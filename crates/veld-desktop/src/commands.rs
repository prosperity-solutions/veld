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

/// Work for the GPUI side. A second builder adds variants as it ports the rest of
/// the window channels; an exhaustive `match` in `shell.rs` makes that a compile
/// error rather than a silently dropped command.
#[derive(Debug)]
pub enum Command {
    /// `veld:window:set-title`. Only ever queued for a detached window.
    SetTitle { window_id: u64, title: String },
    /// `veld:window:close`.
    CloseWindow { window_id: u64 },
    /// `veld:window:focus-self`.
    FocusWindow { window_id: u64 },
    /// `veld:window:new`: another full window, optionally pointed at a worktree.
    NewWindow {
        repo_root: Option<String>,
        worktree_id: Option<u64>,
    },
    /// `veld:app:settings-changed`. A nudge with no value: the daemon owns the
    /// document. Nothing consumes it yet; the settings poll arrives with the
    /// tray and dock-badge work.
    SettingsChanged,
    /// A second launch of the app reached the running one
    /// (`BrowserProcessHandler::on_already_running_app_relaunch`), with its argv.
    SecondInstance { args: Vec<String> },
    /// Begin the quit sequence (menu, Dock, accelerator or a second `terminate:`).
    Quit,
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
