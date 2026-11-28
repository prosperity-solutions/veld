//! The GPUI half of the app: windows, their browsers' layout, the waiting-screen
//! flow, quitting, and the tick that keeps shell state current.
//!
//! **One state, one thread.** Everything here lives in a thread-local on the
//! main thread, which is where GPUI, CEF's UI thread and every CEF handler that
//! reaches this file run. Borrows are kept short and **never held across a call
//! into GPUI or CEF**: both can call back into this file (a render calls
//! `sync_window`, a CEF pump calls `browser_created`), and a held borrow would
//! turn that into a panic.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cef::wrapper::message_router::{BrowserSideRouter, MessageRouterBrowserSide};
use cef::*;
use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    Action, AnyWindowHandle, App, AppContext, AsyncApp, Bounds, Context, IntoElement, KeyBinding,
    Menu, MenuItem, OsAction, Render, Styled, TitlebarOptions, Window, WindowBounds, WindowOptions,
    actions, div, point, px, rgb, size,
};
use serde_json::json;
use veld_desktop_core::waiting_screen::{
    TICK_MS, WaitingTracker, installed_cli_path, is_executable_file, render_html,
};
use veld_desktop_core::window_state::{
    WindowKind, can_open_another, next_suffix, slot_for, traffic_light_y,
};

use crate::bridge::cef::{BridgeHandler, push};
use crate::client::{IdeContext, new_ide_client};
use crate::commands::Command;
use crate::daemon::{AppUrlSpec, app_url, html_data_url, reachable};
use crate::registry::{self, WindowShared};
use crate::{cef_host, platform};

actions!(veld, [Quit, Undo, Redo, Cut, Copy, Paste, SelectAll]);

/// Height of the UI's top bar and the diameter of a macOS traffic light, which
/// together place the buttons the OS draws. Keep in sync with `.topbar.electron`
/// in `crates/veld-daemon/ui/src/styles.css`, as `TOPBAR_HEIGHT` in
/// `desktop/src/main.js` is. 14, not the 12 older recipes say: macOS 26 grew the
/// buttons (see the comment there).
const TOPBAR_HEIGHT: f64 = 40.0;
const TRAFFIC_LIGHT_SIZE: f64 = 14.0;
/// Where the lights' left edge sits, in points. Electron's `trafficLightPosition.x`.
const TRAFFIC_LIGHT_X: f32 = 13.0;

/// The window backdrop (`backgroundColor` in Electron), shown while the page has
/// not painted yet: the app's dark base, not a white flash.
const BACKGROUND: u32 = 0x0d0e10;

/// How long the quit sequence waits for the browsers to close before it stops
/// waiting and shuts CEF down regardless.
const QUIT_GRACE: Duration = Duration::from_secs(5);

/// The self-test's budget for a page to load, and how long it lingers after the
/// load so the window is demonstrably up before it quits through the real path.
const SELFTEST_LOAD_BUDGET: Duration = Duration::from_secs(30);
const SELFTEST_LINGER: Duration = Duration::from_millis(1500);

/// Set when the self-test did not get what it needed; the process exits 1.
pub static SELFTEST_FAILED: AtomicBool = AtomicBool::new(false);

/// What the shell was started with.
#[derive(Clone)]
pub struct Config {
    pub base_url: String,
    /// The daemon's origin, from `base_url`.
    pub origin: String,
    /// The process's half of a layout slot: `main` when packaged, a per-process
    /// name otherwise, so a dev run never shares terminals with the installed app.
    pub slot_base: String,
    /// `--selftest [url]`: load this instead of the daemon, then quit by the real
    /// path.
    pub selftest: Option<String>,
}

/// A `-webkit-app-region` rectangle, in the page's DIP, relative to the
/// browser's top-left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DragRegion {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub draggable: bool,
}

/// One window, as the shell tracks it.
struct Win {
    handle: AnyWindowHandle,
    suffix: Option<String>,
    parent: platform::Parent,
    browser: Option<Browser>,
    /// The size last applied to the browser's view, to skip no-op layouts.
    size: (f64, f64),
    /// URLs this shell loaded itself, which the navigation guard lets through
    /// (the waiting page has no origin to compare). Capped: it holds at most the
    /// handful of waiting pages one window ever shows.
    allowed: Vec<String>,
    regions: Vec<DragRegion>,
    fullscreen: bool,
    zoom: f64,
    /// The user (or the page) closed it; the entry stays until CEF has closed
    /// the browser.
    closing: bool,
}

struct State {
    cfg: Config,
    router: Arc<BrowserSideRouter>,
    windows: BTreeMap<u64, Win>,
    next_id: u64,
    started: Instant,
    /// `Some` once quitting has begun.
    quitting: Option<Instant>,
    /// Whether `stop_app_loop` has been asked for.
    stopped: bool,
    /// Self-test: when the first real page finished loading.
    loaded_at: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}

fn print(line: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

// ---------------------------------------------------------------------------
// Hooks called by the CEF handlers
// ---------------------------------------------------------------------------

/// A browser exists for `window_id`: remember it and lay it out.
pub fn browser_created(window_id: u64, browser: Browser) {
    let known = with_state(|s| {
        s.windows
            .get_mut(&window_id)
            .map(|w| w.browser = Some(browser))
            .is_some()
    });
    if known == Some(true) {
        sync_window(window_id, true);
    }
}

/// CEF finished closing a browser: the window's entry can go.
pub fn browser_closed(window_id: u64, _browser_id: i32) {
    let last_gone = with_state(|s| {
        s.windows.remove(&window_id);
        s.windows.is_empty()
    });
    // Without a Dock to keep the app alive, no windows means the end. macOS keeps
    // running with none (a click on the Dock icon opens one, see `reopen`).
    if last_gone == Some(true) && !cfg!(target_os = "macos") {
        crate::commands::send(Command::Quit);
    }
}

/// The URLs the navigation guard lets `window_id` load besides `/ide`.
pub fn allowed_urls(window_id: u64) -> Vec<String> {
    with_state(|s| s.windows.get(&window_id).map(|w| w.allowed.clone()))
        .flatten()
        .unwrap_or_default()
}

/// Let `window_id` load `url`, which this shell is about to load itself.
fn allow_url(window_id: u64, url: String) {
    with_state(|s| {
        if let Some(w) = s.windows.get_mut(&window_id) {
            if !w.allowed.contains(&url) {
                w.allowed.push(url);
                if w.allowed.len() > 8 {
                    w.allowed.remove(0);
                }
            }
        }
    });
}

pub fn set_drag_regions(window_id: u64, regions: Vec<DragRegion>) {
    with_state(|s| {
        if let Some(w) = s.windows.get_mut(&window_id) {
            w.regions = regions;
        }
    });
}

/// The main frame of `window_id` finished loading `url`.
pub fn main_frame_loaded(window_id: u64, url: &str, status: i32) {
    let selftest = with_state(|s| {
        // The blank page every browser starts on is not "loaded" for the test's
        // purposes, and neither is the waiting page.
        let real = url != "about:blank";
        if s.cfg.selftest.is_some() && real && s.loaded_at.is_none() {
            s.loaded_at = Some(Instant::now());
            true
        } else {
            false
        }
    });
    if selftest == Some(true) {
        let size = with_state(|s| s.windows.get(&window_id).map(|w| w.size)).flatten();
        print(&format!("LOADED {url} status={status}"));
        if let Some((w, h)) = size {
            print(&format!("LAYOUT {}x{}", w as i32, h as i32));
        }
    }
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// Make `window_id`'s browser fill its window's content view.
///
/// Called from the window's `render` (GPUI re-renders on resize) and from the
/// tick, so a missed event costs at most a tick. `force` re-applies the frame
/// even when the size has not changed, for a browser that has just appeared.
pub fn sync_window(window_id: u64, force: bool) {
    let target = with_state(|s| {
        s.windows
            .get(&window_id)
            .and_then(|w| w.browser.clone().map(|b| (w.parent, b, w.size)))
    })
    .flatten();
    let Some((parent, browser, last)) = target else {
        return;
    };
    let (width, height) = platform::content_size(parent);
    if width < 1.0 || height < 1.0 || (!force && last == (width, height)) {
        return;
    }
    let Some(host) = browser.host() else { return };
    platform::set_child_frame(host.window_handle(), width, height);
    host.was_resized();
    with_state(|s| {
        if let Some(w) = s.windows.get_mut(&window_id) {
            w.size = (width, height);
        }
    });
}

/// A window's content: nothing but the backdrop. The page is a native child view
/// of this one, drawn by CEF.
struct Root {
    id: u64,
}

impl Render for Root {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        sync_window(self.id, false);
        div().size_full().bg(rgb(BACKGROUND))
    }
}

// ---------------------------------------------------------------------------
// Opening and closing windows
// ---------------------------------------------------------------------------

/// What to open.
#[derive(Debug, Clone)]
pub struct WindowSpec {
    pub kind: WindowKind,
    /// `None` is the bare base slot; `Some("w2")` a later window's.
    pub suffix: Option<String>,
    /// Whether the shell reopens this window on a slot it owned before. Only then
    /// may the page restore that slot's durable layout.
    pub restored: bool,
    pub seed: Option<String>,
    pub repo_root: Option<String>,
    pub worktree_id: Option<u64>,
    pub settings: bool,
}

impl WindowSpec {
    pub fn main(suffix: Option<String>) -> Self {
        Self {
            kind: WindowKind::Main,
            suffix,
            restored: false,
            seed: None,
            repo_root: None,
            worktree_id: None,
            settings: false,
        }
    }
}

/// Open a window and its browser. `None` when the window cap is reached.
pub fn open_window(cx: &mut App, spec: WindowSpec) -> Option<u64> {
    let (cfg, router, id, count) = with_state(|s| {
        s.next_id += 1;
        (s.cfg.clone(), s.router.clone(), s.next_id, s.windows.len())
    })?;
    if !can_open_another(count) {
        return None;
    }
    let detached = spec.kind == WindowKind::Detached;
    let slot = slot_for(&cfg.slot_base, spec.suffix.as_deref());

    // A detached window keeps a normal frame: the main window's UI draws veld
    // controls into the title-bar row and so has to own it, while a bare dock has
    // no such row and a frameless window with nothing to drag by cannot be moved.
    // The main window is titled by the app, the page's own title is ignored (we
    // never apply it), and a detached window's is set by the page over the bridge.
    let titlebar = TitlebarOptions {
        title: Some("Veld".into()),
        appears_transparent: !detached,
        // The creation-time position assumes the page starts at 100% zoom.
        traffic_light_position: (!detached).then(|| {
            point(
                px(TRAFFIC_LIGHT_X),
                px(traffic_light_y(TOPBAR_HEIGHT, TRAFFIC_LIGHT_SIZE, 1.0) as f32),
            )
        }),
    };
    let min = if detached {
        size(px(420.), px(300.))
    } else {
        size(px(900.), px(540.))
    };
    let options = WindowOptions {
        titlebar: Some(titlebar),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1280.), px(800.)),
            cx,
        ))),
        window_min_size: Some(min),
        ..Default::default()
    };

    let mut parent = None;
    let handle = cx
        .open_window(options, |window, cx| {
            parent = platform::parent_from_window(window);
            cx.new(|_| Root { id })
        })
        .ok()?;
    let parent = parent?;
    let any: AnyWindowHandle = handle.into();

    registry::add_window(
        id,
        WindowShared {
            kind: spec.kind,
            seed: spec.seed.clone(),
            fullscreen: false,
            zoom: 1.0,
        },
    );
    with_state(|s| {
        s.windows.insert(
            id,
            Win {
                handle: any,
                suffix: spec.suffix.clone(),
                parent,
                browser: None,
                size: (0.0, 0.0),
                allowed: vec!["about:blank".to_owned()],
                regions: Vec::new(),
                fullscreen: false,
                zoom: 1.0,
                closing: false,
            },
        );
    });

    // The window's own close affordance (the red light, ⌘W falling through):
    // close the browser first, then let the window go.
    let _ = any.update(cx, |_, window, cx| {
        window.on_window_should_close(cx, move |_, _| {
            begin_close(id);
            true
        });
    });

    let ctx = IdeContext::new(id, cfg.origin.clone(), router);
    let (w, h) = platform::content_size(parent);
    let info = platform::child_window_info(parent, w.max(1.0) as i32, h.max(1.0) as i32);
    let mut client = new_ide_client(ctx);
    let extra = extra_info(&cfg.origin, &slot, spec.kind, spec.restored);
    let settings = BrowserSettings {
        // What shows before the page paints: the app's base, not white.
        background_color: 0xFF00_0000 | BACKGROUND,
        ..Default::default()
    };
    let mut extra = extra;
    let created = browser_host_create_browser(
        Some(&info),
        Some(&mut client),
        Some(&CefString::from("about:blank")),
        Some(&settings),
        extra.as_mut(),
        None,
    );
    if created != 1 {
        eprintln!("[veld] browser_host_create_browser failed for window {id}");
    }

    let url = match &cfg.selftest {
        Some(url) => url.clone(),
        None => app_url(
            &cfg.base_url,
            &AppUrlSpec {
                detached,
                repo_root: spec.repo_root,
                worktree_id: spec.worktree_id,
                settings: spec.settings,
            },
        ),
    };
    if cfg.selftest.is_some() {
        allow_url(id, url.clone());
    }
    let selftest = cfg.selftest.is_some();
    cx.spawn(async move |cx| load_flow(cx, id, cfg.base_url, url, selftest).await)
        .detach();
    Some(id)
}

/// `extra_info` for the renderer: what it needs to decide about the bridge and to
/// fill in its static values. Read-only for the page's life.
fn extra_info(
    origin: &str,
    slot: &str,
    kind: WindowKind,
    restored: bool,
) -> Option<DictionaryValue> {
    let dict = dictionary_value_create()?;
    let set = |key: &str, value: &str| {
        dict.set_string(Some(&CefString::from(key)), Some(&CefString::from(value)));
    };
    set("role", "ide");
    set("origin", origin);
    set("slot", slot);
    set(
        "kind",
        if kind == WindowKind::Detached {
            "detached"
        } else {
            "main"
        },
    );
    set("restored", if restored { "1" } else { "0" });
    Some(dict)
}

/// Begin closing a window: its bridge goes first (a closing window answers no
/// more page calls), then its browser.
fn begin_close(window_id: u64) {
    registry::remove_window(window_id);
    let browser = with_state(|s| {
        s.windows.get_mut(&window_id).and_then(|w| {
            w.closing = true;
            w.browser.clone()
        })
    })
    .flatten();
    if let Some(host) = browser.and_then(|b| b.host()) {
        host.close_browser(1);
    }
}

// ---------------------------------------------------------------------------
// Loading: the daemon, or the waiting screen until it answers
// ---------------------------------------------------------------------------

/// The browser for `window_id`, once CEF has created it (creation is
/// asynchronous). `None` if the window is gone first.
async fn wait_for_browser(cx: &mut AsyncApp, window_id: u64) -> Option<Browser> {
    for _ in 0..200 {
        match with_state(|s| s.windows.get(&window_id).map(|w| w.browser.clone())) {
            Some(Some(Some(browser))) => return Some(browser),
            Some(Some(None)) => {}
            None | Some(None) => return None,
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    None
}

fn load_url(browser: &Browser, url: &str) {
    if let Some(frame) = browser.main_frame() {
        frame.load_url(Some(&CefString::from(url)));
    }
}

fn window_alive(window_id: u64) -> bool {
    with_state(|s| s.windows.get(&window_id).is_some_and(|w| !w.closing)) == Some(true)
}

/// Show `/ide` once the daemon answers, and a page that says what is going on
/// until then.
///
/// Probes `/api/health` every [`TICK_MS`]. The page shown depends on **attempts,
/// not wall-clock time**: a laptop asleep on "Starting Veld…" makes no attempts,
/// and counting them is what keeps it from waking on the diagnostic page having
/// retried zero extra times. An unchanged page is not reloaded (that would restart
/// it and drop a half-made text selection); a shown page is remembered only after
/// its load has been issued.
async fn load_flow(cx: &mut AsyncApp, window_id: u64, base: String, url: String, selftest: bool) {
    let Some(browser) = wait_for_browser(cx, window_id).await else {
        return;
    };
    if selftest {
        load_url(&browser, &url);
        return;
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let mut tracker = WaitingTracker::new();
    loop {
        if !window_alive(window_id) {
            return;
        }
        let probe_base = base.clone();
        let up = cx
            .background_executor()
            .spawn(async move { reachable(&probe_base) })
            .await;
        if up {
            allow_url(window_id, url.clone());
            load_url(&browser, &url);
            return;
        }
        let cli = installed_cli_path(&home, is_executable_file);
        if let Some(page) = tracker.page_to_show(cli.as_deref(), &base) {
            let data_url = html_data_url(&render_html(page.stage, cli.as_deref(), &base));
            allow_url(window_id, data_url.clone());
            load_url(&browser, &data_url);
            tracker.mark_shown(page);
        }
        cx.background_executor()
            .timer(Duration::from_millis(TICK_MS))
            .await;
        tracker.tick();
    }
}

// ---------------------------------------------------------------------------
// Commands from the bridge
// ---------------------------------------------------------------------------

fn handle_command(cx: &mut App, command: Command) {
    match command {
        Command::SetTitle { window_id, title } => {
            if let Some(handle) = window_handle(window_id) {
                let _ = handle.update(cx, |_, window, _| window.set_window_title(&title));
            }
        }
        Command::CloseWindow { window_id } => {
            if let Some(handle) = window_handle(window_id) {
                begin_close(window_id);
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        Command::FocusWindow { window_id } => {
            if let Some(handle) = window_handle(window_id) {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            }
        }
        Command::NewWindow {
            repo_root,
            worktree_id,
        } => {
            let taken: HashSet<Option<String>> =
                with_state(|s| s.windows.values().map(|w| w.suffix.clone()).collect())
                    .unwrap_or_default();
            let Some(suffix) = next_suffix(&taken) else {
                return;
            };
            let mut spec = WindowSpec::main(Some(suffix));
            spec.repo_root = repo_root;
            spec.worktree_id = worktree_id;
            open_window(cx, spec);
        }
        // Acted on by the settings poll (tray, dock badge, update schedule), which
        // is not part of this foundation; the document is the daemon's either way.
        Command::SettingsChanged => {}
        Command::SecondInstance { args } => {
            // A second launch focuses the running app. Forwarding a `veld://`
            // session link out of `args` arrives with the link handling; what is
            // done for it today is to bring the app forward.
            let _ = args;
            cx.activate(true);
            focus_any_or_open(cx);
        }
        Command::Quit => begin_quit(),
    }
}

fn window_handle(window_id: u64) -> Option<AnyWindowHandle> {
    with_state(|s| {
        s.windows
            .get(&window_id)
            .filter(|w| !w.closing)
            .map(|w| w.handle)
    })
    .flatten()
}

/// Raise a window, or open the main one if there is none (a Dock click, a second
/// launch).
fn focus_any_or_open(cx: &mut App) {
    let any = with_state(|s| s.windows.values().find(|w| !w.closing).map(|w| w.handle)).flatten();
    match any {
        Some(handle) => {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
        None => {
            let taken: HashSet<Option<String>> = HashSet::new();
            let _ = taken;
            open_window(cx, WindowSpec::main(None));
        }
    }
}

// ---------------------------------------------------------------------------
// Quitting
// ---------------------------------------------------------------------------

/// Start the quit sequence: close every browser. The tick finishes it.
///
/// This, not `exit()`, is the only way out, because flushing the browsers'
/// storage (the /ide layouts live in `localStorage`) happens when CEF shuts down,
/// and an exit without `cef::shutdown()` loses it.
fn begin_quit() {
    let browsers = with_state(|s| {
        if s.quitting.is_some() {
            return None;
        }
        s.quitting = Some(Instant::now());
        Some(
            s.windows
                .values()
                .filter_map(|w| w.browser.clone())
                .collect::<Vec<_>>(),
        )
    })
    .flatten();
    for browser in browsers.unwrap_or_default() {
        if let Some(host) = browser.host() {
            host.close_browser(1);
        }
    }
}

// ---------------------------------------------------------------------------
// The tick
// ---------------------------------------------------------------------------

/// The page zoom factor of a browser: Chromium's zoom level is logarithmic,
/// factor = 1.2^level.
fn zoom_factor(browser: &Browser) -> f64 {
    browser.host().map_or(1.0, |h| 1.2f64.powf(h.zoom_level()))
}

/// One pass of the housekeeping that has no event to hang off: layout (a missed
/// resize), full-screen and zoom changes (pushed to the page), and the quit and
/// self-test state machines.
fn tick(cx: &mut App) {
    let windows: Vec<(u64, AnyWindowHandle, Option<Browser>, bool, f64)> = with_state(|s| {
        s.windows
            .iter()
            .filter(|(_, w)| !w.closing)
            .map(|(id, w)| (*id, w.handle, w.browser.clone(), w.fullscreen, w.zoom))
            .collect()
    })
    .unwrap_or_default();

    for (id, handle, browser, was_fullscreen, was_zoom) in windows {
        sync_window(id, false);
        let Some(browser) = browser else { continue };

        let fullscreen = handle
            .update(cx, |_, window, _| window.is_fullscreen())
            .unwrap_or(false);
        if fullscreen != was_fullscreen {
            with_state(|s| s.windows.get_mut(&id).map(|w| w.fullscreen = fullscreen));
            registry::update_window(id, |w| w.fullscreen = fullscreen);
            push(
                &browser,
                "veld:window:fullscreen",
                &json!({ "fullScreen": fullscreen }),
            );
        }

        let zoom = zoom_factor(&browser);
        if (zoom - was_zoom).abs() > f64::EPSILON {
            with_state(|s| s.windows.get_mut(&id).map(|w| w.zoom = zoom));
            registry::update_window(id, |w| w.zoom = zoom);
            push(&browser, "veld:window:zoom", &json!({ "zoom": zoom }));
        }
    }

    let (quitting, stopped, browsers_left, selftest, loaded_at, started) = with_state(|s| {
        (
            s.quitting,
            s.stopped,
            s.windows.values().filter(|w| w.browser.is_some()).count(),
            s.cfg.selftest.is_some(),
            s.loaded_at,
            s.started,
        )
    })
    .unwrap_or((None, true, 0, false, None, Instant::now()));

    if selftest && quitting.is_none() {
        match loaded_at {
            Some(at) if at.elapsed() >= SELFTEST_LINGER => begin_quit(),
            None if started.elapsed() >= SELFTEST_LOAD_BUDGET => {
                print("SELFTEST FAILED: the page never finished loading");
                SELFTEST_FAILED.store(true, Ordering::SeqCst);
                begin_quit();
            }
            _ => {}
        }
    }

    if let Some(since) = quitting
        && !stopped
        && (browsers_left == 0 || since.elapsed() > QUIT_GRACE)
    {
        if browsers_left > 0 {
            print(&format!(
                "QUIT grace expired with {browsers_left} browser(s) open"
            ));
        }
        with_state(|s| s.stopped = true);
        platform::stop_app_loop(cx);
    }
}

// ---------------------------------------------------------------------------
// Startup
// ---------------------------------------------------------------------------

/// Everything inside `Application::run`.
pub fn start(
    cx: &mut App,
    cfg: Config,
    pump_requests: UnboundedReceiver<i64>,
    mut commands: UnboundedReceiver<Command>,
) {
    let router = BrowserSideRouter::new(crate::bridge::cef::router_config());
    router.add_handler(Arc::new(BridgeHandler), false);
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            cfg,
            router,
            windows: BTreeMap::new(),
            next_id: 0,
            started: Instant::now(),
            quitting: None,
            stopped: false,
            loaded_at: None,
        });
    });

    cx.activate(true);
    install_menus(cx);
    crate::pump::start(cx, pump_requests);

    // Commands queued by handlers, drained here where there is a context.
    cx.spawn(async move |cx| {
        while let Some(command) = commands.next().await {
            if cx.update(|cx| handle_command(cx, command)).is_err() {
                break;
            }
        }
    })
    .detach();

    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            if cx.update(tick).is_err() {
                break;
            }
        }
    })
    .detach();

    // Browsers can only be created once CEF reports its context initialised.
    cx.spawn(async move |cx| {
        while !cef_host::CONTEXT_READY.load(Ordering::SeqCst) {
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
        }
        let _ = cx.update(|cx| {
            open_window(cx, WindowSpec::main(None));
        });
    })
    .detach();
}

/// The macOS menu bar: the application menu with Quit, and the Edit menu whose
/// standard items reach the focused browser through the responder chain (without
/// them ⌘C and ⌘V do nothing in a CEF view).
fn install_menus(cx: &mut App) {
    cx.on_action(|_: &Quit, _cx| begin_quit());
    cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
    cx.set_menus(vec![
        Menu {
            name: "Veld".into(),
            items: vec![MenuItem::action("Quit Veld", Quit)],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Undo", Undo, OsAction::Undo),
                MenuItem::os_action("Redo", Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", Cut, OsAction::Cut),
                MenuItem::os_action("Copy", Copy, OsAction::Copy),
                MenuItem::os_action("Paste", Paste, OsAction::Paste),
                MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            ],
        },
    ]);
}

/// A Dock click with no window open: open the main one.
pub fn reopen(cx: &mut App) {
    cx.activate(true);
    focus_any_or_open(cx);
}

/// Whether the shell has finished: used by `main` after `Application::run`.
pub fn windows_left() -> usize {
    with_state(|s| s.windows.len()).unwrap_or(0)
}

#[allow(dead_code)]
fn _assert_action<A: Action>() {}
