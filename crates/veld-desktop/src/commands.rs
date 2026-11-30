//! How a bridge handler asks GPUI to do something.
//!
//! A handler runs deep inside CEF's pump, on the UI thread, with no GPUI context
//! in scope; GPUI's `App` is only reachable from a task on its own executor. So a
//! handler decides what it can from the data in `registry.rs`, answers the page
//! at once, and queues a [`Command`] here; one task in `shell.rs` drains the queue
//! with a context and does the window work.
//!
//! The reply therefore describes what the shell *accepted*, not what already
//! happened. That is the same contract the Electron handlers had for the
//! operations that cannot fail past their own checks (`close`, `focus-self`) and
//! it is what makes a window opened from the page possible at all, because
//! creating one needs the context.

use std::sync::OnceLock;

use futures::channel::mpsc::UnboundedSender;

/// Work for the GPUI side. An exhaustive `match` in `shell.rs` makes a new
/// variant a compile error rather than a silently dropped command.
#[derive(Debug)]
pub enum Command {
    /// `veld:window:set-title`. Only ever queued for a detached window.
    SetTitle { window_id: u64, title: String },
    /// `veld:window:close`.
    CloseWindow { window_id: u64 },
    /// `veld:window:focus-self`.
    FocusWindow { window_id: u64 },
    /// Another full window, optionally pointed at a worktree (⌘N, the tray, the
    /// rail's "Open in a new window" after the cap check).
    NewWindow {
        repo_root: Option<String>,
        worktree_id: Option<u64>,
    },
    /// A record `windows::open` reserved is ready to get a real window.
    OpenWindow { id: u64 },
    /// Bring a window forward: restored from the Dock if need be, then key.
    RaiseWindow { id: u64 },
    /// `veld:window:drag-begin`: start the 16 ms cursor poll that carries the drag
    /// across windows. Needs a GPUI context for the real stacking order.
    StartDragPoll,
    /// A drop was pushed at a window; if nobody has answered in `DROP_ACK_MS`,
    /// fall back to the queue.
    ArmDropTimeout { drop_id: u64 },
    /// A notification was clicked.
    NotifyClick(crate::native::NotifyTarget),
    /// An accelerator or menu item. `window` is the window whose browser had the
    /// key; `None` means the menu, which acts on the focused window.
    App {
        command: veld_desktop_core::accelerators::AppCommand,
        window: Option<u64>,
        /// The OS key event behind it, for the duplicate guard (`KeyDedupe`).
        stamp: Option<u64>,
    },
    /// Bring a main window forward, opening one if none is left (the tray).
    FocusPrimary,
    /// Make sure a main window exists and is in front (a session link).
    EnsureMainWindow,
    /// `veld:app:settings-changed`: re-read the settings document now rather than
    /// at the next tick.
    SettingsChanged,
    /// A second launch of the app reached the running one
    /// (`BrowserProcessHandler::on_already_running_app_relaunch`), with its argv.
    SecondInstance { args: Vec<String> },
    /// Begin the quit sequence (menu, Dock, accelerator or a second `terminate:`).
    Quit,
    /// Put text on the system clipboard (a pane's context menu: *Copy Link Address*).
    /// A command because the clipboard is GPUI's, reachable only with a context.
    WriteClipboard(String),
}

static SENDER: OnceLock<UnboundedSender<Command>> = OnceLock::new();

/// Install the queue's sending half. Called once, before CEF can call a handler.
pub fn install(tx: UnboundedSender<Command>) {
    let _ = SENDER.set(tx);
}

/// Queue a command. A closed queue means the app is already past the point where
/// it would be acted on (shutdown), so a send that fails is dropped on purpose.
pub fn send(command: Command) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.unbounded_send(command);
    }
}
