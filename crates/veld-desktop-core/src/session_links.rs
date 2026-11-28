//! `veld://session/<id>`: a session link handed to Veld Desktop.
//!
//! The link a coding agent puts in a pull request is an https URL on the user's own
//! Veld (`/session/<id>`), because GitHub renders no other scheme. That page asks
//! the daemon to send a window to the session; when no window is there to take it
//! and this app is installed, it hands the link here instead, as `veld://`, which
//! is what starts the app when it is not running.
//!
//! From here it is the same request the page makes (`POST
//! /api/session-links/<id>/open`) and the daemon still decides which window goes
//! where (`push_reveal` in `crates/veld-daemon/src/ide.rs`). The one thing this
//! adds is patience: on a cold start no window of ours is connected yet, so the
//! first answers say nobody took it, and the request is repeated until one does.
//!
//! Pure apart from the [`SessionLinkHost`] it is handed, so it is tested without a
//! window system or a daemon. The host is synchronous: the shell runs
//! [`open_session_link`] on a background thread, where blocking in `sleep` and in
//! the dialogs is what the retry loop wants.

use serde::Deserialize;
use serde_json::Value;

/// How long a cold start may take before the link is given up on, in
/// milliseconds. Fresh for every request, not shared across them.
pub const CONNECT_BUDGET_MS: u64 = 30_000;
/// The pause between repeated asks, in milliseconds.
pub const RETRY_MS: u64 = 500;

/// The link id in `url`, or `None` for anything that is not a session link.
///
/// Strict on purpose: this is the one string the operating system hands the app
/// from anywhere on the machine, so only the exact shape the daemon mints passes:
/// scheme `veld`, host exactly `session` (case-sensitive: `veld` is not a special
/// scheme, so URL parsers keep its host as typed), and a path that is a
/// lowercase 32-digit hex id, with surrounding slashes tolerated.
///
/// Parsed by hand rather than with a URL crate to keep this crate free of one,
/// following the WHATWG rules the Electron version got from `new URL`: ASCII
/// tab/newline stripped, userinfo and port ignored, dot segments resolved.
pub fn parse_session_link(url: &str) -> Option<String> {
    let cleaned: String = url
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let (scheme, rest) = cleaned.split_once(':')?;
    let mut scheme_chars = scheme.chars();
    if !scheme_chars.next()?.is_ascii_alphabetic()
        || !scheme_chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    if !scheme.eq_ignore_ascii_case("veld") {
        return None;
    }
    let rest = rest.strip_prefix("//")?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, after) = rest.split_at(authority_end);

    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host_port.rsplit_once(':') {
        Some((host, port)) => {
            if !port.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            host
        }
        None => host_port,
    };
    if host != "session" {
        return None;
    }

    let path = &after[..after.find(['?', '#']).unwrap_or(after.len())];
    let id = normalized_path(path);
    let id = id.trim_matches('/');
    let valid = id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    valid.then(|| id.to_owned())
}

/// The URL `pathname`, with `.` and `..` segments resolved as a parser does.
fn normalized_path(path: &str) -> String {
    let Some(path) = path.strip_prefix('/') else {
        return String::new();
    };
    let segments: Vec<&str> = path.split('/').collect();
    let mut out: Vec<&str> = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        let last = i == segments.len() - 1;
        match seg.to_ascii_lowercase().as_str() {
            ".." | ".%2e" | "%2e." | "%2e%2e" => {
                out.pop();
                if last {
                    out.push("");
                }
            }
            "." | "%2e" => {
                if last {
                    out.push("");
                }
            }
            _ => out.push(seg),
        }
    }
    format!("/{}", out.join("/"))
}

/// The body of one `open` request. Both flags default off: `{}` is the plain ask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OpenBody {
    pub resume: bool,
    pub restore: bool,
}

impl OpenBody {
    pub fn restore() -> Self {
        Self {
            restore: true,
            ..Self::default()
        }
    }

    pub fn resume() -> Self {
        Self {
            resume: true,
            ..Self::default()
        }
    }

    /// The JSON the daemon expects: `{}`, `{"restore":true}` or `{"resume":true}`.
    pub fn to_json(self) -> Value {
        let mut map = serde_json::Map::new();
        if self.restore {
            map.insert("restore".into(), Value::Bool(true));
        }
        if self.resume {
            map.insert("resume".into(), Value::Bool(true));
        }
        Value::Object(map)
    }
}

/// JavaScript truthiness of a JSON value, which is how the daemon's loosely
/// typed fields (`delivered` is a string such as `"electron"`) are read.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn de_truthy<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(truthy(&Value::deserialize(d)?))
}

/// `deleting` is read two ways: `=== false` ("a daemon that can restore from a
/// link says so") and plain truthiness. `None` is a daemon from before that
/// field existed, which is sent to the sidebar instead.
fn de_deleting<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        Value::Bool(b) => Some(b),
        other => Some(truthy(&other)),
    })
}

fn de_string<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => Some(s),
        _ => None,
    })
}

/// The daemon's answer to one `open` request. Every field is optional on the
/// wire; absent ones read as falsy, as they did in the Electron shell.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DaemonAnswer {
    #[serde(deserialize_with = "de_truthy")]
    pub found: bool,
    #[serde(deserialize_with = "de_truthy")]
    pub trashed: bool,
    #[serde(deserialize_with = "de_deleting")]
    pub deleting: Option<bool>,
    /// A window of ours took the link (the wire value is the window kind's name,
    /// e.g. `"electron"`; only its truthiness matters).
    #[serde(deserialize_with = "de_truthy")]
    pub delivered: bool,
    /// `"resumable"`, `"open"`, `"closed"`, ...
    #[serde(deserialize_with = "de_string")]
    pub state: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub worktree: Option<String>,
}

impl DaemonAnswer {
    /// The answer for a 404: no such session.
    pub fn not_found() -> Self {
        Self::default()
    }

    /// The worktree's name, or the stand-in used when the daemon sent none.
    fn name(&self) -> &str {
        self.worktree
            .as_deref()
            .filter(|w| !w.is_empty())
            .unwrap_or("the worktree")
    }
}

/// Map the daemon's HTTP reply to the `open` contract: `{found: false}` for a
/// 404, `None` for any other failure (non-2xx, or a 2xx whose body is not JSON),
/// the parsed answer otherwise. Exceptions (connection refused, timeout) are the
/// caller's `None` too.
///
/// The request itself is `POST {base}/api/session-links/{id}/open` with headers
/// `x-veld-request: 1` and `content-type: application/json`, the JSON of
/// [`OpenBody::to_json`], and a 5 s timeout.
pub fn daemon_answer_from_response(status: u16, body: &str) -> Option<DaemonAnswer> {
    if status == 404 {
        return Some(DaemonAnswer::not_found());
    }
    if !(200..300).contains(&status) {
        return None;
    }
    serde_json::from_str(body).ok()
}

/// What happened to the link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionLinkOutcome {
    Shown,
    Resumed,
    Trashed,
    Unreachable,
    Missing,
    Undelivered,
}

/// The world [`open_session_link`] acts on.
pub trait SessionLinkHost {
    /// One request to the daemon; `None` while it is unreachable.
    fn open(&mut self, id: &str, body: OpenBody) -> Option<DaemonAnswer>;
    /// Make sure a main window exists, so there is something to connect.
    fn ensure_window(&mut self);
    /// A question dialog (a sheet on the focused window when there is one).
    /// Returns the index of the clicked button. The *last* button is the default
    /// and the cancel choice, so Return never starts a process or restores.
    fn ask(&mut self, message: &str, detail: &str, buttons: &[&str]) -> usize;
    /// An information dialog with a single OK.
    fn tell(&mut self, message: &str, detail: &str);
    fn sleep(&mut self, ms: u64);
    /// A monotonic clock, in milliseconds.
    fn now(&mut self) -> u64;
}

/// Ask until a window of ours has taken the link, or the budget runs out.
///
/// Nobody took it: our window is still starting, or the daemon is. Keep asking
/// until a window of ours is connected: every unanswered ask does nothing, so
/// repeating it is safe. A request that got no answer at all is sent again as it
/// was (a restore of a worktree already out of the Trash does nothing); one that
/// was answered is followed by plain asks.
fn request(host: &mut impl SessionLinkHost, id: &str, first: OpenBody) -> Option<DaemonAnswer> {
    let deadline = host.now() + CONNECT_BUDGET_MS;
    let mut answer = host.open(id, first);
    while answer
        .as_ref()
        .is_none_or(|a| a.found && !a.trashed && !a.delivered)
        && host.now() < deadline
    {
        host.sleep(RETRY_MS);
        let body = if answer.is_none() {
            first
        } else {
            OpenBody::default()
        };
        answer = host.open(id, body);
    }
    answer
}

/// Take the user to the session link `id`.
pub fn open_session_link(id: &str, host: &mut impl SessionLinkHost) -> SessionLinkOutcome {
    host.ensure_window();
    let mut answer = request(host, id, OpenBody::default());
    // `deleting: false` is also how a daemon that can restore from a link says so;
    // one from before that sends no `deleting` and is sent to the sidebar below.
    let restorable = answer
        .as_ref()
        .is_some_and(|a| a.found && a.trashed && a.deleting == Some(false));
    if restorable {
        // Restoring changes what the sidebar shows, so it waits for a click: the
        // same rule the page's Restore button follows.
        let name = answer.as_ref().map_or("the worktree", DaemonAnswer::name);
        let choice = host.ask(
            &format!("\u{201c}{name}\u{201d} is in the Trash"),
            "Veld can take it out of the Trash and open it, the same as Restore in the sidebar.",
            &["Restore and open", "Not now"],
        );
        if choice != 0 {
            return SessionLinkOutcome::Trashed;
        }
        answer = request(host, id, OpenBody::restore());
    }
    let Some(answer) = answer else {
        host.tell(
            "Veld is not answering",
            "The session link could not be opened because Veld's daemon did not answer. Try the link again in a moment.",
        );
        return SessionLinkOutcome::Unreachable;
    };
    if !answer.found {
        host.tell(
            "This session could not be found",
            "The link points at a terminal in Veld on the machine that made it, and this machine has no session by that name. Either it was made somewhere else, or the worktree it lived in has since been deleted.",
        );
        return SessionLinkOutcome::Missing;
    }
    let name = answer.name();
    if answer.trashed {
        host.tell(
            &format!("\u{201c}{name}\u{201d} is in the Trash"),
            if answer.deleting == Some(true) {
                "Veld is deleting it right now, so it cannot be restored. If the deletion fails, it returns to Veld's sidebar."
            } else {
                "Restore it from the Trash in Veld's sidebar, then open the link again."
            },
        );
        return SessionLinkOutcome::Trashed;
    }
    if answer.state.as_deref() == Some("resumable") && answer.delivered {
        // Starting an agent is a process, so it waits for a click: the same rule
        // the page's Resume button follows.
        let choice = host.ask(
            &format!("The conversation in \u{201c}{name}\u{201d} has ended"),
            "No terminal is running it any more. Veld can start it again where it left off, in a new tab.",
            &["Resume the conversation", "Not now"],
        );
        if choice == 0 {
            host.open(id, OpenBody::resume());
            return SessionLinkOutcome::Resumed;
        }
        return SessionLinkOutcome::Shown;
    }
    if !answer.delivered {
        host.tell(
            "Veld could not open the session",
            &format!(
                "\u{201c}{name}\u{201d} is on this machine, but no Veld window connected to show it. Open Veld and use the link again."
            ),
        );
        return SessionLinkOutcome::Undelivered;
    }
    SessionLinkOutcome::Shown
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn only_the_exact_link_shape_parses() {
        assert_eq!(
            parse_session_link(&format!("veld://session/{ID}")),
            Some(ID.to_owned())
        );
        assert_eq!(
            parse_session_link(&format!("veld://session/{ID}/")),
            Some(ID.to_owned())
        );
        let upper = ID.to_uppercase();
        for bad in [
            format!("https://veld.localhost/session/{ID}"),
            format!("veld://other/{ID}"),
            format!("veld://session/{upper}"),
            format!("veld://session/{ID}x"),
            "veld://session/../../etc".to_owned(),
            "veld://session/".to_owned(),
            "not a url".to_owned(),
        ] {
            assert_eq!(parse_session_link(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_parser_follows_url_rules_the_javascript_version_got_for_free() {
        // The scheme is case-insensitive, the host is not (a non-special scheme keeps
        // its host as typed), and dot segments resolve before the id is read.
        assert_eq!(
            parse_session_link(&format!("VELD://session/{ID}")),
            Some(ID.to_owned())
        );
        assert_eq!(parse_session_link(&format!("veld://SESSION/{ID}")), None);
        assert_eq!(
            parse_session_link(&format!("veld://session/x/../{ID}?a=b#c")),
            Some(ID.to_owned())
        );
        // No authority at all is not a session link.
        assert_eq!(parse_session_link(&format!("veld:session/{ID}")), None);
    }

    /// A daemon that answers from a script, one entry per call; the last repeats.
    struct Harness {
        answers: Vec<Option<DaemonAnswer>>,
        choice: usize,
        t: u64,
        calls: Vec<(OpenBody, String)>,
        said: Vec<String>,
    }

    fn harness(answers: Vec<Option<DaemonAnswer>>, choice: usize) -> Harness {
        Harness {
            answers,
            choice,
            t: 0,
            calls: Vec::new(),
            said: Vec::new(),
        }
    }

    impl SessionLinkHost for Harness {
        fn open(&mut self, id: &str, body: OpenBody) -> Option<DaemonAnswer> {
            self.calls.push((body, id.to_owned()));
            self.answers[(self.calls.len() - 1).min(self.answers.len() - 1)].clone()
        }
        fn ensure_window(&mut self) {
            self.said.push("window".into());
        }
        fn ask(&mut self, message: &str, _detail: &str, _buttons: &[&str]) -> usize {
            self.said.push(format!("ask:{message}"));
            self.choice
        }
        fn tell(&mut self, message: &str, _detail: &str) {
            self.said.push(format!("tell:{message}"));
        }
        fn sleep(&mut self, ms: u64) {
            self.t += ms;
        }
        fn now(&mut self) -> u64 {
            self.t
        }
    }

    impl Harness {
        fn restores(&self) -> Vec<bool> {
            self.calls.iter().map(|(b, _)| b.restore).collect()
        }
        fn resumes(&self) -> Vec<bool> {
            self.calls.iter().map(|(b, _)| b.resume).collect()
        }
    }

    fn answer(found: bool, worktree: Option<&str>, state: Option<&str>) -> DaemonAnswer {
        DaemonAnswer {
            found,
            worktree: worktree.map(str::to_owned),
            state: state.map(str::to_owned),
            ..DaemonAnswer::default()
        }
    }

    fn shown() -> Option<DaemonAnswer> {
        Some(DaemonAnswer {
            delivered: true,
            ..answer(true, Some("W"), Some("open"))
        })
    }

    fn ended() -> Option<DaemonAnswer> {
        Some(DaemonAnswer {
            delivered: true,
            ..answer(true, Some("W"), Some("resumable"))
        })
    }

    fn trashed() -> Option<DaemonAnswer> {
        Some(DaemonAnswer {
            trashed: true,
            deleting: Some(false),
            ..answer(true, Some("W"), None)
        })
    }

    #[test]
    fn a_cold_start_keeps_asking_until_a_window_of_ours_takes_it() {
        let mut h = harness(
            vec![None, Some(answer(true, None, Some("open"))), shown()],
            0,
        );
        assert_eq!(open_session_link(ID, &mut h), SessionLinkOutcome::Shown);
        assert_eq!(h.calls.len(), 3);
        assert_eq!(h.said, ["window"]);
    }

    #[test]
    fn an_unknown_link_says_so_at_once() {
        let mut h = harness(vec![Some(DaemonAnswer::not_found())], 0);
        assert_eq!(open_session_link(ID, &mut h), SessionLinkOutcome::Missing);
        assert_eq!(h.calls.len(), 1);
        assert_eq!(h.said, ["window", "tell:This session could not be found"]);
    }

    #[test]
    fn a_daemon_that_never_answers_gives_up_after_the_budget() {
        let mut h = harness(vec![None], 0);
        assert_eq!(
            open_session_link(ID, &mut h),
            SessionLinkOutcome::Unreachable
        );
        assert!(h.calls.len() > 1 && h.calls.len() as u64 <= CONNECT_BUDGET_MS / RETRY_MS + 1);
    }

    #[test]
    fn an_ended_conversation_is_resumed_only_on_a_click() {
        let mut yes = harness(vec![ended()], 0);
        assert_eq!(open_session_link(ID, &mut yes), SessionLinkOutcome::Resumed);
        assert_eq!(yes.resumes(), [false, true]);

        let mut no = harness(vec![ended()], 1);
        assert_eq!(open_session_link(ID, &mut no), SessionLinkOutcome::Shown);
        assert_eq!(no.resumes(), [false]);
    }

    #[test]
    fn a_trashed_worktree_is_restored_only_on_a_click_then_opened() {
        let mut yes = harness(vec![trashed(), shown()], 0);
        assert_eq!(open_session_link(ID, &mut yes), SessionLinkOutcome::Shown);
        assert_eq!(yes.restores(), [false, true]);
        assert_eq!(
            yes.said,
            ["window", "ask:\u{201c}W\u{201d} is in the Trash"]
        );

        let mut no = harness(vec![trashed()], 1);
        assert_eq!(open_session_link(ID, &mut no), SessionLinkOutcome::Trashed);
        assert_eq!(no.restores(), [false]);
    }

    #[test]
    fn a_restore_keeps_asking_until_a_window_takes_it_without_restoring_again() {
        let mut h = harness(
            vec![trashed(), Some(answer(true, None, Some("closed"))), shown()],
            0,
        );
        assert_eq!(open_session_link(ID, &mut h), SessionLinkOutcome::Shown);
        assert_eq!(h.restores(), [false, true, false]);
    }

    #[test]
    fn a_restored_worktree_whose_conversation_ended_still_offers_the_resume() {
        let mut h = harness(vec![trashed(), ended()], 0);
        assert_eq!(open_session_link(ID, &mut h), SessionLinkOutcome::Resumed);
        let flags: Vec<(bool, bool)> = h.calls.iter().map(|(b, _)| (b.restore, b.resume)).collect();
        assert_eq!(flags, [(false, false), (true, false), (false, true)]);
    }

    #[test]
    fn a_restore_that_got_no_answer_is_sent_again_not_reported_as_a_deletion() {
        let mut h = harness(vec![trashed(), None, shown()], 0);
        assert_eq!(open_session_link(ID, &mut h), SessionLinkOutcome::Shown);
        assert_eq!(h.restores(), [false, true, true]);
    }

    #[test]
    fn a_daemon_that_cannot_restore_from_a_link_points_at_the_sidebar() {
        // No `deleting` field at all: a daemon from before restore-from-link.
        let mut h = harness(
            vec![Some(DaemonAnswer {
                trashed: true,
                ..answer(true, Some("W"), None)
            })],
            0,
        );
        assert_eq!(open_session_link(ID, &mut h), SessionLinkOutcome::Trashed);
        assert_eq!(h.calls.len(), 1);
        assert_eq!(h.said, ["window", "tell:\u{201c}W\u{201d} is in the Trash"]);
    }

    #[test]
    fn a_worktree_already_being_deleted_is_explained_not_offered() {
        let mut h = harness(
            vec![Some(DaemonAnswer {
                trashed: true,
                deleting: Some(true),
                ..answer(true, Some("W"), None)
            })],
            0,
        );
        assert_eq!(open_session_link(ID, &mut h), SessionLinkOutcome::Trashed);
        assert_eq!(h.calls.len(), 1);
        assert_eq!(h.said, ["window", "tell:\u{201c}W\u{201d} is in the Trash"]);
    }

    #[test]
    fn a_window_that_never_connects_is_explained_not_silent() {
        let mut h = harness(vec![Some(answer(true, Some("W"), Some("open")))], 0);
        assert_eq!(
            open_session_link(ID, &mut h),
            SessionLinkOutcome::Undelivered
        );
        assert_eq!(
            h.said.last().map(String::as_str),
            Some("tell:Veld could not open the session")
        );
    }

    #[test]
    fn the_daemons_loosely_typed_answer_is_read_the_way_the_shell_read_it() {
        // `delivered` is a window-kind string on the wire; only truthiness matters.
        let a: DaemonAnswer = serde_json::from_str(
            r#"{"found":true,"delivered":"electron","state":"open","worktree":"W","deleting":false}"#,
        )
        .unwrap();
        assert!(a.found && a.delivered && !a.trashed);
        assert_eq!(a.deleting, Some(false));
        let none: DaemonAnswer =
            serde_json::from_str(r#"{"found":true,"delivered":null}"#).unwrap();
        assert!(!none.delivered);
        assert_eq!(none.deleting, None);
    }

    #[test]
    fn the_http_reply_maps_to_the_open_contract() {
        assert_eq!(
            daemon_answer_from_response(404, ""),
            Some(DaemonAnswer::not_found())
        );
        assert_eq!(daemon_answer_from_response(500, "{}"), None);
        assert_eq!(daemon_answer_from_response(200, "not json"), None);
        assert!(
            daemon_answer_from_response(200, r#"{"found":true}"#)
                .unwrap()
                .found
        );
    }

    #[test]
    fn the_request_body_is_the_three_shapes_the_daemon_knows() {
        assert_eq!(OpenBody::default().to_json().to_string(), "{}");
        assert_eq!(
            OpenBody::restore().to_json().to_string(),
            r#"{"restore":true}"#
        );
        assert_eq!(
            OpenBody::resume().to_json().to_string(),
            r#"{"resume":true}"#
        );
    }
}
