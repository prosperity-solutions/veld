//! The Dock icon's badge: how many things are unread, across every window.
//!
//! Ported from `desktop/src/dockBadge.js`. Its own module for the reason
//! `tray_visibility` is: the part worth testing — combining windows' reports and turning
//! them into a label — is kept pure of the GUI. The platform is touched only through the
//! text this returns: every method that can change the badge returns `Some(text)` for the
//! caller to hand to the Dock, and `None` when the text did not change ("only report text
//! changes"). **Time is an input** (`now_ms`), never read here.
//!
//! **The page decides what is unread; this only combines.** Every window runs its own
//! inbox and reports its unread sessions, each with its worktree, plus the worktrees it
//! *holds* (see `setBadge` in `crates/veld-daemon/ui/src/shell.ts`). Two rules make the
//! combination honest:
//!
//! - **Ids, not counts.** A main window and a detached one can both know a session, and
//!   adding their counts would show one waiting agent as two. The badge counts distinct
//!   session ids.
//! - **The holder's word wins for a held worktree.** The daemon relays an agent hook to
//!   *every* main window, so each one files it — but reading is per-window, and only the
//!   window holding that worktree can read it (the others are refused the claim). Taking a
//!   plain union therefore kept a session counted forever in a window that could never
//!   clear it. So for a worktree some window holds, only that window's answer counts; for a
//!   worktree nobody holds — the agent in a project you have not opened this run — anyone's
//!   does, since it is news nobody has had the chance to read.
//!
//! **The style is not the page's to say.** A window re-reads settings only on focus, so an
//! unfocused one holds a stale copy; taking its word would bring a number back after the
//! user chose `off`. The main process reads `desktop.dockBadge` from the daemon on the
//! tray's tick and on every settings nudge, as it already does for `desktop.menuBarIcon`,
//! and feeds it to [`DockBadge::set_style`].

use std::collections::{HashMap, HashSet};

use indexmap::{IndexMap, IndexSet};
use serde_json::Value;

use crate::update_policy::Ms;
use crate::validate::{as_safe_integer, utf16_len};

/// The most sessions (or held worktrees) one report may carry. A bound, not a design
/// limit.
pub const MAX_ENTRIES: usize = 1000;
/// A pane id is a short token; anything longer did not come from `/ide`.
pub const MAX_ID_LENGTH: usize = 200;
/// The values `desktop.dockBadge` can take. Mirrors `DOCK_BADGE_STYLES` in
/// `crates/veld-core/src/db/settings_catalog.rs` — a test compares the two, and
/// [`badge_text`] has a case for each.
pub const STYLES: [&str; 3] = ["count", "dot", "off"];
/// The style before the first read, and for any value that is not one of [`STYLES`].
pub const DEFAULT_STYLE: DockBadgeStyle = DockBadgeStyle::Count;

/// How long a reloaded page's previous report is kept while the new page settles.
///
/// A page's first report can say "I hold nothing" only because its layouts are still being
/// fetched, and dropping the old report at once would count other windows' stale copies for
/// that moment. Long enough for a reload, short enough that a window which navigated to the
/// waiting screen stops counting soon.
pub const RELOAD_GRACE_MS: Ms = 10_000.0;

/// How the badge is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockBadgeStyle {
    /// The number of unread sessions, capped at `99+`.
    Count,
    /// A dot when anything is unread.
    Dot,
    /// Nothing, ever.
    Off,
}

impl DockBadgeStyle {
    /// The style named by a settings value, if it is one.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "count" => Some(Self::Count),
            "dot" => Some(Self::Dot),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    /// The settings value for this style.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Dot => "dot",
            Self::Off => "off",
        }
    }
}

/// One window's answer: what it has unread, which worktrees it holds, and whether it is a
/// detached window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Unread sessions: session id to worktree id. A later duplicate id overwrites.
    pub unread: IndexMap<String, u64>,
    /// Worktrees this window holds.
    pub held: IndexSet<u64>,
    /// A detached window: it holds no worktree, but everything in its inbox is its own
    /// panes' terminal events (it files no relayed hooks), which no other window can see —
    /// so nobody else's word can stand in for it.
    pub own: bool,
}

fn worktree_id(v: &Value) -> Option<u64> {
    as_safe_integer(v).and_then(|n| u64::try_from(n).ok())
}

/// A report from a renderer, cleaned up. Anything malformed becomes "nothing unread,
/// nothing held" — the badge's resting state — rather than an error in the main process.
///
/// `{unread: [{sessionId, worktreeId}], held: [worktreeId], own?: bool}`. At most
/// [`MAX_ENTRIES`] of each list are read. An unread entry is kept only if `sessionId` is a
/// non-empty string of at most [`MAX_ID_LENGTH`] UTF-16 units and `worktreeId` is a safe
/// integer at or above 0 (0 is allowed here, unlike `safeWorktreeId`). A held entry must be
/// a safe integer at or above 0; no string coercion.
pub fn parse_report(payload: &Value) -> Report {
    let mut report = Report {
        own: payload.get("own") == Some(&Value::Bool(true)),
        ..Report::default()
    };
    if let Some(entries) = payload.get("unread").and_then(Value::as_array) {
        for entry in entries.iter().take(MAX_ENTRIES) {
            let Some(id) = entry.get("sessionId").and_then(Value::as_str) else {
                continue;
            };
            if id.is_empty() || utf16_len(id) > MAX_ID_LENGTH {
                continue;
            }
            let Some(worktree) = entry.get("worktreeId").and_then(worktree_id) else {
                continue;
            };
            report.unread.insert(id.to_owned(), worktree);
        }
    }
    if let Some(held) = payload.get("held").and_then(Value::as_array) {
        report
            .held
            .extend(held.iter().take(MAX_ENTRIES).filter_map(worktree_id));
    }
    report
}

/// `desktop.dockBadge` out of a `GET /api/settings` body. `fallback` for every shape that
/// is not a known style — a daemon that is down or older than the key must not change what
/// the user already sees.
pub fn dock_badge_style_from(body: &Value, fallback: DockBadgeStyle) -> DockBadgeStyle {
    body.get("settings")
        .and_then(|s| s.get("desktop.dockBadge"))
        .and_then(Value::as_str)
        .and_then(DockBadgeStyle::parse)
        .unwrap_or(fallback)
}

/// What the Dock should say for `count` unread things in `style`.
///
/// `""` clears the badge — that is what the Dock call takes for "none". Past 99 the number
/// stops being information and starts being width: macOS draws the whole string, and a
/// four-digit pill over a 128px icon says nothing a two-digit one does not.
pub fn badge_text(count: usize, style: DockBadgeStyle) -> String {
    if count == 0 {
        return String::new();
    }
    match style {
        DockBadgeStyle::Off => String::new(),
        DockBadgeStyle::Dot => "\u{2022}".to_owned(),
        DockBadgeStyle::Count if count > 99 => "99+".to_owned(),
        DockBadgeStyle::Count => count.to_string(),
    }
}

/// [`badge_text`] for a style given by name. The JS threw for a name with no rendering — "a
/// new style cannot silently fall through to a number" — and this is that guard: an `Err`
/// for an unknown name when there is anything to draw. (With nothing unread the answer is
/// `""` before the style is consulted, as it was.)
pub fn badge_text_for(count: usize, style: &str) -> Result<String, UnknownStyle> {
    if count == 0 {
        return Ok(String::new());
    }
    DockBadgeStyle::parse(style)
        .map(|style| badge_text(count, style))
        .ok_or_else(|| UnknownStyle(style.to_owned()))
}

/// [`badge_text_for`] was asked to render a style it has no rendering for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownStyle(pub String);

impl std::fmt::Display for UnknownStyle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "badgeText: no rendering for style {:?}", self.0)
    }
}

impl std::error::Error for UnknownStyle {}

/// What a `veld:app:set-badge` call asks the platform layer to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportOutcome {
    /// What the handler returns to the page: `false` when there is no Dock or the call came
    /// from a subframe.
    pub accepted: bool,
    /// First report from this sender: attach the platform's listeners (renderer crash, page
    /// navigation, window destroy) exactly once, and route them to
    /// [`DockBadge::render_process_gone`], [`DockBadge::navigated`] and
    /// [`DockBadge::destroyed`].
    pub watch: bool,
    /// The new badge text, if it changed.
    pub apply: Option<String>,
}

/// Combine the windows' reports into the Dock's text.
///
/// Senders are opaque window ids. The tracking of which senders are watched and which have
/// a pending post-navigation drop lives here too, so the whole `registerDockBadgeIpc`
/// state machine is pure and testable; the caller only forwards platform events.
#[derive(Debug)]
pub struct DockBadge {
    reports: IndexMap<u64, Report>,
    style: DockBadgeStyle,
    /// Nothing is shown until the style has been read once: a user who chose `off` must not
    /// see a number flash at launch while the first read is in flight.
    style_known: bool,
    shown: String,
    /// Senders already being watched, so a reload does not stack listeners.
    watched: HashSet<u64>,
    /// Per sender: when the pending forget after a navigation is due, cancelled by a report.
    graces: HashMap<u64, Ms>,
}

impl Default for DockBadge {
    fn default() -> Self {
        Self::new()
    }
}

impl DockBadge {
    /// A badge that shows nothing until [`DockBadge::set_style`] has been called.
    pub fn new() -> Self {
        Self {
            reports: IndexMap::new(),
            style: DEFAULT_STYLE,
            style_known: false,
            shown: String::new(),
            watched: HashSet::new(),
            graces: HashMap::new(),
        }
    }

    fn count(&self) -> usize {
        let held_anywhere: HashSet<u64> = self
            .reports
            .values()
            .flat_map(|r| r.held.iter().copied())
            .collect();
        let mut counted: HashSet<&str> = HashSet::new();
        for report in self.reports.values() {
            for (id, worktree) in &report.unread {
                // `own`: a detached window — see [`Report::own`]. Otherwise only the
                // holder's word counts for a held worktree, and anyone's for an unheld one.
                if report.own || report.held.contains(worktree) || !held_anywhere.contains(worktree)
                {
                    counted.insert(id);
                }
            }
        }
        counted.len()
    }

    /// Recompute, and return the text only if it differs from what the Dock already shows.
    fn refresh(&mut self) -> Option<String> {
        let text = if self.style_known {
            badge_text(self.count(), self.style)
        } else {
            String::new()
        };
        if text == self.shown {
            return None;
        }
        self.shown.clone_from(&text);
        Some(text)
    }

    /// A window's current answer, replacing whatever it said before.
    pub fn report(&mut self, sender: u64, payload: &Value) -> Option<String> {
        self.reports.insert(sender, parse_report(payload));
        self.refresh()
    }

    /// A window went away, or its page did — its report no longer describes anything.
    pub fn forget(&mut self, sender: u64) -> Option<String> {
        if self.reports.shift_remove(&sender).is_some() {
            self.refresh()
        } else {
            None
        }
    }

    /// `desktop.dockBadge`, as the main process last read it from the daemon. An unknown
    /// name is the default, and either way the style is now known.
    pub fn set_style(&mut self, next: &str) -> Option<String> {
        self.style = DockBadgeStyle::parse(next).unwrap_or(DEFAULT_STYLE);
        self.style_known = true;
        self.refresh()
    }

    /// The style in force.
    pub fn style(&self) -> DockBadgeStyle {
        self.style
    }

    /// What the badge currently says.
    pub fn text(&self) -> &str {
        &self.shown
    }

    /// The `veld:app:set-badge` handler's decision.
    ///
    /// Refused (`accepted: false`) where there is no Dock — macOS only: Linux's badge count
    /// works on so few desktops that a setting promising it would mostly be a lie, but the
    /// handler is registered everywhere anyway so a page asking on Linux gets a `false`
    /// rather than an unhandled-channel error. Refused too unless the call came from the
    /// main frame, like every other handler (`senderWindow` in `windows.js`): an iframe
    /// inside the page must not be able to paint the Dock.
    pub fn handle_report(
        &mut self,
        sender: u64,
        payload: &Value,
        has_dock: bool,
        from_main_frame: bool,
    ) -> ReportOutcome {
        if !has_dock || !from_main_frame {
            return ReportOutcome {
                accepted: false,
                watch: false,
                apply: None,
            };
        }
        let watch = self.watched.insert(sender);
        self.graces.remove(&sender);
        ReportOutcome {
            accepted: true,
            watch,
            apply: self.report(sender, payload),
        }
    }

    fn drop_sender(&mut self, sender: u64) -> Option<String> {
        self.graces.remove(&sender);
        self.forget(sender)
    }

    /// The sender's renderer crashed. A crashed renderer keeps its window object, so its
    /// report goes at once.
    pub fn render_process_gone(&mut self, sender: u64) -> Option<String> {
        self.drop_sender(sender)
    }

    /// The sender's window was destroyed: stop watching it and drop its report.
    pub fn destroyed(&mut self, sender: u64) -> Option<String> {
        self.watched.remove(&sender);
        self.drop_sender(sender)
    }

    /// The sender committed a page change — a reload, or the waiting screen. Its old report
    /// is kept for [`RELOAD_GRACE_MS`] and then dropped by [`DockBadge::poll`] unless the
    /// new page has reported (a report cancels the grace).
    ///
    /// Wire this to a *committed* navigation (`did-navigate`) rather than a navigation
    /// *start*: the latter also fires for an external link that the window's will-navigate
    /// handler then cancels, and the page, still alive, would not re-report. Same-document
    /// navigations never reach here. Ignored for a sender that was never watched.
    pub fn navigated(&mut self, sender: u64, now_ms: Ms) {
        if self.watched.contains(&sender) {
            self.graces.insert(sender, now_ms + RELOAD_GRACE_MS);
        }
    }

    /// Drop every report whose post-navigation grace has run out by `now_ms`. Returns each
    /// resulting text change, in the order it happened.
    pub fn poll(&mut self, now_ms: Ms) -> Vec<String> {
        let mut due: Vec<(Ms, u64)> = self
            .graces
            .iter()
            .filter(|(_, at)| **at <= now_ms)
            .map(|(id, at)| (*at, *id))
            .collect();
        due.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        due.into_iter()
            .filter_map(|(_, id)| self.drop_sender(id))
            .collect()
    }

    /// When [`DockBadge::poll`] next has something to do, if anything is pending — for the
    /// caller to arm a single timer from.
    pub fn next_deadline(&self) -> Option<Ms> {
        self.graces.values().copied().reduce(f64::min)
    }
}

#[cfg(test)]
mod tests {
    //! Ported from `desktop/src/dockBadge.test.js` (12 cases). The two handler cases drive
    //! [`DockBadge::handle_report`] and its platform-event methods with an explicit clock in
    //! place of the JS's mocked timers.

    use serde_json::json;

    use super::*;

    fn u(session_id: impl Into<Value>, worktree_id: impl Into<Value>) -> Value {
        json!({"sessionId": session_id.into(), "worktreeId": worktree_id.into()})
    }

    fn badge() -> DockBadge {
        let mut badge = DockBadge::new();
        badge.set_style("count");
        badge
    }

    #[test]
    fn badge_text_a_number_a_dot_or_nothing() {
        use DockBadgeStyle::{Count, Dot, Off};
        assert_eq!(badge_text(0, Count), "");
        assert_eq!(badge_text(3, Count), "3");
        assert_eq!(badge_text(99, Count), "99");
        assert_eq!(badge_text(100, Count), "99+");
        assert_eq!(badge_text(3, Dot), "•");
        assert_eq!(badge_text(0, Dot), "");
        assert_eq!(badge_text(3, Off), "");
        // Every style has a rendering — a new one cannot silently fall through to a number.
        for style in STYLES {
            badge_text_for(1, style).unwrap();
        }
        assert_eq!(badge_text_for(1, "ring"), Err(UnknownStyle("ring".into())));
        assert_eq!(badge_text_for(0, "ring"), Ok(String::new()));
    }

    #[test]
    fn parse_report_anything_malformed_is_nothing_unread_nothing_held() {
        for payload in [
            json!(null),
            json!(3),
            json!("x"),
            json!({}),
            json!({"unread": "a", "held": "b"}),
        ] {
            let r = parse_report(&payload);
            assert_eq!(r.unread.len(), 0, "{payload}");
            assert_eq!(r.held.len(), 0, "{payload}");
        }
        let r = parse_report(&json!({
            "unread": [u("a", 1), u(1, 1), u("", 1), null, u("b", -1), u("c", 2), u("x".repeat(201), 1)],
            "held": [1, "2", -3, 1.5, 4],
        }));
        assert_eq!(
            r.unread.into_iter().collect::<Vec<_>>(),
            [("a".to_owned(), 1), ("c".to_owned(), 2)]
        );
        assert_eq!(r.held.into_iter().collect::<Vec<_>>(), [1, 4]);
    }

    #[test]
    fn dock_badge_style_from_only_moves_off_the_fallback_for_a_style_it_knows() {
        assert_eq!(
            dock_badge_style_from(
                &json!({"settings": {"desktop.dockBadge": "dot"}}),
                DockBadgeStyle::Count
            ),
            DockBadgeStyle::Dot
        );
        for body in [
            json!(null),
            json!({}),
            json!({"settings": {}}),
            json!({"settings": {"desktop.dockBadge": "loud"}}),
        ] {
            assert_eq!(
                dock_badge_style_from(&body, DockBadgeStyle::Off),
                DockBadgeStyle::Off,
                "{body}"
            );
        }
    }

    /// Two windows that both know one session must show 1, not 2.
    #[test]
    fn the_same_session_in_two_windows_is_counted_once() {
        let mut badge = badge();
        badge.report(1, &json!({"unread": [u("a", 7), u("b", 7)], "held": [7]}));
        badge.report(2, &json!({"unread": [u("b", 7)], "held": [7]}));
        assert_eq!(badge.text(), "2");
    }

    /// The reason `held` exists. Every main window files every relayed agent hook, but only
    /// the window holding the worktree can read it — so a copy in another window must not
    /// keep the badge lit after the holder read it.
    #[test]
    fn for_a_held_worktree_only_the_holders_answer_counts() {
        let mut badge = badge();
        badge.report(1, &json!({"unread": [u("a", 7)], "held": [7]}));
        badge.report(2, &json!({"unread": [u("a", 7)], "held": []}));
        assert_eq!(badge.text(), "1");
        // Read in the holder: window 2's stale copy does not bring it back.
        badge.report(1, &json!({"unread": [], "held": [7]}));
        assert_eq!(badge.text(), "");
    }

    /// A detached window's own terminal events: only it can see them, so they count even
    /// while the origin window holds that worktree.
    #[test]
    fn a_detached_windows_entries_always_count() {
        let mut badge = badge();
        badge.report(1, &json!({"unread": [], "held": [7]}));
        badge.report(2, &json!({"unread": [u("d", 7)], "held": [], "own": true}));
        assert_eq!(badge.text(), "1");
        badge.report(2, &json!({"unread": [], "held": [], "own": true}));
        assert_eq!(badge.text(), "");
    }

    /// An agent in a project nobody has open this run is news nobody could have read.
    #[test]
    fn for_a_worktree_nobody_holds_any_windows_answer_counts() {
        let mut badge = badge();
        badge.report(1, &json!({"unread": [], "held": [7]}));
        badge.report(2, &json!({"unread": [u("z", 9)], "held": []}));
        assert_eq!(badge.text(), "1");
        // Somebody opens it: now the holder decides, and it has no copy.
        badge.report(1, &json!({"unread": [], "held": [7, 9]}));
        assert_eq!(badge.text(), "");
    }

    #[test]
    fn a_window_that_goes_away_takes_its_report_with_it() {
        let mut applied = Vec::new();
        let mut badge = DockBadge::new();
        applied.extend(badge.set_style("count"));
        applied.extend(badge.report(1, &json!({"unread": [u("a", 1)], "held": [1]})));
        applied.extend(badge.report(2, &json!({"unread": [u("b", 2)], "held": [2]})));
        applied.extend(badge.forget(1));
        assert_eq!(badge.text(), "1");
        // `set_style("count")` on an empty badge changes nothing, so it is not applied; the
        // JS asserted exactly this list.
        assert_eq!(applied, ["1", "2", "1"]);
    }

    #[test]
    fn the_style_is_the_main_processs_and_an_unchanged_answer_is_not_re_applied() {
        let mut applied = Vec::new();
        let mut badge = DockBadge::new();
        let report = json!({"unread": [u("a", 1)], "held": [1]});
        applied.extend(badge.report(1, &report));
        assert_eq!(
            badge.text(),
            "",
            "nothing is shown before the style has been read"
        );
        applied.extend(badge.set_style("count"));
        applied.extend(badge.report(1, &report));
        applied.extend(badge.set_style("dot"));
        applied.extend(badge.set_style("off"));
        applied.extend(badge.set_style("nonsense"));
        assert_eq!(badge.style(), DockBadgeStyle::Count);
        assert_eq!(applied, ["1", "•", "", "1"]);
    }

    /// The handler's whole lifecycle, driven the way the platform layer would.
    #[test]
    fn the_handler_main_frame_only_one_set_of_listeners_forgets_on_crash_navigation_and_destroy() {
        let mut badge = DockBadge::new();
        let mut applied: Vec<String> = Vec::new();
        applied.extend(badge.set_style("count"));
        let report = json!({"unread": [u("a", 1)], "held": [1]});
        let mut now = 0.0;

        // An iframe is refused.
        let refused = badge.handle_report(1, &report, true, false);
        assert!(!refused.accepted);
        assert!(applied.is_empty());

        let first = badge.handle_report(1, &report, true, true);
        assert!(first.accepted);
        assert!(first.watch);
        applied.extend(first.apply);
        let second = badge.handle_report(1, &report, true, true);
        assert!(!second.watch, "a second report must not stack listeners");
        applied.extend(second.apply);
        assert_eq!(applied, ["1"]);

        // A reload: the old report survives until the new page reports...
        badge.navigated(1, now);
        now += RELOAD_GRACE_MS - 1.0;
        assert!(badge.poll(now).is_empty());
        applied.extend(badge.handle_report(1, &report, true, true).apply);
        now += RELOAD_GRACE_MS;
        applied.extend(badge.poll(now));
        assert_eq!(applied, ["1"]);
        // ...and goes after the grace when it never does.
        badge.navigated(1, now);
        assert_eq!(badge.next_deadline(), Some(now + RELOAD_GRACE_MS));
        now += RELOAD_GRACE_MS;
        applied.extend(badge.poll(now));
        assert_eq!(applied, ["1", ""]);
        assert_eq!(badge.next_deadline(), None);

        applied.extend(badge.handle_report(1, &report, true, true).apply);
        applied.extend(badge.render_process_gone(1));
        applied.extend(badge.handle_report(1, &report, true, true).apply);
        applied.extend(badge.destroyed(1));
        assert_eq!(applied, ["1", "", "1", "", "1", ""]);
        // Destroyed senders are forgotten entirely: the next report watches afresh.
        assert!(badge.handle_report(1, &report, true, true).watch);
    }

    #[test]
    fn the_handler_answers_false_where_there_is_no_dock() {
        let mut badge = DockBadge::new();
        let outcome =
            badge.handle_report(1, &json!({"unread": [u("a", 1)], "held": [1]}), false, true);
        assert!(!outcome.accepted);
    }

    /// The `Choice` values declared in `settings_catalog.rs` for one `NAME: &[Choice]`.
    fn catalog_choices(source: &str, name: &str) -> Vec<String> {
        let marker = format!("{name}: &[Choice] = &[");
        let start = source
            .find(&marker)
            .unwrap_or_else(|| panic!("{name} not found in settings_catalog.rs"))
            + marker.len();
        let block = &source[start..start + source[start..].find("];").unwrap()];
        block
            .match_indices("choice(\"")
            .map(|(at, m)| {
                let rest = &block[at + m.len()..];
                rest[..rest.find('"').unwrap()].to_owned()
            })
            .collect()
    }

    /// The style names live in Rust too, and no compiler sees across the two.
    #[test]
    fn the_styles_match_the_rust_allow_list_and_default() {
        let db = concat!(env!("CARGO_MANIFEST_DIR"), "/../veld-core/src/db");
        let catalog = std::fs::read_to_string(format!("{db}/settings_catalog.rs")).unwrap();
        let mut values = catalog_choices(&catalog, "DOCK_BADGE_STYLES");
        values.sort();
        let mut ours = STYLES.to_vec();
        ours.sort_unstable();
        assert_eq!(values, ours);

        let settings = std::fs::read_to_string(format!("{db}/settings.rs")).unwrap();
        let declared = settings
            .match_indices("SettingKey::DesktopDockBadge,")
            .any(|(at, m)| {
                settings[at + m.len()..]
                    .trim_start()
                    .starts_with("Value::from(\"count\")")
            });
        assert!(
            declared,
            "settings.rs no longer defaults desktop.dockBadge to \"count\""
        );
        assert_eq!(DockBadge::new().style(), DockBadgeStyle::Count);
        assert_eq!(DEFAULT_STYLE.as_str(), "count");
    }
}
