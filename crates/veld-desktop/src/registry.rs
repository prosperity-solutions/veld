//! What any thread may ask about the shell's browsers and windows.
//!
//! CEF calls into this crate from more than one thread. Most callbacks arrive on
//! the UI thread (which is also GPUI's main thread: the pump in `pump.rs` runs
//! CEF's loop from GPUI's foreground executor), but resource-request callbacks
//! (the synchronous reads in `bridge.rs`) run on the IO thread, and
//! `on_schedule_message_pump_work` can fire from anywhere. Those must not reach
//! into GPUI or into a CEF `Browser` (neither is `Send`), so the facts they need
//! live here, behind a lock, as plain data that the UI thread keeps current.
//!
//! The rule that keeps this honest: **the UI thread writes, everyone reads, and
//! nothing here holds a handle.** A value that needs a handle to be produced (the
//! page's zoom factor, which is a call on `BrowserHost`) is sampled by the tick
//! in `shell.rs` and stored as a number.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use veld_desktop_core::window_state::WindowKind;

/// What the shell recorded about one `/ide` browser when it created it.
///
/// This is the authority every bridge request is checked against, not anything
/// the page or the renderer says about itself: a browser id that is not in here
/// is not an `/ide` browser and gets no bridge, however it got a `cefQuery`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdeBrowser {
    /// The shell window the browser fills.
    pub window_id: u64,
    /// The daemon's origin (`scheme://host[:port]`), computed once from the base
    /// URL. A request is honoured only from a frame at exactly this origin.
    pub origin: String,
}

/// The per-window values the page reads synchronously, plus what the shell needs
/// to answer a window-scoped channel without touching GPUI.
#[derive(Debug, Clone)]
pub struct WindowShared {
    pub kind: WindowKind,
    /// The layout this window boots with when it was opened by pulling tabs out
    /// of another one. Kept until the page reports a snapshot (see `seed` in
    /// `desktop/src/windows.js`); reading it never retires it.
    pub seed: Option<String>,
    pub fullscreen: bool,
    /// The page zoom as a factor (1 = 100%).
    pub zoom: f64,
}

struct Inner {
    ide: BTreeMap<i32, IdeBrowser>,
    windows: BTreeMap<u64, WindowShared>,
    /// The file paths of the last OS drag over each browser, by browser id.
    dragged: BTreeMap<i32, Vec<String>>,
}

static STATE: Mutex<Inner> = Mutex::new(Inner {
    ide: BTreeMap::new(),
    windows: BTreeMap::new(),
    dragged: BTreeMap::new(),
});

/// A poisoned lock means a handler panicked while holding it. The data is plain
/// and every writer leaves it consistent between statements, so carrying on with
/// it beats taking down every later request with a second panic.
fn lock() -> MutexGuard<'static, Inner> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn register_ide(browser_id: i32, browser: IdeBrowser) {
    lock().ide.insert(browser_id, browser);
}

pub fn unregister_ide(browser_id: i32) {
    let mut state = lock();
    state.ide.remove(&browser_id);
    state.dragged.remove(&browser_id);
}

/// Record the files of the drag that just entered `browser_id`, replacing the
/// last one. Only a drag that carries files is recorded: one that does not (a
/// tab, some text) must not erase the paths of a drop still being processed.
pub fn set_dragged_paths(browser_id: i32, paths: Vec<String>) {
    if !paths.is_empty() {
        lock().dragged.insert(browser_id, paths);
    }
}

pub fn dragged_paths(browser_id: i32) -> Vec<String> {
    lock().dragged.get(&browser_id).cloned().unwrap_or_default()
}

pub fn ide_browser(browser_id: i32) -> Option<IdeBrowser> {
    lock().ide.get(&browser_id).cloned()
}

pub fn add_window(window_id: u64, shared: WindowShared) {
    lock().windows.insert(window_id, shared);
}

pub fn remove_window(window_id: u64) {
    lock().windows.remove(&window_id);
}

pub fn window_count() -> usize {
    lock().windows.len()
}

/// Read one window's shared state through `f`, or `None` if it is gone.
pub fn with_window<T>(window_id: u64, f: impl FnOnce(&WindowShared) -> T) -> Option<T> {
    lock().windows.get(&window_id).map(f)
}

/// Mutate one window's shared state. Returns whether the window exists.
pub fn update_window(window_id: u64, f: impl FnOnce(&mut WindowShared)) -> bool {
    match lock().windows.get_mut(&window_id) {
        Some(w) => {
            f(w);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_that_was_never_registered_is_unknown() {
        assert_eq!(ide_browser(-7), None);
        let b = IdeBrowser {
            window_id: 1,
            origin: "http://127.0.0.1:19899".into(),
        };
        register_ide(-7, b.clone());
        assert_eq!(ide_browser(-7), Some(b));
        unregister_ide(-7);
        assert_eq!(ide_browser(-7), None);
    }

    #[test]
    fn windows_are_counted_while_they_exist() {
        let before = window_count();
        add_window(
            1_000_001,
            WindowShared {
                kind: WindowKind::Main,
                seed: None,
                fullscreen: false,
                zoom: 1.0,
            },
        );
        assert_eq!(window_count(), before + 1);
        assert!(update_window(1_000_001, |w| w.fullscreen = true));
        assert_eq!(with_window(1_000_001, |w| w.fullscreen), Some(true));
        remove_window(1_000_001);
        assert_eq!(with_window(1_000_001, |w| w.fullscreen), None);
        assert!(!update_window(1_000_001, |_| ()));
    }
}
