//! What the app does for the user beyond its windows: notifications, the Dock
//! badge, the menu-bar icon, the version-skew notice and `veld://` session links.
//!
//! Policy is in `veld-desktop-core` (`dock_badge`, `tray_visibility`, `tray_menu`,
//! `skew_notice`, `session_links`); this file reads the daemon, applies the answer
//! through `native`, and keeps the state those pure types need between calls.
//!
//! **Main thread**, like `windows`. Anything that blocks (an HTTP read, a modal
//! dialog) is handed to a worker first.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::{App, AsyncApp};
use serde_json::{Value, json};
use veld_desktop_core::dock_badge::{DockBadge, dock_badge_style_from};
use veld_desktop_core::session_links::{
    DaemonAnswer, OpenBody, SessionLinkHost, daemon_answer_from_response, open_session_link,
    parse_session_link,
};
use veld_desktop_core::skew_notice::{Row, SkewTracker};
use veld_desktop_core::tray_menu::{
    MAX_ROWS, Mark, header, is_ambiguous, lines, marks_from_repos, running_runs,
};
use veld_desktop_core::tray_visibility::{TrayVisibility, apply_if_tray_present};
use veld_desktop_core::validate::safe_worktree_id;
use veld_desktop_core::window_state::can_open_another;

use crate::commands::{self, Command};
use crate::native::{self, NotifyTarget, TrayAction, TrayEntry};
use crate::{daemon, registry, windows};

/// How often the menu-bar icon's menu is rebuilt and `desktop.menuBarIcon` and
/// `desktop.dockBadge` are re-read: the poll that makes a setting changed from a
/// browser tab or the CLI, with no window of this app involved, take effect.
const TICK: Duration = Duration::from_secs(10);
/// How often the daemon's version is re-read for the skew notice. A loopback GET,
/// so a minute is cheap, and `veld self update` lands long after launch.
const HEALTH_POLL: Duration = Duration::from_secs(60);
/// How long worktree names are reused for the tray's labels. `/api/repos` stats a
/// veld.json per worktree, and names change on the order of minutes.
const MARKS_TTL: Duration = Duration::from_secs(60);
/// Links held while the first windows are still opening.
const MAX_PENDING_LINKS: usize = 16;

/// Set by the page's `settings-changed` nudge: re-read now, not at the next tick.
static NUDGE: AtomicBool = AtomicBool::new(false);

struct AppState {
    base: String,
    packaged: bool,
    version: String,
    started: Instant,
    badge: DockBadge,
    tray: TrayVisibility,
    skew: SkewTracker,
    marks: Option<(Instant, HashMap<String, Mark>)>,
    /// Links that arrived before the windows were restored: a link needs a main
    /// window to connect, and on a cold start the OS delivers it first.
    links_ready: bool,
    pending_links: Vec<String>,
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut AppState) -> T) -> Option<T> {
    APP.with(|a| a.borrow_mut().as_mut().map(f))
}

/// Set up the app surfaces' state.
pub fn init(base: String, packaged: bool) {
    let version = native::bundle_version().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    APP.with(|a| {
        *a.borrow_mut() = Some(AppState {
            base,
            packaged,
            version,
            started: Instant::now(),
            badge: DockBadge::new(),
            tray: TrayVisibility::new(true),
            skew: SkewTracker::new(),
            marks: None,
            links_ready: false,
            pending_links: Vec::new(),
        });
    });
}

/// Start the loops that keep the surfaces current by reading the daemon. Not run in
/// a self-test, which must not reach a real daemon.
pub fn spawn_loops(cx: &mut App) {
    cx.spawn(async move |cx| run(cx).await).detach();
}

pub fn version() -> String {
    with(|a| a.version.clone()).unwrap_or_default()
}

fn base() -> String {
    with(|a| a.base.clone()).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// The loop
// ---------------------------------------------------------------------------

async fn run(cx: &mut AsyncApp) {
    let mut last_tick: Option<Instant> = None;
    let mut last_health: Option<Instant> = None;
    loop {
        let nudged = NUDGE.swap(false, Ordering::SeqCst);
        if nudged || last_tick.is_none_or(|t| t.elapsed() >= TICK) {
            last_tick = Some(Instant::now());
            sync(cx).await;
        }
        if last_health.is_none_or(|t| t.elapsed() >= HEALTH_POLL) {
            last_health = Some(Instant::now());
            check_health(cx).await;
        }
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
    }
}

/// The page saw a setting change: re-read now.
pub fn settings_changed() {
    NUDGE.store(true, Ordering::SeqCst);
}

/// Run a blocking read off the UI thread.
async fn read(cx: &mut AsyncApp, path: &'static str) -> Option<Value> {
    let base = base();
    cx.background_executor()
        .spawn(async move { daemon::get_json(&base, path) })
        .await
}

/// The tick and every nudge: what the settings say, then what the menu says.
/// One loop runs these one after another, so the read and the create-or-destroy
/// of the icon can never interleave with another run's (two icons in the menu
/// bar was the Electron shell's bug when two runs overlapped).
async fn sync(cx: &mut AsyncApp) {
    let settings = read(cx, "/api/settings").await;
    let wanted = with(|a| {
        // A daemon that is down, starting or older than the key keeps the answer
        // the user already has.
        let wanted = a.tray.observe(settings.as_ref());
        if let Some(body) = &settings
            && let Some(text) = a
                .badge
                .set_style(dock_badge_style_from(body, a.badge.style()).as_str())
        {
            native::set_dock_badge(&text);
        }
        wanted
    })
    .unwrap_or(true);
    badge_tick();

    if !cfg!(target_os = "macos") {
        return;
    }
    if !wanted {
        native::tray_destroy();
        return;
    }
    if !native::tray_present() {
        native::tray_create();
    }
    refresh_tray(cx).await;
}

/// Rebuild the icon's menu from the daemon's current runs.
async fn refresh_tray(cx: &mut AsyncApp) {
    let environments = read(cx, "/api/environments").await;
    let runs = environments.as_ref().map(running_runs).unwrap_or_default();
    let ambiguous = is_ambiguous(&runs[..runs.len().min(MAX_ROWS)]);
    let stale = with(|a| {
        a.marks
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= MARKS_TTL)
    })
    .unwrap_or(true);
    // The names are fetched only for rows that need telling apart.
    if ambiguous && stale {
        let repos = read(cx, "/api/repos").await;
        with(|a| {
            // Stamped even on failure, keeping the previous names: against an older
            // daemon, retrying every tick would reinstate the cost the cache avoids.
            let kept = a.marks.take().map(|(_, m)| m).unwrap_or_default();
            let marks = repos.as_ref().map(marks_from_repos).unwrap_or(kept);
            a.marks = Some((Instant::now(), marks));
        });
    }
    let entries = with(|a| {
        let marks = a.marks.as_ref().map(|(_, m)| m.clone()).unwrap_or_default();
        tray_entries(
            environments.as_ref(),
            &marks,
            can_open_another(windows::count()),
            &a.version,
            a.skew.row().as_ref(),
        )
    })
    .unwrap_or_default();
    // Asked *after* the awaits: a destroy that landed while the menu was being
    // built must win, and a reference taken before them would outlive it.
    apply_if_tray_present(native::tray_present(), || native::tray_set_menu(&entries));
}

/// The menu-bar icon's menu.
///
/// "Check for Updates…" is deliberately absent. The updater is out of scope until
/// the native app is released (nothing native is shipped, and the CLI's update
/// handoff targets the Electron `Veld.app`), and a row that does nothing is worse
/// than none.
pub fn tray_entries(
    environments: Option<&Value>,
    marks: &HashMap<String, Mark>,
    can_open_window: bool,
    version: &str,
    skew: Option<&Row>,
) -> Vec<TrayEntry> {
    let item = |action, label: String, enabled| TrayEntry::Item {
        action,
        label,
        enabled,
    };
    let mut out = Vec::new();
    match environments {
        None => out.push(item(
            TrayAction::None,
            "veld daemon unreachable".to_owned(),
            false,
        )),
        Some(body) => {
            let runs = running_runs(body);
            out.push(item(TrayAction::None, header(runs.len()), false));
            let canonical = |root: &str| {
                std::fs::canonicalize(root)
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            };
            for line in lines(&runs, marks, canonical) {
                out.push(item(TrayAction::FocusPrimary, line.label, true));
            }
        }
    }
    out.push(TrayEntry::Separator);
    out.push(item(
        TrayAction::FocusPrimary,
        "Open Veld Desktop".to_owned(),
        true,
    ));
    // Disabled rather than hidden at the cap: a row that vanishes reads as a
    // broken menu, while a greyed one says the app is at its limit.
    out.push(item(
        TrayAction::NewWindow,
        "New Window".to_owned(),
        can_open_window,
    ));
    out.push(item(TrayAction::None, format!("Version {version}"), false));
    if let Some(row) = skew {
        out.push(item(TrayAction::None, row.label.clone(), row.enabled));
    }
    out.push(item(TrayAction::Quit, "Quit".to_owned(), true));
    out
}

// ---------------------------------------------------------------------------
// Version skew
// ---------------------------------------------------------------------------

async fn check_health(cx: &mut AsyncApp) {
    let Some(body) = read(cx, "/api/health").await else {
        // Unreachable says nothing about the version: keep what was last seen.
        return;
    };
    let version = body.get("version").cloned().unwrap_or(Value::Null);
    let observed = with(|a| {
        let packaged = a.packaged;
        let app_version = a.version.clone();
        a.skew.observe(&app_version, &version, packaged)
    });
    let Some(observed) = observed else { return };
    if let Some(notice) = observed.notice {
        // Once per daemon version per session; a notification rather than a
        // dialog, because nothing is broken.
        native::notify(notice.title, &notice.body, None);
    }
    if observed.changed {
        // The skew row lives in the application menu and in the tray's.
        let _ = cx.update(crate::shell::install_menus);
        settings_changed();
    }
}

/// The skew as a menu row, for the application menu.
pub fn skew_row() -> Option<Row> {
    with(|a| a.skew.row()).flatten()
}

// ---------------------------------------------------------------------------
// Notifications and the Dock badge
// ---------------------------------------------------------------------------

/// `String(x ?? "")`, which is what the Electron handler made of every field.
fn js_string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// `veld:app:notify`: a native banner for a terminal's OSC 9, which brings the
/// window forward and tells its page which worktree and session to focus when
/// clicked. `false` when it could not be shown.
pub fn notify(sender: u64, payload: &Value) -> bool {
    if registry::with_window(sender, |_| ()).is_none() {
        return false;
    }
    let target = NotifyTarget {
        window_id: sender,
        worktree_id: payload.get("worktreeId").and_then(safe_worktree_id),
        session_id: js_string(payload.get("sessionId")),
    };
    native::notify(
        &js_string(payload.get("title")),
        &js_string(payload.get("body")),
        Some(&target),
    )
}

/// A notification was clicked.
pub fn notify_click(target: NotifyTarget) {
    if registry::with_window(target.window_id, |_| ()).is_none() {
        return;
    }
    commands::send(Command::RaiseWindow {
        id: target.window_id,
    });
    windows::push(
        target.window_id,
        "veld:app:notify-click",
        &json!({"worktreeId": target.worktree_id, "sessionId": target.session_id}),
    );
}

/// `veld:app:set-badge`: one window's answer for the Dock badge.
pub fn set_badge(sender: u64, payload: &Value) -> bool {
    let registered = registry::with_window(sender, |_| ()).is_some();
    with(|a| {
        let outcome = a
            .badge
            .handle_report(sender, payload, native::HAS_DOCK, registered);
        if let Some(text) = outcome.apply {
            native::set_dock_badge(&text);
        }
        outcome.accepted
    })
    .unwrap_or(false)
}

/// The window is gone: its report no longer describes anything.
pub fn window_destroyed(id: u64) {
    if let Some(Some(text)) = with(|a| a.badge.destroyed(id)) {
        native::set_dock_badge(&text);
    }
}

/// The renderer crashed; a crashed renderer keeps its window, so its report goes
/// at once.
pub fn render_gone(id: u64) {
    if let Some(Some(text)) = with(|a| a.badge.render_process_gone(id)) {
        native::set_dock_badge(&text);
    }
}

/// A page committed a change (a reload, the waiting screen): its report is kept
/// for a grace period and then dropped unless the new page reports.
pub fn navigated(id: u64) {
    with(|a| {
        let now = a.started.elapsed().as_secs_f64() * 1000.0;
        a.badge.navigated(id, now);
    });
}

/// Drop the reports whose post-navigation grace has run out.
pub fn badge_tick() {
    let texts = with(|a| {
        let now = a.started.elapsed().as_secs_f64() * 1000.0;
        a.badge.poll(now)
    })
    .unwrap_or_default();
    for text in texts {
        native::set_dock_badge(&text);
    }
}

// ---------------------------------------------------------------------------
// Dialogs
// ---------------------------------------------------------------------------

/// A native question. Returns the index of the clicked button; the **last** is the
/// default and the cancel choice, so Return never starts a process or restores.
///
/// A standalone dialog, not a sheet on the focused window (the Electron shell
/// attached one): rfd has no parent handle for a GPUI window. On macOS the first
/// button is the default, so the buttons are handed over last-first.
fn ask(message: &str, detail: &str, buttons: &[&str]) -> usize {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
    let last = buttons.len().saturating_sub(1);
    let (Some(first), Some(default)) = (buttons.first(), buttons.last()) else {
        return 0;
    };
    let result = MessageDialog::new()
        .set_level(MessageLevel::Info)
        .set_title(message)
        .set_description(detail)
        .set_buttons(MessageButtons::OkCancelCustom(
            (*default).to_owned(),
            (*first).to_owned(),
        ))
        .show();
    match result {
        MessageDialogResult::Custom(label) if label == *first => 0,
        _ => last,
    }
}

fn tell(message: &str, detail: &str) {
    use rfd::{MessageButtons, MessageDialog, MessageLevel};
    MessageDialog::new()
        .set_level(MessageLevel::Info)
        .set_title(message)
        .set_description(detail)
        .set_buttons(MessageButtons::Ok)
        .show();
}

/// Show an information dialog without blocking the caller: the modal loop of a
/// dialog run from a UI-thread callback would stall CEF's pump behind it.
pub fn tell_later(message: String, detail: String) {
    std::thread::spawn(move || tell(&message, &detail));
}

/// The About panel.
pub fn about() {
    tell_later(
        "Veld".to_owned(),
        format!("Version {}\n\u{a9} Prosperity Solutions", version()),
    );
}

// ---------------------------------------------------------------------------
// Session links
// ---------------------------------------------------------------------------

/// A `veld://session/<id>` link arrived (the OS opened one, or a second launch
/// carried one). Anything else is ignored.
pub fn receive_link(arg: &str) {
    let Some(id) = parse_session_link(arg) else {
        return;
    };
    let run_now = with(|a| {
        if a.links_ready {
            true
        } else {
            if a.pending_links.len() < MAX_PENDING_LINKS {
                a.pending_links.push(id.clone());
            }
            false
        }
    });
    if run_now == Some(true) {
        run_link(id);
    }
}

/// The first windows are open: links that came in on a cold start can go.
pub fn links_ready() {
    let pending = with(|a| {
        a.links_ready = true;
        std::mem::take(&mut a.pending_links)
    })
    .unwrap_or_default();
    for id in pending {
        run_link(id);
    }
}

fn run_link(id: String) {
    let base = base();
    // Off the UI thread: the open loop retries for up to half a minute and the
    // dialogs block.
    std::thread::spawn(move || {
        let mut host = LinkHost {
            base,
            started: Instant::now(),
        };
        open_session_link(&id, &mut host);
    });
}

struct LinkHost {
    base: String,
    started: Instant,
}

impl SessionLinkHost for LinkHost {
    fn open(&mut self, id: &str, body: OpenBody) -> Option<DaemonAnswer> {
        let (status, text) = daemon::post_json(
            &self.base,
            &format!("/api/session-links/{id}/open"),
            &body.to_json(),
        )?;
        daemon_answer_from_response(status, &text)
    }

    fn ensure_window(&mut self) {
        commands::send(Command::EnsureMainWindow);
    }

    fn ask(&mut self, message: &str, detail: &str, buttons: &[&str]) -> usize {
        ask(message, detail, buttons)
    }

    fn tell(&mut self, message: &str, detail: &str) {
        tell(message, detail);
    }

    fn sleep(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    fn now(&mut self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_labels(entries: &[TrayEntry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match e {
                TrayEntry::Separator => "---".to_owned(),
                TrayEntry::Item { label, enabled, .. } => {
                    format!("{}{label}", if *enabled { "" } else { "(off) " })
                }
            })
            .collect()
    }

    #[test]
    fn the_tray_menu_lists_runs_then_the_fixed_rows() {
        let body = json!({"projects": [
            {"name": "web", "project_root": "/p/web", "runs": [{"name": "dev", "status": "running"}]},
        ]});
        let entries = tray_entries(Some(&body), &HashMap::new(), true, "1.2.3", None);
        assert_eq!(
            entry_labels(&entries),
            [
                "(off) 1 running run",
                "web / dev \u{2014} running",
                "---",
                "Open Veld Desktop",
                "New Window",
                "(off) Version 1.2.3",
                "Quit",
            ]
        );
    }

    #[test]
    fn an_unreachable_daemon_and_the_window_cap_show_in_the_menu() {
        let entries = tray_entries(None, &HashMap::new(), false, "1.2.3", None);
        let labels = entry_labels(&entries);
        assert_eq!(labels[0], "(off) veld daemon unreachable");
        assert!(labels.contains(&"(off) New Window".to_owned()));
    }

    #[test]
    fn the_skew_row_sits_before_quit_and_there_is_no_update_row() {
        let skew = Row {
            label: "veld CLI is 2.0.0 \u{2014} run `veld update`".to_owned(),
            enabled: false,
        };
        let entries = tray_entries(None, &HashMap::new(), true, "1.0.0", Some(&skew));
        let labels = entry_labels(&entries);
        assert_eq!(labels[labels.len() - 2], format!("(off) {}", skew.label));
        assert_eq!(labels.last().unwrap(), "Quit");
        assert!(labels.iter().all(|l| !l.contains("Check for Updates")));
    }

    #[test]
    fn a_run_row_and_a_new_window_row_do_what_their_label_says() {
        let body = json!({"projects": [
            {"name": "a", "project_root": null, "runs": [{"name": "r", "status": "starting"}]},
        ]});
        let entries = tray_entries(Some(&body), &HashMap::new(), true, "1", None);
        let actions: Vec<TrayAction> = entries
            .iter()
            .filter_map(|e| match e {
                TrayEntry::Item { action, .. } => Some(*action),
                TrayEntry::Separator => None,
            })
            .collect();
        assert_eq!(actions[1], TrayAction::FocusPrimary);
        assert!(actions.contains(&TrayAction::NewWindow));
        assert_eq!(*actions.last().unwrap(), TrayAction::Quit);
    }

    #[test]
    fn notification_fields_are_stringified_the_way_the_page_expects() {
        assert_eq!(js_string(None), "");
        assert_eq!(js_string(Some(&Value::Null)), "");
        assert_eq!(js_string(Some(&json!("hi"))), "hi");
        assert_eq!(js_string(Some(&json!(7))), "7");
    }

    #[test]
    fn a_link_that_arrives_before_the_windows_wait_and_junk_is_ignored() {
        APP.with(|a| {
            *a.borrow_mut() = Some(AppState {
                base: "http://127.0.0.1:1".into(),
                packaged: false,
                version: "0".into(),
                started: Instant::now(),
                badge: DockBadge::new(),
                tray: TrayVisibility::new(true),
                skew: SkewTracker::new(),
                marks: None,
                links_ready: false,
                pending_links: Vec::new(),
            });
        });
        receive_link("https://example.com/session/0123456789abcdef0123456789abcdef");
        receive_link("--some-flag");
        assert_eq!(with(|a| a.pending_links.len()), Some(0));
        receive_link("veld://session/0123456789abcdef0123456789abcdef");
        assert_eq!(
            with(|a| a.pending_links.clone()),
            Some(vec!["0123456789abcdef0123456789abcdef".to_owned()])
        );
    }

    #[test]
    fn the_badge_follows_reports_and_refuses_an_unknown_window() {
        APP.with(|a| {
            *a.borrow_mut() = Some(AppState {
                base: String::new(),
                packaged: false,
                version: "0".into(),
                started: Instant::now(),
                badge: DockBadge::new(),
                tray: TrayVisibility::new(true),
                skew: SkewTracker::new(),
                marks: None,
                links_ready: true,
                pending_links: Vec::new(),
            });
        });
        // No window registered under this id: refused, whatever the OS.
        assert!(!set_badge(9_999_001, &json!({"unread": []})));
    }
}
