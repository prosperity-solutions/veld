//! CEF subprocess entry point (GPU, renderer, plugin, alerts, utility).
//!
//! Everything lives in the library; this file exists so the subprocesses are a
//! binary of their own. See `veld_desktop::run_helper_process`.

fn main() {
    veld_desktop::run_helper_process();
}
