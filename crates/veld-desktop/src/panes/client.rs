//! The CEF `Client` of a browser pane and every handler it needs.
//!
//! Handlers find their pane by serial (see the module doc of `panes`) and copy what
//! they need out of the table before calling CEF. A pane's client is **not** an
//! `/ide` client: no message router, no bridge, no entry in the registry, so a page
//! inside a pane cannot reach `veldDesktop` or `cefQuery`.

use cef::*;
use serde_json::json;
use veld_desktop_core::accelerators::command_for;
use veld_desktop_core::browser_menu::{
    ContextMenuParams as MenuParams, EditCommand, MediaType, MenuAction, MenuCaps, MenuEntry,
    NavCommand, clipboard_text, context_menu_items,
};
use veld_desktop_core::browser_pane::{
    ERR_ABORTED, FocusVerdict, MENU_ID_USER_FIRST, PaneError, cert_error_text, focus_verdict,
    is_cert_error_code, menu_edit_flags, pane_accelerator,
};
use veld_desktop_core::validate::safe_url_str;

use super::{FrozenMenu, with_pane};
use crate::commands::{self, Command};
use crate::platform;

/// Everything a pane's browser reports, for the pane with this serial.
pub fn new_pane_client(serial: u64) -> Client {
    PaneClient::new(serial)
}

/// The download handler shared with the `/ide` browser: panes save where it does.
pub fn ide_downloads() -> DownloadHandler {
    crate::client::IdeDownloads::new()
}

wrap_client! {
    struct PaneClient {
        serial: u64,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(PaneLifeSpan::new(self.serial))
        }
        fn load_handler(&self) -> Option<LoadHandler> {
            Some(PaneLoads::new(self.serial))
        }
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(PaneDisplay::new(self.serial))
        }
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(PaneRequests::new(self.serial))
        }
        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(PaneKeys::new(self.serial))
        }
        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(PaneFocus::new(self.serial))
        }
        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            Some(PaneMenu::new(self.serial))
        }
        fn find_handler(&self) -> Option<FindHandler> {
            Some(PaneFind::new(self.serial))
        }
        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(PanePermissions::new(self.serial))
        }
        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(ide_downloads())
        }
    }
}

/// The window and view of a pane, for a push.
fn names(serial: u64) -> Option<(u64, String)> {
    with_pane(serial, |p| (p.window_id, p.view_id.clone()))
}

// ---------------------------------------------------------------------------
// Life span
// ---------------------------------------------------------------------------

wrap_life_span_handler! {
    struct PaneLifeSpan {
        serial: u64,
    }

    impl LifeSpanHandler {
        // `target=_blank` and `window.open` inside a pane: never a window of its own.
        // The UI decides where a tab opens, so the request goes up (R12).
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
            let url = target_url.map(|u| u.to_string()).unwrap_or_default();
            if let (Some(url), Some((window_id, view_id)), Some(profile)) = (
                safe_url_str(&url),
                names(self.serial),
                with_pane(self.serial, |p| p.profile.clone()),
            ) {
                super::push_to(
                    window_id,
                    "veld:browser:open-request",
                    &json!({ "viewId": view_id, "url": url, "profile": profile }),
                );
            }
            1
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                super::browser_created(self.serial, browser.clone());
            }
        }

        // `window.close()` from the page. Not ours (we did not ask): the pane is
        // already on its way out, so the UI is told and closes the tab (R17).
        fn do_close(&self, browser: Option<&mut Browser>) -> i32 {
            let page_closed = with_pane(self.serial, |p| !std::mem::replace(&mut p.disposed, true));
            if page_closed == Some(true)
                && let Some((window_id, view_id)) = names(self.serial)
            {
                super::with(|t| {
                    t.index.remove(&(window_id, view_id.clone()));
                });
                super::push_to(window_id, "veld:browser:closed", &json!({ "viewId": view_id }));
            }
            // As the `/ide` browser: left alone, closing a windowed browser closes
            // the top-level window it sits in, and that is GPUI's.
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
            if let Some(browser) = browser {
                super::browser_closed(self.serial, browser.identifier());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Loading and display
// ---------------------------------------------------------------------------

wrap_load_handler! {
    struct PaneLoads {
        serial: u64,
    }

    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            _browser: Option<&mut Browser>,
            is_loading: i32,
            can_go_back: i32,
            can_go_forward: i32,
        ) {
            with_pane(self.serial, |p| {
                p.loading = is_loading == 1;
                p.can_back = can_go_back == 1;
                p.can_forward = can_go_forward == 1;
            });
            super::push_state(self.serial, None);
        }

        // A new navigation clears the sticky error of the last one (R14).
        fn on_load_start(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _transition_type: TransitionType,
        ) {
            if frame.is_some_and(|f| f.is_main() == 1) {
                with_pane(self.serial, |p| p.cert_pending = false);
                super::frame_started(self.serial);
                super::push_state(self.serial, Some(None));
            }
        }

        fn on_load_end(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            http_status_code: i32,
        ) {
            let Some(frame) = frame else { return };
            if frame.is_main() != 1 {
                return;
            }
            let url = CefString::from(&frame.url()).to_string();
            if with_pane(self.serial, |p| p.selftest) == Some(true) && url != "about:blank" {
                super::selftest_loaded(self.serial, &url, http_status_code);
            }
        }

        // A failed main-frame load (R14). A user cancel or a navigation superseded by
        // another is not a failure to show; a certificate failure was already
        // reported with its own kind and must not be overwritten by this one.
        fn on_load_error(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            error_code: Errorcode,
            error_text: Option<&CefString>,
            failed_url: Option<&CefString>,
        ) {
            if !frame.is_some_and(|f| f.is_main() == 1) {
                return;
            }
            let raw: sys::cef_errorcode_t = error_code.into();
            let code = raw as i32;
            if code == ERR_ABORTED {
                return;
            }
            let cert = with_pane(self.serial, |p| std::mem::take(&mut p.cert_pending));
            if is_cert_error_code(code) && cert == Some(true) {
                return;
            }
            let error = PaneError {
                kind: "load",
                code: Some(code),
                text: error_text.map(|t| t.to_string()).unwrap_or_default(),
                url: failed_url.map(|u| u.to_string()).unwrap_or_default(),
            };
            super::push_state(self.serial, Some(Some(error)));
        }
    }
}

wrap_display_handler! {
    struct PaneDisplay {
        serial: u64,
    }

    impl DisplayHandler {
        // The committed URL of the main frame (R13). Also what a profile's origin log
        // and the per-site permission panel follow.
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            if !frame.is_some_and(|f| f.is_main() == 1) {
                return;
            }
            let url = url.map(|u| u.to_string()).unwrap_or_default();
            if let Some(profile) = with_pane(self.serial, |p| {
                p.url = url.clone();
                p.profile.clone()
            }) {
                super::profiles::record_origin(&profile, &url);
            }
            super::push_state(self.serial, None);
            super::push_permissions(self.serial);
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            let title = title.map(|t| t.to_string()).unwrap_or_default();
            with_pane(self.serial, |p| p.title = title);
            super::push_state(self.serial, None);
        }
    }
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

wrap_request_handler! {
    struct PaneRequests {
        serial: u64,
    }

    impl RequestHandler {
        // Navigation is limited to http(s) (R10), whatever asks: a redirect, a link,
        // the page's own script. A pane previews a dev server; `file:` would read the
        // disk and `javascript:` would run in the page's own origin. Subframes are the
        // page's business (an iframe of `about:srcdoc`).
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let (Some(frame), Some(request)) = (frame, request) else {
                return 0;
            };
            if frame.is_main() != 1 {
                return 0;
            }
            let url = CefString::from(&request.url()).to_string();
            let allowed = with_pane(self.serial, |p| p.allowed_url.clone()).flatten();
            let ok = url == "about:blank"
                || safe_url_str(&url).is_some()
                || allowed.as_deref() == Some(url.as_str());
            i32::from(!ok)
        }

        // A certificate error is reported to the page and the load refused: never
        // trusted, never offered a way through (R15).
        fn on_certificate_error(
            &self,
            _browser: Option<&mut Browser>,
            cert_error: Errorcode,
            request_url: Option<&CefString>,
            _ssl_info: Option<&mut Sslinfo>,
            _callback: Option<&mut Callback>,
        ) -> i32 {
            let raw: sys::cef_errorcode_t = cert_error.into();
            let code = raw as i32;
            with_pane(self.serial, |p| p.cert_pending = true);
            let error = PaneError {
                kind: "cert",
                code: Some(code),
                text: cert_error_text(code),
                url: request_url.map(|u| u.to_string()).unwrap_or_default(),
            };
            super::push_state(self.serial, Some(Some(error)));
            // 0: not continued, so the request is cancelled.
            0
        }

        // A crashed or killed renderer leaves a blank view; the pane says so rather
        // than reloading by itself (R18).
        fn on_render_process_terminated(
            &self,
            _browser: Option<&mut Browser>,
            _status: TerminationStatus,
            _error_code: i32,
            _error_string: Option<&CefString>,
        ) {
            with_pane(self.serial, |p| {
                p.frame_ready = false;
                p.loading = false;
            });
            let error = PaneError {
                kind: "crash",
                code: None,
                text: "The page crashed".to_owned(),
                url: String::new(),
            };
            super::push_state(self.serial, Some(Some(error)));
        }
    }
}

// ---------------------------------------------------------------------------
// Keyboard and focus
// ---------------------------------------------------------------------------

wrap_keyboard_handler! {
    struct PaneKeys {
        serial: u64,
    }

    impl KeyboardHandler {
        // A focused pane swallows every key, so the chords the app owns are taken
        // here before the page sees them (R66). The app's own accelerators first
        // ("the menu wins", same as the `/ide` browser), then the page's table
        // (find, tab, worktree, palette...), which the UI answers.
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
            let Some((window_id, view_id)) = names(self.serial) else {
                return 0;
            };
            if let Some(command) = command_for(
                event.windows_key_code,
                event.modifiers,
                cfg!(target_os = "macos"),
            ) {
                commands::send(Command::App {
                    command,
                    window: Some(window_id),
                    stamp: crate::native::key_event_stamp(os_event),
                });
                return 1;
            }
            match pane_accelerator(event.windows_key_code, event.modifiers) {
                Some(accelerator) => {
                    super::push_to(
                        window_id,
                        "veld:browser:accelerator",
                        &json!({ "viewId": view_id, "accelerator": accelerator }),
                    );
                    1
                }
                None => 0,
            }
        }
    }
}

wrap_focus_handler! {
    struct PaneFocus {
        serial: u64,
    }

    impl FocusHandler {
        // The focus guard (R61-R65). A load that grabs the keyboard it was not asked
        // for is refused; CEF names the cause, so a click or an explicit request is
        // never mistaken for one and the press-timing heuristics of the Electron
        // guard are not needed.
        fn on_set_focus(&self, _browser: Option<&mut Browser>, source: FocusSource) -> i32 {
            let entry = with_pane(self.serial, |p| p.focus);
            let Some(entry) = entry else { return 0 };
            let verdict = focus_verdict(&entry, super::now_ms(), source == FocusSource::NAVIGATION);
            i32::from(verdict == FocusVerdict::Refuse)
        }

        // The pane has the keyboard: the page learns it, because a native view is
        // outside the host document and nothing else says which dock is focused.
        fn on_got_focus(&self, _browser: Option<&mut Browser>) {
            if super::note_focus(self.serial)
                && let Some((window_id, view_id)) = names(self.serial)
            {
                super::push_to(window_id, "veld:browser:focused", &json!({ "viewId": view_id }));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Context menu
// ---------------------------------------------------------------------------

/// The menu's model as the core describes it, from what CEF reports.
fn menu_params(params: &ContextMenuParams) -> MenuParams {
    let text = |s: CefStringUserfree| CefString::from(&s).to_string();
    let link = {
        let filtered = text(params.link_url());
        if filtered.is_empty() {
            text(params.unfiltered_link_url())
        } else {
            filtered
        }
    };
    let kind = params.media_type();
    let media_type = if kind == ContextMenuMediaType::IMAGE {
        MediaType::Image
    } else if kind == ContextMenuMediaType::VIDEO {
        MediaType::Video
    } else if kind == ContextMenuMediaType::AUDIO {
        MediaType::Audio
    } else if kind == ContextMenuMediaType::CANVAS {
        MediaType::Canvas
    } else if kind == ContextMenuMediaType::FILE {
        MediaType::File
    } else if kind == ContextMenuMediaType::PLUGIN {
        MediaType::Plugin
    } else {
        MediaType::None
    };
    let flags: sys::cef_context_menu_edit_state_flags_t = params.edit_state_flags().into();
    MenuParams {
        link_url: link,
        src_url: text(params.source_url()),
        media_type,
        selection_text: text(params.selection_text()),
        is_editable: params.is_editable() == 1,
        has_image_contents: Some(params.has_image_contents() == 1),
        edit_flags: menu_edit_flags(flags.0),
    }
}

wrap_context_menu_handler! {
    struct PaneMenu {
        serial: u64,
    }

    impl ContextMenuHandler {
        // The menu is native (R67-R76) for the reason the core module gives: a pane
        // paints over every piece of app UI, so a DOM menu would mean freezing the page
        // around it. The core decides the items; this renders them through CEF's model
        // with command ids above `MENU_ID_USER_FIRST`.
        fn on_before_context_menu(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
        ) {
            let (Some(browser), Some(params), Some(model)) = (browser, params, model) else {
                return;
            };
            let frozen = menu_params(params);
            let caps = MenuCaps {
                can_go_back: browser.can_go_back() == 1,
                can_go_forward: browser.can_go_forward() == 1,
                can_inspect: true,
            };
            let entries = context_menu_items(Some(&frozen), Some(&caps));
            model.clear();
            let mut ids = Vec::new();
            for entry in entries {
                match entry {
                    MenuEntry::Separator => {
                        model.add_separator();
                    }
                    MenuEntry::Item(item) => {
                        let command = MENU_ID_USER_FIRST + ids.len() as i32;
                        model.add_item(command, Some(&CefString::from(item.label)));
                        // Copy Image needs the bitmap, which CEF gives no call for
                        // (R72, a documented gap): greyed rather than a dead item.
                        let enabled = item.enabled
                            && item.id != veld_desktop_core::browser_menu::MenuId::CopyImage;
                        model.set_enabled(command, i32::from(enabled));
                        ids.push(item.id);
                    }
                }
            }
            let (x, y) = (params.xcoord(), params.ycoord());
            with_pane(self.serial, |p| {
                p.menu = Some(FrozenMenu {
                    ids,
                    params: frozen,
                    x,
                    y,
                });
            });
        }

        fn on_context_menu_command(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _params: Option<&mut ContextMenuParams>,
            command_id: i32,
            _event_flags: EventFlags,
        ) -> i32 {
            let Some(browser) = browser else { return 0 };
            let index = command_id - MENU_ID_USER_FIRST;
            if index < 0 {
                return 0;
            }
            let chosen = with_pane(self.serial, |p| {
                let menu = p.menu.as_ref()?;
                let id = *menu.ids.get(index as usize)?;
                Some((id, menu.params.clone(), menu.x, menu.y))
            })
            .flatten();
            let Some((id, params, x, y)) = chosen else {
                return 0;
            };
            let frame = frame.map(|f| f.clone()).or_else(|| browser.focused_frame());
            match id.action() {
                MenuAction::OpenLinkInNewTab => {
                    // Re-validated here: the menu builder is not a trust boundary.
                    if let (Some(url), Some((window_id, view_id)), Some(profile)) = (
                        safe_url_str(&params.link_url),
                        names(self.serial),
                        with_pane(self.serial, |p| p.profile.clone()),
                    ) {
                        super::push_to(
                            window_id,
                            "veld:browser:open-request",
                            &json!({ "viewId": view_id, "url": url, "profile": profile }),
                        );
                    }
                }
                MenuAction::CopyText(source) => {
                    commands::send(Command::WriteClipboard(clipboard_text(source, &params)));
                }
                // Greyed in the menu (see above); unreachable, and refusing is the
                // safe reading of it.
                MenuAction::CopyImageBitmap => {}
                MenuAction::Edit(edit) => {
                    if let Some(frame) = frame {
                        match edit {
                            EditCommand::Undo => frame.undo(),
                            EditCommand::Redo => frame.redo(),
                            EditCommand::Cut => frame.cut(),
                            EditCommand::Copy => frame.copy(),
                            EditCommand::Paste => frame.paste(),
                            EditCommand::SelectAll => frame.select_all(),
                        }
                    }
                }
                MenuAction::Navigate(nav) => match nav {
                    NavCommand::Back => browser.go_back(),
                    NavCommand::Forward => browser.go_forward(),
                    NavCommand::Reload => browser.reload(),
                },
                MenuAction::InspectElement => {
                    if let Some(host) = browser.host() {
                        // Detached and explicit, then at the click point (R73).
                        super::open_dev_tools(&host, Some(Point { x, y }));
                    }
                }
            }
            1
        }
    }
}

// ---------------------------------------------------------------------------
// Find in page
// ---------------------------------------------------------------------------

wrap_find_handler! {
    struct PaneFind {
        serial: u64,
    }

    impl FindHandler {
        fn on_find_result(
            &self,
            _browser: Option<&mut Browser>,
            identifier: i32,
            count: i32,
            _selection_rect: Option<&Rect>,
            active_match_ordinal: i32,
            _final_update: i32,
        ) {
            if let Some((window_id, view_id)) = names(self.serial) {
                super::push_to(
                    window_id,
                    "veld:browser:find-result",
                    &json!({
                        "viewId": view_id,
                        "requestId": identifier,
                        "matches": count,
                        "activeMatchOrdinal": active_match_ordinal,
                    }),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------

wrap_permission_handler! {
    struct PanePermissions {
        serial: u64,
    }

    impl PermissionHandler {
        fn on_request_media_access_permission(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> i32 {
            let Some(callback) = callback.map(|c| c.clone()) else {
                return 0;
            };
            let origin = requesting_origin.map(|o| o.to_string()).unwrap_or_default();
            let main = frame.is_some_and(|f| f.is_main() == 1);
            super::with_perms(|p| {
                super::perm::media_request(p, self.serial, &origin, main, requested_permissions, callback);
            });
            1
        }

        fn on_show_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            prompt_id: u64,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> i32 {
            let Some(callback) = callback.map(|c| c.clone()) else {
                return 0;
            };
            let origin = requesting_origin.map(|o| o.to_string()).unwrap_or_default();
            super::with_perms(|p| {
                super::perm::permission_prompt(
                    p,
                    self.serial,
                    prompt_id,
                    &origin,
                    requested_permissions,
                    callback,
                );
            });
            1
        }

        fn on_dismiss_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            prompt_id: u64,
            _result: PermissionRequestResult,
        ) {
            super::try_with_perms(|p| super::perm::dismissed(p, self.serial, prompt_id));
        }
    }
}
