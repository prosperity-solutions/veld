//! The `Client` of an `/ide` browser: every handler the app's content browser
//! needs, each doing the least that is correct.
//!
//! Handlers run on the UI thread (which is GPUI's main thread) except where
//! noted, and reach the GPUI side only through `shell` and `commands`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cef::wrapper::message_router::{BrowserSideRouter, MessageRouterBrowserSideHandlerCallbacks};
use cef::*;

use veld_desktop_core::accelerators::command_for;

use crate::bridge::cef::sync_read_handler;
use crate::commands::{self, Command};
use crate::guard::{Verdict, download_target, judge_navigation, open_externally};
use crate::platform;
use crate::registry::{self, IdeBrowser};
use crate::shell;

/// A renderer that crashes this many times within [`CRASH_WINDOW`] is not
/// reloaded again: a page that crashes on load would otherwise reload forever.
const MAX_CRASH_RELOADS: usize = 3;
const CRASH_WINDOW: Duration = Duration::from_secs(30);

/// Everything an `/ide` browser's handlers share.
#[derive(Clone)]
pub struct IdeContext {
    pub window_id: u64,
    /// The daemon's origin, for the navigation guard.
    pub origin: String,
    pub router: Arc<BrowserSideRouter>,
    crashes: Arc<Mutex<Vec<Instant>>>,
}

impl IdeContext {
    pub fn new(window_id: u64, origin: String, router: Arc<BrowserSideRouter>) -> Self {
        Self {
            window_id,
            origin,
            router,
            crashes: Arc::default(),
        }
    }

    /// Record a crash and say whether to reload after it.
    fn crash_allows_reload(&self) -> bool {
        let now = Instant::now();
        let Ok(mut crashes) = self.crashes.lock() else {
            return false;
        };
        crashes.retain(|t| now.duration_since(*t) < CRASH_WINDOW);
        crashes.push(now);
        crashes.len() <= MAX_CRASH_RELOADS
    }
}

wrap_client! {
    pub struct IdeClient {
        ctx: IdeContext,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(IdeLifeSpan::new(self.ctx.clone()))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(IdeRequests::new(self.ctx.clone()))
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(IdeDownloads::new())
        }

        fn drag_handler(&self) -> Option<DragHandler> {
            Some(IdeDrags::new(self.ctx.clone()))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(IdeLoads::new(self.ctx.clone()))
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(IdeKeys::new(self.ctx.clone()))
        }

        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(IdeFocus::new(self.ctx.clone()))
        }

        // `cefQuery` requests and their answers travel as process messages; the
        // router recognises its own and ignores the rest.
        fn on_process_message_received(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> i32 {
            i32::from(self.ctx.router.on_process_message_received(
                browser.map(|b| b.clone()),
                frame.map(|f| f.clone()),
                source_process,
                message.map(|m| m.clone()),
            ))
        }
    }
}

wrap_life_span_handler! {
    struct IdeLifeSpan {
        ctx: IdeContext,
    }

    impl LifeSpanHandler {
        // A popup from the app's own page (`target=_blank`, `window.open`) is never
        // shown inside the shell: it goes to the user's browser, if it is a link
        // that may go there, and is cancelled either way.
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            if let Some(url) = target_url.map(|u| u.to_string())
                && let Some(external) = crate::guard::external_url(&url)
            {
                open_externally(&external);
            }
            1
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return };
            registry::register_ide(
                browser.identifier(),
                IdeBrowser {
                    window_id: self.ctx.window_id,
                    origin: self.ctx.origin.clone(),
                },
            );
            shell::browser_created(self.ctx.window_id, browser.clone());
        }

        fn do_close(&self, browser: Option<&mut Browser>) -> i32 {
            // Left alone, closing a windowed browser closes the top-level window it
            // sits in, and that is GPUI's. Returning 1 says the shell owns the
            // teardown; taking the browser's view out of its parent is that
            // teardown, and it is what lets CEF go on to `on_before_close`.
            if platform::DO_CLOSE_OWNS_TEARDOWN {
                if let Some(host) = browser.and_then(|b| b.host()) {
                    platform::detach_child(host.window_handle());
                }
                1
            } else {
                0
            }
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return };
            self.ctx.router.on_before_close(Some(browser.clone()));
            registry::unregister_ide(browser.identifier());
            shell::browser_closed(self.ctx.window_id, browser.identifier());
        }
    }
}

wrap_request_handler! {
    struct IdeRequests {
        ctx: IdeContext,
    }

    impl RequestHandler {
        // The navigation guard. Only main-frame navigations are judged: what a
        // subframe loads (an iframe pane showing a dev server) is the page's own
        // business and carries no bridge, because the injection gate withholds it
        // from every frame but the main one.
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let (Some(browser), Some(frame), Some(request)) = (browser, frame, request) else {
                return 0;
            };
            if frame.is_main() != 1 {
                return 0;
            }
            let target = CefString::from(&request.url()).to_string();
            match judge_navigation(&target, &self.ctx.origin, &shell::allowed_urls(self.ctx.window_id)) {
                Verdict::Allow => {
                    // Pending queries belong to the page that is going away.
                    self.ctx
                        .router
                        .on_before_browse(Some(browser.clone()), Some(frame.clone()));
                    0
                }
                Verdict::Cancel { open_externally: external } => {
                    if let Some(url) = external {
                        open_externally(&url);
                    }
                    1
                }
            }
        }

        // The synchronous reads of the bridge are answered here; see
        // `bridge::cef::sync_read_handler`.
        fn resource_request_handler(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _is_navigation: i32,
            _is_download: i32,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            sync_read_handler(browser?, frame?, request?)
        }

        // A crashed or killed renderer leaves a blank view. Reloading brings the
        // page back (its state is in the daemon and in storage, not in the
        // renderer), within a budget so that a page that crashes on load does not
        // reload forever.
        fn on_render_process_terminated(
            &self,
            browser: Option<&mut Browser>,
            status: TerminationStatus,
            _error_code: i32,
            _error_string: Option<&CefString>,
        ) {
            let Some(browser) = browser else { return };
            self.ctx
                .router
                .on_render_process_terminated(Some(browser.clone()));
            // A crashed renderer keeps its window, and its Dock-badge report with it
            // unless told.
            shell::render_gone(self.ctx.window_id);
            if self.ctx.crash_allows_reload() {
                eprintln!("[veld] renderer terminated ({status:?}); reloading");
                browser.reload();
            } else {
                eprintln!("[veld] renderer terminated ({status:?}) too often; not reloading");
            }
        }
    }
}

wrap_download_handler! {
    pub struct IdeDownloads;

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> i32 {
            1
        }

        // CEF cancels a download unless the handler supplies a path. Save to the
        // Downloads folder under the suggested name, without a dialog and without
        // overwriting: what Electron did by default.
        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            _download_item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 {
            let (Some(name), Some(callback)) = (suggested_name, callback) else {
                return 0;
            };
            let Some(dir) = downloads_dir() else { return 0 };
            let path = download_target(&dir, &name.to_string(), |p| p.exists());
            callback.cont(Some(&CefString::from(path.to_string_lossy().as_ref())), 0);
            1
        }
    }
}

/// `~/Downloads`.
fn downloads_dir() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(std::path::PathBuf::from(home).join("Downloads"))
}

wrap_drag_handler! {
    struct IdeDrags {
        ctx: IdeContext,
    }

    impl DragHandler {
        // The one moment the browser process sees the paths of a dragged-in file;
        // the renderer never does. Recorded per browser for `pathForFile`.
        fn on_drag_enter(
            &self,
            browser: Option<&mut Browser>,
            drag_data: Option<&mut DragData>,
            _mask: DragOperationsMask,
        ) -> i32 {
            if let (Some(browser), Some(drag)) = (browser, drag_data) {
                let mut list = CefStringList::new();
                if drag.file_paths(Some(&mut list)) > 0 {
                    registry::set_dragged_paths(browser.identifier(), list.into_iter().collect());
                }
            }
            // Not cancelled: the drag itself is the page's.
            0
        }

        // `-webkit-app-region: drag` areas, which is how a window with no title bar
        // is moved by its top bar.
        fn on_draggable_regions_changed(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            regions: Option<&[DraggableRegion]>,
        ) {
            if frame.is_some_and(|f| f.is_main() == 1) {
                let rects = regions
                    .unwrap_or_default()
                    .iter()
                    .map(|r| shell::DragRegion {
                        x: r.bounds.x,
                        y: r.bounds.y,
                        width: r.bounds.width,
                        height: r.bounds.height,
                        draggable: r.draggable != 0,
                    })
                    .collect();
                shell::set_drag_regions(self.ctx.window_id, rects);
            }
        }
    }
}

wrap_load_handler! {
    struct IdeLoads {
        ctx: IdeContext,
    }

    impl LoadHandler {
        // A page is leaving: a drop listener and a tab strip do not survive that,
        // and the renderer gets no chance to say so. Only a main-frame load counts,
        // and CEF does not report a same-document navigation (`pushState`, which
        // `/ide` does on every worktree selection) here at all.
        fn on_load_start(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _transition_type: TransitionType,
        ) {
            if frame.is_some_and(|f| f.is_main() == 1) {
                shell::main_frame_started(self.ctx.window_id);
            }
        }

        fn on_load_end(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            http_status_code: i32,
        ) {
            let Some(frame) = frame else { return };
            if frame.is_main() == 1 {
                let url = CefString::from(&frame.url()).to_string();
                shell::main_frame_loaded(self.ctx.window_id, &url, http_status_code);
            }
        }
    }
}

wrap_keyboard_handler! {
    struct IdeKeys {
        ctx: IdeContext,
    }

    impl KeyboardHandler {
        // The app's accelerators, taken before the page sees the key: "the menu
        // wins". A focused browser swallows every keystroke, so a page-level
        // handler would leave the tab chords dead in a browser pane, and doing
        // nothing there is worse than not having them. The application menu and
        // this end in the same handler (`shell::dispatch`).
        //
        // Edit chords are not taken: the menu's Edit items reach the focused
        // browser through the responder chain.
        #[allow(clippy::not_unsafe_ptr_arg_deref)]
        fn on_pre_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            os_event: *mut u8,
            _is_keyboard_shortcut: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            let Some(event) = event else { return 0 };
            if event.type_ != KeyEventType::RAWKEYDOWN {
                return 0;
            }
            match command_for(
                event.windows_key_code,
                event.modifiers,
                cfg!(target_os = "macos"),
            ) {
                Some(command) => {
                    commands::send(Command::App {
                        command,
                        window: Some(self.ctx.window_id),
                        stamp: crate::native::key_event_stamp(os_event),
                    });
                    1
                }
                None => 0,
            }
        }
    }
}

wrap_focus_handler! {
    struct IdeFocus {
        ctx: IdeContext,
    }

    impl FocusHandler {
        // The page has the keyboard back: no browser pane holds it. A windowed child
        // gives no blur event, so this is how the panes' focus guard learns it.
        fn on_got_focus(&self, _browser: Option<&mut Browser>) {
            crate::panes::ide_got_focus(self.ctx.window_id);
        }
    }
}

/// An `/ide` client for `window_id`.
pub fn new_ide_client(ctx: IdeContext) -> Client {
    IdeClient::new(ctx)
}
