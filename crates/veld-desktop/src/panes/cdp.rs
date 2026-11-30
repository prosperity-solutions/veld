//! DevTools-protocol calls on a pane's browser.
//!
//! Electron had `webContents.debugger`; CEF has `send_dev_tools_message`, which
//! takes the JSON of one protocol message and delivers every message (results and
//! events) to an observer registered on the same host. Emulation, screenshots and
//! storage clearing all go through here.
//!
//! **One observer per browser, alive as long as the pane.** The protocol session CEF
//! opens for an observer is what holds an `Emulation.*` override, so dropping the
//! registration drops the override with it.
//!
//! Everything runs on the UI thread (CEF delivers the observer there), so the
//! pending table is a plain thread-local.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use cef::*;
use serde_json::{Value, json};

/// How long a call may go unanswered before its continuation runs as a failure.
/// A reply that never comes (the renderer crashed mid-call) must not leave a
/// page's `capture()` promise, or a session clear, pending for good.
const CALL_TIMEOUT: Duration = Duration::from_secs(8);

/// What a protocol call came back with.
#[derive(Debug, Clone)]
pub struct Reply {
    pub ok: bool,
    /// The `result` object on success; `Null` on failure.
    pub result: Value,
}

impl Reply {
    fn failed() -> Self {
        Self {
            ok: false,
            result: Value::Null,
        }
    }
}

type Continuation = Box<dyn FnOnce(Reply)>;

struct Pending {
    deadline: Instant,
    done: Continuation,
}

thread_local! {
    /// Calls awaiting an answer, by (browser id, message id).
    static PENDING: RefCell<HashMap<(i32, i32), Pending>> = RefCell::new(HashMap::new());
    static NEXT_ID: Cell<i32> = const { Cell::new(1) };
}

fn next_id() -> i32 {
    NEXT_ID.with(|n| {
        let id = n.get();
        n.set(id.wrapping_add(1).max(1));
        id
    })
}

/// Send `method` to `browser`. `done` runs with the answer, or with a failure if
/// the browser refused the message or never answered. Returns whether it was sent.
pub fn send(
    browser: &Browser,
    method: &str,
    params: &Value,
    done: Option<Box<dyn FnOnce(Reply)>>,
) -> bool {
    let Some(host) = browser.host() else {
        if let Some(done) = done {
            done(Reply::failed());
        }
        return false;
    };
    let id = next_id();
    let message = json!({ "id": id, "method": method, "params": params }).to_string();
    let key = (browser.identifier(), id);
    if let Some(done) = done {
        PENDING.with(|p| {
            p.borrow_mut().insert(
                key,
                Pending {
                    deadline: Instant::now() + CALL_TIMEOUT,
                    done,
                },
            )
        });
    }
    let accepted = host.send_dev_tools_message(Some(message.as_bytes())) == 1;
    if !accepted {
        // Refused outright: nothing will ever answer it.
        resolve(key, Reply::failed());
    }
    accepted
}

/// Run the continuation of a call, once.
fn resolve(key: (i32, i32), reply: Reply) {
    let pending = PENDING.with(|p| p.borrow_mut().remove(&key));
    if let Some(pending) = pending {
        (pending.done)(reply);
    }
}

/// Fail every call whose answer is overdue, and every call of a browser that is
/// gone (`browser_id`'s closing). Called from the shell tick.
pub fn sweep() {
    let now = Instant::now();
    let overdue: Vec<(i32, i32)> = PENDING.with(|p| {
        p.borrow()
            .iter()
            .filter(|(_, v)| v.deadline <= now)
            .map(|(k, _)| *k)
            .collect()
    });
    for key in overdue {
        resolve(key, Reply::failed());
    }
}

/// A browser is closing: nothing it was asked will be answered.
pub fn browser_closed(browser_id: i32) {
    let keys: Vec<(i32, i32)> = PENDING.with(|p| {
        p.borrow()
            .keys()
            .filter(|(b, _)| *b == browser_id)
            .copied()
            .collect()
    });
    for key in keys {
        resolve(key, Reply::failed());
    }
}

/// Parse one protocol message and, if it answers a call of ours, run it.
fn deliver(browser_id: i32, message: &[u8]) {
    let Ok(v) = serde_json::from_slice::<Value>(message) else {
        return;
    };
    let Some(id) = v.get("id").and_then(Value::as_i64) else {
        return;
    };
    let reply = match v.get("error") {
        Some(_) => Reply::failed(),
        None => Reply {
            ok: true,
            result: v.get("result").cloned().unwrap_or(Value::Null),
        },
    };
    resolve((browser_id, id as i32), reply);
}

wrap_dev_tools_message_observer! {
    pub struct PaneObserver;

    impl DevToolsMessageObserver {
        fn on_dev_tools_message(
            &self,
            browser: Option<&mut Browser>,
            message: Option<&[u8]>,
        ) -> ::std::os::raw::c_int {
            if let (Some(browser), Some(message)) = (browser, message) {
                deliver(browser.identifier(), message);
            }
            // Not "handled": CEF's own logging of protocol traffic stays as it was.
            0
        }
    }
}

/// Start observing `browser`'s protocol traffic. The registration must be kept for
/// the pane's life: dropping it detaches the session and with it every override.
pub fn observe(browser: &Browser) -> Option<Registration> {
    let mut observer = PaneObserver::new();
    browser
        .host()?
        .add_dev_tools_message_observer(Some(&mut observer))
}
