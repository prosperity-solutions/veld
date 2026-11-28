//! Driving CEF's message loop from GPUI's.
//!
//! The app has two event loops that both want the main thread: AppKit's (GPUI)
//! and Chromium's. CEF's `external_message_pump` mode resolves it: CEF asks the
//! embedder to call `do_message_loop_work()` "soon" (`on_schedule_message_pump_work`,
//! from any thread, with a delay), and the embedder does so from its own loop.
//! Here that is a task on GPUI's foreground executor.
//!
//! Two sources feed it, because either alone is not enough:
//!  - the requests CEF makes, honoured with their delay, where **a newer delayed
//!    request supersedes older ones** (the contract of the API: the latest
//!    schedule is the only one that matters);
//!  - a ~30 Hz fallback tick, because a request can be lost across the
//!    threads it travels through and a browser that stops being pumped looks
//!    exactly like a frozen app.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::App;

/// Written by `on_schedule_message_pump_work` (any thread), drained on GPUI's
/// foreground executor.
static PUMP_TX: OnceLock<UnboundedSender<i64>> = OnceLock::new();

/// Set once `cef::shutdown()` has run: after it, `do_message_loop_work` is a
/// crash, and a tick that is already scheduled must not make it.
static SHUT_DOWN: AtomicBool = AtomicBool::new(false);

/// The fallback tick: ~30 Hz.
const TICK: Duration = Duration::from_millis(33);

/// Create the queue. Must happen before `cef::initialize`: CEF may ask for work
/// from any thread before GPUI's executor is running, and the requests wait here.
pub fn install() -> UnboundedReceiver<i64> {
    let (tx, rx) = unbounded();
    let _ = PUMP_TX.set(tx);
    rx
}

/// `on_schedule_message_pump_work`.
pub fn schedule(delay_ms: i64) {
    if let Some(tx) = PUMP_TX.get() {
        let _ = tx.unbounded_send(delay_ms);
    }
}

/// Run one slice of CEF's loop.
pub fn pump() {
    if !SHUT_DOWN.load(Ordering::SeqCst) {
        cef::do_message_loop_work();
    }
}

/// Record that CEF is gone. Called right after `cef::shutdown()`.
pub fn mark_shut_down() {
    SHUT_DOWN.store(true, Ordering::SeqCst);
}

/// Start both pump tasks on GPUI's executor.
pub fn start(cx: &mut App, mut requests: UnboundedReceiver<i64>) {
    cx.spawn(async move |cx| {
        let mut generation = 0u64;
        let latest = Rc::new(Cell::new(0u64));
        while let Some(delay) = requests.next().await {
            if delay <= 0 {
                pump();
                continue;
            }
            generation += 1;
            latest.set(generation);
            let (mine, latest) = (generation, latest.clone());
            let background = cx.background_executor().clone();
            cx.foreground_executor()
                .spawn(async move {
                    background.timer(Duration::from_millis(delay as u64)).await;
                    if latest.get() == mine {
                        pump();
                    }
                })
                .detach();
        }
    })
    .detach();

    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(TICK).await;
            pump();
        }
    })
    .detach();
}
