//! What only the operating system can answer or do, behind one surface.
//!
//! The shell's decisions are in `veld-desktop-core` and the CEF/GPUI wiring is in
//! `shell`/`windows`/`app`; this is the thin layer under them that asks AppKit
//! where the pointer is, badges the Dock, shows a notification, puts an icon in
//! the menu bar, and moves a window by its page-drawn title bar.
//!
//! macOS is the real implementation. Everywhere else the same functions exist and
//! say "nothing here": no Dock, no menu-bar icon, no global pointer to poll. (Linux
//! gets desktop notifications, the one part of this surface it has a native answer
//! for in this PR.) Nothing outside this directory is conditional on the OS.

use veld_desktop_core::window_state::{Bounds, Display, Point};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(not(target_os = "macos"))]
mod other;
#[cfg(not(target_os = "macos"))]
pub use other::*;

/// What a click on a notification has to tell the page, which echoes it back
/// (`veld:app:notify-click`) so the click handler needs no other state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyTarget {
    pub window_id: u64,
    pub worktree_id: Option<u64>,
    pub session_id: String,
}

/// One row of the menu-bar icon's menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEntry {
    Separator,
    Item {
        action: TrayAction,
        label: String,
        enabled: bool,
    },
}

/// What a tray row does when clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// A header or a status line.
    None,
    /// `focusPrimary()`: a run row, or "Open Veld Desktop".
    FocusPrimary,
    NewWindow,
    Quit,
}

/// What a left mouse-down on the page's top bar means for the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressAction {
    /// The page's: let it through.
    Pass,
    /// Swallow it and move the window.
    Drag,
    /// A double-click on the bar: zoom the window.
    Zoom,
    Minimize,
    /// A double-click, and the user turned that gesture off.
    Swallow,
}

/// A pointer event the pointer monitor reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerKind {
    Move,
    Up,
}

/// A rectangle the platform reports, or `None` when the window is gone.
pub type Frame = Option<Bounds>;

/// Convenience for the displays list, which is empty where it is not known.
pub type Displays = Vec<Display>;

/// A point on screen.
pub type Cursor = Point;
