//! Everywhere but macOS: the same surface, answering "nothing here".
//!
//! No Dock to badge, no menu-bar icon, no global pointer to poll and no
//! page-drawn title bar to drag by (a non-macOS window keeps its native frame).
//! Notifications are the exception: Linux has a desktop-notification service and
//! `notify-rust` speaks to it.

use veld_desktop_core::window_state::{Bounds, Display, Point};

use super::{NotifyTarget, PressAction, TrayEntry};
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

/// A desktop notification. Linux cannot hear the click through `notify-rust`'s
/// portable API, so `target` goes unused there.
pub fn notify(title: &str, body: &str, _target: Option<&NotifyTarget>) -> bool {
    #[cfg(target_os = "linux")]
    {
        notify_rust::Notification::new()
            .summary(title)
            .body(body)
            .appname("Veld")
            .show()
            .is_ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (title, body);
        false
    }
}

pub fn tray_present() -> bool {
    false
}

pub fn tray_create() {}

pub fn tray_destroy() {}

pub fn tray_set_menu(_entries: &[TrayEntry]) {}
