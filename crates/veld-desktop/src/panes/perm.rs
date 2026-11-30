//! Permissions for pane pages: the policy glue around `veld_desktop_core::permissions`.
//!
//! Everything that *decides* is in the core crate (and tested there); this file is
//! the state it needs (the user's stored answers, the window's project rules, the
//! prompts waiting for the page's UI) and the CEF callbacks it ends in.
//!
//! **Two CEF routes, neither of which is Electron's.** A device request
//! (`getUserMedia`) arrives at `on_request_media_access_permission`; every other
//! prompt-gated permission arrives at `on_show_permission_prompt` (CEF 158 runs
//! Chromium's permission UI through it). What CEF has *no* counterpart for:
//!
//!  - a **synchronous check** (Electron's `setPermissionCheckHandler`, which
//!    answers `navigator.permissions.query` and `enumerateDevices` label access).
//!    Chromium answers those from its own content settings; veld cannot veto them.
//!    The grants that matter are all behind a request that does come through here,
//!    so a page that is denied here is denied the capability, only its `query()`
//!    can read "prompt" where Electron said "denied".
//!  - a **user-gesture flag** on a media request, so `getDisplayMedia` (the
//!    desktop-capture bits) fails **closed** here, always: the core's rule is that
//!    a stored Allow must never become a script-callable screen capture, and
//!    without the flag that cannot be proven.
//!  - the **requesting frame** on a permission prompt, so those are attributed to
//!    the requesting origin with `main_frame: false`. That only matters for an
//!    origin-less request (the clipboard exemption), which is refused.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use cef::*;
use serde_json::{Value, json};
use veld_desktop_core::permissions::{
    Answer, Context, Deletions, DisplayMediaGrant, DisplayMediaRequest, PermissionId, ProjectRule,
    PromptAnswer, PromptTable, Store, Subject, VELD_PERMISSIONS, Verdict, cef_media, decide,
    forget_partition, merge_for_write, origin_key, parse_origin, resolve_display_media,
    revocation_key, sanitize_store, set_answer, set_answer_raw, site_settings,
    subject_for_cef_media_access, subject_for_cef_permission_types, trusted_origin_keys,
};
use veld_desktop_core::validate::{is_permission_rule, partition_for};

/// The project's rules and the origins veld serves, for one window.
#[derive(Default, Clone)]
pub struct Policy {
    pub rules: Vec<ProjectRule>,
    pub trusted: Vec<String>,
}

/// What the page's prompt is holding open.
enum Waiting {
    Media {
        callback: MediaAccessCallback,
        mask: u32,
    },
    Prompt {
        callback: PermissionPromptCallback,
    },
}

struct Pending {
    waiting: Waiting,
    window_id: u64,
    serial: u64,
    ids: Vec<PermissionId>,
    origin_key: String,
    partition: String,
    prompt_id: Option<u64>,
}

#[derive(Default)]
pub struct Permissions {
    store: Store,
    deletions: Deletions,
    path: Option<PathBuf>,
    prompts: PromptTable,
    pending: HashMap<u64, Pending>,
    policies: HashMap<u64, Policy>,
}

/// Monotonic milliseconds, the clock the prompt table is measured on.
fn now_ms() -> u64 {
    super::now_ms() as u64
}

impl Permissions {
    pub fn load(path: PathBuf) -> Self {
        let store = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .map(|v| sanitize_store(&v))
            .unwrap_or_default();
        Self {
            store,
            path: Some(path),
            ..Default::default()
        }
    }

    /// Persist the store, merged with what another instance may have written.
    /// Temp file and rename; a failure keeps the deletions queued for the next write.
    fn save(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let on_disk = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .map(|v| sanitize_store(&v))
            .unwrap_or_default();
        let merged = merge_for_write(&on_disk, &self.store, &self.deletions);
        let Ok(body) = serde_json::to_string_pretty(&merged) else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, body).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
            self.deletions = Deletions::default();
        }
    }
}

/// `setPolicy`: keep only rules the core accepts, and only machine-local trusted origins.
pub fn set_policy(perms: &mut Permissions, window_id: u64, payload: &Value) {
    let ids: Vec<&str> = VELD_PERMISSIONS.iter().map(|id| id.as_str()).collect();
    let rules = payload
        .get("rules")
        .and_then(Value::as_array)
        .map(|rules| {
            rules
                .iter()
                .filter(|r| is_permission_rule(r, &ids))
                .filter_map(|r| serde_json::from_value::<ProjectRule>(r.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let urls: Vec<&str> = payload
        .get("trustedOrigins")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let trusted = trusted_origin_keys(urls);
    perms.policies.insert(window_id, Policy { rules, trusted });
}

/// The decision for `subject` at `origin_url`, in the partition of `profile`.
fn decide_for(
    perms: &Permissions,
    window_id: u64,
    profile: &str,
    origin_url: &str,
    main_frame: bool,
    subject: &Subject,
) -> veld_desktop_core::permissions::Outcome {
    let origin = parse_origin(origin_url);
    let policy = perms.policies.get(&window_id).cloned().unwrap_or_default();
    let partition = partition_for(profile);
    let ctx = Context {
        origin: origin.as_ref(),
        stored: perms.store.get(&partition),
        rules: &policy.rules,
        trusted_origins: &policy.trusted,
        main_frame,
    };
    decide(subject, &ctx)
}

/// What a request resolved to.
enum Resolved {
    Allow,
    Deny,
    Ask(Vec<PermissionId>),
}

fn resolve(
    perms: &Permissions,
    window_id: u64,
    profile: &str,
    origin_url: &str,
    main_frame: bool,
    subject: &Subject,
) -> Resolved {
    let outcome = decide_for(perms, window_id, profile, origin_url, main_frame, subject);
    match outcome.verdict {
        Verdict::Allow => Resolved::Allow,
        Verdict::Deny => {
            eprintln!(
                "[veld] permission {:?} denied: {}",
                outcome.ids.iter().map(|i| i.as_str()).collect::<Vec<_>>(),
                outcome.source.as_str()
            );
            Resolved::Deny
        }
        Verdict::Ask => Resolved::Ask(outcome.ids),
    }
}

/// A device request (`getUserMedia`, `getDisplayMedia`).
pub fn media_request(
    perms: &mut Permissions,
    serial: u64,
    origin: &str,
    main_frame: bool,
    mask: u32,
    callback: MediaAccessCallback,
) {
    let Some((window_id, profile, view_id, pane_url)) = super::pane_facts(serial) else {
        callback.cancel();
        return;
    };
    let desktop = cef_media::DESKTOP_AUDIO_CAPTURE | cef_media::DESKTOP_VIDEO_CAPTURE;
    if mask & desktop != 0 {
        // Fails closed: see the module comment. Run through the core anyway so the
        // rule that refuses it is the core's and not a copy here.
        let policy = perms.policies.get(&window_id).cloned().unwrap_or_default();
        let parsed = parse_origin(origin);
        let partition = partition_for(&profile);
        let ctx = Context {
            origin: parsed.as_ref(),
            stored: perms.store.get(&partition),
            rules: &policy.rules,
            trusted_origins: &policy.trusted,
            main_frame,
        };
        let grant = resolve_display_media(
            &DisplayMediaRequest {
                main_frame,
                user_gesture: false,
                audio_requested: mask & cef_media::DESKTOP_AUDIO_CAPTURE != 0,
            },
            &ctx,
        );
        debug_assert_eq!(grant, DisplayMediaGrant::None);
        callback.cancel();
        return;
    }
    let subject = subject_for_cef_media_access(mask);
    match resolve(perms, window_id, &profile, origin, main_frame, &subject) {
        Resolved::Allow => callback.cont(mask),
        Resolved::Deny => callback.cancel(),
        Resolved::Ask(ids) => open_prompt(
            perms,
            Pending {
                waiting: Waiting::Media { callback, mask },
                window_id,
                serial,
                ids,
                origin_key: parse_origin(origin)
                    .map(|o| origin_key(&o))
                    .unwrap_or_default(),
                partition: partition_for(&profile),
                prompt_id: None,
            },
            window_id,
            &view_id,
            &profile,
            origin,
            main_frame,
            &pane_url,
        ),
    }
}

/// Every other prompt-gated permission.
pub fn permission_prompt(
    perms: &mut Permissions,
    serial: u64,
    prompt_id: u64,
    origin: &str,
    mask: u32,
    callback: PermissionPromptCallback,
) {
    let Some((window_id, profile, view_id, pane_url)) = super::pane_facts(serial) else {
        callback.cont(PermissionRequestResult::DISMISS);
        return;
    };
    let subject = subject_for_cef_permission_types(mask);
    // `main_frame: false`: CEF names no frame on a prompt.
    match resolve(perms, window_id, &profile, origin, false, &subject) {
        Resolved::Allow => callback.cont(PermissionRequestResult::ACCEPT),
        Resolved::Deny => callback.cont(PermissionRequestResult::DENY),
        Resolved::Ask(ids) => open_prompt(
            perms,
            Pending {
                waiting: Waiting::Prompt { callback },
                window_id,
                serial,
                ids,
                origin_key: parse_origin(origin)
                    .map(|o| origin_key(&o))
                    .unwrap_or_default(),
                partition: partition_for(&profile),
                prompt_id: Some(prompt_id),
            },
            window_id,
            &view_id,
            &profile,
            origin,
            false,
            &pane_url,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn open_prompt(
    perms: &mut Permissions,
    pending: Pending,
    window_id: u64,
    view_id: &str,
    profile: &str,
    origin: &str,
    main_frame: bool,
    pane_url: &str,
) {
    // A second prompt for the same pane replaces the first, as one dialog does.
    let stale = perms.prompts.abandon_matching(window_id, Some(view_id));
    for id in stale {
        finish(perms, id, PromptAnswer::Unanswered);
    }
    let request_id = perms.prompts.open(window_id, view_id, now_ms());
    let payload = json!({
        "requestId": request_id,
        "viewId": view_id,
        "profile": profile,
        "permissions": pending.ids.iter().map(|i| i.as_str()).collect::<Vec<_>>(),
        "origin": origin,
        "isMainFrame": main_frame,
        "paneUrl": pane_url,
    });
    perms.pending.insert(request_id, pending);
    super::push_to(window_id, "veld:browser:permission-request", &payload);
}

/// Run the callback of a finished prompt and remember what the user said.
fn finish(perms: &mut Permissions, request_id: u64, answer: PromptAnswer) {
    let Some(p) = perms.pending.remove(&request_id) else {
        return;
    };
    if let Some(remember) = answer.remembered() {
        for id in &p.ids {
            perms.store =
                set_answer_keyed(&perms.store, &p.partition, &p.origin_key, *id, remember);
        }
        perms.save();
    }
    match p.waiting {
        Waiting::Media { callback, mask } => {
            if answer.granted() {
                callback.cont(mask);
            } else {
                callback.cancel();
            }
        }
        Waiting::Prompt { callback } => callback.cont(match answer {
            PromptAnswer::Allow => PermissionRequestResult::ACCEPT,
            PromptAnswer::Deny => PermissionRequestResult::DENY,
            // Nobody answered: not a Block the user chose, so Chromium is told it
            // was dismissed and may ask again.
            PromptAnswer::Unanswered => PermissionRequestResult::DISMISS,
        }),
    }
}

fn set_answer_keyed(
    store: &Store,
    partition: &str,
    origin_key_str: &str,
    id: PermissionId,
    answer: Answer,
) -> Store {
    let origin = parse_origin(origin_key_str);
    set_answer(store, partition, origin.as_ref(), id, Some(answer))
}

/// `permission-reply`. Returns the pane the prompt was for, so the caller can push
/// its refreshed per-site state once the permission table is no longer borrowed.
pub fn reply(
    perms: &mut Permissions,
    window_id: u64,
    request_id: u64,
    verdict: &str,
) -> Option<u64> {
    let answer = perms.prompts.reply(window_id, request_id, verdict)?;
    let serial = perms.pending.get(&request_id).map(|p| p.serial);
    finish(perms, request_id, answer);
    serial
}

/// `permission-abandon`.
pub fn abandon(perms: &mut Permissions, window_id: u64, request_id: u64) {
    if let Some(answer) = perms.prompts.abandon(window_id, request_id) {
        finish(perms, request_id, answer);
    }
}

/// A pane or a whole window is gone: its prompts resolve unanswered.
pub fn abandon_for(perms: &mut Permissions, window_id: u64, view_id: Option<&str>) {
    for id in perms.prompts.abandon_matching(window_id, view_id) {
        finish(perms, id, PromptAnswer::Unanswered);
    }
}

/// Chromium dismissed a prompt itself (the page navigated, the tab went).
pub fn dismissed(perms: &mut Permissions, serial: u64, prompt_id: u64) {
    let hit: Vec<(u64, u64)> = perms
        .pending
        .iter()
        .filter(|(_, p)| p.serial == serial && p.prompt_id == Some(prompt_id))
        .map(|(id, p)| (*id, p.window_id))
        .collect();
    for (request_id, window_id) in hit {
        // Dropped without calling back: Chromium has already closed the prompt, and
        // a second answer would be refused. The table entry still has to go.
        perms.pending.remove(&request_id);
        let _ = perms.prompts.abandon(window_id, request_id);
    }
}

/// Backstop expiry; called from the tick.
pub fn expire(perms: &mut Permissions) {
    for id in perms.prompts.expire_due(now_ms()) {
        finish(perms, id, PromptAnswer::Unanswered);
    }
}

/// `set-permission` from the per-site panel.
pub fn set_permission(
    perms: &mut Permissions,
    partition: &str,
    origin_url: &str,
    permission: &str,
    verdict: &str,
) {
    let origin = parse_origin(origin_url);
    let Some(parsed) = origin.as_ref() else {
        return;
    };
    perms.store = set_answer_raw(
        &perms.store,
        partition,
        origin.as_ref(),
        permission,
        verdict,
    );
    if verdict != "allow" && verdict != "deny" {
        if let Some(id) = PermissionId::parse(permission) {
            perms
                .deletions
                .revoked
                .insert(revocation_key(partition, &origin_key(parsed), id));
        }
    }
    perms.save();
}

/// A profile was signed out: forget what it was allowed, on disk too.
pub fn forget_profile(perms: &mut Permissions, profile: &str) {
    let partition = partition_for(profile);
    perms.store = forget_partition(&perms.store, &partition);
    perms.deletions.cleared.insert(partition);
    perms.save();
}

/// The per-site panel's rows for `origin_url`.
pub fn site_state(perms: &Permissions, window_id: u64, profile: &str, origin_url: &str) -> Value {
    let origin = parse_origin(origin_url);
    let policy = perms.policies.get(&window_id).cloned().unwrap_or_default();
    let partition = partition_for(profile);
    let ctx = Context {
        origin: origin.as_ref(),
        stored: perms.store.get(&partition),
        rules: &policy.rules,
        trusted_origins: &policy.trusted,
        main_frame: true,
    };
    let settings: Vec<Value> = site_settings(&ctx)
        .iter()
        .map(|s| {
            json!({
                "id": s.id.as_str(),
                "verdict": s.verdict.as_str(),
                "source": s.source.as_str(),
            })
        })
        .collect();
    json!({
        "origin": origin.as_ref().map(origin_key),
        "settings": settings,
    })
}

/// Partitions with anything stored, for a test of the profile's reach.
#[allow(dead_code)]
pub fn partitions(perms: &Permissions) -> BTreeSet<String> {
    perms.store.keys().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pushed_policy_keeps_only_rules_the_core_accepts_and_local_trusted_origins() {
        let mut perms = Permissions::default();
        let payload = json!({
            "rules": [
                {"origin": {"scheme": "http", "host": "localhost", "port": 3000}, "allow": ["camera"]},
                // A wildcard over a whole TLD would grant every host under it.
                {"origin": {"scheme": "https", "host": "com", "wildcard": true}, "allow": ["camera"]},
                {"origin": {"scheme": "ftp", "host": "x"}, "allow": []},
            ],
            "trustedOrigins": ["http://localhost:5173/", "https://example.com/"],
        });
        set_policy(&mut perms, 7, &payload);
        let policy = &perms.policies[&7];
        assert_eq!(policy.rules.len(), 1);
        // A public origin is never in the silent-capture set.
        assert_eq!(policy.trusted, vec!["http://localhost:5173".to_owned()]);
    }

    fn camera_row(state: &Value) -> Value {
        state["settings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "camera")
            .unwrap()
            .clone()
    }

    #[test]
    fn the_site_panel_reports_a_config_grant_as_config_and_an_unknown_site_as_none() {
        let mut perms = Permissions::default();
        set_policy(
            &mut perms,
            1,
            &json!({"rules": [
                {"origin": {"scheme": "http", "host": "localhost", "port": 3000}, "allow": ["camera"]},
            ]}),
        );
        let state = site_state(&perms, 1, "default", "http://localhost:3000/app");
        assert_eq!(state["origin"], json!("http://localhost:3000"));
        let camera = camera_row(&state);
        assert_eq!(camera["verdict"], json!("allow"));
        assert_eq!(camera["source"], json!("config"));
        // No origin to attribute a grant to: the panel has no site to show.
        assert!(site_state(&perms, 1, "default", "about:blank")["origin"].is_null());
    }

    #[test]
    fn a_stored_answer_is_per_session_and_a_cleared_session_forgets_it() {
        let mut perms = Permissions::default();
        set_permission(
            &mut perms,
            &partition_for("work"),
            "http://localhost:3000",
            "camera",
            "deny",
        );
        let verdict = |perms: &Permissions, profile: &str| {
            camera_row(&site_state(perms, 1, profile, "http://localhost:3000/"))["verdict"].clone()
        };
        assert_eq!(verdict(&perms, "work"), json!("deny"));
        assert_eq!(verdict(&perms, "default"), json!("ask"));
        forget_profile(&mut perms, "work");
        assert_eq!(verdict(&perms, "work"), json!("ask"));
    }
}
