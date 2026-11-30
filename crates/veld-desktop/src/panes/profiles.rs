//! Session profiles: one persistent `RequestContext` per name, and what "clear this
//! session" has to do to empty one.
//!
//! A profile is a cookie jar the page names (`persist:veld-browser-<profile>` in
//! Electron). CEF's equivalent is a `RequestContext` with its own `cache_path`,
//! which must sit under the process's `root_cache_path`; that is where the jar
//! survives a restart.
//!
//! **Clearing is a job, not a call.** Electron had `session.clearStorageData()`;
//! CEF has no such call for DOM storage. Cookies and the HTTP cache have their own
//! managers, and everything else (local storage, IndexedDB, service workers, cache
//! storage) goes through the DevTools `Storage` domain, one origin at a time, which
//! needs a live browser *in that profile* to carry the message. So a job may first
//! have to create a hidden carrier pane. Each step reports through a callback that
//! only sets a flag; [`tick`] advances the job, which keeps every step on one
//! thread with no re-entrancy into the pane table.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use cef::*;
use serde_json::{Value, json};
use veld_desktop_core::browser_pane::{OriginLog, http_origin_of, profile_dir_name};

use super::cdp;
use crate::bridge::Reply;

/// A clear that has not finished in this long is reported as failed: an unanswered
/// step (a renderer that died mid-clear) must not leave the menu item spinning.
const JOB_TIMEOUT: Duration = Duration::from_secs(25);

struct Profiles {
    root: Option<PathBuf>,
    contexts: HashMap<String, RequestContext>,
    origins: OriginLog,
}

thread_local! {
    static PROFILES: RefCell<Profiles> = RefCell::new(Profiles {
        root: None,
        contexts: HashMap::new(),
        origins: OriginLog::default(),
    });
    static JOBS: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
}

/// Where the origin log lives under the data root.
fn log_path(root: &std::path::Path) -> PathBuf {
    root.join("pane-origins.json")
}

/// Set the data root and read the origin log a previous run left.
pub fn init(root: PathBuf) {
    let origins = std::fs::read_to_string(log_path(&root))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .map(|v| OriginLog::from_json(&v))
        .unwrap_or_default();
    PROFILES.with(|p| {
        let mut p = p.borrow_mut();
        p.root = Some(root);
        p.origins = origins;
    });
}

/// Write the origin log: temp file and rename, so a crash leaves the old log, not a
/// torn one. Failure is only a clear that may miss an old origin later.
fn save_log() {
    let (path, body) = PROFILES.with(|p| {
        let p = p.borrow();
        (
            p.root.as_ref().map(|r| log_path(r)),
            p.origins.to_json().to_string(),
        )
    });
    let Some(path) = path else { return };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Note that `profile` loaded a page from `url`'s origin.
pub fn record_origin(profile: &str, url: &str) {
    let Some(origin) = http_origin_of(url) else {
        return;
    };
    let changed = PROFILES.with(|p| p.borrow_mut().origins.record(profile, &origin));
    if changed {
        save_log();
    }
}

/// The persistent context of `profile`, created on first use.
pub fn context_for(profile: &str) -> Option<RequestContext> {
    if let Some(ctx) = PROFILES.with(|p| p.borrow().contexts.get(profile).cloned()) {
        return Some(ctx);
    }
    let root = PROFILES.with(|p| p.borrow().root.clone())?;
    let dir = root.join("Partitions").join(profile_dir_name(profile));
    let settings = RequestContextSettings {
        cache_path: dir.to_string_lossy().as_ref().into(),
        // A session cookie that survives a restart is what a "stay signed in" pane
        // expects of a persistent jar.
        persist_session_cookies: 1,
        ..Default::default()
    };
    let ctx = request_context_create_context(Some(&settings), None)?;
    PROFILES.with(|p| {
        p.borrow_mut()
            .contexts
            .insert(profile.to_owned(), ctx.clone())
    });
    Some(ctx)
}

// ---------------------------------------------------------------------------
// Clearing a session
// ---------------------------------------------------------------------------

wrap_completion_callback! {
    struct Flag {
        done: Rc<Cell<bool>>,
    }

    impl CompletionCallback {
        fn on_complete(&self) {
            self.done.set(true);
        }
    }
}

wrap_delete_cookies_callback! {
    struct CookieFlag {
        done: Rc<Cell<bool>>,
    }

    impl DeleteCookiesCallback {
        fn on_complete(&self, _num_deleted: i32) {
            self.done.set(true);
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Stage {
    /// Waiting for a browser of the profile to carry protocol messages.
    Carrier,
    Cookies,
    Origins,
    Cache,
    Finish,
}

struct Job {
    window_id: u64,
    profile: String,
    stage: Stage,
    started: Instant,
    /// The hidden pane created for this job, if the profile had none open.
    carrier: Option<u64>,
    /// Whichever step is in flight reports here.
    step_done: Rc<Cell<bool>>,
    /// Origins still to clear, and how many protocol answers are outstanding.
    pending_origins: Rc<Cell<usize>>,
    /// Every step succeeded so far.
    ok: Rc<Cell<bool>>,
    reply: Option<Reply>,
}

/// Start clearing `profile` for the page of `window_id`; `reply` gets `true` only
/// once the jar is empty.
pub fn clear_session(window_id: u64, profile: &str, reply: Reply) {
    let carrier = if super::browser_of_profile(profile).is_some() {
        None
    } else {
        super::create_carrier(window_id, profile)
    };
    if carrier.is_none() && super::browser_of_profile(profile).is_none() {
        // No pane and none could be made: nothing can carry the storage clear.
        reply(Ok(Value::Bool(false)));
        return;
    }
    JOBS.with(|j| {
        j.borrow_mut().push(Job {
            window_id,
            profile: profile.to_owned(),
            stage: Stage::Carrier,
            started: Instant::now(),
            carrier,
            step_done: Rc::new(Cell::new(false)),
            pending_origins: Rc::new(Cell::new(0)),
            ok: Rc::new(Cell::new(true)),
            reply: Some(reply),
        })
    });
}

/// Advance every job one step. Called from the shell tick.
pub fn tick() {
    // Taken out so a step may create or dispose panes (which can queue more work)
    // without a borrow held across it.
    let mut jobs = JOBS.with(|j| std::mem::take(&mut *j.borrow_mut()));
    for job in &mut jobs {
        step(job);
    }
    jobs.retain(|j| j.reply.is_some());
    JOBS.with(|j| {
        let mut now = j.borrow_mut();
        jobs.append(&mut now);
        *now = jobs;
    });
}

fn fail(job: &mut Job) {
    job.ok.set(false);
    job.stage = Stage::Finish;
    job.step_done.set(true);
}

fn step(job: &mut Job) {
    if job.started.elapsed() > JOB_TIMEOUT && job.stage != Stage::Finish {
        fail(job);
    }
    match job.stage {
        Stage::Carrier => {
            if super::browser_of_profile(&job.profile).is_some() {
                job.stage = Stage::Cookies;
                job.step_done.set(false);
                start_cookies(job);
            }
        }
        Stage::Cookies => {
            if job.step_done.get() {
                job.stage = Stage::Origins;
                start_origins(job);
            }
        }
        Stage::Origins => {
            if job.pending_origins.get() == 0 {
                job.stage = Stage::Cache;
                job.step_done.set(false);
                start_cache(job);
            }
        }
        Stage::Cache => {
            if job.step_done.get() {
                job.stage = Stage::Finish;
            }
        }
        Stage::Finish => finish(job),
    }
}

fn start_cookies(job: &mut Job) {
    let Some(ctx) = context_for(&job.profile) else {
        return fail(job);
    };
    let mut cb = CookieFlag::new(job.step_done.clone());
    let manager = ctx.cookie_manager(None::<&mut CompletionCallback>);
    // An empty URL and name is "every cookie".
    let sent = manager.is_some_and(|m| m.delete_cookies(None, None, Some(&mut cb)) == 1);
    if !sent {
        fail(job);
    }
}

fn start_origins(job: &mut Job) {
    let Some(browser) = super::browser_of_profile(&job.profile) else {
        return fail(job);
    };
    // Every origin the profile ever loaded, plus whatever its panes show now (a
    // page can be open that the log has not seen written yet).
    let mut origins: Vec<String> =
        PROFILES.with(|p| p.borrow().origins.origins(&job.profile).to_vec());
    for url in super::urls_of_profile(&job.profile) {
        if let Some(o) = http_origin_of(&url)
            && !origins.contains(&o)
        {
            origins.push(o);
        }
    }
    job.pending_origins.set(origins.len());
    for origin in origins {
        let pending = job.pending_origins.clone();
        let ok = job.ok.clone();
        let sent = cdp::send(
            &browser,
            "Storage.clearDataForOrigin",
            &json!({ "origin": origin, "storageTypes": "all" }),
            Some(Box::new(move |reply| {
                if !reply.ok {
                    ok.set(false);
                }
                pending.set(pending.get().saturating_sub(1));
            })),
        );
        // A refused send already ran its continuation as a failure.
        let _ = sent;
    }
}

fn start_cache(job: &mut Job) {
    let Some(ctx) = context_for(&job.profile) else {
        return fail(job);
    };
    // Not awaited: the cache is not the session's identity, and the flush below is
    // what the job waits for.
    let mut cb = Flag::new(Rc::new(Cell::new(false)));
    ctx.clear_http_cache(Some(&mut cb));
    // Flushing makes the cookie deletion durable, so a quit right after the clear
    // does not bring the jar back.
    let manager = ctx.cookie_manager(None::<&mut CompletionCallback>);
    let mut flush = Flag::new(job.step_done.clone());
    if !manager.is_some_and(|m| m.flush_store(Some(&mut flush)) == 1) {
        job.step_done.set(true);
    }
}

fn finish(job: &mut Job) {
    let ok = job.ok.get();
    if ok {
        // The jar is empty: what the profile remembered about it goes too.
        PROFILES.with(|p| p.borrow_mut().origins.forget(&job.profile));
        save_log();
        super::forget_profile_permissions(&job.profile);
    }
    // Reload while the carrier is still here, then let it go.
    super::reload_profile(&job.profile);
    if let Some(serial) = job.carrier.take() {
        super::dispose_serial(serial);
    }
    if let Some(reply) = job.reply.take() {
        reply(Ok(Value::Bool(ok)));
    }
    let _ = job.window_id;
}
