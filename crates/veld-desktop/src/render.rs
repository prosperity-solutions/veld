//! The renderer-process half of the bridge: deciding which page gets
//! `window.veldDesktop` and `cefQuery`, injecting them, and delivering pushes.
//!
//! Runs in the CEF renderer subprocess (`veld-desktop-helper`), which builds the
//! same `App` as the browser process so that this handler exists there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use cef::wrapper::message_router::{
    MessageRouterRendererSide, MessageRouterRendererSideHandlerCallbacks, RendererSideRouter,
};
use cef::*;

use crate::bridge::cef::{PUSH_MESSAGE, router_config};
use crate::bridge::origin_of;

/// What the browser process told this renderer about a browser when it created
/// it (`extra_info`). Read-only for the page's whole life.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Role {
    /// `"ide"` for the app's own content browser; anything else (or nothing) gets
    /// no bridge at all.
    pub role: String,
    /// The daemon's origin, which the page's frame must be at.
    pub origin: String,
    pub slot: String,
    pub kind: String,
    pub restored: bool,
}

/// Whether to inject the bridge into a main-frame context at `frame_url`.
///
/// **All three, and only these three**: the browser's role is `ide`, the frame is
/// the main frame, and its URL's origin is the daemon's. A subframe, a pane
/// browser, the waiting page (`data:`, no origin) and a page the browser
/// navigated to by some route the guards missed all fail one of them, and a
/// context that is refused here never even has a `cefQuery`.
pub fn should_inject(role: Option<&Role>, is_main_frame: bool, frame_url: &str) -> bool {
    let Some(role) = role else { return false };
    is_main_frame
        && role.role == "ide"
        && !role.origin.is_empty()
        && origin_of(frame_url).as_deref() == Some(role.origin.as_str())
}

/// The first argument of the bridge expression: the values that do not change
/// for a window, as JSON.
pub fn boot_json(role: &Role) -> String {
    serde_json::json!({
        "version": cef_version(),
        "slot": role.slot,
        "kind": role.kind,
        "restored": role.restored,
    })
    .to_string()
}

/// The CEF version string (`158.0.6+g23f1736+chromium-158.0.8127.89`), which
/// `veldDesktop.version` carries in place of Electron's version number.
pub fn cef_version() -> String {
    String::from_utf8_lossy(sys::CEF_VERSION)
        .trim_end_matches('\0')
        .to_owned()
}

/// The script evaluated in a page's context: `bridge.js` is a function
/// expression, called with the boot values. Its value is the push function.
pub fn bridge_script(role: &Role) -> String {
    format!(
        "{}({})",
        include_str!("bridge.js").trim_end(),
        boot_json(role)
    )
}

thread_local! {
    /// Per browser, from `extra_info`. Renderer main thread only.
    static ROLES: RefCell<HashMap<i32, Role>> = RefCell::new(HashMap::new());
    /// Per browser: the bridge's push function and the context it lives in.
    static PUSH: RefCell<HashMap<i32, (V8Value, V8Context)>> = RefCell::new(HashMap::new());
}

fn read_string(dict: &DictionaryValue, key: &str) -> String {
    let key = CefString::from(key);
    if dict.has_key(Some(&key)) == 1 {
        CefString::from(&dict.string(Some(&key))).to_string()
    } else {
        String::new()
    }
}

/// The `extra_info` the browser process builds, as a [`Role`].
fn role_from(dict: &DictionaryValue) -> Role {
    Role {
        role: read_string(dict, "role"),
        origin: read_string(dict, "origin"),
        slot: read_string(dict, "slot"),
        kind: read_string(dict, "kind"),
        restored: read_string(dict, "restored") == "1",
    }
}

wrap_render_process_handler! {
    pub struct VeldRenderHandler {
        router: Arc<RendererSideRouter>,
    }

    impl RenderProcessHandler {
        fn on_browser_created(
            &self,
            browser: Option<&mut Browser>,
            extra_info: Option<&mut DictionaryValue>,
        ) {
            if let (Some(browser), Some(info)) = (browser, extra_info) {
                let role = role_from(info);
                ROLES.with(|roles| roles.borrow_mut().insert(browser.identifier(), role));
            }
        }

        fn on_browser_destroyed(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                let id = browser.identifier();
                ROLES.with(|roles| roles.borrow_mut().remove(&id));
                PUSH.with(|push| push.borrow_mut().remove(&id));
            }
        }

        fn on_context_created(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            context: Option<&mut V8Context>,
        ) {
            let (Some(browser), Some(frame), Some(context)) = (browser, frame, context) else {
                return;
            };
            let id = browser.identifier();
            let url = CefString::from(&frame.url()).to_string();
            let role = ROLES.with(|roles| roles.borrow().get(&id).cloned());
            if !should_inject(role.as_ref(), frame.is_main() == 1, &url) {
                return;
            }
            let Some(role) = role else { return };

            // Only now does this context get `cefQuery`: the router registers its
            // function on the context it is handed, so withholding the call is
            // what withholds the capability.
            self.router.on_context_created(
                Some(browser.clone()),
                Some(frame.clone()),
                Some(context.clone()),
            );

            let mut result: Option<V8Value> = None;
            let mut exception: Option<V8Exception> = None;
            let ok = context.eval(
                Some(&CefString::from(bridge_script(&role).as_str())),
                Some(&CefString::from("veld://bridge.js")),
                0,
                Some(&mut result),
                Some(&mut exception),
            );
            match (ok, result) {
                (1, Some(push)) if push.is_function() == 1 => {
                    PUSH.with(|map| map.borrow_mut().insert(id, (push, context.clone())));
                }
                _ => eprintln!("[veld] the bridge script failed to evaluate for browser {id}"),
            }
        }

        fn on_context_released(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            context: Option<&mut V8Context>,
        ) {
            if let (Some(browser), Some(frame), Some(context)) = (browser, frame, context) {
                // The router tolerates contexts it never saw; a push function whose
                // context is gone must not be called, so a main-frame release drops it.
                if frame.is_main() == 1 {
                    PUSH.with(|map| map.borrow_mut().remove(&browser.identifier()));
                }
                self.router.on_context_released(
                    Some(browser.clone()),
                    Some(frame.clone()),
                    Some(context.clone()),
                );
            }
        }

        fn on_process_message_received(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> i32 {
            let Some(message) = message else { return 0 };
            let name = CefString::from(&message.name()).to_string();
            if name == PUSH_MESSAGE {
                if let (Some(browser), Some(args)) = (browser, message.argument_list()) {
                    deliver_push(browser.identifier(), &args);
                }
                return 1;
            }
            i32::from(self.router.on_process_message_received(
                browser.map(|b| b.clone()),
                frame.map(|f| f.clone()),
                Some(source_process),
                Some(message.clone()),
            ))
        }
    }
}

/// Hand a `veld:push` to the bridge's listeners in this browser's main frame.
fn deliver_push(browser_id: i32, args: &ListValue) {
    let Some((push, context)) = PUSH.with(|map| map.borrow().get(&browser_id).cloned()) else {
        return;
    };
    let channel = CefString::from(&args.string(0)).to_string();
    let payload = CefString::from(&args.string(1)).to_string();
    let (Some(channel), Some(payload)) = (
        v8_value_create_string(Some(&CefString::from(channel.as_str()))),
        v8_value_create_string(Some(&CefString::from(payload.as_str()))),
    ) else {
        return;
    };
    let mut context = context;
    push.execute_function_with_context(
        Some(&mut context),
        None,
        Some(&[Some(channel), Some(payload)]),
    );
}

/// A fresh renderer-side router and the handler that owns it.
pub fn new_render_handler() -> RenderProcessHandler {
    VeldRenderHandler::new(RendererSideRouter::new(router_config()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ide() -> Role {
        Role {
            role: "ide".into(),
            origin: "http://127.0.0.1:19899".into(),
            slot: "main".into(),
            kind: "main".into(),
            restored: false,
        }
    }

    #[test]
    fn only_the_daemons_main_frame_in_an_ide_browser_is_injected() {
        let r = ide();
        assert!(should_inject(
            Some(&r),
            true,
            "http://127.0.0.1:19899/ide?shell=electron"
        ));
        // Each gate on its own.
        assert!(!should_inject(None, true, "http://127.0.0.1:19899/ide"));
        assert!(!should_inject(
            Some(&r),
            false,
            "http://127.0.0.1:19899/ide"
        ));
        assert!(!should_inject(Some(&r), true, "http://127.0.0.1:19900/ide"));
        assert!(!should_inject(Some(&r), true, "data:text/html,waiting"));
        assert!(!should_inject(Some(&r), true, "about:blank"));
        let pane = Role {
            role: "pane".into(),
            ..ide()
        };
        assert!(!should_inject(
            Some(&pane),
            true,
            "http://127.0.0.1:19899/ide"
        ));
        let no_origin = Role {
            origin: String::new(),
            ..ide()
        };
        assert!(!should_inject(
            Some(&no_origin),
            true,
            "http://127.0.0.1:19899/ide"
        ));
    }

    #[test]
    fn the_bridge_script_is_one_call_of_the_function_expression() {
        let script = bridge_script(&ide());
        assert!(script.contains("(function (boot)"));
        assert!(
            script.contains(r#"})({"#),
            "the boot object is the call's argument"
        );
        assert!(script.contains(r#""slot":"main""#));
        assert!(script.contains(&format!(r#""version":"{}""#, cef_version())));
        assert!(script.ends_with("})"));
    }

    #[test]
    fn the_version_is_cefs_full_version_string() {
        let v = cef_version();
        assert!(v.contains("chromium-"), "{v}");
        assert!(!v.contains('\0'));
    }
}
