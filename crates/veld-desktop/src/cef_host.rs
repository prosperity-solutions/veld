//! The CEF `App`, shared by the browser process and every subprocess.
//!
//! One `App` implementation serves both on purpose: CEF asks the *process*
//! for its handlers, and the render-process handler (the bridge injection) has to
//! exist in the renderer subprocess, which is the helper binary and runs
//! `execute_process` with this same type.

use std::sync::atomic::{AtomicBool, Ordering};

use cef::*;

use crate::commands::{self, Command};
use crate::pump;
use crate::render::new_render_handler;

/// Set once `on_context_initialized` has run: browsers may be created from then
/// on, and not before.
pub static CONTEXT_READY: AtomicBool = AtomicBool::new(false);

/// Whether this run is `--selftest`. Read in `on_before_command_line_processing`,
/// which runs before anything else in the process has a say.
pub static SELFTEST: AtomicBool = AtomicBool::new(false);

wrap_app! {
    pub struct VeldApp;

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            // Browser process only (an empty type). Chromium's keychain-backed
            // cookie encryption blocks on a CI machine with no keychain, so the
            // self-test, and only the self-test, asks for the mock one. A normal
            // run uses the real keychain, as Electron did, which is what keeps
            // cookies encrypted at rest.
            let is_browser = process_type.is_none_or(|t| t.to_string().is_empty());
            if is_browser && SELFTEST.load(Ordering::SeqCst) {
                if let Some(line) = command_line {
                    line.append_switch(Some(&CefString::from("use-mock-keychain")));
                }
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(VeldBrowserProcessHandler::new())
        }

        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            // Asked for once per process by CEF; the router inside holds the
            // renderer's pending queries, so it must not be rebuilt per call.
            thread_local! {
                static HANDLER: RenderProcessHandler = new_render_handler();
            }
            Some(HANDLER.with(|h| h.clone()))
        }
    }
}

wrap_browser_process_handler! {
    struct VeldBrowserProcessHandler;

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            CONTEXT_READY.store(true, Ordering::SeqCst);
        }

        // May be called from ANY thread. `delay_ms <= 0` means "as soon as possible".
        fn on_schedule_message_pump_work(&self, delay_ms: i64) {
            pump::schedule(delay_ms);
        }

        // A second launch of the packaged app reached this one: CEF's process
        // singleton (keyed on the cache directory) forwards its command line here
        // and ends the second process. This is Electron's `second-instance`.
        // Returning 1 says the shell handled it, which suppresses CEF's default
        // (a new browser window nobody asked for).
        fn on_already_running_app_relaunch(
            &self,
            command_line: Option<&mut CommandLine>,
            _current_directory: Option<&CefString>,
        ) -> i32 {
            let mut args = Vec::new();
            if let Some(line) = command_line {
                let mut list = CefStringList::new();
                line.arguments(Some(&mut list));
                args.extend(list);
            }
            commands::send(Command::SecondInstance { args });
            1
        }
    }
}

/// A fresh `App`.
pub fn new_app() -> App {
    VeldApp::new()
}
