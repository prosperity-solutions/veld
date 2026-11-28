//! Whether the menu-bar icon is wanted, and how to act on that answer safely.
//!
//! Ported from `desktop/src/trayVisibility.js`. The I/O (reading the settings, creating and
//! destroying the tray) is the caller's; what lives here is the part that was subtly wrong
//! before it had a test, as three small pure pieces: parse the settings document
//! ([`menu_bar_icon_from`]), remember the last answer ([`TrayVisibility`]), and run syncs one
//! at a time ([`SerialQueue`]).

use std::collections::VecDeque;

use serde_json::Value;

/// Read `desktop.menuBarIcon` out of a `GET /api/settings` body.
///
/// `fallback` is returned for **every** shape that is not a boolean, and that is the
/// load-bearing rule rather than defensive habit: a daemon older than the key sends no such
/// field, a daemon that is down sends nothing at all, and neither may take the icon away from
/// a user who never asked to lose it. So only an explicit `false` from a daemon that answered
/// turns it off. A value of the wrong type must not be coerced: `"false"` is truthy and `0` is
/// falsy, so coercion would be wrong in both directions.
pub fn menu_bar_icon_from(body: &Value, fallback: bool) -> bool {
    body.get("settings")
        .and_then(|s| s.get("desktop.menuBarIcon"))
        .and_then(Value::as_bool)
        .unwrap_or(fallback)
}

/// Whether the menu-bar icon is wanted, remembering the last answer.
///
/// The keep-last-answer rule in state form: each settings read is folded in with the
/// *previous* answer as its fallback, so a failed fetch (`None`), an older daemon or a
/// malformed body leaves the icon as it was, and only an explicit boolean moves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrayVisibility {
    wanted: bool,
}

impl TrayVisibility {
    /// Start from the answer to keep until the daemon says otherwise (the icon is on by
    /// default).
    pub fn new(initial: bool) -> Self {
        Self { wanted: initial }
    }

    /// Fold in one settings read: `None` when the fetch failed, otherwise the parsed body.
    /// Returns the answer now in force.
    pub fn observe(&mut self, body: Option<&Value>) -> bool {
        if let Some(body) = body {
            self.wanted = menu_bar_icon_from(body, self.wanted);
        }
        self.wanted
    }

    /// The answer in force.
    pub fn wanted(&self) -> bool {
        self.wanted
    }
}

/// Calls that run one after another, never overlapping.
///
/// The tray sync reads the setting and *then* creates or destroys the tray, with a suspension
/// in the middle. Two overlapping runs both observed "no tray yet" across that gap and both
/// created one — two icons in the menu bar, the first orphaned beyond the reach of the
/// variable that tracks it. That is reachable with no unusual timing at all: the 10 s tick and
/// a window's settings nudge, or two windows nudging at once.
///
/// **Chained, deliberately, rather than coalesced.** Handing the in-flight run to a second
/// caller would be cheaper and is wrong here: a nudge means "the document just changed", and
/// the run already in flight may have read it before that change landed — so the toggle would
/// appear to do nothing until the next tick. Every submitted job runs, in submission order, so
/// every nudge is followed by a *fresh* read.
///
/// A failing job must not poison the queue and stop every later sync: the caller reports
/// completion with [`SerialQueue::finish`] whether the job succeeded or failed, and the worker
/// is expected to handle its own errors.
///
/// This is the state machine only; the caller runs the jobs it hands back, on whatever
/// executor it has.
#[derive(Debug)]
pub struct SerialQueue<T> {
    running: bool,
    pending: VecDeque<T>,
}

impl<T> Default for SerialQueue<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> SerialQueue<T> {
    /// An idle queue.
    pub fn new() -> Self {
        Self {
            running: false,
            pending: VecDeque::new(),
        }
    }

    /// Submit a job. Returns it back when nothing is in flight, meaning "start it now";
    /// otherwise queues it behind the others and returns `None`.
    pub fn submit(&mut self, job: T) -> Option<T> {
        if self.running {
            self.pending.push_back(job);
            None
        } else {
            self.running = true;
            Some(job)
        }
    }

    /// The in-flight job ended, successfully or not. Returns the next job to start, if any;
    /// when there is none the queue goes idle. A call with nothing in flight is ignored.
    pub fn finish(&mut self) -> Option<T> {
        if !self.running {
            return None;
        }
        let next = self.pending.pop_front();
        self.running = next.is_some();
        next
    }

    /// Whether a job is in flight.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// How many jobs are waiting behind the in-flight one.
    pub fn waiting(&self) -> usize {
        self.pending.len()
    }
}

/// Run `apply` on the tray only if it still exists *now*, at the moment of applying.
///
/// The shape a tray refresh must have, because the wrong one reads as correct: building the
/// menu suspends, and a destroy can land during it. Capturing the tray reference before the
/// suspension (`tray?.setContextMenu(await trayMenu())`) evaluates it **before** the
/// argument, so the reference outlives the destroy and the native call throws on a destroyed
/// tray. Asking "is there a tray" after the menu is ready — which is what passing the
/// then-current presence here amounts to — is what makes the destroy win. Returns whether
/// `apply` ran.
pub fn apply_if_tray_present(present_now: bool, apply: impl FnOnce()) -> bool {
    if present_now {
        apply();
    }
    present_now
}

#[cfg(test)]
mod tests {
    //! Ported from `desktop/src/trayVisibility.test.js` (6 cases). The three
    //! promise-ordering cases drive [`SerialQueue`] by hand, which is the same invariant
    //! without a runtime.

    use std::cell::Cell;

    use serde_json::json;

    use super::*;

    #[test]
    fn an_explicit_boolean_is_taken_either_way() {
        assert!(!menu_bar_icon_from(
            &json!({"settings": {"desktop.menuBarIcon": false}}),
            true
        ));
        assert!(menu_bar_icon_from(
            &json!({"settings": {"desktop.menuBarIcon": true}}),
            false
        ));
    }

    /// The direction that matters: nothing but a boolean may remove the icon.
    ///
    /// Each of these is a real state — a daemon older than the key sends no field, a daemon
    /// that is down produces no body, and a truncated read produces neither — and every one
    /// of them must keep the icon the user already has.
    #[test]
    fn anything_that_is_not_a_boolean_keeps_the_previous_answer() {
        for body in [
            json!(null),
            json!({}),
            json!({"settings": {}}),
            json!({"settings": null}),
            // A value of the wrong type must not be coerced: "false" is truthy and 0 is
            // falsy, so coercion would be wrong in both directions.
            json!({"settings": {"desktop.menuBarIcon": null}}),
            json!({"settings": {"desktop.menuBarIcon": "false"}}),
            json!({"settings": {"desktop.menuBarIcon": 0}}),
            json!({"settings": {"desktop.menuBarIcon": 1}}),
            json!("not an object"),
            json!(42),
        ] {
            assert!(menu_bar_icon_from(&body, true), "body: {body}");
            assert!(!menu_bar_icon_from(&body, false), "body: {body}");
        }

        // The same rule as state: a failed fetch and a non-boolean both keep the last answer,
        // and only an explicit boolean moves it.
        let mut tray = TrayVisibility::new(true);
        assert!(tray.observe(None));
        assert!(tray.observe(Some(&json!({"settings": {"desktop.menuBarIcon": "false"}}))));
        assert!(!tray.observe(Some(&json!({"settings": {"desktop.menuBarIcon": false}}))));
        assert!(
            !tray.observe(None),
            "a daemon that went away does not bring it back"
        );
        assert!(!tray.observe(Some(&json!({}))));
        assert!(tray.observe(Some(&json!({"settings": {"desktop.menuBarIcon": true}}))));
        assert!(tray.wanted());
    }

    /// The bug this module exists for.
    ///
    /// Two callers overlapping across the worker's own suspension both saw "no tray yet" and
    /// both created one — two menu-bar icons, the first orphaned. The invariant is that no
    /// second run starts while one is in flight.
    #[test]
    fn serialised_calls_never_overlap() {
        let mut queue = SerialQueue::new();
        let (mut in_flight, mut max_in_flight) = (0, 0);
        let mut start = |job: Option<i32>, in_flight: &mut i32| {
            if job.is_some() {
                *in_flight += 1;
                max_in_flight = max_in_flight.max(*in_flight);
            }
            job
        };
        // Four callers arrive while nothing has finished.
        let mut current = start(queue.submit(1), &mut in_flight);
        for n in 2..=4 {
            assert_eq!(start(queue.submit(n), &mut in_flight), None);
        }
        assert_eq!(queue.waiting(), 3);
        while current.is_some() {
            in_flight -= 1;
            current = start(queue.finish(), &mut in_flight);
        }
        assert_eq!(max_in_flight, 1, "two runs were in flight at once");
        assert_eq!(in_flight, 0);
        assert!(!queue.is_running());
    }

    /// ...and each call really runs, rather than being folded into the one in flight: a nudge
    /// means "read it again", and the run already going may have read the document before the
    /// change that prompted the nudge.
    #[test]
    fn every_call_runs_in_order() {
        let mut queue = SerialQueue::new();
        let mut seen = Vec::new();
        let mut current = queue.submit(1);
        queue.submit(2);
        queue.submit(3);
        while let Some(n) = current {
            seen.push(n);
            current = queue.finish();
        }
        assert_eq!(seen, [1, 2, 3]);
    }

    /// One failure must not poison the chain — otherwise a single unreachable-daemon read
    /// would stop the tray syncing for the rest of the session.
    #[test]
    fn a_rejection_does_not_stop_later_calls() {
        let mut queue = SerialQueue::new();
        let mut seen = Vec::new();
        let mut current = queue.submit(1);
        queue.submit(2);
        while let Some(n) = current {
            let outcome: Result<(), &str> = if n == 1 {
                Err("daemon unreachable")
            } else {
                Ok(())
            };
            if outcome.is_ok() {
                seen.push(n);
            }
            // Completion is reported either way.
            current = queue.finish();
        }
        assert_eq!(seen, [2]);
        assert_eq!(queue.finish(), None, "finishing an idle queue is ignored");
    }

    /// The shape `refreshTray` must have, pinned here because the wrong one reads as correct.
    ///
    /// `tray?.setContextMenu(await trayMenu())` evaluates `tray` **before** the argument, so
    /// the reference outlives a destroy landing during the menu build and the native call
    /// throws on the destroyed tray. Reading the global after the await is what makes the
    /// destroy win. This test is the executable statement of that difference.
    #[test]
    fn a_destroyed_tray_must_not_be_called_after_the_menu_resolves() {
        let tray = Cell::new(true);
        let calls = Cell::new(0);
        let set_menu = || calls.set(calls.get() + 1);

        // The wrong shape, for contrast: presence is captured before the menu is built.
        let captured_before_await = tray.get();
        tray.set(false); // the destroy lands during the build
        assert!(
            apply_if_tray_present(captured_before_await, set_menu),
            "captured-before-await is the trap being avoided"
        );
        assert_eq!(calls.get(), 1);

        // The shape the caller uses: presence is read once the menu is ready.
        tray.set(true);
        tray.set(false); // the destroy lands during the build
        assert!(
            !apply_if_tray_present(tray.get(), set_menu),
            "a destroyed tray was still called"
        );
        assert_eq!(calls.get(), 1);
    }
}
