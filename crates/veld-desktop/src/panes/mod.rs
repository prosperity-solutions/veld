//! Embedded browser panes: `veldDesktop.browser`.
//!
//! The /ide page owns every pane's *geometry and intent* (which URL, which device,
//! which zoom, where on screen); this module is the applier. Each pane is a CEF
//! windowed child browser stacked above its window's `/ide` browser, positioned at
//! the rect the page sends. The page-side contract is `browserHost.ts`; the
//! behaviour being ported is `desktop/src/browserViews.js`, cited by requirement
//! number (`R<n>`) from `specs/browser.md`.
//!
//! **One table, one thread.** Everything lives in thread-locals on the UI thread,
//! which is where the bridge, every CEF handler and GPUI's main thread already run.
//! A handler finds its pane by *serial* (a counter, never reused), not by view id:
//! the page recreates a view under the same id on a session switch, and the old
//! browser's late callbacks must not land on the new one.
//!
//! **Never call CEF or the DevTools helper from inside a table borrow.** Several CEF
//! calls re-enter a handler synchronously (`set_focus` raises `on_set_focus`; a
//! refused protocol message runs its continuation at once), and a borrow held across
//! one is a panic. Every function below copies what it needs out of the table, lets
//! go, and only then talks to CEF.
//!
//! **Isolation.** A pane has no bridge: the renderer injects `veldDesktop` only into
//! a browser created with the `ide` role in its extra info, and a pane is created
//! with none. It is never registered as an `/ide` browser, so the bridge refuses
//! anything it sends. Its navigations are limited to http(s) (`on_before_browse`).

pub mod cdp;
mod client;
mod perm;
mod profiles;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Instant;

use cef::*;
use serde_json::{Value, json};
use veld_desktop_core::base_background::{BaseBackgroundEntry, base_background};
use veld_desktop_core::browser_menu::MenuId;
use veld_desktop_core::browser_pane::{
    CdpTag, FindPlan, MAX_PANES, PaneError, PaneState, argb, background_params, cdp_plan,
    cdp_report, contains, device_metrics_params, emulation_needs_reload, find_plan, pane_rect,
    radius_dip, reported_url, state_json,
};
use veld_desktop_core::focus_steal::FocusEntry;
use veld_desktop_core::validate::{
    Emulation, MediaOverrides, is_profile_name, is_view_id, partition_for, safe_color,
    safe_emulation, safe_media, safe_radius, safe_scale, safe_url, safe_zoom,
};
use veld_desktop_core::window_state::{Bounds, emulation_scale};

use crate::bridge::Reply;
use crate::platform;

/// The menu a right-click raised, kept until it is dismissed or chosen: the params
/// are copied at build time because the CEF object is not valid afterwards.
pub struct FrozenMenu {
    pub ids: Vec<MenuId>,
    pub params: veld_desktop_core::browser_menu::ContextMenuParams,
    pub x: i32,
    pub y: i32,
}

pub struct Pane {
    pub window_id: u64,
    pub view_id: String,
    pub profile: String,
    pub parent: platform::Parent,
    pub browser: Option<Browser>,
    /// Loaded once the browser exists and its emulation has been applied.
    pub initial_url: Option<String>,
    /// The one non-http(s) URL this pane may load: the self-test's `data:` page.
    pub allowed_url: Option<String>,
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
    pub rect: Option<Bounds>,
    pub visible: bool,
    pub scale: f64,
    pub radius: u32,
    pub emulation: Option<Emulation>,
    pub media: Option<MediaOverrides>,
    pub applied_ua: String,
    pub metrics_scale: Option<f64>,
    pub held: bool,
    pub touch_active: bool,
    pub media_active: bool,
    pub safe_area_active: bool,
    pub zoom: f64,
    pub surface: String,
    pub frame_ready: bool,
    pub error: Option<PaneError>,
    /// A certificate error was just reported: the load error that follows the same
    /// failure must not replace it.
    pub cert_pending: bool,
    pub focus: FocusEntry,
    pub dev_tools_open: bool,
    pub menu: Option<FrozenMenu>,
    pub registration: Option<Registration>,
    /// We asked for it to close (as opposed to the page's `window.close()`).
    pub disposed: bool,
    /// A hidden pane a session clear created to carry its protocol messages.
    pub carrier: bool,
    pub selftest: bool,
}

struct Panes {
    next_serial: u64,
    table: BTreeMap<u64, Pane>,
    /// Live panes only: a disposed pane leaves this at once and the table when its
    /// browser has closed.
    index: HashMap<(u64, String), u64>,
    /// Windows whose page armed pointer forwarding (a resize drag).
    armed: HashSet<u64>,
}

thread_local! {
    static PANES: RefCell<Panes> = RefCell::new(Panes {
        next_serial: 1,
        table: BTreeMap::new(),
        index: HashMap::new(),
        armed: HashSet::new(),
    });
    static PERMS: RefCell<perm::Permissions> = RefCell::new(perm::Permissions::default());
    static SELFTEST: RefCell<Option<String>> = const { RefCell::new(None) };
    static PANE_LOADED: Cell<bool> = const { Cell::new(false) };
}

fn with<T>(f: impl FnOnce(&mut Panes) -> T) -> T {
    PANES.with(|p| f(&mut p.borrow_mut()))
}

fn with_pane<T>(serial: u64, f: impl FnOnce(&mut Pane) -> T) -> Option<T> {
    with(|t| t.table.get_mut(&serial).map(f))
}

pub fn with_perms<T>(f: impl FnOnce(&mut perm::Permissions) -> T) -> T {
    PERMS.with(|p| f(&mut p.borrow_mut()))
}

/// Like [`with_perms`], but `None` instead of a panic if a callback re-entered while
/// the permission table was already borrowed (CEF raising a dismissal from inside
/// the `cont` that answered it).
pub fn try_with_perms<T>(f: impl FnOnce(&mut perm::Permissions) -> T) -> Option<T> {
    PERMS.with(|p| p.try_borrow_mut().ok().map(|mut p| f(&mut p)))
}

/// Monotonic milliseconds since the first call: the clock the focus guard and the
/// prompt table share.
pub fn now_ms() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

pub fn push_to(window_id: u64, channel: &str, payload: &Value) {
    crate::windows::push(window_id, channel, payload);
}

/// Set up the profile root and the stored permissions, and note the self-test pane.
pub fn init(root: PathBuf, selftest_pane: Option<String>) {
    profiles::init(root.clone());
    PERMS.with(|p| *p.borrow_mut() = perm::Permissions::load(root.join("permissions.json")));
    SELFTEST.with(|s| *s.borrow_mut() = selftest_pane);
}

// ---------------------------------------------------------------------------
// Lookups
// ---------------------------------------------------------------------------

fn serial_of(window_id: u64, view_id: &str) -> Option<u64> {
    with(|t| t.index.get(&(window_id, view_id.to_owned())).copied())
}

/// `(serial)` of the pane a payload's `viewId` names in `window_id`.
fn target(window_id: u64, payload: &Value) -> Option<u64> {
    serial_of(window_id, payload.get("viewId")?.as_str()?)
}

fn browser_of(serial: u64) -> Option<Browser> {
    with_pane(serial, |p| p.browser.clone()).flatten()
}

/// What the permission code needs to know about a pane.
pub fn pane_facts(serial: u64) -> Option<(u64, String, String, String)> {
    with_pane(serial, |p| {
        (
            p.window_id,
            p.profile.clone(),
            p.view_id.clone(),
            p.url.clone(),
        )
    })
}

/// Any live browser of `profile`, in any window.
pub fn browser_of_profile(profile: &str) -> Option<Browser> {
    with(|t| {
        t.table
            .values()
            .find(|p| p.profile == profile && !p.disposed)
            .and_then(|p| p.browser.clone())
    })
}

pub fn urls_of_profile(profile: &str) -> Vec<String> {
    with(|t| {
        t.table
            .values()
            .filter(|p| p.profile == profile && !p.disposed)
            .map(|p| p.url.clone())
            .collect()
    })
}

fn host_zoom(window_id: u64) -> f64 {
    crate::registry::with_window(window_id, |w| w.zoom).unwrap_or(1.0)
}

// ---------------------------------------------------------------------------
// State pushes
// ---------------------------------------------------------------------------

fn state_of(p: &Pane, error: Option<Option<&PaneError>>) -> Value {
    state_json(
        &PaneState {
            view_id: &p.view_id,
            url: reported_url(&p.url),
            title: &p.title,
            loading: p.loading,
            can_go_back: p.can_back,
            can_go_forward: p.can_forward,
            profile: &p.profile,
            touch_active: p.touch_active,
            media_active: p.media_active,
            safe_area_active: p.safe_area_active,
            dev_tools_open: p.dev_tools_open,
        },
        error,
    )
}

/// Push `veld:browser:state`. `error`: `None` leaves the key out, `Some(None)` clears
/// a sticky error, `Some(Some(e))` sets one (and remembers it on the pane).
pub fn push_state(serial: u64, error: Option<Option<PaneError>>) {
    let Some((window_id, payload, carrier)) = with_pane(serial, |p| {
        if let Some(e) = &error {
            p.error = e.clone();
        }
        let payload = state_of(p, error.as_ref().map(Option::as_ref));
        (p.window_id, payload, p.carrier)
    }) else {
        return;
    };
    if !carrier {
        push_to(window_id, "veld:browser:state", &payload);
    }
}

/// The per-site permission panel's state for the pane's current site.
pub fn push_permissions(serial: u64) {
    let Some((window_id, profile, view_id, url)) = pane_facts(serial) else {
        return;
    };
    let mut payload = with_perms(|perms| perm::site_state(perms, window_id, &profile, &url));
    payload["viewId"] = json!(view_id);
    push_to(window_id, "veld:browser:permissions", &payload);
}

// ---------------------------------------------------------------------------
// Creating and destroying
// ---------------------------------------------------------------------------

/// `veld:browser:reset`: drop every pane this window's previous page left.
pub fn reset(window_id: u64) -> Value {
    dispose_window(window_id);
    Value::Null
}

/// `veld:browser:create` (R2-R9). Resolves to the pane's state, or `null` when the
/// sender's window is not known to the shell.
pub fn create(window_id: u64, payload: &Value) -> Result<Value, String> {
    create_with(window_id, payload, None)
}

/// [`create`] for the self-test: the same path, with one URL allowed past the http(s)
/// gate so a `data:` page can stand in for a dev server.
pub fn create_selftest(window_id: u64, url: &str) -> Result<Value, String> {
    let payload = json!({ "viewId": "selftest-pane", "profile": "default" });
    create_with(window_id, &payload, Some(url.to_owned()))
}

fn create_with(
    window_id: u64,
    payload: &Value,
    selftest_url: Option<String>,
) -> Result<Value, String> {
    let view = payload.get("viewId").cloned().unwrap_or(Value::Null);
    if !is_view_id(&view) {
        return Err("invalid view id".to_owned());
    }
    let view_id = view.as_str().unwrap_or_default().to_owned();
    let profile = match payload.get("profile") {
        Some(Value::String(s)) => {
            if !is_profile_name(&Value::String(s.clone())) {
                return Err("invalid profile name".to_owned());
            }
            s.clone()
        }
        _ => "default".to_owned(),
    };
    let Some(parent) = crate::shell::parent_of(window_id) else {
        return Ok(Value::Null);
    };
    if let Some(serial) = serial_of(window_id, &view_id) {
        return Ok(with_pane(serial, |p| state_of(p, None)).unwrap_or(Value::Null));
    }
    let live = with(|t| {
        t.index
            .keys()
            .filter(|(w, v)| *w == window_id && !v.starts_with('\0'))
            .count()
    });
    if live >= MAX_PANES {
        return Err(format!("too many browser panes (max {MAX_PANES})"));
    }
    let url = match &selftest_url {
        Some(u) => Some(u.clone()),
        None => payload.get("url").and_then(safe_url),
    };
    let pane = Pane {
        window_id,
        view_id: view_id.clone(),
        profile,
        parent,
        browser: None,
        initial_url: url.clone(),
        allowed_url: selftest_url.clone(),
        url: String::new(),
        title: String::new(),
        loading: url.is_some(),
        can_back: false,
        can_forward: false,
        rect: None,
        visible: true,
        scale: 1.0,
        radius: 0,
        emulation: payload.get("emulation").and_then(safe_emulation),
        media: payload.get("media").and_then(safe_media),
        applied_ua: String::new(),
        metrics_scale: None,
        held: false,
        touch_active: false,
        media_active: false,
        safe_area_active: false,
        zoom: payload.get("zoom").and_then(safe_zoom).unwrap_or(1.0),
        surface: payload
            .get("background")
            .and_then(safe_color)
            .unwrap_or_else(|| "#ffffff".to_owned()),
        frame_ready: false,
        error: None,
        cert_pending: false,
        focus: FocusEntry::default(),
        dev_tools_open: false,
        menu: None,
        registration: None,
        disposed: false,
        carrier: false,
        selftest: selftest_url.is_some(),
    };
    let serial = insert(pane);
    if !spawn_browser(serial) {
        remove(serial);
        return Err("could not create the browser pane".to_owned());
    }
    Ok(with_pane(serial, |p| state_of(p, None)).unwrap_or(Value::Null))
}

fn insert(pane: Pane) -> u64 {
    with(|t| {
        let serial = t.next_serial;
        t.next_serial += 1;
        t.index
            .insert((pane.window_id, pane.view_id.clone()), serial);
        t.table.insert(serial, pane);
        serial
    })
}

fn remove(serial: u64) {
    with(|t| {
        if let Some(p) = t.table.remove(&serial) {
            let key = (p.window_id, p.view_id.clone());
            if t.index.get(&key) == Some(&serial) {
                t.index.remove(&key);
            }
        }
    });
}

/// A hidden pane in `profile` for a session clear, when the profile has none open.
pub fn create_carrier(window_id: u64, profile: &str) -> Option<u64> {
    let parent = crate::shell::parent_of(window_id)?;
    // A name no page can send (view ids are alphanumeric, `-` and `_`).
    let view_id = format!("\0carrier-{}", with(|t| t.next_serial));
    let pane = Pane {
        window_id,
        view_id,
        profile: profile.to_owned(),
        parent,
        browser: None,
        initial_url: None,
        allowed_url: None,
        url: String::new(),
        title: String::new(),
        loading: false,
        can_back: false,
        can_forward: false,
        rect: None,
        visible: false,
        scale: 1.0,
        radius: 0,
        emulation: None,
        media: None,
        applied_ua: String::new(),
        metrics_scale: None,
        held: false,
        touch_active: false,
        media_active: false,
        safe_area_active: false,
        zoom: 1.0,
        surface: "#ffffff".to_owned(),
        frame_ready: false,
        error: None,
        cert_pending: false,
        focus: FocusEntry::default(),
        dev_tools_open: false,
        menu: None,
        registration: None,
        disposed: false,
        carrier: true,
        selftest: false,
    };
    let serial = insert(pane);
    if spawn_browser(serial) {
        Some(serial)
    } else {
        remove(serial);
        None
    }
}

/// Ask CEF for the browser of `serial`. Creation is asynchronous: the browser
/// arrives in `client::on_after_created`.
fn spawn_browser(serial: u64) -> bool {
    let Some((parent, profile, entry)) = with_pane(serial, |p| {
        (
            p.parent,
            p.profile.clone(),
            BaseBackgroundEntry {
                surface: p.surface.clone(),
                frame_ready: false,
            },
        )
    }) else {
        return false;
    };
    let Some(mut context) = profiles::context_for(&profile) else {
        return false;
    };
    // 1x1 at the parent's origin and hidden until the first bounds arrive: the page
    // sends the real rect a frame after `create`, and a view at a default size would
    // flash over the window in between.
    let info = platform::child_window_info(parent, 1, 1);
    let settings = BrowserSettings {
        background_color: argb(base_background(&entry)).unwrap_or(0xFFFF_FFFF),
        ..Default::default()
    };
    let mut cef_client = client::new_pane_client(serial);
    let created = browser_host_create_browser(
        Some(&info),
        Some(&mut cef_client),
        Some(&CefString::from("about:blank")),
        Some(&settings),
        None::<&mut DictionaryValue>,
        Some(&mut context),
    );
    created == 1
}

/// `veld:browser:destroy` (R16).
pub fn destroy(window_id: u64, payload: &Value) -> Value {
    if let Some(view) = payload.get("viewId").and_then(Value::as_str) {
        with_perms(|p| perm::abandon_for(p, window_id, Some(view)));
        if let Some(serial) = serial_of(window_id, view) {
            dispose_serial(serial);
        }
    }
    Value::Null
}

/// Close one pane's browser. The table entry stays until `on_before_close`.
pub fn dispose_serial(serial: u64) {
    let Some(browser) = with(|t| {
        let p = t.table.get_mut(&serial)?;
        p.disposed = true;
        let key = (p.window_id, p.view_id.clone());
        let browser = p.browser.clone();
        if t.index.get(&key) == Some(&serial) {
            t.index.remove(&key);
        }
        Some(browser)
    }) else {
        return;
    };
    // Not created yet: `browser_created` closes it on arrival.
    if let Some(host) = browser.and_then(|b| b.host()) {
        host.close_browser(1);
    }
}

/// Every pane of a window (it is closing, or its page reloaded).
pub fn dispose_window(window_id: u64) {
    with_perms(|p| perm::abandon_for(p, window_id, None));
    with(|t| {
        t.armed.remove(&window_id);
    });
    let serials: Vec<u64> = with(|t| {
        t.table
            .iter()
            .filter(|(_, p)| p.window_id == window_id && !p.disposed)
            .map(|(s, _)| *s)
            .collect()
    });
    for serial in serials {
        dispose_serial(serial);
    }
}

/// The quit sequence: close every pane's browser.
pub fn close_all() {
    let serials: Vec<u64> = with(|t| {
        t.table
            .iter()
            .filter(|(_, p)| !p.disposed)
            .map(|(s, _)| *s)
            .collect()
    });
    for serial in serials {
        dispose_serial(serial);
    }
}

/// Browsers not yet closed, for the quit sequence to wait on.
pub fn open_count() -> usize {
    with(|t| t.table.values().filter(|p| p.browser.is_some()).count())
}

/// Called by the life-span handler when a browser exists.
pub(crate) fn browser_created(serial: u64, browser: Browser) {
    let disposed = with_pane(serial, |p| {
        p.browser = Some(browser.clone());
        p.disposed
    })
    .unwrap_or(true);
    if disposed {
        if let Some(host) = browser.host() {
            host.close_browser(1);
        }
        return;
    }
    let registration = cdp::observe(&browser);
    with_pane(serial, |p| p.registration = registration);
    apply_geometry(serial);
    apply_zoom(serial);
    apply_background(serial);
    // The emulated user agent and touch support are read by a document while it
    // loads, so they go in before the first load (R9).
    apply_cdp(serial, After::LoadInitial);
}

/// Called by the life-span handler when a browser has closed.
pub(crate) fn browser_closed(serial: u64, browser_id: i32) {
    cdp::browser_closed(browser_id);
    remove(serial);
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// `veld:browser:bounds` (R26-R32).
pub fn set_bounds(window_id: u64, payload: &Value) -> Value {
    let Some(serial) = target(window_id, payload) else {
        return Value::Null;
    };
    let host = host_zoom(window_id);
    // Rejected, not clamped: a hidden or mid-layout pane reports a zero box.
    let Some(rect) = payload.get("rect").and_then(|r| pane_rect(r, host)) else {
        return Value::Null;
    };
    let scale = safe_scale(payload.get("scale").unwrap_or(&Value::Null));
    let radius = safe_radius(payload.get("radius").unwrap_or(&Value::Null));
    let rescale = with_pane(serial, |p| {
        p.rect = Some(rect);
        p.scale = scale;
        p.radius = radius;
        // Only a changed factor re-asserts the metrics: that relayouts the page.
        p.emulation.is_some() && p.metrics_scale != Some(emulation_scale(scale, host))
    })
    .unwrap_or(false);
    apply_geometry(serial);
    if rescale {
        apply_cdp(serial, After::Nothing);
    }
    Value::Null
}

/// Place the pane's view from what the table holds.
fn apply_geometry(serial: u64) {
    let Some((browser, parent, rect, visible, radius, window_id)) = with_pane(serial, |p| {
        (
            p.browser.clone(),
            p.parent,
            p.rect,
            p.visible,
            p.radius,
            p.window_id,
        )
    }) else {
        return;
    };
    let Some(host) = browser.and_then(|b| b.host()) else {
        return;
    };
    let handle = host.window_handle();
    if let Some(rect) = rect {
        let (_, parent_height) = platform::content_size(parent);
        platform::place_child(handle, parent_height, rect);
        let radius = radius_dip(radius, host_zoom(window_id));
        platform::set_child_radius(handle, f64::from(radius));
    }
    // Hidden until the first accepted bounds: see `spawn_browser`.
    platform::set_child_visible(handle, visible && rect.is_some());
    host.was_resized();
}

/// `veld:browser:visible` (R33).
pub fn set_visible(window_id: u64, payload: &Value) -> Value {
    if let Some(serial) = target(window_id, payload) {
        let visible = payload
            .get("visible")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        with_pane(serial, |p| p.visible = visible);
        apply_geometry(serial);
    }
    Value::Null
}

/// The window's own page moved (zoom, resize): re-place every pane's radius, which
/// is in the page's zoomed pixels. Cheap, and called from the shell tick.
pub fn window_resized(window_id: u64) {
    let serials: Vec<u64> = with(|t| {
        t.table
            .iter()
            .filter(|(_, p)| p.window_id == window_id && !p.disposed && p.rect.is_some())
            .map(|(s, _)| *s)
            .collect()
    });
    for serial in serials {
        apply_geometry(serial);
    }
}

// ---------------------------------------------------------------------------
// Navigation
// ---------------------------------------------------------------------------

/// `veld:browser:navigate` (R10): http(s) only.
pub fn navigate(window_id: u64, payload: &Value) -> Result<Value, String> {
    let Some(serial) = target(window_id, payload) else {
        return Ok(Value::Null);
    };
    let Some(url) = payload.get("url").and_then(safe_url) else {
        return Err("Not an http(s) address".to_owned());
    };
    match browser_of(serial) {
        Some(browser) => {
            if let Some(frame) = browser.main_frame() {
                frame.load_url(Some(&CefString::from(url.as_str())));
            }
        }
        None => {
            with_pane(serial, |p| p.initial_url = Some(url));
        }
    }
    Ok(Value::Null)
}

/// `veld:browser:command` (R11).
pub fn command(window_id: u64, payload: &Value) -> Value {
    let Some(serial) = target(window_id, payload) else {
        return Value::Null;
    };
    let Some(browser) = browser_of(serial) else {
        return Value::Null;
    };
    match payload.get("command").and_then(Value::as_str) {
        Some("back") => browser.go_back(),
        Some("forward") => browser.go_forward(),
        Some("reload") => browser.reload(),
        Some("stop") => browser.stop_load(),
        Some("focus") => {
            // An explicit request vouches for the focus that follows (the guard).
            with_pane(serial, |p| p.focus.requested_at = now_ms());
            if let Some(host) = browser.host() {
                host.set_focus(1);
            }
        }
        _ => {}
    }
    Value::Null
}

// ---------------------------------------------------------------------------
// Emulation
// ---------------------------------------------------------------------------

/// What to do once an emulation batch has been answered.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum After {
    Nothing,
    /// The emulated user agent changed: the page has to be reloaded to see it.
    Reload,
    /// A fresh pane: now it may load.
    LoadInitial,
}

fn run_after(serial: u64, after: After) {
    match after {
        After::Nothing => {}
        After::Reload => {
            if let Some(b) = browser_of(serial) {
                b.reload();
            }
        }
        After::LoadInitial => {
            let url = with_pane(serial, |p| p.initial_url.take()).flatten();
            if let (Some(url), Some(browser)) = (url, browser_of(serial))
                && let Some(frame) = browser.main_frame()
            {
                frame.load_url(Some(&CefString::from(url.as_str())));
            }
        }
    }
}

struct Batch {
    results: RefCell<Vec<(CdpTag, bool)>>,
    remaining: Cell<usize>,
}

/// Make the pane's device, user agent, touch, media and safe-area overrides match
/// what it was asked for (R39-R46). Idempotent: every call replaces the last, so
/// "last caller wins" needs no queue.
fn apply_cdp(serial: u64, after: After) {
    let Some((browser, emulation, media, held, metrics_on, ua_applied, window_id)) =
        with_pane(serial, |p| {
            (
                p.browser.clone(),
                p.emulation.clone(),
                p.media.clone(),
                p.held,
                p.metrics_scale.is_some(),
                p.applied_ua.clone(),
                p.window_id,
            )
        })
    else {
        return;
    };
    let Some(browser) = browser else { return };
    let host = host_zoom(window_id);
    let plan = cdp_plan(emulation.as_ref(), media.as_ref(), held);
    let want_ua = emulation
        .as_ref()
        .and_then(|e| e.user_agent.clone())
        .unwrap_or_default();
    let ua_call = want_ua != ua_applied;
    let metrics_call = emulation.is_some() || metrics_on;
    let total = plan.len() + usize::from(ua_call) + usize::from(metrics_call);
    if total == 0 {
        run_after(serial, after);
        return;
    }
    let scale = with_pane(serial, |p| p.scale).unwrap_or(1.0);
    with_pane(serial, |p| {
        p.applied_ua = want_ua.clone();
        p.metrics_scale = emulation.as_ref().map(|_| emulation_scale(scale, host));
    });
    let batch = Rc::new(Batch {
        results: RefCell::new(Vec::new()),
        remaining: Cell::new(total),
    });
    let finish: Rc<dyn Fn()> = {
        let batch = batch.clone();
        let emulation = emulation.clone();
        let media = media.clone();
        Rc::new(move || {
            if batch.remaining.get() != 0 {
                return;
            }
            let results = batch.results.borrow().clone();
            let (touch, media_on, safe) = cdp_report(emulation.as_ref(), media.as_ref(), &results);
            with_pane(serial, |p| {
                p.touch_active = touch;
                p.media_active = media_on;
                p.safe_area_active = safe;
                p.held = touch || media_on || safe;
            });
            push_state(serial, None);
            run_after(serial, after);
        })
    };
    let done = |tag: Option<CdpTag>| -> Box<dyn FnOnce(cdp::Reply)> {
        let batch = batch.clone();
        let finish = finish.clone();
        Box::new(move |reply| {
            if let Some(tag) = tag {
                batch.results.borrow_mut().push((tag, reply.ok));
            }
            batch.remaining.set(batch.remaining.get().saturating_sub(1));
            finish();
        })
    };
    if metrics_call {
        match &emulation {
            Some(e) => cdp::send(
                &browser,
                "Emulation.setDeviceMetricsOverride",
                &device_metrics_params(e, emulation_scale(scale, host)),
                Some(done(None)),
            ),
            None => cdp::send(
                &browser,
                "Emulation.clearDeviceMetricsOverride",
                &json!({}),
                Some(done(None)),
            ),
        };
    }
    if ua_call {
        // An empty override is "the browser's own", which is how it is cleared.
        cdp::send(
            &browser,
            "Emulation.setUserAgentOverride",
            &json!({ "userAgent": want_ua }),
            Some(done(None)),
        );
    }
    for call in plan {
        cdp::send(
            &browser,
            call.method,
            &call.params,
            Some(done(Some(call.tag))),
        );
    }
}

/// `veld:browser:emulate` (R40-R42).
pub fn emulate(window_id: u64, payload: &Value) -> Value {
    let Some(serial) = target(window_id, payload) else {
        return Value::Null;
    };
    let next = payload.get("emulation").and_then(safe_emulation);
    let reload = with_pane(serial, |p| {
        let reload = emulation_needs_reload(p.emulation.as_ref(), next.as_ref());
        p.emulation = next;
        reload && !p.url.is_empty()
    })
    .unwrap_or(false);
    apply_cdp(
        serial,
        if reload {
            After::Reload
        } else {
            After::Nothing
        },
    );
    Value::Null
}

/// `veld:browser:media` (R44-R45).
pub fn set_media(window_id: u64, payload: &Value) -> Value {
    if let Some(serial) = target(window_id, payload) {
        let next = payload.get("media").and_then(safe_media);
        with_pane(serial, |p| p.media = next);
        apply_cdp(serial, After::Nothing);
    }
    Value::Null
}

/// Apply the pane's page zoom (R43). Chromium's zoom level is logarithmic,
/// factor = 1.2^level.
fn apply_zoom(serial: u64) {
    let Some((browser, zoom)) = with_pane(serial, |p| (p.browser.clone(), p.zoom)) else {
        return;
    };
    if let Some(host) = browser.and_then(|b| b.host()) {
        host.set_zoom_level(zoom.ln() / 1.2f64.ln());
    }
}

/// `veld:browser:zoom` (R37-R38).
pub fn set_zoom(window_id: u64, payload: &Value) -> Value {
    if let (Some(serial), Some(zoom)) = (
        target(window_id, payload),
        payload.get("zoom").and_then(safe_zoom),
    ) {
        with_pane(serial, |p| p.zoom = zoom);
        apply_zoom(serial);
    }
    Value::Null
}

/// The colour under a pane: the page's theme surface until a frame has committed,
/// white after (R47-R49). Applied to the browser as a protocol override and given to
/// the view at creation.
fn apply_background(serial: u64) {
    let Some((browser, surface, frame_ready)) = with_pane(serial, |p| {
        (p.browser.clone(), p.surface.clone(), p.frame_ready)
    }) else {
        return;
    };
    let colour = base_background(&BaseBackgroundEntry {
        surface,
        frame_ready,
    })
    .to_owned();
    if let (Some(browser), Some(params)) = (browser, background_params(&colour)) {
        cdp::send(
            &browser,
            "Emulation.setDefaultBackgroundColorOverride",
            &params,
            None,
        );
    }
}

/// `veld:browser:background` (R47): window-wide.
pub fn set_background(window_id: u64, payload: &Value) -> Value {
    let Some(colour) = payload.get("background").and_then(safe_color) else {
        return Value::Null;
    };
    let serials: Vec<u64> = with(|t| {
        t.table
            .iter_mut()
            .filter(|(_, p)| p.window_id == window_id && !p.disposed)
            .map(|(s, p)| {
                p.surface = colour.clone();
                *s
            })
            .collect()
    });
    for serial in serials {
        apply_background(serial);
    }
    Value::Null
}

/// A main frame committed (or started): the pane has something to paint now, and its
/// zoom, which Chromium keeps per origin, is asserted again (R43).
pub(crate) fn frame_started(serial: u64) {
    let first =
        with_pane(serial, |p| !std::mem::replace(&mut p.frame_ready, true)).unwrap_or(false);
    with_pane(serial, |p| p.focus.nav_started_at = now_ms());
    apply_zoom(serial);
    if first {
        apply_background(serial);
    }
}

// ---------------------------------------------------------------------------
// DevTools, find, capture
// ---------------------------------------------------------------------------

/// `veld:browser:devtools` (R50): always its own window, never docked inside the
/// pane's box, where it would fight the page's bounds mirroring.
pub fn dev_tools(window_id: u64, payload: &Value) -> Value {
    let Some(serial) = target(window_id, payload) else {
        return Value::Null;
    };
    let Some(host) = browser_of(serial).and_then(|b| b.host()) else {
        return Value::Null;
    };
    let open = host.has_dev_tools() == 1;
    match (payload.get("action").and_then(Value::as_str), open) {
        (Some("toggle"), true) | (Some("close"), true) => host.close_dev_tools(),
        (Some("toggle"), false) | (Some("open"), false) => open_dev_tools(&host, None),
        _ => {}
    }
    refresh_dev_tools_state(serial);
    Value::Null
}

/// Open DevTools in a window of its own, optionally inspecting the element at
/// `at` (page coordinates).
pub fn open_dev_tools(host: &BrowserHost, at: Option<Point>) {
    let info = WindowInfo {
        runtime_style: RuntimeStyle::ALLOY,
        ..Default::default()
    };
    host.show_dev_tools(
        Some(&info),
        None::<&mut Client>,
        Some(&BrowserSettings::default()),
        at.as_ref(),
    );
}

fn refresh_dev_tools_state(serial: u64) {
    let Some(host) = browser_of(serial).and_then(|b| b.host()) else {
        return;
    };
    let open = host.has_dev_tools() == 1;
    let changed = with_pane(serial, |p| {
        std::mem::replace(&mut p.dev_tools_open, open) != open
    })
    .unwrap_or(false);
    if changed {
        push_state(serial, None);
    }
}

/// `veld:browser:find` (R55-R56).
pub fn find(window_id: u64, payload: &Value) -> Value {
    let Some(serial) = target(window_id, payload) else {
        return Value::Null;
    };
    let Some(host) = browser_of(serial).and_then(|b| b.host()) else {
        return Value::Null;
    };
    let action = payload.get("action").and_then(Value::as_str).unwrap_or("");
    let text = payload.get("text").and_then(Value::as_str).unwrap_or("");
    let search = |t: &str, forward: i32, next: i32| {
        host.find(Some(&CefString::from(t)), forward, 0, next);
    };
    match find_plan(action, text) {
        FindPlan::Stop => host.stop_finding(1),
        FindPlan::Start(t) => search(&t, 1, 0),
        FindPlan::Next(t) => search(&t, 1, 1),
        FindPlan::Previous(t) => search(&t, 0, 1),
        FindPlan::Noop => {}
    }
    Value::Null
}

/// `veld:browser:capture` (R51): a still of the pane as a data URL, `null` when
/// there is nothing to capture.
pub fn capture(window_id: u64, payload: &Value, reply: Reply) {
    let (Some(serial), true) = (target(window_id, payload), true) else {
        return reply(Ok(Value::Null));
    };
    let live = with_pane(serial, |p| {
        (p.visible && p.rect.is_some(), p.browser.clone())
    });
    let Some((true, Some(browser))) = live else {
        // A hidden view paints nothing: the page already holds its still.
        return reply(Ok(Value::Null));
    };
    cdp::send(
        &browser,
        "Page.captureScreenshot",
        &json!({ "format": "jpeg", "quality": 80 }),
        Some(Box::new(move |r| {
            let data = r
                .result
                .get("data")
                .and_then(Value::as_str)
                .filter(|_| r.ok)
                .map(|d| format!("data:image/jpeg;base64,{d}"));
            reply(Ok(data.map_or(Value::Null, Value::String)));
        })),
    );
}

// ---------------------------------------------------------------------------
// Pointer forwarding, focus
// ---------------------------------------------------------------------------

/// `veld:browser:drag` (R59): window-wide, and view-less on purpose.
pub fn drag(window_id: u64, payload: &Value) -> Value {
    let on = payload.get("dragging").and_then(Value::as_bool) == Some(true);
    with(|t| {
        if on {
            t.armed.insert(window_id);
        } else {
            t.armed.remove(&window_id);
        }
    });
    Value::Null
}

/// A mouse move or release over a window, from the app's event monitor: `(x, y)`
/// in the content view's points, top-left origin. Forwarded to the page as the
/// pointer of the pane it is over, while the page has armed forwarding (R60).
pub fn pointer(window_id: u64, kind: crate::native::PointerKind, x: f64, y: f64) {
    let hits: Vec<String> = with(|t| {
        if !t.armed.contains(&window_id) {
            return Vec::new();
        }
        t.table
            .values()
            .filter(|p| {
                p.window_id == window_id
                    && !p.disposed
                    && p.visible
                    && p.rect.as_ref().is_some_and(|r| contains(r, x, y))
            })
            .map(|p| p.view_id.clone())
            .collect()
    });
    let zoom = host_zoom(window_id);
    let ty = match kind {
        crate::native::PointerKind::Move => "mouseMove",
        crate::native::PointerKind::Up => "mouseUp",
    };
    for view_id in hits {
        push_to(
            window_id,
            "veld:browser:pointer",
            &json!({ "viewId": view_id, "type": ty, "x": x / zoom, "y": y / zoom }),
        );
    }
}

/// A pane took the keyboard. Returns whether it is news (it did not hold it already).
pub(crate) fn note_focus(serial: u64) -> bool {
    with(|t| {
        let Some(window_id) = t.table.get(&serial).map(|p| p.window_id) else {
            return false;
        };
        for (s, p) in t.table.iter_mut() {
            if p.window_id == window_id && *s != serial {
                p.focus.focused = false;
            }
        }
        t.table
            .get_mut(&serial)
            .is_some_and(|p| !std::mem::replace(&mut p.focus.focused, true))
    })
}

/// The `/ide` page got the keyboard back: no pane has it. There is no blur event
/// from a windowed child, so this is how the guard learns a pane lost focus.
pub fn ide_got_focus(window_id: u64) {
    with(|t| {
        for p in t.table.values_mut().filter(|p| p.window_id == window_id) {
            p.focus.focused = false;
        }
    });
}

// ---------------------------------------------------------------------------
// Permissions channels
// ---------------------------------------------------------------------------

/// `veld:browser:policy` (R77).
pub fn set_policy(window_id: u64, payload: &Value) -> Value {
    with_perms(|p| perm::set_policy(p, window_id, payload));
    Value::Null
}

/// `veld:browser:permission-reply` (R84).
pub fn permission_reply(window_id: u64, payload: &Value) -> Value {
    let id = payload.get("requestId").and_then(Value::as_u64);
    let verdict = payload.get("verdict").and_then(Value::as_str).unwrap_or("");
    if let Some(id) = id {
        let serial = with_perms(|p| perm::reply(p, window_id, id, verdict));
        if let Some(serial) = serial {
            push_permissions(serial);
        }
    }
    Value::Null
}

/// `veld:browser:permission-abandon` (R85).
pub fn permission_abandon(window_id: u64, payload: &Value) -> Value {
    if let Some(id) = payload.get("requestId").and_then(Value::as_u64) {
        with_perms(|p| perm::abandon(p, window_id, id));
    }
    Value::Null
}

/// `veld:browser:permissions` (R91).
pub fn permissions(window_id: u64, payload: &Value) -> Value {
    if let Some(serial) = target(window_id, payload) {
        push_permissions(serial);
    }
    Value::Null
}

/// `veld:browser:set-permission` (R92).
pub fn set_permission(window_id: u64, payload: &Value) -> Value {
    let Some(serial) = target(window_id, payload) else {
        return Value::Null;
    };
    let Some((_, profile, _, _)) = pane_facts(serial) else {
        return Value::Null;
    };
    let origin = payload.get("origin").and_then(Value::as_str).unwrap_or("");
    let permission = payload
        .get("permission")
        .and_then(Value::as_str)
        .unwrap_or("");
    let verdict = payload.get("verdict").and_then(Value::as_str).unwrap_or("");
    with_perms(|p| {
        perm::set_permission(p, &partition_for(&profile), origin, permission, verdict);
    });
    push_permissions(serial);
    Value::Null
}

/// A session was cleared: its permission answers go with its cookies.
pub fn forget_profile_permissions(profile: &str) {
    with_perms(|p| perm::forget_profile(p, profile));
}

// ---------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------

/// `veld:browser:clear-session` (R105-R108). Resolves `true` only once the jar is
/// empty.
pub fn clear_session(window_id: u64, payload: &Value, reply: Reply) {
    let name = payload.get("profile").cloned().unwrap_or(Value::Null);
    if !is_profile_name(&name) {
        return reply(Ok(Value::Bool(false)));
    }
    profiles::clear_session(window_id, name.as_str().unwrap_or_default(), reply);
}

/// Reload every pane of `profile`, in every window.
pub fn reload_profile(profile: &str) {
    let browsers: Vec<Browser> = with(|t| {
        t.table
            .values()
            .filter(|p| p.profile == profile && !p.disposed && !p.carrier)
            .filter_map(|p| p.browser.clone())
            .collect()
    });
    for browser in browsers {
        browser.reload();
    }
}

// ---------------------------------------------------------------------------
// Housekeeping
// ---------------------------------------------------------------------------

/// The shell's tick: answers that never came, expired prompts, session clears in
/// flight, and DevTools windows the user closed.
pub fn tick() {
    cdp::sweep();
    profiles::tick();
    with_perms(perm::expire);
    let open: Vec<u64> = with(|t| {
        t.table
            .iter()
            .filter(|(_, p)| p.dev_tools_open)
            .map(|(s, _)| *s)
            .collect()
    });
    for serial in open {
        refresh_dev_tools_state(serial);
    }
}

// ---------------------------------------------------------------------------
// Self-test
// ---------------------------------------------------------------------------

/// The URL `--selftest-pane` asked for, if any.
pub fn selftest_url() -> Option<String> {
    SELFTEST.with(|s| s.borrow().clone())
}

/// Whether the self-test pane has loaded.
pub fn selftest_pane_loaded() -> bool {
    PANE_LOADED.with(Cell::get)
}

/// The self-test pane's main frame finished loading: say so, place it where a page
/// would, and take a capture through the path the bridge uses.
pub(crate) fn selftest_loaded(serial: u64, url: &str, status: i32) {
    if PANE_LOADED.with(|l| l.replace(true)) {
        return;
    }
    let Some(window_id) = with_pane(serial, |p| p.window_id) else {
        return;
    };
    crate::shell::say(&format!("PANE_LOADED {url} status={status}"));
    // Through the bridge's own entry points, so the self-test covers them.
    let _ = set_bounds(
        window_id,
        &json!({
            "viewId": "selftest-pane",
            "rect": { "x": 40, "y": 80, "width": 400, "height": 300 },
            "scale": 1,
            "radius": 12,
        }),
    );
    let _ = set_visible(
        window_id,
        &json!({ "viewId": "selftest-pane", "visible": true }),
    );
    let (w, h) = with_pane(serial, |p| p.rect.map(|r| (r.width, r.height)))
        .flatten()
        .unwrap_or((0, 0));
    crate::shell::say(&format!("PANE_PLACED {w}x{h}"));
    capture(
        window_id,
        &json!({ "viewId": "selftest-pane" }),
        Box::new(|r| {
            let len = r.ok().and_then(|v| v.as_str().map(str::len)).unwrap_or(0);
            crate::shell::say(&format!("PANE_CAPTURE len={len}"));
        }),
    );
}
