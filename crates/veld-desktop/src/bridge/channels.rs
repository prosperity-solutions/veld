//! The channel table: every `window.veldDesktop` channel the Electron preload
//! has, and what this shell answers on each.
//!
//! **Implemented** channels do real work. **Stubbed** channels are listed with
//! their exact name and the answer an older shell's absence would have led the
//! page to, so a page that calls one gets a degraded feature rather than a
//! `TypeError` or an unhandled rejection. That is deliberate and documented per
//! channel below; the rest of the window and app channels replace their stub
//! with `Dispatch::register` and nothing else changes.
//!
//! The `veld:browser:*` channels are not here at all. `veldDesktop.browser` is
//! not exposed (see `bridge.js`), so nothing calls them, and listing them would
//! hand a page capabilities the shell does not have.

use serde_json::{Value, json};
use veld_desktop_core::validate::{safe_repo_root, safe_title, safe_worktree_id};
use veld_desktop_core::window_state::{WindowKind, can_open_another};

use super::Dispatch;
use crate::commands::{self, Command};
use crate::registry;

/// Register a channel that resolves to a fixed answer. The answer is the whole
/// documentation of the stub, so it sits at the call site next to its reason.
fn stub(d: &mut Dispatch, channel: &'static str, answer: Value) {
    d.register(channel, move |_| Ok(answer.clone()));
}

/// The table this shell serves.
pub fn default_dispatch() -> Dispatch {
    let mut d = Dispatch::new();

    // --- Synchronous reads (`sendSync`) -------------------------------------
    //
    // Served by the XHR transport only: in Electron these were `ipcMain.on`
    // channels, which an `invoke` cannot reach either.

    // The seed is read on every load of this window and never retired by a read;
    // the page's first *snapshot* is what retires it (`veld:window:snapshot`,
    // stubbed below, owned by the window-transfer work).
    d.register_sync("seed", |c| {
        registry::with_window(c.window_id, |w| match &w.seed {
            Some(s) => Value::String(s.clone()),
            None => Value::Null,
        })
    });
    d.register_sync("fullscreen", |c| {
        registry::with_window(c.window_id, |w| Value::Bool(w.fullscreen))
    });
    d.register_sync("zoom", |c| {
        registry::with_window(c.window_id, |w| json!(w.zoom))
    });
    // The paths of the files in the last OS drag over this browser, for
    // `pathForFile`. Not a preload channel (Electron answered `pathForFile`
    // in-process), the transport for the one thing CEF does not give a renderer.
    d.register_sync("dragged-paths", |c| {
        Some(json!(registry::dragged_paths(c.browser_id)))
    });

    // --- Window: implemented ------------------------------------------------

    // Open another full window. `⌘N` sends nothing (the new window falls back to
    // the app-wide last selection); the rail's "Open in a new window" sends the
    // worktree that was right-clicked. A window past the cap is refused with a
    // reason the page can show.
    d.register("veld:window:new", |call| {
        if !can_open_another(registry::window_count()) {
            return Ok(json!({"opened": false, "reason": "cap"}));
        }
        commands::send(Command::NewWindow {
            repo_root: call.payload.get("repoRoot").and_then(safe_repo_root),
            worktree_id: call.payload.get("worktreeId").and_then(safe_worktree_id),
        });
        Ok(json!({"opened": true, "reason": null}))
    });

    // Bring this window to the front. Deliberately not gated on which window
    // asks: the page asking is the page the daemon told to raise itself, and a
    // window raising itself is not a capability worth defending.
    d.register("veld:window:focus-self", |call| {
        let exists = registry::with_window(call.window_id, |_| ()).is_some();
        if exists {
            commands::send(Command::FocusWindow {
                window_id: call.window_id,
            });
        }
        Ok(Value::Bool(exists))
    });

    // A detached window's title bar: the active tab, since there is no top bar in
    // one to say what it holds. A main window is titled by the app, so for one
    // this is `false`, whatever the page says.
    d.register("veld:window:set-title", |call| {
        let detached = registry::with_window(call.window_id, |w| w.kind == WindowKind::Detached);
        if detached != Some(true) {
            return Ok(Value::Bool(false));
        }
        let title = call
            .payload
            .get("title")
            .and_then(safe_title)
            .unwrap_or_else(|| "Veld".to_owned());
        commands::send(Command::SetTitle {
            window_id: call.window_id,
            title,
        });
        Ok(Value::Bool(true))
    });

    // Close the calling window. Two callers: a detached window whose last tab was
    // closed, and ⌘W in any window with no tab left. Pinned to the caller's own
    // window by construction (the id comes from the registry), so it is never a
    // way to close somebody else's.
    d.register("veld:window:close", |call| {
        let exists = registry::with_window(call.window_id, |_| ()).is_some();
        if exists {
            commands::send(Command::CloseWindow {
                window_id: call.window_id,
            });
        }
        Ok(Value::Bool(exists))
    });

    // --- App ------------------------------------------------------------------

    // A nudge with no value; the daemon owns the settings document. The hook the
    // settings poll (tray, dock badge, update schedule) attaches to; for now it
    // only has to succeed, which is also what a shell that converges on its next
    // poll anyway would do.
    d.register("veld:app:settings-changed", |_| {
        commands::send(Command::SettingsChanged);
        Ok(Value::Null)
    });

    // --- Window: stubbed for the window-state work ----------------------------
    //
    // Each answer is what makes /ide behave as it does against a shell that
    // predates the channel (the page feature-detects, or tolerates the answer).

    // Reporting which worktree the window shows feeds drop routing, which needs a
    // second window to matter. `false` is "not registered", and the page does
    // nothing different on it.
    stub(&mut d, "veld:window:shows", json!(false));
    // Legacy bundles only (worktree ownership is the daemon's for a current one).
    // With the single window this shell opens today nothing can hold a worktree
    // elsewhere, so granting is the honest answer; the arbitration over several
    // windows comes with the window registry.
    stub(&mut d, "veld:window:legacy-claim", json!({"ok": true}));
    stub(&mut d, "veld:window:legacy-elsewhere", json!([]));
    // Tab drags: no cross-window carrying yet, so a drag never starts one. Both
    // answer `false`, which the page reads as "the shell did not take part" and
    // keeps its own in-window drag.
    stub(&mut d, "veld:window:drag-begin", json!(false));
    stub(&mut d, "veld:window:drag-end", json!(false));
    // No listener bookkeeping without drop routing.
    stub(&mut d, "veld:window:drops-ready", json!(false));
    stub(&mut d, "veld:window:drop-applied", json!(false));
    // A tab released outside the window. `moved:false, opened:false` is the
    // refusal the page already handles ("The desktop shell refused the
    // request"): the tab stays where it is, which is the safe direction.
    stub(
        &mut d,
        "veld:window:drop-out",
        json!({"moved": false, "opened": false, "reason": "unsupported"}),
    );
    // Detach refuses, so the page leaves the tabs in its own layout rather than
    // dropping them on the floor (it removes them only after an `opened:true`).
    stub(
        &mut d,
        "veld:window:detach",
        json!({"opened": false, "reason": "unsupported", "accepted": []}),
    );
    // Only a detached window reports a snapshot, and none can exist yet.
    stub(&mut d, "veld:window:snapshot", json!(false));
    // The strip report feeds cross-window cycling; with nothing retained the
    // page falls back to cycling its own tabs, as it does in a browser tab.
    stub(&mut d, "veld:window:tabs", json!(false));
    stub(&mut d, "veld:window:cycle-tab", Value::Null);
    // An empty hand-back queue.
    stub(&mut d, "veld:window:take-adopted", json!([]));

    // --- App: stubbed for the app-surfaces work -------------------------------

    // No native notification or dock badge yet: `false` is "not shown", which the
    // page already handles for a shell without notification support.
    stub(&mut d, "veld:app:notify", json!(false));
    stub(&mut d, "veld:app:set-badge", json!(false));

    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::Call;
    use crate::bridge::SyncCall;
    use crate::registry::WindowShared;

    /// Every `ipcRenderer.invoke("…")` in preload.js outside `veld:browser:`, which
    /// is the list this table has to cover.
    const PRELOAD_INVOKES: &[&str] = &[
        "veld:window:new",
        "veld:window:shows",
        "veld:window:legacy-claim",
        "veld:window:legacy-elsewhere",
        "veld:window:focus-self",
        "veld:window:drag-begin",
        "veld:window:drag-end",
        "veld:window:drops-ready",
        "veld:window:drop-applied",
        "veld:window:drop-out",
        "veld:window:detach",
        "veld:window:snapshot",
        "veld:window:tabs",
        "veld:window:cycle-tab",
        "veld:window:set-title",
        "veld:window:close",
        "veld:window:take-adopted",
        "veld:app:notify",
        "veld:app:settings-changed",
        "veld:app:set-badge",
    ];

    #[test]
    fn every_preload_channel_is_in_the_table() {
        let d = default_dispatch();
        let have = d.channels();
        for name in PRELOAD_INVOKES {
            assert!(have.contains(name), "missing {name}");
        }
        assert_eq!(
            have.len(),
            PRELOAD_INVOKES.len(),
            "unexpected extra channel: {have:?}"
        );
        assert!(have.iter().all(|c| !c.starts_with("veld:browser:")));
    }

    #[test]
    fn bridge_js_invokes_exactly_the_channels_the_table_has() {
        // The page side and the table drift apart silently otherwise: a typo in
        // one is a channel the other never hears of.
        let js = include_str!("../bridge.js");
        let mut invoked: Vec<&str> = js
            .split("invoke(\"")
            .skip(1)
            .map(|rest| &rest[..rest.find('"').unwrap()])
            .collect();
        invoked.sort_unstable();
        invoked.dedup();
        assert_eq!(invoked, default_dispatch().channels());
    }

    fn with_window(kind: WindowKind, id: u64, f: impl FnOnce()) {
        registry::add_window(
            id,
            WindowShared {
                kind,
                seed: Some("{\"seed\":1}".into()),
                fullscreen: true,
                zoom: 1.5,
            },
        );
        f();
        registry::remove_window(id);
    }

    #[test]
    fn sync_reads_answer_from_the_windows_current_state() {
        let d = default_dispatch();
        with_window(WindowKind::Main, 2_000_001, || {
            let c = SyncCall {
                window_id: 2_000_001,
                browser_id: -1,
            };
            assert_eq!(d.sync_value("seed", &c), Some(json!("{\"seed\":1}")));
            assert_eq!(d.sync_value("fullscreen", &c), Some(json!(true)));
            assert_eq!(d.sync_value("zoom", &c), Some(json!(1.5)));
            assert_eq!(d.sync_value("nonsense", &c), None);
        });
        // A window that is gone has nothing to say, which the transport turns into
        // the daemon's ordinary 404.
        let gone = SyncCall {
            window_id: 2_000_002,
            browser_id: -1,
        };
        assert_eq!(d.sync_value("zoom", &gone), None);
    }

    #[test]
    fn a_main_window_cannot_be_retitled_by_its_page() {
        let d = default_dispatch();
        with_window(WindowKind::Main, 2_000_003, || {
            let p = json!({"title": "pwned"});
            let call = Call {
                window_id: 2_000_003,
                payload: &p,
            };
            assert_eq!(
                d.invoke("veld:window:set-title", &call),
                Some(Ok(json!(false)))
            );
        });
    }

    #[test]
    fn stubs_answer_what_an_older_shell_would_have_led_the_page_to() {
        let d = default_dispatch();
        let p = Value::Null;
        let call = Call {
            window_id: 1,
            payload: &p,
        };
        let get = |c: &str| d.invoke(c, &call).unwrap().unwrap();
        assert_eq!(get("veld:window:detach")["opened"], json!(false));
        assert_eq!(get("veld:window:drop-out")["moved"], json!(false));
        assert_eq!(get("veld:window:cycle-tab"), Value::Null);
        assert_eq!(get("veld:window:take-adopted"), json!([]));
    }
}
