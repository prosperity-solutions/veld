//! The browser process: GPUI owns the app and its windows, CEF the browsers.
//!
//! The body is in the library (`veld_desktop::run_browser_process`) so the
//! bundle scripts, the tests and the two binaries share one definition of
//! startup and shutdown order, which is the part that is easy to get wrong.

fn main() {
    std::process::exit(veld_desktop::run_browser_process());
}
