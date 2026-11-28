//! The one pure rule behind "a page load must not move the keyboard".
//!
//! A module of its own for one function: nothing in the browser-view layer can be
//! unit-tested, and this rule can.
//!
//! Chromium gives a native browser view keyboard focus on **every** committed
//! main-frame navigation, including a reload it started itself. Measured on
//! Electron 43 with a page carrying `<meta http-equiv="refresh" content="3">`:
//! the view takes focus 2-26 ms after navigation start, once per refresh, and
//! (this is the part that makes it a bug rather than a quirk) it does so while the
//! view is hidden, i.e. while its tab is not even the one on screen. So a
//! background pane previewing an auto-refreshing dev server emptied the keyboard
//! out of whatever the user was actually typing in, every few seconds, with
//! nothing on screen changing to explain it.
//!
//! (The `<iframe>` backend has no such behaviour: measured the same way, the host
//! document's `activeElement` is untouched across an iframe's reloads. This is a
//! native-view problem only, which is why the fix lives in the shell.)
//!
//! The rule: **a navigation may keep the keyboard in a pane that already had it,
//! and may never take it into one that did not**, unless the keyboard was
//! explicitly *asked* for there. Clicking into a page, and following a link from
//! a page you are already typing in, both keep working. A reload of a pane you
//! are not in does nothing.
//!
//! The first half of that rests on a measured fact worth writing down, because two
//! review angles independently guessed the other way: **Chromium does not blur a
//! view that already holds focus when its own page reloads.** It raises `focus`
//! again with no `blur` in between, so `entry.focused` is still true when the
//! guard reads it. (Checked against the patched code: a pane focused explicitly,
//! then left to refresh three times, was accepted every time and the host never
//! got the keyboard back.) If that ever changes, this rule silently inverts for
//! the one pane the user is actually typing in, which is why it is stated here
//! rather than left to be re-derived.
//!
//! The first load of a freshly created pane is guarded too, so opening a browser
//! pane leaves the keyboard where it already was in `/ide`. That is deliberate
//! rather than an oversight: the exception would have to read "except when the
//! view has never navigated", which is also the state a crashed-and-reloaded
//! renderer is in, and one rule with no exceptions is the one the next reader can
//! predict. The cost is one click before the keyboard reaches a newly opened page.

/// How long after a navigation starts an incoming focus is attributed to it, in
/// milliseconds.
///
/// **Recency alone, deliberately, not "is the load still running".** The first
/// version also required a navigation start with no stop-loading after it, and
/// that is a race the measurements themselves show: the steal lands 2-26 ms after
/// the navigation starts and the load finishes 5-125 ms after it, so the two
/// overlap, and every observed margin between them was 3-20 ms. A load that
/// finishes inside that margin (a memory-cache reload, a 304 on localhost, a
/// `data:` URL) would have disarmed the guard before the focus it exists to
/// refuse ever arrived. Nothing is lost by dropping the flag: a focus in this
/// window that the user asked for is covered by [`FOCUS_REQUEST_WINDOW_MS`], and
/// the load is the only other thing that raises one.
///
/// Generously above the 26 ms the steal was measured at, because the cost of being
/// generous is now only that an *unrequested* focus is refused for a second after
/// a navigation, and the load is what those are.
pub const LOAD_FOCUS_WINDOW_MS: f64 = 1000.0;

/// How long an explicit request for the keyboard vouches for the focus that
/// follows, in milliseconds.
///
/// Three things set it, and they are the ways the keyboard is *asked* to come here
/// rather than arriving on its own: a press on the page, the app's own `focus`
/// command over IPC, and the hand-back that undoes a refused steal.
///
/// Without it the guard has a real hole: a page that takes a while to load leaves
/// the window above open for as long as it does, and a click landing inside that
/// window is indistinguishable, on navigation state alone, from Chromium's own
/// refocus, so the user's click into a slow-loading pane was refused, and so was
/// an explicit "focus this pane" that happened to land during one.
///
/// Deliberately short. It vouches for a focus raised in the same gesture, not for
/// the pane taking focus at will for a quarter second afterwards.
///
/// **Both orderings are covered, because which one Chromium uses is not something
/// the shell can rely on.** If the press is reported before the focus, the focus
/// is let through here. If the focus lands first it is refused, and the input
/// handler that records the press re-focuses the view behind it, which this
/// window is then what accepts.
pub const FOCUS_REQUEST_WINDOW_MS: f64 = 250.0;

/// What the guard reads off a browser-view entry.
///
/// All timestamps come from the **same monotonic clock** (an `Instant` measured
/// from process start, in milliseconds), not wall-clock time. The default for an
/// unset stamp is negative infinity, not zero: the clock's origin is process
/// start, so a `0` default would put a pane created in the app's first second
/// inside both windows. Negative infinity is what makes "has not happened" mean
/// it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusEntry {
    /// The view already holds the keyboard.
    pub focused: bool,
    /// When the last main-frame navigation started.
    pub nav_started_at: f64,
    /// When the keyboard was last explicitly asked for in this view.
    pub requested_at: f64,
}

impl Default for FocusEntry {
    /// A fresh entry: nothing has navigated and nothing has asked.
    fn default() -> Self {
        Self {
            focused: false,
            nav_started_at: f64::NEG_INFINITY,
            requested_at: f64::NEG_INFINITY,
        }
    }
}

/// Did this focus arrive because the page loaded, rather than because something
/// asked for the keyboard to be here?
pub fn is_load_focus(entry: &FocusEntry, now: f64) -> bool {
    // It already held the keyboard. Whatever the navigation is, it is not taking
    // focus from anyone: this is the click-a-link case.
    if entry.focused {
        return false;
    }
    // The keyboard was just asked for here. Nothing a load does looks like that.
    if now - entry.requested_at <= FOCUS_REQUEST_WINDOW_MS {
        return false;
    }
    now - entry.nav_started_at <= LOAD_FOCUS_WINDOW_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mirrors what the browser-view layer seeds a fresh entry with: nothing has
    /// navigated and nothing has asked, so both stamps are "has not happened".
    fn entry(over: impl FnOnce(&mut FocusEntry)) -> FocusEntry {
        let mut e = FocusEntry::default();
        over(&mut e);
        e
    }

    #[test]
    fn a_focus_arriving_just_after_a_navigation_started_belongs_to_the_load() {
        let e = entry(|e| e.nav_started_at = 1000.0);
        assert!(is_load_focus(&e, 1005.0));
    }

    #[test]
    fn a_pane_that_already_had_the_keyboard_keeps_it_across_its_own_navigation() {
        // Clicking a link in a pane you are typing in. Chromium raises `focus` again
        // with no `blur` between, so `focused` is still true here: measured, and the
        // reason the module says so out loud.
        let e = entry(|e| {
            e.focused = true;
            e.nav_started_at = 1000.0;
        });
        assert!(!is_load_focus(&e, 1005.0));
    }

    #[test]
    fn a_focus_long_after_the_last_navigation_is_somebody_asking() {
        // Clicking into an idle pane, with no press recorded yet because the ordering
        // put the focus first.
        let e = entry(|e| e.nav_started_at = 1000.0);
        assert!(!is_load_focus(&e, 1000.0 + LOAD_FOCUS_WINDOW_MS + 1.0));
    }

    #[test]
    fn a_pane_that_has_never_navigated_cannot_be_blamed_on_a_load() {
        assert!(!is_load_focus(&FocusEntry::default(), 1005.0));
    }

    #[test]
    fn the_deadline_is_the_only_navigation_state_consulted() {
        // Deliberately no "is the load still running" half: the steal (2-26 ms after
        // the start) and the stop-loading event (5-125 ms after) overlap, so a fast
        // load would have disarmed the guard before the focus it exists to refuse
        // arrived.
        let nav = entry(|e| e.nav_started_at = 1000.0);
        assert!(is_load_focus(&nav, 1000.0 + LOAD_FOCUS_WINDOW_MS));
        assert!(!is_load_focus(&nav, 1000.0 + LOAD_FOCUS_WINDOW_MS + 1.0));
    }

    #[test]
    fn the_measured_steal_is_well_inside_the_deadline() {
        // Measured on Electron 43: the view takes focus 2-26 ms after navigation
        // start. The window is generous on purpose: an unrequested focus in that
        // second is what the load raises.
        const { assert!(LOAD_FOCUS_WINDOW_MS > 26.0) };
    }

    #[test]
    fn a_request_for_the_keyboard_outranks_a_navigation_in_flight() {
        // Clicking into a pane that is still loading, the app's own `focus` command
        // landing during one, and the hand-back that undoes a refused steal: all three
        // are indistinguishable from Chromium's refocus on navigation state alone.
        let asked = entry(|e| {
            e.nav_started_at = 1000.0;
            e.requested_at = 1200.0;
        });
        assert!(!is_load_focus(&asked, 1200.0 + FOCUS_REQUEST_WINDOW_MS));
    }

    #[test]
    fn a_request_stops_vouching_once_it_is_old() {
        let stale = entry(|e| {
            e.nav_started_at = 1000.0;
            e.requested_at = 1000.0;
        });
        assert!(is_load_focus(
            &stale,
            1000.0 + FOCUS_REQUEST_WINDOW_MS + 1.0
        ));
    }

    #[test]
    fn the_request_window_is_shorter_than_the_navigation_deadline() {
        // It vouches for a focus raised in the same gesture, not for the pane taking
        // focus at will for as long as a load runs.
        const { assert!(FOCUS_REQUEST_WINDOW_MS < LOAD_FOCUS_WINDOW_MS) };
    }

    #[test]
    fn a_zero_stamp_is_not_read_as_just_now_at_the_clocks_origin() {
        // The stamps come from a clock whose origin is process start, so a `0`
        // default would put a pane created in the app's first second inside both
        // windows. Negative infinity is what makes "has not happened" mean it.
        let started = entry(|e| e.nav_started_at = 0.0);
        assert!(is_load_focus(&started, 1.0), "a zero start is a real start");
        let asked = entry(|e| {
            e.nav_started_at = 0.0;
            e.requested_at = 0.0;
        });
        assert!(!is_load_focus(&asked, 1.0));
        assert!(
            !is_load_focus(&FocusEntry::default(), 1.0),
            "an unset entry is inside no window"
        );
    }
}
