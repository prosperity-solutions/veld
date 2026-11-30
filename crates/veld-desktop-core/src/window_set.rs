//! The live window set: every rule `desktop/src/windows.js` keeps in its
//! `windows` map, with no window system in it.
//!
//! [`window_state`](crate::window_state) holds the *functions* (suffixes, hand-back
//! target, cycle order, drag hit test). This holds the *state they run over*, and
//! the transitions between states, so that the parts of the Electron file that
//! were hard to get right (the seed's retirement, the adopt queue's two
//! producers, the closing window nobody may hand tabs to, a drop's ack binding)
//! are tested here and not by opening windows.
//!
//! Nothing in here sends a message or touches a window. A method that needs one
//! done returns what to do (a target id, a transfer list, a drop id) and the
//! shell does it; "is the page loaded" and "what are the bounds" are inputs.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::validate::{build_seed_layout, transfer_from_seed};
use crate::window_state::{
    ClosingWindow, CycleRecord, CycleTabs, DragPoll, DragWindow, DropDelivery, DropListener,
    Navigation, OwnerRecord, Point, StoredWindow, SuffixChoice, TabTransfer, WindowKind,
    WindowSummary, can_open_another, cycle_order, drop_delivery, hand_back_target,
    hand_back_transfers, next_in_cycle, next_listener_state, next_suffix, owns_worktree, poll_drag,
    release_claims,
};

/// How long a drop waits for the receiving window to say which tabs it placed.
pub const DROP_ACK_MS: u64 = 2000;
/// How many un-drained transfers may be parked on one window. Only a window whose
/// renderer is not answering gets a queued drop, so a queue this deep means it is
/// not coming back and the tabs are better off staying where they are.
pub const MAX_PENDING_ADOPT: usize = 8;
/// The cadence of the global cursor poll during a cross-window drag.
pub const DRAG_POLL_MS: u64 = 16;

/// A transfer as the shell holds it: validated tab records, opaque to this layer.
pub type Transfer = TabTransfer<Value>;

/// One window, as the set knows it. The platform window itself is the shell's.
#[derive(Debug, Clone)]
pub struct WindowRecord {
    /// Creation order, **never reused** (unlike a suffix).
    pub id: u64,
    pub suffix: Option<String>,
    pub kind: WindowKind,
    /// Which window a detached one came from, as a suffix: the only form that
    /// survives into `windows.json`.
    pub origin: Option<String>,
    /// The same thing for this run, as a record id. Suffixes are recycled, so
    /// after `w2` closes and a new window takes the number, `origin: "w2"` names a
    /// window these tabs never came from; the id never repeats.
    pub origin_id: Option<u64>,
    /// The worktree a detached window is a dock *for*. Never read for a main one.
    pub worktree_id: Option<u64>,
    pub repo_root: Option<String>,
    /// The layout this window boots with, retired by its first non-empty
    /// snapshot (not by a read, and not by the page loading).
    pub seed: Option<String>,
    /// What the window would hand back if it closed now.
    pub snapshot: Option<Transfer>,
    /// Its tab strip, as reported on every layout change.
    pub tabs: Option<CycleTabs>,
    /// Tabs handed to this window that its renderer has not collected yet.
    pub pending_adopt: Vec<Transfer>,
    /// Set on `close`, which is before the window is gone: the record is alive and
    /// matchable in that gap and its queue has already been handed on, so nothing
    /// may be given to it any more.
    pub closing: bool,
    pub drop_listener: DropListener,
}

/// What to open. The shell turns this into a reserved record.
#[derive(Debug, Clone)]
pub struct NewWindow {
    pub kind: WindowKind,
    pub suffix: SuffixChoice,
    pub origin: Option<String>,
    pub origin_id: Option<u64>,
    pub seed: Option<String>,
    pub repo_root: Option<String>,
    pub worktree_id: Option<u64>,
}

impl NewWindow {
    pub fn main() -> Self {
        Self {
            kind: WindowKind::Main,
            suffix: SuffixChoice::Allocate,
            origin: None,
            origin_id: None,
            seed: None,
            repo_root: None,
            worktree_id: None,
        }
    }
}

/// The answer to `veld:window:legacy-claim`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LegacyClaim {
    NoWindow,
    Granted,
    Invalid,
    /// Another live window shows it. `raise` is that window, set unless the page
    /// said `focusHolder: false`.
    ShownElsewhere {
        raise: Option<u64>,
    },
}

/// What a `drop-out` decided, before anything is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropPlan {
    /// The tabs belong in `target`, but it has no listener to push at: park them.
    Queue { target: u64 },
    /// Push `drop-here` at `target` and wait [`DROP_ACK_MS`] for the ack.
    Send { target: u64 },
    /// No window owns the worktree: open a detached one.
    Detach,
}

/// The answer to a refused or accepted queueing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Queued {
    Refused,
    /// Parked; the shell nudges `adopt`, raises the window and answers
    /// `{moved:true, accepted}`.
    Parked,
}

/// What a `cycle-tab` press resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cycle {
    /// Nothing to do (the page falls back to its own tabs).
    Nothing,
    /// The next tab is in the calling window: it activates it itself.
    Own { tab_id: String },
    /// The next tab is in another window: raise it and push `activate-tab`.
    Other { target: u64, tab_id: String },
}

/// The cross-window drag in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Drag {
    source: u64,
    over: Option<u64>,
}

/// Every open window and the state routing between them.
#[derive(Debug, Default)]
pub struct WindowSet {
    /// Creation order.
    records: Vec<WindowRecord>,
    next_id: u64,
    /// worktree -> the window showing it. A routing hint, not an authority: who
    /// may *show* a worktree is the daemon's.
    showing: HashMap<u64, u64>,
    drag: Option<Drag>,
    /// Where the last drag ended. Kept after the drag is over because the page
    /// ends the drag and *then* asks where the tab goes.
    last_over: Option<u64>,
    /// drop id -> the window it was sent to. The ack is bound to it: ids are
    /// sequential, so without the binding any page could settle another window's
    /// drop with an invented list.
    pending_drops: HashMap<u64, u64>,
    next_drop: u64,
}

impl WindowSet {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            next_drop: 1,
            ..Self::default()
        }
    }

    pub fn count(&self) -> usize {
        self.records.len()
    }

    pub fn records(&self) -> &[WindowRecord] {
        &self.records
    }

    pub fn get(&self, id: u64) -> Option<&WindowRecord> {
        self.records.iter().find(|r| r.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut WindowRecord> {
        self.records.iter_mut().find(|r| r.id == id)
    }

    /// The suffixes spoken for, the bare base as `None`.
    pub fn taken_suffixes(&self) -> HashSet<Option<String>> {
        self.records.iter().map(|r| r.suffix.clone()).collect()
    }

    /// Reserve a record: the id, suffix and slot are settled here, synchronously,
    /// so two requests in one tick cannot both pass the cap or take one suffix.
    ///
    /// An allocating request is refused at the cap or with no suffix left; an
    /// explicit one (a restore, or the bare base for a main window) skips the cap,
    /// as the restore budget has already bounded it.
    pub fn reserve(&mut self, spec: NewWindow) -> Option<u64> {
        let suffix = match spec.suffix {
            SuffixChoice::Explicit(s) => s,
            SuffixChoice::Allocate => {
                if !can_open_another(self.records.len()) {
                    return None;
                }
                Some(next_suffix(&self.taken_suffixes())?)
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        self.records.push(WindowRecord {
            id,
            suffix,
            kind: spec.kind,
            origin: spec.origin,
            origin_id: spec.origin_id,
            worktree_id: spec.worktree_id,
            repo_root: spec.repo_root,
            seed: spec.seed,
            snapshot: None,
            tabs: None,
            pending_adopt: Vec::new(),
            closing: false,
            drop_listener: DropListener::Unknown,
        });
        Some(id)
    }

    /// The window is gone. Returns the ids of drops that were waiting on it, which
    /// the shell resolves with "never answered" so they take the queue path
    /// without a two-second stall.
    pub fn remove(&mut self, id: u64) -> Vec<u64> {
        if self.drag.is_some_and(|d| d.source == id) {
            self.drag = None;
        }
        release_claims(&mut self.showing, id);
        self.records.retain(|r| r.id != id);
        let settled: Vec<u64> = self
            .pending_drops
            .iter()
            .filter(|(_, target)| **target == id)
            .map(|(drop, _)| *drop)
            .collect();
        for drop in &settled {
            self.pending_drops.remove(drop);
        }
        settled
    }

    /// Records that are neither gone nor closing: the ones anything may be given.
    fn live_ids(&self) -> Vec<u64> {
        self.records
            .iter()
            .filter(|r| !r.closing)
            .map(|r| r.id)
            .collect()
    }

    /// The first live main window, creation order.
    pub fn first_main(&self) -> Option<u64> {
        self.records
            .iter()
            .find(|r| r.kind == WindowKind::Main)
            .map(|r| r.id)
    }

    /// `focusPrimary`'s pick: a main window, else any window.
    pub fn primary(&self) -> Option<u64> {
        self.first_main().or(self.records.first().map(|r| r.id))
    }

    // --- navigation ----------------------------------------------------------

    /// A page navigated: a drop listener does not survive it, and neither does a
    /// tab strip. `is_same_document` must be filtered out: `/ide` calls
    /// `history.replaceState` on every worktree selection, and clearing the strip
    /// on that drops the window from cycling for good (its push is deduped on the
    /// ids, which did not change).
    pub fn navigated(&mut self, id: u64, nav: Navigation) {
        if let Some(r) = self.get_mut(id) {
            r.drop_listener = next_listener_state(r.drop_listener, nav);
            if nav.is_main_frame && !nav.is_same_document {
                r.tabs = None;
            }
        }
    }

    // --- worktree claims -----------------------------------------------------

    fn prune_showing(&mut self) {
        let ids: HashSet<u64> = self.records.iter().map(|r| r.id).collect();
        self.showing.retain(|_, id| ids.contains(id));
    }

    /// `veld:window:shows`: main windows only. Always clears the sender's claims
    /// first; an invalid id still returns `true` (it only clears).
    pub fn shows(&mut self, sender: u64, worktree_id: Option<u64>) -> bool {
        if self.get(sender).is_none_or(|r| r.kind != WindowKind::Main) {
            return false;
        }
        release_claims(&mut self.showing, sender);
        if let Some(w) = worktree_id {
            self.showing.insert(w, sender);
        }
        self.prune_showing();
        true
    }

    /// `veld:window:legacy-claim`, for an `/ide` bundle older than the shell.
    pub fn legacy_claim(
        &mut self,
        sender: u64,
        worktree_id: Option<u64>,
        focus_holder: bool,
    ) -> LegacyClaim {
        let Some(record) = self.get(sender) else {
            return LegacyClaim::NoWindow;
        };
        if record.kind != WindowKind::Main {
            return LegacyClaim::Granted;
        }
        let Some(worktree_id) = worktree_id else {
            return LegacyClaim::Invalid;
        };
        self.prune_showing();
        if let Some(&holder) = self.showing.get(&worktree_id)
            && holder != sender
        {
            if self.get(holder).is_some_and(|h| !h.closing) {
                return LegacyClaim::ShownElsewhere {
                    raise: focus_holder.then_some(holder),
                };
            }
            self.showing.remove(&worktree_id);
        }
        release_claims(&mut self.showing, sender);
        self.showing.insert(worktree_id, sender);
        LegacyClaim::Granted
    }

    /// `veld:window:legacy-elsewhere`.
    pub fn legacy_elsewhere(&mut self, sender: u64) -> Vec<u64> {
        if self.get(sender).is_none() {
            return Vec::new();
        }
        self.prune_showing();
        let mut ids: Vec<u64> = self
            .showing
            .iter()
            .filter(|(_, id)| **id != sender)
            .map(|(w, _)| *w)
            .collect();
        ids.sort_unstable();
        ids
    }

    fn owns(&self, record: &WindowRecord, worktree_id: u64) -> bool {
        owns_worktree(
            &OwnerRecord {
                id: record.id,
                kind: record.kind,
                worktree_id: record.worktree_id,
            },
            worktree_id,
            &self.showing,
        )
    }

    // --- snapshot, strip, adopt ------------------------------------------------

    /// `veld:window:snapshot`: detached windows only. **Only a non-empty
    /// snapshot retires the seed**, because a snapshot is the proof that
    /// something else now holds those tabs; clearing it on an empty one would
    /// leave the window holding neither.
    pub fn set_snapshot(&mut self, id: u64, worktree_id: Option<u64>, tabs: Vec<Value>) -> bool {
        let Some(r) = self.get_mut(id) else {
            return false;
        };
        if r.kind != WindowKind::Detached {
            return false;
        }
        r.snapshot = match worktree_id {
            Some(worktree_id) if !tabs.is_empty() => Some(TabTransfer { worktree_id, tabs }),
            _ => None,
        };
        if r.snapshot.is_some() {
            r.seed = None;
        }
        true
    }

    /// `veld:window:tabs`: any window.
    pub fn set_tabs(&mut self, id: u64, worktree_id: Option<u64>, ids: Vec<String>) -> bool {
        let Some(r) = self.get_mut(id) else {
            return false;
        };
        r.tabs = match worktree_id {
            Some(worktree_id) if !ids.is_empty() => Some(CycleTabs { worktree_id, ids }),
            _ => None,
        };
        true
    }

    /// `veld:window:take-adopted`: drains the queue.
    pub fn take_adopted(&mut self, id: u64) -> Vec<Transfer> {
        self.get_mut(id)
            .map(|r| std::mem::take(&mut r.pending_adopt))
            .unwrap_or_default()
    }

    // --- closing ---------------------------------------------------------------

    /// The window's `close`: **nothing may be given to it from here on.**
    pub fn begin_close(&mut self, id: u64) {
        if let Some(r) = self.get_mut(id) {
            r.closing = true;
        }
    }

    /// Give a closing window's tabs to another one. Returns the window to nudge
    /// with `adopt`. `quitting` hands nothing on (every window is closing too, and
    /// the persisted set must stay as it was).
    ///
    /// Past [`MAX_PENDING_ADOPT`] on purpose, unlike [`Self::queue_drop`]: that cap
    /// can refuse because refusing leaves the tabs where they are, but here there
    /// is no "where they are", the closing window held the only copy.
    pub fn hand_back(&mut self, id: u64, quitting: bool) -> Option<u64> {
        if quitting {
            return None;
        }
        let record = self.get_mut(id)?;
        // A queue is a resting place, never a grave: what was handed to this window
        // and never collected is carried on whatever kind of window this is.
        let carried = std::mem::take(&mut record.pending_adopt);
        // The seed is the fallback for a window that never got far enough to report
        // a snapshot; its tabs were released by the origin the moment the detach was
        // accepted.
        let own = if record.kind == WindowKind::Detached {
            record.snapshot.clone().or_else(|| {
                record
                    .seed
                    .as_deref()
                    .and_then(transfer_from_seed)
                    .map(|s| TabTransfer {
                        worktree_id: s.worktree_id,
                        tabs: s.tabs,
                    })
            })
        } else {
            None
        };
        let closing = ClosingWindow {
            origin: record.origin.clone(),
            origin_id: record.origin_id,
        };
        let kind = record.kind;
        let transfers = hand_back_transfers(kind, carried, own);
        if transfers.is_empty() {
            return None;
        }
        let others: Vec<WindowSummary> = self
            .records
            .iter()
            .filter(|r| r.id != id && !r.closing)
            .map(|r| WindowSummary {
                id: r.id,
                suffix: r.suffix.clone(),
                kind: r.kind,
            })
            .collect();
        let target = hand_back_target(&closing, &others)?.id;
        self.get_mut(target)?.pending_adopt.extend(transfers);
        Some(target)
    }

    /// After a restore, resolve every persisted `origin` suffix to the id it now
    /// refers to, once. From then on the suffix branch of the hand-back target
    /// never runs, which matters because from the first ⌘N on a freed suffix can
    /// belong to a window these tabs never came from.
    pub fn resolve_origins(&mut self) {
        let by_suffix: HashMap<Option<String>, u64> = self
            .records
            .iter()
            .map(|r| (r.suffix.clone(), r.id))
            .collect();
        for r in &mut self.records {
            if r.origin_id.is_none()
                && let Some(origin) = &r.origin
            {
                r.origin_id = by_suffix.get(&Some(origin.clone())).copied();
            }
        }
    }

    // --- drag and drop ----------------------------------------------------------

    /// A tab drag started in `source`. Returns the previous drag's end (a drag
    /// that was still going is ended first, which every window is told about).
    pub fn begin_drag(&mut self, source: u64) {
        self.end_drag();
        self.last_over = None;
        self.drag = Some(Drag { source, over: None });
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Idempotent. Returns whether a drag was in flight (so the shell tells every
    /// window `drag-end` only once).
    pub fn end_drag(&mut self) -> bool {
        match self.drag.take() {
            Some(d) => {
                self.last_over = d.over;
                true
            }
            None => false,
        }
    }

    /// One tick of the cursor poll. `windows` is front to back.
    pub fn poll(&mut self, point: Point, windows: &[DragWindow]) -> Option<DragPoll> {
        let drag = self.drag?;
        let out = poll_drag(point, windows, drag.source, drag.over);
        self.drag = Some(Drag {
            over: out.over_id,
            ..drag
        });
        Some(out)
    }

    /// Where a drop-out goes. Commits the target the drag already worked out and
    /// does not recompute one: the poll watched the pointer for the whole gesture,
    /// and asking again at release was the mistake every earlier version made.
    ///
    /// `target_ready` is the shell's own knowledge that the target has the app on
    /// screen and is not loading; it is not the page's to report, and it covers
    /// the whole gap before the page exists whatever the UI's version.
    pub fn plan_drop(
        &mut self,
        from: u64,
        worktree_id: u64,
        target_ready: impl Fn(u64) -> bool,
    ) -> DropPlan {
        self.end_drag();
        let target = self
            .last_over
            .and_then(|id| self.get(id))
            .filter(|r| !r.closing && r.id != from && self.owns(r, worktree_id))
            .map(|r| (r.id, r.drop_listener));
        let Some((target, listener)) = target else {
            return DropPlan::Detach;
        };
        if !target_ready(target) || drop_delivery(listener) == DropDelivery::Queue {
            DropPlan::Queue { target }
        } else {
            DropPlan::Send { target }
        }
    }

    /// Register a pushed drop and return its id.
    pub fn begin_drop(&mut self, target: u64) -> u64 {
        let id = self.next_drop;
        self.next_drop += 1;
        self.pending_drops.insert(id, target);
        id
    }

    /// The ack timeout fired. Whether the drop was still pending.
    pub fn expire_drop(&mut self, drop_id: u64) -> bool {
        self.pending_drops.remove(&drop_id).is_some()
    }

    /// `veld:window:drop-applied`: bound to the window the drop was sent to.
    pub fn settle_drop(&mut self, drop_id: u64, sender: u64) -> bool {
        match self.pending_drops.get(&drop_id) {
            Some(target) if *target == sender => {
                self.pending_drops.remove(&drop_id);
                true
            }
            _ => false,
        }
    }

    /// Park a cross-window drop for a window that cannot answer for it yet. A
    /// closing window is refused (its queue was already handed on), as is a full
    /// one; refusing leaves the tabs where they are, the direction the whole
    /// protocol prefers.
    pub fn queue_drop(&mut self, target: u64, transfer: Transfer) -> Queued {
        match self.get_mut(target) {
            Some(r) if !r.closing && r.pending_adopt.len() < MAX_PENDING_ADOPT => {
                r.pending_adopt.push(transfer);
                Queued::Parked
            }
            _ => Queued::Refused,
        }
    }

    // --- cycling -----------------------------------------------------------------

    /// `veld:window:cycle-tab`. The sender may only cycle a worktree it is
    /// actually showing, or a payload could pick which windows get raised by
    /// naming their worktree.
    pub fn cycle(
        &self,
        sender: u64,
        worktree_id: u64,
        delta: i32,
        active_id: Option<&str>,
    ) -> Cycle {
        let Some(s) = self.get(sender) else {
            return Cycle::Nothing;
        };
        if !self.owns(s, worktree_id) {
            return Cycle::Nothing;
        }
        let live: Vec<CycleRecord> = self
            .records
            .iter()
            .filter(|r| !r.closing)
            .map(|r| CycleRecord {
                id: r.id,
                tabs: r.tabs.clone(),
            })
            .collect();
        let order = cycle_order(&live, worktree_id);
        match next_in_cycle(&order, sender, active_id, delta) {
            None => Cycle::Nothing,
            Some(e) if e.record_id == sender => Cycle::Own {
                tab_id: e.tab_id.clone(),
            },
            Some(e) => Cycle::Other {
                target: e.record_id,
                tab_id: e.tab_id.clone(),
            },
        }
    }

    // --- seeds and persistence ---------------------------------------------------

    /// The seed a detach would boot a window with.
    pub fn seed_for(worktree_id: u64, tabs: &[Value], ratio: &Value) -> Option<String> {
        build_seed_layout(worktree_id, tabs, ratio)
    }

    /// The records to write to `windows.json`: every live window, with the bounds
    /// the shell reads for it.
    pub fn stored(
        &self,
        bounds: impl Fn(u64) -> Option<crate::window_state::Bounds>,
    ) -> Vec<StoredWindow> {
        self.records
            .iter()
            .map(|r| StoredWindow {
                suffix: r.suffix.clone(),
                kind: r.kind,
                origin: r.origin.clone(),
                worktree_id: r.worktree_id,
                repo_root: r.repo_root.clone(),
                bounds: bounds(r.id),
            })
            .collect()
    }

    /// Ids of windows that may be handed anything (not closing).
    pub fn live(&self) -> Vec<u64> {
        self.live_ids()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_state::{Bounds, MAX_WINDOWS};
    use serde_json::json;

    fn tab(id: &str) -> Value {
        json!({"id": id, "kind": "terminal"})
    }

    fn transfer(worktree_id: u64, ids: &[&str]) -> Transfer {
        TabTransfer {
            worktree_id,
            tabs: ids.iter().map(|i| tab(i)).collect(),
        }
    }

    fn main_window(set: &mut WindowSet) -> u64 {
        set.reserve(NewWindow::main()).unwrap()
    }

    fn detached(set: &mut WindowSet, origin: &WindowRecord, seed: Option<String>) -> u64 {
        set.reserve(NewWindow {
            kind: WindowKind::Detached,
            origin: origin.suffix.clone(),
            origin_id: Some(origin.id),
            seed,
            worktree_id: Some(7),
            ..NewWindow::main()
        })
        .unwrap()
    }

    #[test]
    fn allocation_takes_the_lowest_free_suffix_and_stops_at_the_cap() {
        let mut set = WindowSet::new();
        let a = main_window(&mut set);
        let b = main_window(&mut set);
        assert_eq!(set.get(a).unwrap().suffix.as_deref(), Some("w2"));
        assert_eq!(set.get(b).unwrap().suffix.as_deref(), Some("w3"));
        set.remove(a);
        let c = main_window(&mut set);
        assert_eq!(set.get(c).unwrap().suffix.as_deref(), Some("w2"));
        assert!(c > b, "ids are never reused");
        while set.count() < MAX_WINDOWS {
            main_window(&mut set);
        }
        assert_eq!(set.reserve(NewWindow::main()), None);
        // An explicit reopen on the bare base is not an allocation.
        assert!(
            set.reserve(NewWindow {
                suffix: SuffixChoice::Explicit(None),
                ..NewWindow::main()
            })
            .is_some()
        );
    }

    #[test]
    fn only_a_nonempty_snapshot_retires_the_seed() {
        let mut set = WindowSet::new();
        let m = main_window(&mut set);
        let origin = set.get(m).unwrap().clone();
        let d = detached(&mut set, &origin, Some("{}".into()));
        // A main window never keeps a snapshot.
        assert!(!set.set_snapshot(m, Some(7), vec![tab("a")]));
        assert!(set.set_snapshot(d, Some(7), vec![]));
        assert!(
            set.get(d).unwrap().seed.is_some(),
            "empty must not retire it"
        );
        assert!(set.set_snapshot(d, None, vec![tab("a")]));
        assert!(
            set.get(d).unwrap().seed.is_some(),
            "no worktree: no snapshot"
        );
        assert!(set.set_snapshot(d, Some(7), vec![tab("a")]));
        assert!(set.get(d).unwrap().seed.is_none());
    }

    #[test]
    fn closing_a_detached_window_hands_its_tabs_back_to_its_origin() {
        let mut set = WindowSet::new();
        let m1 = main_window(&mut set);
        let m2 = main_window(&mut set);
        let origin = set.get(m2).unwrap().clone();
        let d = detached(&mut set, &origin, None);
        set.set_snapshot(d, Some(7), vec![tab("a"), tab("b")]);
        set.begin_close(d);
        assert_eq!(set.hand_back(d, false), Some(m2));
        let got = set.take_adopted(m2);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].tabs.len(), 2);
        assert!(set.take_adopted(m1).is_empty());
        assert!(set.take_adopted(m2).is_empty(), "drained");
    }

    #[test]
    fn a_window_closed_before_any_snapshot_hands_back_its_seed() {
        let mut set = WindowSet::new();
        let m = main_window(&mut set);
        let origin = set.get(m).unwrap().clone();
        let seed = WindowSet::seed_for(7, &[tab("a")], &json!(0.5));
        let d = detached(&mut set, &origin, seed);
        set.begin_close(d);
        assert_eq!(set.hand_back(d, false), Some(m));
        assert_eq!(set.take_adopted(m)[0].tabs[0]["id"], "a");
    }

    #[test]
    fn a_quit_hands_nothing_on_and_a_closing_origin_is_skipped() {
        let mut set = WindowSet::new();
        let m1 = main_window(&mut set);
        let m2 = main_window(&mut set);
        let origin = set.get(m2).unwrap().clone();
        let d = detached(&mut set, &origin, None);
        set.set_snapshot(d, Some(7), vec![tab("a")]);
        set.begin_close(d);
        assert_eq!(set.hand_back(d, true), None);
        // The origin is closing too: the tabs go to any other main window.
        set.begin_close(m2);
        assert_eq!(set.hand_back(d, false), Some(m1));
    }

    #[test]
    fn an_undrained_queue_is_carried_on_even_by_a_main_window() {
        let mut set = WindowSet::new();
        let a = main_window(&mut set);
        let b = main_window(&mut set);
        assert_eq!(set.queue_drop(a, transfer(7, &["x"])), Queued::Parked);
        set.begin_close(a);
        assert_eq!(set.hand_back(a, false), Some(b));
        assert_eq!(set.take_adopted(b)[0].tabs[0]["id"], "x");
    }

    #[test]
    fn a_queue_refuses_a_closing_window_and_stops_at_its_cap() {
        let mut set = WindowSet::new();
        let a = main_window(&mut set);
        for _ in 0..MAX_PENDING_ADOPT {
            assert_eq!(set.queue_drop(a, transfer(7, &["x"])), Queued::Parked);
        }
        assert_eq!(set.queue_drop(a, transfer(7, &["x"])), Queued::Refused);
        set.take_adopted(a);
        set.begin_close(a);
        assert_eq!(set.queue_drop(a, transfer(7, &["x"])), Queued::Refused);
        assert_eq!(set.queue_drop(999, transfer(7, &["x"])), Queued::Refused);
    }

    #[test]
    fn hand_back_may_overshoot_the_queue_cap() {
        let mut set = WindowSet::new();
        let a = main_window(&mut set);
        let origin = set.get(a).unwrap().clone();
        for _ in 0..MAX_PENDING_ADOPT {
            set.queue_drop(a, transfer(7, &["x"]));
        }
        let d = detached(&mut set, &origin, None);
        set.set_snapshot(d, Some(7), vec![tab("y")]);
        set.begin_close(d);
        assert_eq!(set.hand_back(d, false), Some(a));
        assert_eq!(set.take_adopted(a).len(), MAX_PENDING_ADOPT + 1);
    }

    #[test]
    fn restored_origins_resolve_to_ids_once() {
        let mut set = WindowSet::new();
        let m = set
            .reserve(NewWindow {
                suffix: SuffixChoice::Explicit(None),
                ..NewWindow::main()
            })
            .unwrap();
        let d = set
            .reserve(NewWindow {
                kind: WindowKind::Detached,
                suffix: SuffixChoice::Explicit(Some("w2".into())),
                origin: Some("w3".into()),
                ..NewWindow::main()
            })
            .unwrap();
        let w3 = set
            .reserve(NewWindow {
                suffix: SuffixChoice::Explicit(Some("w3".into())),
                ..NewWindow::main()
            })
            .unwrap();
        set.resolve_origins();
        assert_eq!(set.get(d).unwrap().origin_id, Some(w3));
        assert_eq!(set.get(m).unwrap().origin_id, None);
    }

    #[test]
    fn shows_is_main_only_and_one_worktree_per_window() {
        let mut set = WindowSet::new();
        let m = main_window(&mut set);
        let origin = set.get(m).unwrap().clone();
        let d = detached(&mut set, &origin, None);
        assert!(!set.shows(d, Some(7)));
        assert!(set.shows(m, Some(7)));
        assert!(set.shows(m, Some(8)));
        assert_eq!(
            set.showing.get(&7),
            None,
            "reporting a new one clears the old"
        );
        assert!(set.shows(m, None), "an invalid id only clears");
        assert!(set.showing.is_empty());
    }

    #[test]
    fn legacy_claims_arbitrate_between_windows() {
        let mut set = WindowSet::new();
        let a = main_window(&mut set);
        let b = main_window(&mut set);
        assert_eq!(set.legacy_claim(99, Some(7), true), LegacyClaim::NoWindow);
        assert_eq!(set.legacy_claim(a, None, true), LegacyClaim::Invalid);
        assert_eq!(set.legacy_claim(a, Some(7), true), LegacyClaim::Granted);
        assert_eq!(
            set.legacy_claim(b, Some(7), true),
            LegacyClaim::ShownElsewhere { raise: Some(a) }
        );
        assert_eq!(
            set.legacy_claim(b, Some(7), false),
            LegacyClaim::ShownElsewhere { raise: None }
        );
        assert_eq!(set.legacy_elsewhere(b), vec![7]);
        // A holder that is closing is stale: the claim proceeds.
        set.begin_close(a);
        assert_eq!(set.legacy_claim(b, Some(7), true), LegacyClaim::Granted);
        assert!(set.legacy_elsewhere(b).is_empty());
    }

    fn two_windows_with_a_drag() -> (WindowSet, u64, u64) {
        let mut set = WindowSet::new();
        let a = main_window(&mut set);
        let b = main_window(&mut set);
        set.shows(b, Some(7));
        set.begin_drag(a);
        let wins = [
            DragWindow {
                id: b,
                minimized: false,
                visible: true,
                bounds: Bounds::new(0, 0, 500, 500),
                content_bounds: Bounds::new(0, 30, 500, 470),
            },
            DragWindow {
                id: a,
                minimized: false,
                visible: true,
                bounds: Bounds::new(0, 0, 1000, 1000),
                content_bounds: Bounds::new(0, 30, 1000, 970),
            },
        ];
        // `b` is in front: the real z-order, which Electron could not see.
        let tick = set.poll(Point { x: 10, y: 50 }, &wins).unwrap();
        assert_eq!(tick.over_id, Some(b));
        assert_eq!(tick.drag_over, Some((b, Point { x: 10, y: 20 })));
        (set, a, b)
    }

    #[test]
    fn a_drop_onto_the_window_the_poll_tracked_is_sent_and_acked_by_that_window_only() {
        let (mut set, a, b) = two_windows_with_a_drag();
        assert_eq!(set.plan_drop(a, 7, |_| true), DropPlan::Send { target: b });
        let id = set.begin_drop(b);
        assert!(
            !set.settle_drop(id, a),
            "bound to the window it was sent to"
        );
        assert!(!set.settle_drop(id + 1, b));
        assert!(set.settle_drop(id, b));
        assert!(!set.settle_drop(id, b), "settled once");
        let id2 = set.begin_drop(b);
        assert!(set.expire_drop(id2));
        assert!(!set.expire_drop(id2));
    }

    #[test]
    fn the_answer_survives_the_drag_ending_first() {
        // The page ends the drag and then asks where the tab goes; clearing the
        // answer on the first call made every cross-window drop open a window.
        let (mut set, a, b) = two_windows_with_a_drag();
        assert!(set.end_drag());
        assert!(!set.end_drag());
        assert_eq!(set.plan_drop(a, 7, |_| true), DropPlan::Send { target: b });
        // ...and is reset by the next drag.
        set.begin_drag(a);
        set.end_drag();
        assert_eq!(set.plan_drop(a, 7, |_| true), DropPlan::Detach);
    }

    #[test]
    fn a_target_that_cannot_answer_gets_the_queue_and_a_wrong_one_a_new_window() {
        let (mut set, a, b) = two_windows_with_a_drag();
        assert_eq!(
            set.plan_drop(a, 7, |_| false),
            DropPlan::Queue { target: b }
        );

        let (mut set, a, b) = two_windows_with_a_drag();
        set.end_drag();
        set.get_mut(b).unwrap().drop_listener = DropListener::Gone;
        assert_eq!(set.plan_drop(a, 7, |_| true), DropPlan::Queue { target: b });

        // Another worktree: not a window those tabs belong in.
        let (mut set, a, _) = two_windows_with_a_drag();
        assert_eq!(set.plan_drop(a, 8, |_| true), DropPlan::Detach);

        // A closing target is not a target at all.
        let (mut set, a, b) = two_windows_with_a_drag();
        set.begin_close(b);
        assert_eq!(set.plan_drop(a, 7, |_| true), DropPlan::Detach);
    }

    #[test]
    fn removing_a_window_ends_its_drag_and_settles_its_drops() {
        let (mut set, a, b) = two_windows_with_a_drag();
        let id = set.begin_drop(b);
        assert_eq!(set.remove(b), vec![id]);
        assert!(set.dragging());
        set.remove(a);
        assert!(!set.dragging(), "no poll against a dead source");
    }

    #[test]
    fn a_detached_dock_is_a_target_by_its_worktree_without_reporting() {
        let mut set = WindowSet::new();
        let a = main_window(&mut set);
        let origin = set.get(a).unwrap().clone();
        let d = detached(&mut set, &origin, None);
        set.begin_drag(a);
        let wins = [DragWindow {
            id: d,
            minimized: false,
            visible: true,
            bounds: Bounds::new(0, 0, 500, 500),
            content_bounds: Bounds::new(0, 0, 500, 500),
        }];
        set.poll(Point { x: 5, y: 5 }, &wins);
        assert_eq!(set.plan_drop(a, 7, |_| true), DropPlan::Send { target: d });
    }

    #[test]
    fn navigation_clears_the_strip_only_for_a_real_main_frame_load() {
        let mut set = WindowSet::new();
        let a = main_window(&mut set);
        set.shows(a, Some(7));
        set.set_tabs(a, Some(7), vec!["t1".into()]);
        set.get_mut(a).unwrap().drop_listener = DropListener::Ready;
        let nav = |main, same| Navigation {
            is_main_frame: main,
            is_same_document: same,
        };
        set.navigated(a, nav(true, true));
        set.navigated(a, nav(false, false));
        assert!(set.get(a).unwrap().tabs.is_some());
        assert_eq!(set.get(a).unwrap().drop_listener, DropListener::Ready);
        set.navigated(a, nav(true, false));
        assert!(set.get(a).unwrap().tabs.is_none());
        assert_eq!(set.get(a).unwrap().drop_listener, DropListener::Gone);
    }

    #[test]
    fn cycling_walks_every_window_showing_the_worktree() {
        let mut set = WindowSet::new();
        let a = main_window(&mut set);
        let origin = set.get(a).unwrap().clone();
        let d = detached(&mut set, &origin, None);
        set.shows(a, Some(7));
        set.set_tabs(a, Some(7), vec!["a1".into(), "a2".into()]);
        set.set_tabs(d, Some(7), vec!["d1".into()]);
        assert_eq!(
            set.cycle(a, 7, 1, Some("a1")),
            Cycle::Own {
                tab_id: "a2".into()
            }
        );
        assert_eq!(
            set.cycle(a, 7, 1, Some("a2")),
            Cycle::Other {
                target: d,
                tab_id: "d1".into()
            }
        );
        assert_eq!(
            set.cycle(d, 7, 1, Some("d1")),
            Cycle::Other {
                target: a,
                tab_id: "a1".into()
            }
        );
        // Not showing that worktree: nothing, so the page cycles its own.
        assert_eq!(set.cycle(a, 8, 1, None), Cycle::Nothing);
        assert_eq!(set.cycle(99, 7, 1, None), Cycle::Nothing);
        // A closing window contributes nothing.
        set.begin_close(d);
        assert_eq!(
            set.cycle(a, 7, 1, Some("a2")),
            Cycle::Own {
                tab_id: "a1".into()
            }
        );
    }

    #[test]
    fn stored_records_follow_creation_order_with_the_shells_bounds() {
        let mut set = WindowSet::new();
        let a = main_window(&mut set);
        let b = main_window(&mut set);
        let got = set.stored(|id| (id == b).then(|| Bounds::new(1, 2, 300, 400)));
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].bounds, None);
        assert_eq!(got[1].bounds, Some(Bounds::new(1, 2, 300, 400)));
        assert_eq!(got[0].suffix.as_deref(), Some("w2"));
        let _ = a;
    }
}
