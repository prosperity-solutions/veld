//! The GPUI half of the app: windows, their browsers' layout, the waiting-screen
//! flow, the application menu, quitting, and the tick that keeps shell state
//! current.
//!
//! **One state, one thread.** Everything here lives in a thread-local on the
//! main thread, which is where GPUI, CEF's UI thread and every CEF handler that
//! reaches this file run. Borrows are kept short and **never held across a call
//! into GPUI or CEF**: both can call back into this file (a render calls
//! `sync_window`, a CEF pump calls `browser_created`), and a held borrow would
//! turn that into a panic.
//!
//! *Which* windows exist, and what they hold, is `windows`; this file is the
//! platform window and browser behind each of them.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cef::wrapper::message_router::{BrowserSideRouter, MessageRouterBrowserSide};
use cef::*;
use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    Action, AnyWindowHandle, App, AppContext, AsyncApp, Bounds, ClipboardItem, Context,
    IntoElement, KeyBinding, Menu, MenuItem, OsAction, Render, Styled, SystemMenuType,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, point, px, rgb, size,
};
use serde_json::json;
use veld_desktop_core::accelerators::{
    AppCommand, KeyDedupe, keystroke, next_zoom_level, tab_command,
};
use veld_desktop_core::waiting_screen::{
    TICK_MS, WaitingTracker, installed_cli_path, is_executable_file, render_html,
};
use veld_desktop_core::window_set::DRAG_POLL_MS;
use veld_desktop_core::window_state::{
    Bounds as Rect, DragWindow, MAX_WINDOWS, Navigation, WindowKind, slot_for, traffic_light_y,
};

pub use veld_desktop_core::drag_region::Region as DragRegion;
use veld_desktop_core::drag_region::is_draggable;

use crate::bridge::cef::{BridgeHandler, push};
use crate::client::{IdeContext, new_ide_client};
use crate::commands::Command;
use crate::daemon::{AppUrlSpec, app_url, html_data_url, reachable};
use crate::native::{self, PressAction};
use crate::registry;
use crate::{app, cef_host, platform, windows};

/// The menu's actions. Their own module so that `Copy` and `Quit` and the like
/// are not names in this file's scope.
mod act {
    use gpui::actions;

    actions!(
        veld,
        [
            About,
            Settings,
            NewWindow,
            NewTab,
            CloseTab,
            CloseWindow,
            Quit,
            Hide,
            HideOthers,
            UnhideAll,
            Reload,
            ForceReload,
            ToggleDevTools,
            ResetZoom,
            ZoomIn,
            ZoomOut,
            ToggleFullscreen,
            Minimize,
            ZoomWindow,
            BringAllToFront,
            // A menu row that only states something. Nothing handles it, which is
            // how a GPUI menu item comes out disabled.
            Nothing,
            Undo,
            Redo,
            Cut,
            Copy,
            Paste,
            SelectAll,
        ]
    );
}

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
    /// Where the window set is remembered between launches. `None` writes nothing
    /// (the self-test).
    pub state_file: Option<PathBuf>,
    /// Whether this runs from an app bundle.
    pub packaged: bool,
    /// The data root: where profiles, stored permissions and the origin log live.
    pub profile_root: PathBuf,
    /// `--selftest-pane <url>`: also create one browser pane on this page.
    pub selftest_pane: Option<String>,
}

/// One window, as the shell tracks it.
struct Win {
    handle: AnyWindowHandle,
    kind: WindowKind,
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
    /// The zoom the traffic lights were last placed for.
    traffic_zoom: Option<f64>,
    /// The frame last seen, so a move or resize arms a persist.
    last_frame: Option<Rect>,
    /// The user (or the page) closed it; the entry stays until CEF has closed
    /// the browser.
    closing: bool,
}

struct State {
    cfg: Config,
    router: Arc<BrowserSideRouter>,
    windows: BTreeMap<u64, Win>,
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

/// A line on stdout, flushed: what the self-test's output is made of.
pub fn say(line: &str) {
    print(line);
}

fn print(line: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

// ---------------------------------------------------------------------------
// What the rest of the app asks of a window
// ---------------------------------------------------------------------------

/// The browser of `window_id`, once CEF has created it.
pub fn browser_for(window_id: u64) -> Option<Browser> {
    with_state(|s| s.windows.get(&window_id).and_then(|w| w.browser.clone())).flatten()
}

/// The platform parent view of a window, which a browser pane attaches to.
pub fn parent_of(window_id: u64) -> Option<platform::Parent> {
    with_state(|s| {
        s.windows
            .get(&window_id)
            .filter(|w| !w.closing)
            .map(|w| w.parent)
    })
    .flatten()
}

/// The window's frame on screen, top-left origin.
pub fn frame_of(window_id: u64) -> Option<Rect> {
    let parent = with_state(|s| s.windows.get(&window_id).map(|w| w.parent)).flatten()?;
    native::window_frame(parent)
}

/// Whether the window has the app on screen and is not loading it: the shell's own
/// knowledge, which covers the whole gap before the page exists whatever the UI's
/// version. `isLoading` alone does not: it is false before the first load and again
/// while the waiting page sits there through a daemon restart.
pub fn page_ready(window_id: u64) -> bool {
    let Some((browser, origin)) = with_state(|s| {
        (
            s.windows.get(&window_id).and_then(|w| w.browser.clone()),
            s.cfg.origin.clone(),
        )
    }) else {
        return false;
    };
    let Some(browser) = browser else { return false };
    if browser.is_loading() == 1 {
        return false;
    }
    browser.main_frame().is_some_and(|frame| {
        let url = CefString::from(&frame.url()).to_string();
        crate::bridge::origin_of(&url).as_deref() == Some(origin.as_str())
    })
}

/// Give the page the keyboard, rather than whichever child view had it.
pub fn focus_page(window_id: u64) {
    if let Some(host) = browser_for(window_id).and_then(|b| b.host()) {
        host.set_focus(1);
    }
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
    windows::on_closed(window_id);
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

/// A main frame started loading something.
pub fn main_frame_started(window_id: u64) {
    windows::navigated(
        window_id,
        Navigation {
            is_main_frame: true,
            is_same_document: false,
        },
    );
    app::navigated(window_id);
}

/// The renderer of `window_id` crashed or was killed.
pub fn render_gone(window_id: u64) {
    app::render_gone(window_id);
}

/// The main frame of `window_id` finished loading `url`.
pub fn main_frame_loaded(window_id: u64, url: &str, status: i32) {
    windows::page_loaded(window_id);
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
        // The pane is created through the bridge's own entry point, once the page it
        // would sit in has loaded.
        if let Some(pane_url) = crate::panes::selftest_url() {
            match crate::panes::create_selftest(window_id, &pane_url) {
                Ok(state) if !state.is_null() => print("PANE_CREATED"),
                other => {
                    print(&format!("SELFTEST FAILED: pane create answered {other:?}"));
                    SELFTEST_FAILED.store(true, Ordering::SeqCst);
                }
            }
        }
    }
}

/// A left mouse-down on a window's page, as the drag monitor reports it: `(x, y)`
/// in the page's DIP, top-left origin.
fn press_decision(window_id: u64, x: f64, y: f64, double: bool) -> PressAction {
    let hit = with_state(|s| {
        s.windows
            .get(&window_id)
            .map(|w| (is_draggable(&w.regions, x, y), w.fullscreen))
    })
    .flatten();
    match hit {
        // A full-screen window has no title bar to move by, and the OS's own
        // gesture for it is not a drag.
        Some((true, false)) if double => native::double_click_press(),
        Some((true, false)) => PressAction::Drag,
        _ => PressAction::Pass,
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

/// Open the window and browser for a record `windows::open` reserved. `None` when
/// the reservation is gone or GPUI refuses.
fn open_window(cx: &mut App, id: u64) -> Option<()> {
    let launch = windows::take_launch(id)?;
    let (cfg, router) = with_state(|s| (s.cfg.clone(), s.router.clone()))?;
    let detached = launch.kind == WindowKind::Detached;
    let slot = slot_for(&cfg.slot_base, launch.suffix.as_deref());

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
    let bounds = match launch.bounds {
        Some(b) => Bounds {
            origin: point(px(b.x as f32), px(b.y as f32)),
            size: size(px(b.width as f32), px(b.height as f32)),
        },
        None => Bounds::centered(None, size(px(1280.), px(800.)), cx),
    };
    let options = WindowOptions {
        titlebar: Some(titlebar),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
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

    with_state(|s| {
        s.windows.insert(
            id,
            Win {
                handle: any,
                kind: launch.kind,
                parent,
                browser: None,
                size: (0.0, 0.0),
                allowed: vec!["about:blank".to_owned()],
                regions: Vec::new(),
                fullscreen: false,
                zoom: 1.0,
                traffic_zoom: None,
                last_frame: None,
                closing: false,
            },
        );
    });
    native::register_window(parent, id);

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
    let mut extra = extra_info(&cfg.origin, &slot, launch.kind, launch.restored);
    let settings = BrowserSettings {
        // What shows before the page paints: the app's base, not white.
        background_color: 0xFF00_0000 | BACKGROUND,
        ..Default::default()
    };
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
                repo_root: launch.repo_root,
                worktree_id: launch.worktree_id,
                settings: launch.settings,
            },
        ),
    };
    if cfg.selftest.is_some() {
        allow_url(id, url.clone());
    }
    let selftest = cfg.selftest.is_some();
    cx.spawn(async move |cx| load_flow(cx, id, cfg.base_url, url, selftest).await)
        .detach();
    Some(())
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
/// more page calls), then its browser. Idempotent: the red light, a bridge call
/// and the quit can all arrive for one window.
fn begin_close(window_id: u64) {
    let state = with_state(|s| {
        s.windows.get_mut(&window_id).map(|w| {
            let already = w.closing;
            w.closing = true;
            (already, w.browser.clone())
        })
    })
    .flatten();
    let Some((already, browser)) = state else {
        return;
    };
    if already {
        return;
    }
    registry::remove_window(window_id);
    // Its panes sit above its page: they go first, with any prompt they raised.
    crate::panes::dispose_window(window_id);
    // What the window holds goes to another one, and nothing may be given to it
    // from here on.
    windows::on_close(window_id);
    match browser.and_then(|b| b.host()) {
        Some(host) => host.close_browser(1),
        // Closed before its browser existed: there is nothing to wait for.
        None => browser_closed(window_id, -1),
    }
}

fn close_window(cx: &mut App, window_id: u64) {
    if let Some(handle) = window_handle(window_id) {
        begin_close(window_id);
        let _ = handle.update(cx, |_, window, _| window.remove_window());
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
// Commands from the bridge and the menus
// ---------------------------------------------------------------------------

fn handle_command(cx: &mut App, command: Command) {
    match command {
        Command::SetTitle { window_id, title } => {
            if let Some(handle) = window_handle(window_id) {
                let _ = handle.update(cx, |_, window, _| window.set_window_title(&title));
            }
        }
        Command::CloseWindow { window_id } => close_window(cx, window_id),
        Command::FocusWindow { window_id } | Command::RaiseWindow { id: window_id } => {
            raise(cx, window_id);
        }
        Command::NewWindow {
            repo_root,
            worktree_id,
        } => {
            if windows::open_main(repo_root, worktree_id).is_none() {
                say_window_cap();
            }
        }
        Command::OpenWindow { id } => {
            if open_window(cx, id).is_none() {
                // A reservation that never became a window must not stay in the
                // set: it would be persisted and hold a suffix.
                windows::discard(id);
            }
        }
        Command::StartDragPoll => start_drag_poll(cx),
        Command::ArmDropTimeout { drop_id } => {
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(windows::drop_ack_timeout())
                    .await;
                let _ = cx.update(|_| windows::drop_expired(drop_id));
            })
            .detach();
        }
        Command::NotifyClick(target) => app::notify_click(target),
        Command::App {
            command,
            window,
            stamp,
        } => dispatch_once(cx, command, window, stamp),
        Command::FocusPrimary => {
            cx.activate(true);
            windows::focus_primary();
        }
        Command::EnsureMainWindow => {
            cx.activate(true);
            windows::ensure_main_window();
        }
        // The loop in `app` re-reads on its next pass (within a quarter second).
        Command::SettingsChanged => {}
        Command::SecondInstance { args } => {
            // A second launch focuses the running app, and may carry a link.
            cx.activate(true);
            windows::focus_primary();
            for arg in &args {
                app::receive_link(arg);
            }
        }
        Command::Quit => begin_quit(),
        Command::WriteClipboard(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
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

/// Bring a window forward the way a click on it would.
fn raise(cx: &mut App, window_id: u64) {
    let target = with_state(|s| {
        s.windows
            .get(&window_id)
            .filter(|w| !w.closing)
            .map(|w| (w.handle, w.parent))
    })
    .flatten();
    if let Some((handle, parent)) = target {
        native::raise_window(parent);
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
}

/// The window with the keyboard, as the shell's id for it.
fn focused_id(cx: &App) -> Option<u64> {
    let active = cx.active_window()?;
    with_state(|s| {
        s.windows
            .iter()
            .find(|(_, w)| w.handle == active && !w.closing)
            .map(|(id, _)| *id)
    })
    .flatten()
}

/// `⌘N`, the tray and the rail's cap check: open a window, or say why not. A key
/// that silently does nothing at the cap is the worst version of a limit.
fn say_window_cap() {
    app::tell_later(
        format!("Veld Desktop is limited to {MAX_WINDOWS} windows."),
        "Close one and try again.".to_owned(),
    );
}

thread_local! {
    static KEYS: RefCell<KeyDedupe> = RefCell::new(KeyDedupe::default());
}

/// [`dispatch`], unless this is the second sighting of a key event that already ran
/// the command (the menu's key equivalent and a browser's `on_pre_key_event` see the
/// same chord; see `KeyDedupe`).
fn dispatch_once(cx: &mut App, command: AppCommand, window: Option<u64>, stamp: Option<u64>) {
    if KEYS.with(|k| k.borrow_mut().first(command, stamp)) {
        dispatch(cx, command, window);
    }
}

/// Run an accelerator or a menu item. The one place both routes end up, so the
/// chord and the menu row cannot disagree about what they do.
pub fn dispatch(cx: &mut App, command: AppCommand, window: Option<u64>) {
    let target = window.or_else(|| focused_id(cx));
    let browser = || target.and_then(browser_for);
    match command {
        AppCommand::About => app::about(),
        AppCommand::Settings => windows::open_settings(target),
        AppCommand::NewWindow => {
            if windows::open_main(None, None).is_none() {
                say_window_cap();
            }
        }
        AppCommand::NewTab | AppCommand::CloseTab => {
            if let Some(name) = tab_command(command) {
                windows::tab_command(target, name);
            }
        }
        AppCommand::CloseWindow => {
            if let Some(id) = target {
                close_window(cx, id);
            }
        }
        AppCommand::Quit => begin_quit(),
        AppCommand::Hide => cx.hide(),
        AppCommand::HideOthers => cx.hide_other_apps(),
        AppCommand::UnhideAll => cx.unhide_other_apps(),
        AppCommand::Reload => {
            if let Some(b) = browser() {
                b.reload();
            }
        }
        AppCommand::ForceReload => {
            if let Some(b) = browser() {
                b.reload_ignore_cache();
            }
        }
        AppCommand::ToggleDevTools => {
            if let Some(host) = browser().and_then(|b| b.host()) {
                if host.has_dev_tools() == 1 {
                    host.close_dev_tools();
                } else {
                    let info = WindowInfo {
                        runtime_style: RuntimeStyle::ALLOY,
                        ..Default::default()
                    };
                    host.show_dev_tools(
                        Some(&info),
                        None::<&mut Client>,
                        Some(&BrowserSettings::default()),
                        None,
                    );
                }
            }
        }
        AppCommand::ResetZoom | AppCommand::ZoomIn | AppCommand::ZoomOut => {
            if let Some(host) = browser().and_then(|b| b.host()) {
                host.set_zoom_level(next_zoom_level(host.zoom_level(), command));
            }
        }
        AppCommand::ToggleFullscreen | AppCommand::Minimize | AppCommand::ZoomWindow => {
            let handle = target.and_then(window_handle);
            if let Some(handle) = handle {
                let _ = handle.update(cx, |_, window, _| match command {
                    AppCommand::ToggleFullscreen => window.toggle_fullscreen(),
                    AppCommand::Minimize => window.minimize_window(),
                    _ => window.zoom_window(),
                });
            }
        }
        AppCommand::BringAllToFront => cx.activate(true),
    }
}

// ---------------------------------------------------------------------------
// The cross-window drag
// ---------------------------------------------------------------------------

/// Every window as the drag poll sees it, front to back by the real stacking
/// order (`window_stack`), so two overlapping windows under the pointer resolve to
/// the one on top. Electron had no stacking order and picked the first created.
fn drag_windows(cx: &mut App) -> Vec<DragWindow> {
    let mut entries: Vec<(u64, AnyWindowHandle, platform::Parent)> = with_state(|s| {
        s.windows
            .iter()
            .filter(|(_, w)| !w.closing)
            .map(|(id, w)| (*id, w.handle, w.parent))
            .collect()
    })
    .unwrap_or_default();
    let order = cx.window_stack().unwrap_or_default();
    // Stable: windows the stack does not list keep creation order, after the rest.
    entries
        .sort_by_key(|(_, handle, _)| order.iter().position(|o| o == handle).unwrap_or(usize::MAX));
    entries
        .into_iter()
        .filter_map(|(id, _, parent)| {
            Some(DragWindow {
                id,
                minimized: false,
                visible: !native::window_hidden(parent),
                bounds: native::window_frame(parent)?,
                content_bounds: native::content_frame(parent)?,
            })
        })
        .collect()
}

/// The 16 ms cursor poll, for as long as this drag lasts.
fn start_drag_poll(cx: &mut App) {
    let generation = windows::drag_generation();
    cx.spawn(async move |cx| {
        while windows::dragging() && windows::drag_generation() == generation {
            cx.background_executor()
                .timer(Duration::from_millis(DRAG_POLL_MS))
                .await;
            if windows::drag_generation() != generation {
                break;
            }
            let ok = cx.update(|cx| {
                let stack = drag_windows(cx);
                windows::drag_tick(&stack);
            });
            if ok.is_err() {
                break;
            }
        }
    })
    .detach();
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
    // Before anything closes: the closes that follow must not shrink the window
    // set that is already on disk.
    windows::set_quitting(true);
    native::tray_destroy();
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
    crate::panes::close_all();
}

// ---------------------------------------------------------------------------
// The tick
// ---------------------------------------------------------------------------

/// The page zoom factor of a browser: Chromium's zoom level is logarithmic,
/// factor = 1.2^level.
fn zoom_factor(browser: &Browser) -> f64 {
    browser.host().map_or(1.0, |h| 1.2f64.powf(h.zoom_level()))
}

/// What the tick reads per window.
struct Seen {
    id: u64,
    handle: AnyWindowHandle,
    parent: platform::Parent,
    browser: Option<Browser>,
    kind: WindowKind,
    fullscreen: bool,
    zoom: f64,
    traffic_zoom: Option<f64>,
    last_frame: Option<Rect>,
}

/// One pass of the housekeeping that has no event to hang off: layout (a missed
/// resize), full-screen and zoom changes (pushed to the page), the traffic lights
/// (which follow the zoom), a window that moved (persisted), and the quit and
/// self-test state machines.
fn tick(cx: &mut App) {
    let seen: Vec<Seen> = with_state(|s| {
        s.windows
            .iter()
            .filter(|(_, w)| !w.closing)
            .map(|(id, w)| Seen {
                id: *id,
                handle: w.handle,
                parent: w.parent,
                browser: w.browser.clone(),
                kind: w.kind,
                fullscreen: w.fullscreen,
                zoom: w.zoom,
                traffic_zoom: w.traffic_zoom,
                last_frame: w.last_frame,
            })
            .collect()
    })
    .unwrap_or_default();

    for w in seen {
        let id = w.id;
        sync_window(id, false);

        let frame = native::window_frame(w.parent);
        if frame != w.last_frame {
            with_state(|s| s.windows.get_mut(&id).map(|win| win.last_frame = frame));
            windows::touch();
        }

        let Some(browser) = w.browser else { continue };

        let fullscreen = w
            .handle
            .update(cx, |_, window, _| window.is_fullscreen())
            .unwrap_or(false);
        if fullscreen != w.fullscreen {
            with_state(|s| {
                s.windows
                    .get_mut(&id)
                    .map(|win| win.fullscreen = fullscreen)
            });
            registry::update_window(id, |win| win.fullscreen = fullscreen);
            push(
                &browser,
                "veld:window:fullscreen",
                &json!({ "fullScreen": fullscreen }),
            );
        }

        let zoom = zoom_factor(&browser);
        if (zoom - w.zoom).abs() > f64::EPSILON {
            with_state(|s| s.windows.get_mut(&id).map(|win| win.zoom = zoom));
            registry::update_window(id, |win| win.zoom = zoom);
            push(&browser, "veld:window:zoom", &json!({ "zoom": zoom }));
            // A pane's corner radius is in the page's zoomed pixels.
            crate::panes::window_resized(id);
        }

        // The page's top bar scales with its zoom and the OS draws the lights at a
        // fixed size, so they follow the factor. Re-applied while zoomed because
        // GPUI puts them back to its creation-time position on every resize.
        if w.kind == WindowKind::Main
            && !fullscreen
            && (w.traffic_zoom != Some(zoom) || (zoom - 1.0).abs() > f64::EPSILON)
        {
            native::set_traffic_lights(
                w.parent,
                f64::from(TRAFFIC_LIGHT_X),
                f64::from(traffic_light_y(TOPBAR_HEIGHT, TRAFFIC_LIGHT_SIZE, zoom)),
            );
            with_state(|s| {
                s.windows
                    .get_mut(&id)
                    .map(|win| win.traffic_zoom = Some(zoom))
            });
        }
    }

    // SIGTERM (`veld self update`'s second attempt) arrives as a flag, never as
    // work in the handler; this is where it becomes the normal quit.
    if crate::signals::take_term() {
        begin_quit();
    }

    windows::flush_if_due();
    app::badge_tick();
    crate::panes::tick();

    let (quitting, stopped, browsers_left, selftest, loaded_at, started) = with_state(|s| {
        (
            s.quitting,
            s.stopped,
            s.windows.values().filter(|w| w.browser.is_some()).count() + crate::panes::open_count(),
            s.cfg.selftest.is_some(),
            s.loaded_at,
            s.started,
        )
    })
    .unwrap_or((None, true, 0, false, None, Instant::now()));

    let pane_wanted = crate::panes::selftest_url().is_some();
    if selftest && quitting.is_none() {
        match loaded_at {
            // The pane has to have loaded too, when one was asked for.
            Some(at)
                if pane_wanted
                    && !crate::panes::selftest_pane_loaded()
                    && at.elapsed() >= SELFTEST_LOAD_BUDGET =>
            {
                print("SELFTEST FAILED: the pane never finished loading");
                SELFTEST_FAILED.store(true, Ordering::SeqCst);
                begin_quit();
            }
            Some(at)
                if at.elapsed() >= SELFTEST_LINGER
                    && (!pane_wanted || crate::panes::selftest_pane_loaded()) =>
            {
                begin_quit()
            }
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
    let selftest = cfg.selftest.is_some();
    windows::init(cfg.slot_base.clone(), cfg.state_file.clone());
    crate::panes::init(cfg.profile_root.clone(), cfg.selftest_pane.clone());
    app::init(cfg.base_url.clone(), cfg.packaged);
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            cfg,
            router,
            windows: BTreeMap::new(),
            started: Instant::now(),
            quitting: None,
            stopped: false,
            loaded_at: None,
        });
    });

    cx.activate(true);
    install_actions(cx);
    install_menus(cx);
    native::install_drag_monitor(press_decision);
    native::install_pointer_monitor(crate::panes::pointer);
    crate::pump::start(cx, pump_requests);
    // A self-test must not reach a real daemon, and these loops would.
    if !selftest {
        app::spawn_loops(cx);
    }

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
        let _ = cx.update(|_| {
            windows::restore(selftest);
            // Links that arrived on a cold start waited for this.
            app::links_ready();
        });
    })
    .detach();
}

/// Route one menu action to [`dispatch`].
macro_rules! route {
    ($cx:expr, $($action:ident => $command:ident),+ $(,)?) => {
        $( $cx.on_action(|_: &act::$action, cx| {
            dispatch_once(cx, AppCommand::$command, None, crate::native::current_key_stamp())
        }); )+
    };
}

/// A key binding for the accelerator `command` is advertised with.
fn bind<A: Action>(command: AppCommand, action: A) -> Option<KeyBinding> {
    keystroke(command).map(|k| KeyBinding::new(k, action, None))
}

/// The application menu, mirroring `buildAppMenu` in `desktop/src/main.js`.
///
/// Both ways in (this and the browsers' `on_pre_key_event`) end in [`dispatch`].
/// The Edit items reach the focused browser through the responder chain: without
/// them ⌘C and ⌘V do nothing in a CEF view.
///
/// "Check for Updates…" is absent on purpose: the updater is out of scope until
/// the native app is released. Rebuilt when the version skew changes, since that
/// row lives here.
pub fn install_menus(cx: &mut App) {
    cx.clear_key_bindings();
    cx.bind_keys(
        [
            bind(AppCommand::Settings, act::Settings),
            bind(AppCommand::NewWindow, act::NewWindow),
            bind(AppCommand::NewTab, act::NewTab),
            bind(AppCommand::CloseTab, act::CloseTab),
            bind(AppCommand::CloseWindow, act::CloseWindow),
            bind(AppCommand::Quit, act::Quit),
            bind(AppCommand::Hide, act::Hide),
            bind(AppCommand::HideOthers, act::HideOthers),
            bind(AppCommand::Reload, act::Reload),
            bind(AppCommand::ForceReload, act::ForceReload),
            bind(AppCommand::ToggleDevTools, act::ToggleDevTools),
            bind(AppCommand::ResetZoom, act::ResetZoom),
            bind(AppCommand::ZoomIn, act::ZoomIn),
            bind(AppCommand::ZoomOut, act::ZoomOut),
            bind(AppCommand::ToggleFullscreen, act::ToggleFullscreen),
            bind(AppCommand::Minimize, act::Minimize),
        ]
        .into_iter()
        .flatten(),
    );
    set_menus(cx);
}

/// Register what each menu action does. Once: a second registration would run
/// every action twice.
fn install_actions(cx: &mut App) {
    route!(
        cx,
        About => About,
        Settings => Settings,
        NewWindow => NewWindow,
        NewTab => NewTab,
        CloseTab => CloseTab,
        CloseWindow => CloseWindow,
        Quit => Quit,
        Hide => Hide,
        HideOthers => HideOthers,
        UnhideAll => UnhideAll,
        Reload => Reload,
        ForceReload => ForceReload,
        ToggleDevTools => ToggleDevTools,
        ResetZoom => ResetZoom,
        ZoomIn => ZoomIn,
        ZoomOut => ZoomOut,
        ToggleFullscreen => ToggleFullscreen,
        Minimize => Minimize,
        ZoomWindow => ZoomWindow,
        BringAllToFront => BringAllToFront,
    );
}

fn set_menus(cx: &mut App) {
    let mut about_items = vec![MenuItem::action(
        format!("Veld Desktop {}", app::version()),
        act::Nothing,
    )];
    if let Some(row) = app::skew_row() {
        about_items.push(MenuItem::action(row.label, act::Nothing));
    }
    let mut veld = vec![
        MenuItem::action("About Veld", act::About),
        MenuItem::separator(),
        MenuItem::action("Settings\u{2026}", act::Settings),
        MenuItem::separator(),
    ];
    veld.extend(about_items);
    veld.extend([
        MenuItem::separator(),
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        MenuItem::action("Hide Veld", act::Hide),
        MenuItem::action("Hide Others", act::HideOthers),
        MenuItem::action("Show All", act::UnhideAll),
        MenuItem::separator(),
        MenuItem::action("Quit Veld", act::Quit),
    ]);

    cx.set_menus(vec![
        Menu {
            name: "Veld".into(),
            items: veld,
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New Window", act::NewWindow),
                MenuItem::action("New Tab", act::NewTab),
                MenuItem::separator(),
                MenuItem::action("Close Tab", act::CloseTab),
                MenuItem::action("Close Window", act::CloseWindow),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Undo", act::Undo, OsAction::Undo),
                MenuItem::os_action("Redo", act::Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", act::Cut, OsAction::Cut),
                MenuItem::os_action("Copy", act::Copy, OsAction::Copy),
                MenuItem::os_action("Paste", act::Paste, OsAction::Paste),
                MenuItem::os_action("Select All", act::SelectAll, OsAction::SelectAll),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Reload", act::Reload),
                MenuItem::action("Force Reload", act::ForceReload),
                MenuItem::action("Toggle Developer Tools", act::ToggleDevTools),
                MenuItem::separator(),
                MenuItem::action("Actual Size", act::ResetZoom),
                MenuItem::action("Zoom In", act::ZoomIn),
                MenuItem::action("Zoom Out", act::ZoomOut),
                MenuItem::separator(),
                MenuItem::action("Toggle Full Screen", act::ToggleFullscreen),
            ],
        },
        Menu {
            name: "Window".into(),
            items: vec![
                MenuItem::action("Minimize", act::Minimize),
                MenuItem::action("Zoom", act::ZoomWindow),
                MenuItem::separator(),
                MenuItem::action("Bring All to Front", act::BringAllToFront),
            ],
        },
    ]);
}

/// A Dock click with no window open: open the main one.
pub fn reopen(cx: &mut App) {
    // A window opened (or reopened) means we are not on our way out after all.
    windows::set_quitting(false);
    cx.activate(true);
    windows::focus_primary();
}

/// Whether the shell has finished: used by `main` after `Application::run`.
pub fn windows_left() -> usize {
    with_state(|s| s.windows.len()).unwrap_or(0)
}

#[allow(dead_code)]
fn _assert_action<A: Action>() {}
