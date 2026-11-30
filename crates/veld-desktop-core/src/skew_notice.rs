//! What the app says when it and the daemon are the mismatched halves of one
//! release: the once-per-session notification and the menu row.
//!
//! The detection itself is [`update_policy::version_skew`]; this is the
//! `noteDaemonVersion` / `skewMenuItem` pair from `desktop/src/updater.js`, which
//! was welded to Electron's `Notification` and `Menu` and so had no test.

use std::collections::HashSet;

use serde_json::Value;

use crate::update_policy::{Behind, VersionSkew, version_skew};

/// A notification to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: &'static str,
    pub body: String,
}

/// A menu row. `enabled: false` is a plain line of text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub enabled: bool,
}

/// What one reachability check changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Observed {
    /// The skew row appeared, vanished, or now names another daemon version: the
    /// menus that carry it are rebuilt.
    pub changed: bool,
    /// Tell the user, at most once per distinct daemon version per session.
    pub notice: Option<Notice>,
}

/// The skew as last seen, and which versions the user has already been told about.
#[derive(Debug, Default)]
pub struct SkewTracker {
    current: Option<VersionSkew>,
    reported: HashSet<String>,
}

impl SkewTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold in the version a successful `/api/health` reported. Called on every
    /// successful check, so it also *clears* the notice when `veld update` catches
    /// the daemon up. A body that did not state its version (`Value::Null`) clears
    /// a stale skew rather than leaving one on screen.
    pub fn observe(
        &mut self,
        app_version: &str,
        daemon_version: &Value,
        packaged: bool,
    ) -> Observed {
        let skew = version_skew(app_version, daemon_version, packaged);
        let was = self.current.as_ref().map(|s| s.daemon_version.as_str());
        let now = skew.as_ref().map(|s| s.daemon_version.as_str());
        let changed = was != now;
        self.current = skew.clone();
        let notice = skew
            .filter(|s| self.reported.insert(s.daemon_version.clone()))
            .map(|s| notice(&s));
        Observed { changed, notice }
    }

    /// The skew as a menu row, or `None` when the two agree.
    pub fn row(&self) -> Option<Row> {
        self.current.as_ref().map(row)
    }
}

/// The notification for a skew. A notification rather than a dialog: nothing is
/// broken, and the app is usable in exactly the state the user just opened it in.
pub fn notice(skew: &VersionSkew) -> Notice {
    let (daemon, app) = (&skew.daemon_version, &skew.app_version);
    Notice {
        title: "Veld versions don't match",
        body: match skew.behind {
            Behind::Daemon => {
                format!("The veld CLI is {daemon}, this app is {app}. Run `veld update`.")
            }
            Behind::App => {
                format!("The veld CLI is {daemon}, this app is {app}. Update Veld Desktop.")
            }
        },
    }
}

/// The row for a skew.
///
/// When the *app* is behind, the Electron row was a button running a manual update
/// check. The updater is not part of the native app yet (nothing native is
/// released, and the CLI's handoff targets the Electron `Veld.app`), so that row is
/// text here and says what is true.
pub fn row(skew: &VersionSkew) -> Row {
    match skew.behind {
        Behind::Daemon => Row {
            label: format!(
                "veld CLI is {} \u{2014} run `veld update`",
                skew.daemon_version
            ),
            enabled: false,
        },
        Behind::App => Row {
            label: format!(
                "Veld Desktop is {}, daemon is {}",
                skew.app_version, skew.daemon_version
            ),
            enabled: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_dev_run_and_agreement_say_nothing() {
        let mut t = SkewTracker::new();
        assert_eq!(
            t.observe("0.3.0", &json!("9.9.9"), false),
            Observed::default()
        );
        assert_eq!(
            t.observe("0.3.0", &json!("0.3.0"), true),
            Observed::default()
        );
        assert_eq!(t.row(), None);
    }

    #[test]
    fn the_notice_is_once_per_session_per_daemon_version() {
        let mut t = SkewTracker::new();
        let first = t.observe("0.3.0", &json!("0.2.0"), true);
        assert!(first.changed);
        let n = first.notice.unwrap();
        assert_eq!(n.title, "Veld versions don't match");
        assert_eq!(
            n.body,
            "The veld CLI is 0.2.0, this app is 0.3.0. Run `veld update`."
        );
        // The next poll: still skewed, same version: no repeat, no rebuild.
        let again = t.observe("0.3.0", &json!("0.2.0"), true);
        assert_eq!(again, Observed::default());
        // Caught up, then behind again at the same version: still told once.
        assert!(t.observe("0.3.0", &json!("0.3.0"), true).changed);
        let back = t.observe("0.3.0", &json!("0.2.0"), true);
        assert!(back.changed);
        assert_eq!(back.notice, None);
        // A different daemon version is new news.
        assert!(t.observe("0.3.0", &json!("0.1.0"), true).notice.is_some());
    }

    #[test]
    fn a_non_string_version_clears_the_row_and_never_repeats_a_toast() {
        let mut t = SkewTracker::new();
        t.observe("0.3.0", &json!("0.2.0"), true);
        assert!(t.row().is_some());
        let o = t.observe("0.3.0", &json!(null), true);
        assert!(o.changed);
        assert_eq!(o.notice, None);
        assert_eq!(t.row(), None);
        assert_eq!(t.observe("0.3.0", &json!(42), true), Observed::default());
    }

    #[test]
    fn the_app_behind_asks_for_an_update_and_the_daemon_behind_for_veld_update() {
        let mut t = SkewTracker::new();
        let o = t.observe("0.2.0", &json!("0.3.0"), true);
        assert_eq!(
            o.notice.unwrap().body,
            "The veld CLI is 0.3.0, this app is 0.2.0. Update Veld Desktop."
        );
        assert_eq!(
            t.row().unwrap().label,
            "Veld Desktop is 0.2.0, daemon is 0.3.0"
        );
        let mut t = SkewTracker::new();
        t.observe("0.3.0", &json!("0.2.0"), true);
        let row = t.row().unwrap();
        assert_eq!(row.label, "veld CLI is 0.2.0 \u{2014} run `veld update`");
        assert!(!row.enabled);
    }
}
