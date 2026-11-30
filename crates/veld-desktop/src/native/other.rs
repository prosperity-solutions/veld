//! Everywhere but macOS: the same surface, answering "nothing here".
//!
//! No Dock to badge, no menu-bar icon, no global pointer to poll and no
//! page-drawn title bar to drag by (a non-macOS window keeps its native frame).
//! Notifications are the exception: Linux has a desktop-notification service and
//! `notify-rust` speaks to it.

use veld_desktop_core::window_state::{Bounds, Display, Point};

use super::{NotifyTarget, PointerKind, PressAction, TrayEntry};
use crate::platform::Parent;

pub fn cursor_position() -> Point {
    // (0, 0) is what `detach_bounds` reads as "no idea", which is the truth here.
    Point { x: 0, y: 0 }
}

pub fn displays() -> Vec<Display> {
    Vec::new()
}

pub fn window_frame(_parent: Parent) -> Option<Bounds> {
    None
}

pub fn content_frame(_parent: Parent) -> Option<Bounds> {
    None
}

pub fn window_hidden(_parent: Parent) -> bool {
    false
}

pub fn set_traffic_lights(_parent: Parent, _x: f64, _y: f64) {}

pub fn register_window(_parent: Parent, _id: u64) {}

pub fn unregister_window(_id: u64) {}

pub fn zoom_window(_parent: Parent) {}

pub fn miniaturize_window(_parent: Parent) {}

pub fn raise_window(_parent: Parent) {}

pub fn install_drag_monitor(_decide: fn(u64, f64, f64, bool) -> PressAction) {}

/// No pointer monitor on X11: a drag armed over a pane does not forward its pointer
/// there (documented gap; the page keeps the events its own view receives).
pub fn install_pointer_monitor(_forward: fn(u64, PointerKind, f64, f64)) {}

pub fn double_click_press() -> PressAction {
    PressAction::Pass
}

pub fn set_dock_badge(_text: &str) {}

/// No Dock: `veld:app:set-badge` answers `false`.
pub const HAS_DOCK: bool = false;

pub fn bundle_identifier() -> Option<String> {
    None
}

pub fn bundle_version() -> Option<String> {
    None
}

/// Notifications still waiting for the user, bounded so a storm of OSC 9 banners
/// cannot pile up one parked thread each without limit.
#[cfg(target_os = "linux")]
static WAITING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(target_os = "linux")]
const MAX_WAITING: usize = 32;

/// A desktop notification. On Linux a click is heard through the `default` action
/// (what servers invoke when the banner body is clicked): `wait_for_action` blocks,
/// so it lives on a worker thread, and the click goes back to the main thread the
/// only way anything does, as a queued `Command::NotifyClick`.
pub fn notify(title: &str, body: &str, target: Option<&NotifyTarget>) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::sync::atomic::Ordering;

        let mut note = notify_rust::Notification::new();
        note.summary(title).body(body).appname("Veld");
        // Without a target there is nothing to tell the page, so no action either:
        // some servers draw an action as a button.
        if target.is_some() {
            note.action("default", "Open");
        }
        let Ok(handle) = note.show() else {
            return false;
        };
        if let Some(target) = target.cloned()
            && WAITING.fetch_add(1, Ordering::SeqCst) < MAX_WAITING
        {
            let spawned = std::thread::Builder::new()
                .name("veld-notify-wait".to_owned())
                .spawn(move || {
                    handle.wait_for_action(|action| {
                        // `__closed` is the notification going away unclicked.
                        if action != "__closed" {
                            crate::commands::send(crate::commands::Command::NotifyClick(target));
                        }
                    });
                    WAITING.fetch_sub(1, Ordering::SeqCst);
                });
            if spawned.is_err() {
                WAITING.fetch_sub(1, Ordering::SeqCst);
            }
        } else if target.is_some() {
            WAITING.fetch_sub(1, Ordering::SeqCst);
        }
        true
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (title, body, target);
        false
    }
}

pub fn tray_present() -> bool {
    false
}

pub fn tray_create() {}

pub fn tray_destroy() {}

pub fn tray_set_menu(_entries: &[TrayEntry]) {}

/// No `NSEvent` here and no menu path that could double a chord (X11 key events
/// go to the focused browser's window, not through a native menu bar).
pub fn key_event_stamp(_os_event: *mut u8) -> Option<u64> {
    None
}

pub fn current_key_stamp() -> Option<u64> {
    None
}
