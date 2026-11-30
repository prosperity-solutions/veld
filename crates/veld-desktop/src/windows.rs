//! The set of open windows and everything that moves between them: tab drags,
//! drops, detaching, handing tabs back, persistence across launches.
//!
//! `desktop/src/windows.js` is the model. The rules (suffixes, the seed's
//! retirement, who may be handed what, a drop's ack binding) are
//! [`veld_desktop_core::window_set`], tested without a window system; this file
//! is the part that has to touch one.
//!
//! **Main thread only.** The state is a thread-local, and every caller is on the
//! UI thread: bridge handlers run from CEF's pump, which GPUI drives from its
//! foreground executor. Borrows are kept short and never held across a push to a
//! browser, a reply to a page or a call into `shell`, all of which can come back
//! here.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use veld_desktop_core::validate::{
    build_seed_layout, is_view_id, safe_repo_root, safe_tab_id, safe_tab_ids, safe_transfer_tabs,
    safe_worktree_id,
};
use veld_desktop_core::window_set::{
    Cycle, DROP_ACK_MS, DropPlan, LegacyClaim, NewWindow, Queued, Transfer, WindowSet,
};
use veld_desktop_core::window_state::{
    Bounds, DragWindow, DropListener, Navigation, SuffixChoice, TabTransfer, WindowKind,
    can_open_another, detach_bounds, parse_window_list, persist_window_set, read_last_main_bounds,
    read_state_raw, restore_budget,
};

use crate::bridge::Reply;
use crate::commands::{self, Command};
use crate::registry::{self, WindowShared};
use crate::{native, shell};

/// How long after the first change a persist waits. Throttled, not a resetting
/// debounce: a window dragged for ten seconds still gets written during the drag.
const PERSIST_THROTTLE: Duration = Duration::from_millis(400);

/// What a reserved window needs to be opened with that is not in its record.
struct Launch {
    bounds: Option<Bounds>,
    restored: bool,
    settings: bool,
}

/// What `shell::open_window` needs to know about a reserved window.
#[derive(Debug, Clone)]
pub struct LaunchInfo {
    pub kind: WindowKind,
    pub suffix: Option<String>,
    pub repo_root: Option<String>,
    pub worktree_id: Option<u64>,
    pub bounds: Option<Bounds>,
    /// The window reopens a slot it owned before, so its page may restore that
    /// slot's durable layout.
    pub restored: bool,
    pub settings: bool,
}

/// A `drop-out` waiting for the receiving window to say what it placed.
struct PendingDrop {
    reply: Reply,
    worktree_id: u64,
    tabs: Vec<Value>,
    target: u64,
}

struct Wins {
    set: WindowSet,
    launch: HashMap<u64, Launch>,
    drops: HashMap<u64, PendingDrop>,
    /// The quit latch. One-way from here; only something that *knows* the quit is
    /// not happening clears it (opening a window, a Dock click), never a window
    /// event: the front window's close hands focus on mid-teardown, and inferring
    /// from that was wrong in both directions in the Electron shell.
    quitting: bool,
    state_file: Option<PathBuf>,
    base: String,
    last_main: Option<Bounds>,
    persist_due: Option<Instant>,
    /// Bumped by every drag start, so a poll loop from an earlier drag stops.
    drag_generation: u64,
}

impl Wins {
    fn new() -> Self {
        Self {
            set: WindowSet::new(),
            launch: HashMap::new(),
            drops: HashMap::new(),
            quitting: false,
            state_file: None,
            base: String::new(),
            last_main: None,
            persist_due: None,
            drag_generation: 0,
        }
    }
}

thread_local! {
    static W: RefCell<Wins> = RefCell::new(Wins::new());
}

fn with<T>(f: impl FnOnce(&mut Wins) -> T) -> T {
    W.with(|w| f(&mut w.borrow_mut()))
}

/// Set up for this run: the slot base the persisted set is keyed by, and the file
/// (`None` writes nothing, which is the self-test's way of not touching a profile).
pub fn init(base: String, state_file: Option<PathBuf>) {
    let raw = state_file
        .as_deref()
        .map(read_state_raw)
        .unwrap_or_default();
    with(|w| {
        w.base = base;
        w.last_main = read_last_main_bounds(&raw);
        w.state_file = state_file;
    });
}

pub fn count() -> usize {
    with(|w| w.set.count())
}

pub fn is_quitting() -> bool {
    with(|w| w.quitting)
}

pub fn set_quitting(value: bool) {
    with(|w| w.quitting = value);
}

/// Tell a window's page something. A window with no browser yet hears nothing.
pub fn push(id: u64, channel: &str, payload: &Value) {
    if let Some(browser) = shell::browser_for(id) {
        crate::bridge::cef::push(&browser, channel, payload);
    }
}

fn push_all(channel: &str) {
    let ids: Vec<u64> = with(|w| w.set.records().iter().map(|r| r.id).collect());
    for id in ids {
        push(id, channel, &Value::Null);
    }
}

fn raise(id: u64) {
    commands::send(Command::RaiseWindow { id });
}

// ---------------------------------------------------------------------------
// Opening
// ---------------------------------------------------------------------------

/// Reserve a window and ask the GPUI side to open it. `None` at the cap.
///
/// Reserved **here, synchronously**: two requests in one tick must not both pass
/// the cap or take one suffix, and a page asking to open a window has to be told
/// "cap" in its own reply, which the GPUI side (reached through a queue) cannot
/// answer.
pub fn open(
    spec: NewWindow,
    restored: bool,
    settings: bool,
    stored: Option<Bounds>,
) -> Option<u64> {
    let kind = spec.kind;
    let seed = spec.seed.clone();
    let origin_frame = spec.origin_id.and_then(shell::frame_of);
    let displays = native::displays();
    let bounds = match (stored, kind) {
        // What was persisted, moved back onto a display that exists now. Electron
        // keeps it as-is and leans on AppKit's `constrainFrameRect` to rescue an
        // off-screen titled window (windows spec F4); GPUI gives no such promise,
        // and a monitor unplugged since the last run would strand the window.
        (Some(b), _) => veld_desktop_core::window_state::bounds_on_screen(Some(b), &displays),
        // Under the pointer, which is where the tab was let go.
        (None, WindowKind::Detached) => Some(detach_bounds(
            origin_frame,
            native::cursor_position(),
            &displays,
        )),
        // Where the last main window was, if that place still exists.
        (None, WindowKind::Main) => with(|w| w.last_main)
            .and_then(|b| veld_desktop_core::window_state::bounds_on_screen(Some(b), &displays)),
    };
    let id = with(|w| {
        let id = w.set.reserve(spec)?;
        // Opening a window means we are not on our way out after all.
        w.quitting = false;
        w.launch.insert(
            id,
            Launch {
                bounds,
                restored,
                settings,
            },
        );
        Some(id)
    })?;
    registry::add_window(
        id,
        WindowShared {
            kind,
            seed,
            fullscreen: false,
            zoom: 1.0,
        },
    );
    touch();
    commands::send(Command::OpenWindow { id });
    Some(id)
}

/// A new full window on a fresh suffix.
pub fn open_main(repo_root: Option<String>, worktree_id: Option<u64>) -> Option<u64> {
    open(
        NewWindow {
            repo_root,
            worktree_id,
            ..NewWindow::main()
        },
        false,
        false,
        None,
    )
}

/// A main window on the bare base slot when it is free (where the previous main
/// window's layout is), a fresh suffix when something already holds it. Never two
/// windows on one slot, which is the collision slots exist to prevent.
pub fn open_bare_main(settings: bool) -> Option<u64> {
    let bare_taken = with(|w| w.set.taken_suffixes().contains(&None));
    if bare_taken {
        open(NewWindow::main(), false, settings, None)
    } else {
        open(
            NewWindow {
                suffix: SuffixChoice::Explicit(None),
                ..NewWindow::main()
            },
            true,
            settings,
            None,
        )
    }
}

/// Reopen the windows the last run ended with, and always at least one main one.
pub fn restore(selftest: bool) {
    let (base, path) = with(|w| (w.base.clone(), w.state_file.clone()));
    let stored = match path {
        Some(path) if !selftest => parse_window_list(&read_state_raw(&path), &base),
        _ => Vec::new(),
    };
    let budget = restore_budget(&stored);
    let mut opened_main = false;
    for entry in stored {
        if count() >= budget {
            break;
        }
        let kind = entry.kind;
        let spec = NewWindow {
            kind,
            suffix: SuffixChoice::Explicit(entry.suffix),
            origin: entry.origin,
            origin_id: None,
            seed: None,
            repo_root: entry.repo_root,
            worktree_id: entry.worktree_id,
        };
        if open(spec, true, false, entry.bounds).is_some() && kind == WindowKind::Main {
            opened_main = true;
        }
    }
    // Resolved once, here: from the first new window on, a freed suffix can belong
    // to a window these tabs never came from.
    with(|w| w.set.resolve_origins());
    if !opened_main {
        open_bare_main(false);
    }
}

/// The window the shell is about to open, once.
pub fn take_launch(id: u64) -> Option<LaunchInfo> {
    with(|w| {
        let launch = w.launch.remove(&id)?;
        let record = w.set.get(id)?;
        Some(LaunchInfo {
            kind: record.kind,
            suffix: record.suffix.clone(),
            repo_root: record.repo_root.clone(),
            worktree_id: record.worktree_id,
            bounds: launch.bounds,
            restored: launch.restored,
            settings: launch.settings,
        })
    })
}

// ---------------------------------------------------------------------------
// Closing
// ---------------------------------------------------------------------------

/// The window's `close`: **nothing may be given to it from here on**, and what it
/// holds goes to another window.
pub fn on_close(id: u64) {
    let target = with(|w| {
        w.set.begin_close(id);
        let quitting = w.quitting;
        w.set.hand_back(id, quitting)
    });
    if let Some(target) = target {
        // Queued, then nudged, never sent as a payload: the listener on the other
        // end exists only once the page has mounted.
        push(target, "veld:window:adopt", &Value::Null);
    }
}

/// The window is gone.
pub fn on_closed(id: u64) {
    let (settled, drag_ended) = with(|w| {
        w.launch.remove(&id);
        let was = w.set.dragging();
        let settled = w.set.remove(id);
        (settled, was && !w.set.dragging())
    });
    registry::remove_window(id);
    native::unregister_window(id);
    crate::app::window_destroyed(id);
    // Otherwise every other window stays view-frozen with no visible cause.
    if drag_ended {
        push_all("veld:window:drag-end");
    }
    // Waiting on a window that is not going to answer: take the fallback now, not
    // after the timeout.
    for drop in settled {
        finish_drop(drop, None);
    }
    touch();
}

/// An open that failed before it had a window.
pub fn discard(id: u64) {
    on_closed(id);
}

// ---------------------------------------------------------------------------
// Persistence
// ---------------------------------------------------------------------------

/// Something about the window set changed: write it soon.
pub fn touch() {
    with(|w| {
        if !w.quitting && w.state_file.is_some() && w.persist_due.is_none() {
            w.persist_due = Some(Instant::now() + PERSIST_THROTTLE);
        }
    });
}

/// Called from the tick: write the set if a change has waited long enough.
pub fn flush_if_due() {
    let due = with(|w| w.persist_due.is_some_and(|at| Instant::now() >= at));
    if !due {
        return;
    }
    with(|w| w.persist_due = None);
    persist_now();
}

fn persist_now() {
    let ids: Vec<u64> = with(|w| w.set.records().iter().map(|r| r.id).collect());
    // Read before borrowing: asking a window for its frame calls into `shell`.
    let frames: HashMap<u64, Bounds> = ids
        .into_iter()
        .filter_map(|id| {
            shell::frame_of(id)
                .and_then(Bounds::validated)
                .map(|b| (id, b))
        })
        .collect();
    with(|w| {
        // A quit closes every window one by one and each close would shrink the
        // recorded set; the set as it stood before is already on disk.
        if w.quitting {
            return;
        }
        let Some(path) = w.state_file.clone() else {
            return;
        };
        // The last live main window's bounds, kept apart from the set so that
        // closing the last window still leaves a size to open the next one at.
        if let Some(b) = w.set.first_main().and_then(|id| frames.get(&id)) {
            w.last_main = Some(*b);
        }
        let records = w.set.stored(|id| frames.get(&id).copied());
        // An unwritable profile costs the window set on the next launch, nothing
        // else: the app still runs.
        let _ = persist_window_set(&path, &w.base, &records, w.last_main);
    });
}

// ---------------------------------------------------------------------------
// Page lifecycle
// ---------------------------------------------------------------------------

/// A main frame started loading something: a page's drop listener and tab strip
/// do not survive that.
pub fn navigated(id: u64, nav: Navigation) {
    with(|w| w.set.navigated(id, nav));
}

/// A page finished loading. A window opened mid-drag is polled and asked to
/// resolve a target like any other, so it has to freeze its views like any other.
pub fn page_loaded(id: u64) {
    if with(|w| w.set.dragging()) {
        push(id, "veld:window:drag-begin", &Value::Null);
    }
}

// ---------------------------------------------------------------------------
// Drag
// ---------------------------------------------------------------------------

pub fn dragging() -> bool {
    with(|w| w.set.dragging())
}

pub fn drag_generation() -> u64 {
    with(|w| w.drag_generation)
}

/// One tick of the cursor poll: carry the pointer to the window it is over.
/// `windows` is front to back, the real stacking order.
pub fn drag_tick(windows: &[DragWindow]) {
    let point = native::cursor_position();
    let Some(poll) = with(|w| w.set.poll(point, windows)) else {
        return;
    };
    if let Some(previous) = poll.drag_out_to {
        push(previous, "veld:window:drag-out", &Value::Null);
    }
    if let Some((id, at)) = poll.drag_over {
        push(id, "veld:window:drag-over", &json!({"x": at.x, "y": at.y}));
    }
}

// ---------------------------------------------------------------------------
// Bridge channels. Each takes the calling window and the payload, answers with
// the value the Electron handler did.
// ---------------------------------------------------------------------------

pub fn new_window(sender: u64, payload: &Value) -> Value {
    if with(|w| w.set.get(sender).is_none()) {
        return json!({"opened": false, "reason": "no-window"});
    }
    if !can_open_another(count()) {
        return json!({"opened": false, "reason": "cap"});
    }
    let opened = open_main(
        payload.get("repoRoot").and_then(safe_repo_root),
        payload.get("worktreeId").and_then(safe_worktree_id),
    )
    .is_some();
    json!({"opened": opened, "reason": if opened { Value::Null } else { json!("cap") }})
}

pub fn shows(sender: u64, payload: &Value) -> Value {
    let worktree_id = payload.get("worktreeId").and_then(safe_worktree_id);
    Value::Bool(with(|w| w.set.shows(sender, worktree_id)))
}

pub fn legacy_claim(sender: u64, payload: &Value) -> Value {
    let worktree_id = payload.get("worktreeId").and_then(safe_worktree_id);
    // Only a deliberate pick raises the other window; a window working out what it
    // may display asks about several in a row.
    let focus_holder = payload.get("focusHolder") != Some(&Value::Bool(false));
    match with(|w| w.set.legacy_claim(sender, worktree_id, focus_holder)) {
        LegacyClaim::NoWindow => json!({"ok": false, "reason": "no-window"}),
        LegacyClaim::Granted => json!({"ok": true}),
        LegacyClaim::Invalid => json!({"ok": false, "reason": "invalid"}),
        LegacyClaim::ShownElsewhere { raise: holder } => {
            if let Some(holder) = holder {
                raise(holder);
            }
            json!({"ok": false, "reason": "shown-elsewhere"})
        }
    }
}

pub fn legacy_elsewhere(sender: u64) -> Value {
    json!(with(|w| w.set.legacy_elsewhere(sender)))
}

/// A tab drag started in `sender`: every window freezes its views, and the cursor
/// starts being carried to whichever one it is over.
pub fn drag_begin(sender: u64) -> Value {
    if with(|w| w.set.get(sender).is_none()) {
        return Value::Bool(false);
    }
    // A drag still going is ended first, and every window told.
    if with(|w| w.set.end_drag()) {
        push_all("veld:window:drag-end");
    }
    with(|w| {
        w.set.begin_drag(sender);
        w.drag_generation += 1;
    });
    push_all("veld:window:drag-begin");
    commands::send(Command::StartDragPoll);
    Value::Bool(true)
}

/// …and ended, however it ended. Idempotent: `drop-out` ends it too.
pub fn drag_end(sender: u64) -> Value {
    if with(|w| w.set.get(sender).is_none()) {
        return Value::Bool(false);
    }
    end_drag();
    Value::Bool(true)
}

fn end_drag() {
    if with(|w| w.set.end_drag()) {
        push_all("veld:window:drag-end");
    }
}

/// The page reports whether it has a drop listener mounted.
///
/// The Electron shell registered no handler for this, so the preload's call
/// rejected and the page carried on without it (spec finding F1). Here it does
/// what the channel's name and `drop_delivery` say it is for: a window that said
/// `false` after having said `true` is queued for rather than pushed at.
pub fn drops_ready(sender: u64, payload: &Value) -> Value {
    let ready = payload.get("ready") == Some(&Value::Bool(true));
    with(|w| match w.set.get_mut(sender) {
        Some(record) => {
            record.drop_listener = if ready {
                DropListener::Ready
            } else {
                DropListener::Gone
            };
            Value::Bool(true)
        }
        None => Value::Bool(false),
    })
}

/// The receiving window reporting which tabs it actually placed.
pub fn drop_applied(sender: u64, payload: &Value) -> Value {
    let Some(drop_id) = payload.get("dropId").and_then(Value::as_u64) else {
        return Value::Bool(false);
    };
    // Bound to the window the drop was *sent* to: ids are sequential, and without
    // this any renderer could settle another window's drop with an invented list.
    if !with(|w| w.set.settle_drop(drop_id, sender)) {
        return Value::Bool(false);
    }
    let accepted: Vec<Value> = payload
        .get("accepted")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter(|v| is_view_id(v)).cloned().collect())
        .unwrap_or_default();
    finish_drop(drop_id, Some(accepted));
    Value::Bool(true)
}

/// The drop's ack timeout fired.
pub fn drop_expired(drop_id: u64) {
    if with(|w| w.set.expire_drop(drop_id)) {
        finish_drop(drop_id, None);
    }
}

fn tab_ids(tabs: &[Value]) -> Vec<Value> {
    tabs.iter()
        .map(|t| t.get("id").cloned().unwrap_or(Value::Null))
        .collect()
}

/// Park tabs for a window that cannot answer for them yet, nudge it, raise it.
fn queue_drop(target: u64, worktree_id: u64, tabs: Vec<Value>) -> Value {
    let accepted = tab_ids(&tabs);
    let queued = with(|w| w.set.queue_drop(target, TabTransfer { worktree_id, tabs }));
    match queued {
        Queued::Refused => json!({"moved": false, "opened": false, "reason": "refused"}),
        Queued::Parked => {
            push(target, "veld:window:adopt", &Value::Null);
            // The user dropped *on* this window, and a window that takes the tabs
            // and stays behind another one reads as nothing having happened.
            raise(target);
            json!({"moved": true, "opened": false, "accepted": accepted})
        }
    }
}

/// Answer the page whose `drop-out` was waiting. `None` is "never answered": the
/// queue, which the shell owns and hands on if the window closes. An empty list is
/// a refusal to respect, not a reason to re-deliver through the queue.
fn finish_drop(drop_id: u64, accepted: Option<Vec<Value>>) {
    let Some(pending) = with(|w| w.drops.remove(&drop_id)) else {
        return;
    };
    let answer = match accepted {
        None => queue_drop(pending.target, pending.worktree_id, pending.tabs),
        Some(list) if list.is_empty() => {
            json!({"moved": false, "opened": false, "reason": "refused"})
        }
        Some(list) => {
            raise(pending.target);
            json!({"moved": true, "opened": false, "accepted": list})
        }
    };
    (pending.reply)(Ok(answer));
}

/// A tab released outside its own window: onto another window of this worktree,
/// or onto nothing.
///
/// Commits the target the drag already worked out and does not recompute one: the
/// poll watched the pointer for the whole gesture, and asking again at release was
/// the mistake every earlier version made.
pub fn drop_out(from: u64, payload: &Value, reply: Reply) {
    let from_record = with(|w| w.set.get(from).map(|r| (r.id, r.suffix.clone())));
    let Some((from_id, from_suffix)) = from_record else {
        reply(Ok(json!({"moved": false, "opened": false})));
        return;
    };
    let worktree_id = payload.get("worktreeId").and_then(safe_worktree_id);
    let tabs = safe_transfer_tabs(payload.get("tabs").unwrap_or(&Value::Null));
    let Some(worktree_id) = worktree_id.filter(|_| !tabs.is_empty()) else {
        reply(Ok(
            json!({"moved": false, "opened": false, "reason": "invalid"}),
        ));
        return;
    };

    // Ends the drag, and every window is told.
    let was_dragging = with(|w| w.set.dragging());
    let plan = with(|w| w.set.plan_drop(from_id, worktree_id, shell::page_ready));
    if was_dragging {
        push_all("veld:window:drag-end");
    }

    match plan {
        DropPlan::Queue { target } => reply(Ok(queue_drop(target, worktree_id, tabs))),
        DropPlan::Send { target } => {
            let drop_id = with(|w| {
                let id = w.set.begin_drop(target);
                w.drops.insert(
                    id,
                    PendingDrop {
                        reply,
                        worktree_id,
                        tabs: tabs.clone(),
                        target,
                    },
                );
                id
            });
            // `drop-here`, not the queue: the target has been previewing a
            // *position*, and that is where these belong.
            push(
                target,
                "veld:window:drop-here",
                &json!({"dropId": drop_id, "worktreeId": worktree_id, "tabs": tabs}),
            );
            commands::send(Command::ArmDropTimeout { drop_id });
        }
        DropPlan::Detach => {
            if !can_open_another(count()) {
                reply(Ok(
                    json!({"moved": false, "opened": false, "reason": "cap"}),
                ));
                return;
            }
            let ratio = payload.get("ratio").unwrap_or(&Value::Null);
            let Some(seed) = build_seed_layout(worktree_id, &tabs, ratio) else {
                reply(Ok(
                    json!({"moved": false, "opened": false, "reason": "invalid"}),
                ));
                return;
            };
            let opened = open(
                detached_spec(from_id, from_suffix, seed, payload, worktree_id),
                false,
                false,
                None,
            )
            .is_some();
            reply(Ok(json!({
                "moved": false,
                "opened": opened,
                "reason": if opened { Value::Null } else { json!("cap") },
                "accepted": if opened { Value::Array(tab_ids(&tabs)) } else { json!([]) },
            })));
        }
    }
}

fn detached_spec(
    origin_id: u64,
    origin: Option<String>,
    seed: String,
    payload: &Value,
    worktree_id: u64,
) -> NewWindow {
    NewWindow {
        kind: WindowKind::Detached,
        suffix: SuffixChoice::Allocate,
        origin,
        origin_id: Some(origin_id),
        seed: Some(seed),
        repo_root: payload.get("repoRoot").and_then(safe_repo_root),
        worktree_id: Some(worktree_id),
    }
}

/// Pull tabs out into a window of their own. The page removes them from its own
/// layout only after this resolves, so a refusal leaves them where they are.
pub fn detach(from: u64, payload: &Value) -> Value {
    let Some((from_id, from_suffix)) = with(|w| w.set.get(from).map(|r| (r.id, r.suffix.clone())))
    else {
        return json!({"opened": false, "reason": "no-window"});
    };
    if !can_open_another(count()) {
        return json!({"opened": false, "reason": "cap"});
    }
    let worktree_id = payload.get("worktreeId").and_then(safe_worktree_id);
    let tabs = safe_transfer_tabs(payload.get("tabs").unwrap_or(&Value::Null));
    let Some(worktree_id) = worktree_id.filter(|_| !tabs.is_empty()) else {
        return json!({"opened": false, "reason": "invalid"});
    };
    let ratio = payload.get("ratio").unwrap_or(&Value::Null);
    let Some(seed) = build_seed_layout(worktree_id, &tabs, ratio) else {
        return json!({"opened": false, "reason": "invalid"});
    };
    let opened = open(
        detached_spec(from_id, from_suffix, seed, payload, worktree_id),
        false,
        false,
        None,
    )
    .is_some();
    // The accepted ids, not just `opened`: validation drops tabs one by one, so "a
    // window opened" does not mean "all of them went", and the page releases
    // exactly what it is told went.
    json!({
        "opened": opened,
        "reason": if opened { Value::Null } else { json!("cap") },
        "accepted": if opened { Value::Array(tab_ids(&tabs)) } else { json!([]) },
    })
}

/// Collect tabs handed to this window.
pub fn take_adopted(sender: u64) -> Value {
    let taken: Vec<Transfer> = with(|w| w.set.take_adopted(sender));
    Value::Array(
        taken
            .into_iter()
            .map(|t| json!({"worktreeId": t.worktree_id, "tabs": t.tabs}))
            .collect(),
    )
}

/// What this window would hand back if it closed now. Detached windows only.
pub fn snapshot(sender: u64, payload: &Value) -> Value {
    let worktree_id = payload.get("worktreeId").and_then(safe_worktree_id);
    let tabs = safe_transfer_tabs(payload.get("tabs").unwrap_or(&Value::Null));
    let (accepted, seed) = with(|w| {
        let accepted = w.set.set_snapshot(sender, worktree_id, tabs);
        (accepted, w.set.get(sender).and_then(|r| r.seed.clone()))
    });
    if accepted {
        // **This is where the seed is retired**, and only by a non-empty snapshot:
        // that is the proof something else now holds the tabs.
        registry::update_window(sender, |w| w.seed = seed);
    }
    Value::Bool(accepted)
}

/// This window's tab strip, in drawn order. Every window reports.
pub fn tabs(sender: u64, payload: &Value) -> Value {
    let worktree_id = payload.get("worktreeId").and_then(safe_worktree_id);
    let ids = safe_tab_ids(payload.get("tabIds").unwrap_or(&Value::Null));
    Value::Bool(with(|w| w.set.set_tabs(sender, worktree_id, ids)))
}

/// Step to the next or previous tab of the worktree the calling window shows,
/// across every window showing it.
pub fn cycle_tab(sender: u64, payload: &Value) -> Value {
    let Some(worktree_id) = payload.get("worktreeId").and_then(safe_worktree_id) else {
        return Value::Null;
    };
    let delta = match payload.get("delta").and_then(Value::as_i64) {
        Some(1) => 1,
        Some(-1) => -1,
        _ => return Value::Null,
    };
    let active = payload.get("activeId").and_then(safe_tab_id);
    match with(|w| w.set.cycle(sender, worktree_id, delta, active.as_deref())) {
        Cycle::Nothing => Value::Null,
        Cycle::Own { tab_id } => json!({"tabId": tab_id}),
        Cycle::Other { target, tab_id } => {
            raise(target);
            // The keyboard goes to the page, not to whichever child had it.
            shell::focus_page(target);
            push(
                target,
                "veld:window:activate-tab",
                &json!({"tabId": tab_id}),
            );
            json!({"focused": true})
        }
    }
}

// ---------------------------------------------------------------------------
// Commands that act on "the focused window"
// ---------------------------------------------------------------------------

/// Hand a File-menu tab command (`"new"` / `"close"`) to a window. No fallback to
/// another window: a tab command is about the strip in front of you.
pub fn tab_command(window: Option<u64>, command: &str) {
    let Some(id) = window else { return };
    if with(|w| w.set.get(id).is_some_and(|r| !r.closing)) {
        push(id, "veld:app:tab-command", &json!({"command": command}));
    }
}

/// Ask a window with chrome to open settings: the focused one if it is a main
/// window, otherwise any main window (raised), otherwise a new one that opens
/// settings itself, since a push would race the page load.
pub fn open_settings(focused: Option<u64>) {
    let focused_main = focused.filter(|id| {
        with(|w| {
            w.set
                .get(*id)
                .is_some_and(|r| r.kind == WindowKind::Main && !r.closing)
        })
    });
    if let Some(id) = focused_main {
        push(id, "veld:app:settings", &Value::Null);
        return;
    }
    match with(|w| w.set.first_main()) {
        Some(id) => {
            raise(id);
            push(id, "veld:app:settings", &Value::Null);
        }
        None => {
            open_bare_main(true);
        }
    }
}

/// A main window in front, opening one if none is left (a session link needs one
/// and a detached window cannot take it).
pub fn ensure_main_window() {
    match with(|w| w.set.first_main()) {
        Some(id) => raise(id),
        None => {
            open_bare_main(false);
        }
    }
}

/// A main window in front, else any window, else a new main one.
pub fn focus_primary() {
    match with(|w| w.set.primary()) {
        Some(id) => raise(id),
        None => {
            open_bare_main(false);
        }
    }
}

/// How long a drop waits for its ack.
pub fn drop_ack_timeout() -> Duration {
    Duration::from_millis(DROP_ACK_MS)
}

pub fn kind_of(id: u64) -> Option<WindowKind> {
    with(|w| w.set.get(id).map(|r| r.kind))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    /// The registry is process-wide while each test's window set is its own, so two
    /// tests running together would hand out the same ids to it. One at a time, and
    /// from a clean slate.
    fn fresh() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        with(|w| *w = Wins::new());
        for id in 0..32 {
            registry::remove_window(id);
        }
        guard
    }

    fn tab(id: &str) -> Value {
        json!({"id": id, "kind": "terminal"})
    }

    fn main_window() -> u64 {
        open_bare_main(false).unwrap()
    }

    type Captured = Rc<RefCell<Option<Result<Value, String>>>>;

    /// A reply that records what it was given.
    fn capture() -> (Reply, Captured) {
        let slot = Rc::new(RefCell::new(None));
        let inner = slot.clone();
        (Box::new(move |r| *inner.borrow_mut() = Some(r)), slot)
    }

    #[test]
    fn a_drop_onto_nothing_opens_a_detached_window_and_says_which_tabs_went() {
        let _guard = fresh();
        let from = main_window();
        let (reply, got) = capture();
        drop_out(
            from,
            &json!({"worktreeId": 7, "tabs": [tab("a"), tab("b")], "repoRoot": "/r"}),
            reply,
        );
        let answer = got.borrow().clone().unwrap().unwrap();
        assert_eq!(answer["opened"], json!(true));
        assert_eq!(answer["moved"], json!(false));
        assert_eq!(answer["accepted"], json!(["a", "b"]));
        assert_eq!(count(), 2);
    }

    #[test]
    fn an_invalid_drop_is_refused_before_anything_opens() {
        let _guard = fresh();
        let from = main_window();
        let (reply, got) = capture();
        drop_out(from, &json!({"worktreeId": 7, "tabs": []}), reply);
        let answer = got.borrow().clone().unwrap().unwrap();
        assert_eq!(answer["reason"], json!("invalid"));
        assert_eq!(count(), 1);
    }

    #[test]
    fn the_window_cap_is_reported_to_the_page() {
        let _guard = fresh();
        let from = main_window();
        for _ in 0..7 {
            assert_eq!(new_window(from, &Value::Null)["opened"], json!(true));
        }
        assert_eq!(
            new_window(from, &Value::Null),
            json!({"opened": false, "reason": "cap"})
        );
        assert_eq!(
            detach(from, &json!({"worktreeId": 1, "tabs": [tab("a")]}))["reason"],
            json!("cap")
        );
    }

    #[test]
    fn closing_a_detached_window_hands_its_tabs_back_and_a_quit_does_not() {
        let _guard = fresh();
        let main = main_window();
        let answer = detach(main, &json!({"worktreeId": 7, "tabs": [tab("a")]}));
        assert_eq!(answer["opened"], json!(true));
        let detached = with(|w| w.set.records().last().unwrap().id);

        on_close(detached);
        let adopted = take_adopted(main);
        assert_eq!(adopted[0]["worktreeId"], json!(7));
        assert_eq!(adopted[0]["tabs"][0]["id"], json!("a"));

        // The same again, quitting: nothing is handed on.
        let answer = detach(main, &json!({"worktreeId": 7, "tabs": [tab("b")]}));
        assert_eq!(answer["opened"], json!(true));
        let second = with(|w| w.set.records().last().unwrap().id);
        set_quitting(true);
        on_close(second);
        assert_eq!(take_adopted(main), json!([]));
    }

    #[test]
    fn only_a_nonempty_snapshot_retires_the_seed_a_page_reads() {
        let _guard = fresh();
        let main = main_window();
        detach(main, &json!({"worktreeId": 7, "tabs": [tab("a")]}));
        let detached = with(|w| w.set.records().last().unwrap().id);
        assert!(registry::with_window(detached, |w| w.seed.is_some()).unwrap());

        assert_eq!(
            snapshot(detached, &json!({"worktreeId": 7, "tabs": []})),
            json!(true)
        );
        assert!(registry::with_window(detached, |w| w.seed.is_some()).unwrap());

        snapshot(detached, &json!({"worktreeId": 7, "tabs": [tab("a")]}));
        assert!(registry::with_window(detached, |w| w.seed.is_none()).unwrap());
        // A main window has no snapshot to keep.
        assert_eq!(
            snapshot(main, &json!({"worktreeId": 7, "tabs": [tab("a")]})),
            json!(false)
        );
    }

    #[test]
    fn a_drop_nobody_answers_falls_back_to_the_queue() {
        let _guard = fresh();
        let a = main_window();
        let b = open_main(None, None).unwrap();
        // The drag tracked `b` as the window under the pointer.
        with(|w| {
            w.set.begin_drag(a);
            let over = DragWindow {
                id: b,
                minimized: false,
                visible: true,
                bounds: Bounds::new(0, 0, 100, 100),
                content_bounds: Bounds::new(0, 0, 100, 100),
            };
            w.set.poll(
                veld_desktop_core::window_state::Point { x: 5, y: 5 },
                &[over],
            );
            // `b` shows the worktree, which is what makes it a target.
            w.set.shows(b, Some(7));
        });
        let (reply, got) = capture();
        // No page is loaded in a test, so the shell's own readiness check sends it
        // straight to the queue instead of waiting out the ack.
        drop_out(a, &json!({"worktreeId": 7, "tabs": [tab("a")]}), reply);
        let answer = got.borrow().clone().unwrap().unwrap();
        assert_eq!(answer["moved"], json!(true));
        assert_eq!(take_adopted(b)[0]["tabs"][0]["id"], json!("a"));
    }

    #[test]
    fn a_parked_drop_answers_from_the_ack_and_a_wrong_window_cannot_settle_it() {
        let _guard = fresh();
        let a = main_window();
        let b = open_main(None, None).unwrap();
        let other = open_main(None, None).unwrap();
        let (reply, got) = capture();
        let drop_id = with(|w| {
            let id = w.set.begin_drop(b);
            w.drops.insert(
                id,
                PendingDrop {
                    reply,
                    worktree_id: 7,
                    tabs: vec![tab("a")],
                    target: b,
                },
            );
            id
        });
        let _ = a;
        assert_eq!(
            drop_applied(other, &json!({"dropId": drop_id, "accepted": ["a"]})),
            json!(false)
        );
        assert!(got.borrow().is_none());
        assert_eq!(
            drop_applied(b, &json!({"dropId": drop_id, "accepted": ["a"]})),
            json!(true)
        );
        let answer = got.borrow().clone().unwrap().unwrap();
        assert_eq!(answer["moved"], json!(true));
        assert_eq!(answer["accepted"], json!(["a"]));
    }

    #[test]
    fn an_empty_ack_is_a_refusal_and_a_timeout_takes_the_queue() {
        let _guard = fresh();
        let a = main_window();
        let b = open_main(None, None).unwrap();
        let park = |target: u64| {
            let (reply, got) = capture();
            let id = with(|w| {
                let id = w.set.begin_drop(target);
                w.drops.insert(
                    id,
                    PendingDrop {
                        reply,
                        worktree_id: 7,
                        tabs: vec![tab("t")],
                        target,
                    },
                );
                id
            });
            (id, got)
        };
        let (id, got) = park(b);
        drop_applied(b, &json!({"dropId": id, "accepted": []}));
        assert_eq!(
            got.borrow().clone().unwrap().unwrap()["reason"],
            json!("refused")
        );

        let (id, got) = park(b);
        drop_expired(id);
        assert_eq!(got.borrow().clone().unwrap().unwrap()["moved"], json!(true));
        assert_eq!(take_adopted(b).as_array().unwrap().len(), 1);
        let _ = a;
    }

    #[test]
    fn the_window_set_is_written_throttled_and_never_while_quitting() {
        let _guard = fresh();
        let dir = std::env::temp_dir().join(format!("veld-windows-test-{}", std::process::id()));
        let file = dir.join("windows.json");
        init("main".into(), Some(file.clone()));
        main_window();
        open_main(None, None).unwrap();

        // Armed once, written only when due.
        flush_if_due();
        assert!(!file.exists());
        with(|w| w.persist_due = Some(Instant::now()));
        flush_if_due();
        let raw = std::fs::read_to_string(&file).unwrap();
        assert_eq!(parse_window_list(&raw, "main").len(), 2);

        set_quitting(true);
        touch();
        assert!(with(|w| w.persist_due.is_none()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_restore_reopens_the_stored_set_on_its_slots_and_resolves_origins() {
        let _guard = fresh();
        let dir = std::env::temp_dir().join(format!("veld-restore-test-{}", std::process::id()));
        let file = dir.join("windows.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &file,
            r#"{"main":[
                {"suffix":null,"kind":"main"},
                {"suffix":"w2","kind":"detached","origin":"w3","worktreeId":4},
                {"suffix":"w3","kind":"main"}
            ]}"#,
        )
        .unwrap();
        init("main".into(), Some(file));
        restore(false);
        assert_eq!(count(), 3);
        with(|w| {
            let detached = w
                .set
                .records()
                .iter()
                .find(|r| r.suffix.as_deref() == Some("w2"));
            let origin = w
                .set
                .records()
                .iter()
                .find(|r| r.suffix.as_deref() == Some("w3"));
            assert_eq!(detached.unwrap().origin_id, origin.map(|r| r.id));
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_restore_with_only_detached_windows_still_opens_a_main_one() {
        let _guard = fresh();
        let dir = std::env::temp_dir().join(format!("veld-restore2-test-{}", std::process::id()));
        let file = dir.join("windows.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &file,
            r#"{"main":[{"suffix":null,"kind":"detached","worktreeId":4}]}"#,
        )
        .unwrap();
        init("main".into(), Some(file));
        restore(false);
        assert_eq!(count(), 2);
        assert!(with(|w| w.set.first_main()).is_some());
        let _ = std::fs::remove_dir_all(dir);
    }
}
