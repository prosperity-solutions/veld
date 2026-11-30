//! The channel table: every `window.veldDesktop` channel the Electron preload
//! has, and what this shell answers on each.
//!
//! Every channel is implemented: the window ones in `windows`, the app ones in
//! `app`. This file is only the table, and each handler is a line that names the
//! caller's window and hands the payload on. The caller's window comes from the
//! registry, never from the payload: a page does not get to name one.
//!
//! The `veld:browser:*` channels are the embedded browser panes (`panes`). They go
//! through the same authorisation as every other channel (the sender must be the
//! window's registered `/ide` browser, main frame, daemon origin), and the pane a
//! payload names is looked up *within the sender's window*, so a page cannot reach
//! another window's panes by naming their ids.

use serde_json::{Value, json};
use veld_desktop_core::validate::safe_title;
use veld_desktop_core::window_state::WindowKind;

use super::Dispatch;
use crate::commands::{self, Command};
use crate::{app, panes, registry, windows};

/// The table this shell serves.
pub fn default_dispatch() -> Dispatch {
    let mut d = Dispatch::new();

    // --- Synchronous reads (`sendSync`) -------------------------------------
    //
    // Served by the XHR transport only: in Electron these were `ipcMain.on`
    // channels, which an `invoke` cannot reach either.

    // The seed is read on every load of this window and never retired by a read;
    // the page's first non-empty *snapshot* is what retires it
    // (`veld:window:snapshot`).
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

    // --- Window --------------------------------------------------------------

    // Open another full window. `⌘N` sends nothing (the new window falls back to
    // the app-wide last selection); the rail's "Open in a new window" sends the
    // worktree that was right-clicked. A window past the cap is refused with a
    // reason the page can show.
    d.register("veld:window:new", |c| {
        Ok(windows::new_window(c.window_id, c.payload))
    });

    // Reporting which worktree the window shows feeds drop routing.
    d.register("veld:window:shows", |c| {
        Ok(windows::shows(c.window_id, c.payload))
    });
    // Legacy bundles only (worktree ownership is the daemon's for a current one).
    d.register("veld:window:legacy-claim", |c| {
        Ok(windows::legacy_claim(c.window_id, c.payload))
    });
    d.register("veld:window:legacy-elsewhere", |c| {
        Ok(windows::legacy_elsewhere(c.window_id))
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

    // Tab drags: every window freezes its views and the cursor is carried to
    // whichever one it is over, until it ends.
    d.register("veld:window:drag-begin", |c| {
        Ok(windows::drag_begin(c.window_id))
    });
    d.register("veld:window:drag-end", |c| {
        Ok(windows::drag_end(c.window_id))
    });
    d.register("veld:window:drops-ready", |c| {
        Ok(windows::drops_ready(c.window_id, c.payload))
    });
    d.register("veld:window:drop-applied", |c| {
        Ok(windows::drop_applied(c.window_id, c.payload))
    });
    // A tab released outside its window. Answered when the receiving window has
    // said what it placed, so it cannot be a plain handler.
    d.register_async("veld:window:drop-out", |c, reply| {
        windows::drop_out(c.window_id, c.payload, reply);
    });
    d.register("veld:window:detach", |c| {
        Ok(windows::detach(c.window_id, c.payload))
    });
    d.register("veld:window:snapshot", |c| {
        Ok(windows::snapshot(c.window_id, c.payload))
    });
    d.register("veld:window:tabs", |c| {
        Ok(windows::tabs(c.window_id, c.payload))
    });
    d.register("veld:window:cycle-tab", |c| {
        Ok(windows::cycle_tab(c.window_id, c.payload))
    });
    d.register("veld:window:take-adopted", |c| {
        Ok(windows::take_adopted(c.window_id))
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

    // --- App -------------------------------------------------------------------

    // A nudge with no value; the daemon owns the settings document, so this
    // re-reads it rather than taking the page's word for what it says.
    d.register("veld:app:settings-changed", |_| {
        app::settings_changed();
        commands::send(Command::SettingsChanged);
        Ok(Value::Null)
    });
    d.register("veld:app:notify", |c| {
        Ok(Value::Bool(app::notify(c.window_id, c.payload)))
    });
    d.register("veld:app:set-badge", |c| {
        Ok(Value::Bool(app::set_badge(c.window_id, c.payload)))
    });

    // --- Browser panes -------------------------------------------------------

    d.register("veld:browser:reset", |c| Ok(panes::reset(c.window_id)));
    d.register("veld:browser:create", |c| {
        panes::create(c.window_id, c.payload)
    });
    d.register("veld:browser:bounds", |c| {
        Ok(panes::set_bounds(c.window_id, c.payload))
    });
    d.register("veld:browser:visible", |c| {
        Ok(panes::set_visible(c.window_id, c.payload))
    });
    d.register("veld:browser:navigate", |c| {
        panes::navigate(c.window_id, c.payload)
    });
    d.register("veld:browser:command", |c| {
        Ok(panes::command(c.window_id, c.payload))
    });
    d.register("veld:browser:emulate", |c| {
        Ok(panes::emulate(c.window_id, c.payload))
    });
    d.register("veld:browser:media", |c| {
        Ok(panes::set_media(c.window_id, c.payload))
    });
    d.register("veld:browser:background", |c| {
        Ok(panes::set_background(c.window_id, c.payload))
    });
    d.register("veld:browser:zoom", |c| {
        Ok(panes::set_zoom(c.window_id, c.payload))
    });
    d.register("veld:browser:devtools", |c| {
        Ok(panes::dev_tools(c.window_id, c.payload))
    });
    d.register("veld:browser:drag", |c| {
        Ok(panes::drag(c.window_id, c.payload))
    });
    d.register("veld:browser:destroy", |c| {
        Ok(panes::destroy(c.window_id, c.payload))
    });
    // Answered when the session is empty, not when the clear was accepted.
    d.register_async("veld:browser:clear-session", |c, reply| {
        panes::clear_session(c.window_id, c.payload, reply);
    });
    d.register_async("veld:browser:capture", |c, reply| {
        panes::capture(c.window_id, c.payload, reply);
    });
    d.register("veld:browser:find", |c| {
        Ok(panes::find(c.window_id, c.payload))
    });
    d.register("veld:browser:policy", |c| {
        Ok(panes::set_policy(c.window_id, c.payload))
    });
    d.register("veld:browser:permission-reply", |c| {
        Ok(panes::permission_reply(c.window_id, c.payload))
    });
    d.register("veld:browser:permission-abandon", |c| {
        Ok(panes::permission_abandon(c.window_id, c.payload))
    });
    d.register("veld:browser:permissions", |c| {
        Ok(panes::permissions(c.window_id, c.payload))
    });
    d.register("veld:browser:set-permission", |c| {
        Ok(panes::set_permission(c.window_id, c.payload))
    });

    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::Call;
    use crate::bridge::SyncCall;
    use crate::registry::WindowShared;

    /// Every `ipcRenderer.invoke("…")` in preload.js, which is the list this table
    /// has to cover.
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
        "veld:browser:reset",
        "veld:browser:create",
        "veld:browser:bounds",
        "veld:browser:visible",
        "veld:browser:navigate",
        "veld:browser:command",
        "veld:browser:emulate",
        "veld:browser:media",
        "veld:browser:background",
        "veld:browser:zoom",
        "veld:browser:devtools",
        "veld:browser:drag",
        "veld:browser:destroy",
        "veld:browser:clear-session",
        "veld:browser:capture",
        "veld:browser:find",
        "veld:browser:policy",
        "veld:browser:permission-reply",
        "veld:browser:permission-abandon",
        "veld:browser:permissions",
        "veld:browser:set-permission",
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
    fn a_window_the_shell_does_not_know_gets_the_refusal_each_handler_documents() {
        let d = default_dispatch();
        let p = json!({"worktreeId": 1, "tabs": [{"id": "a", "kind": "terminal"}]});
        let call = Call {
            window_id: 2_000_099,
            payload: &p,
        };
        let get = |c: &str| d.invoke(c, &call).unwrap().unwrap();
        assert_eq!(get("veld:window:new")["reason"], json!("no-window"));
        assert_eq!(get("veld:window:detach")["reason"], json!("no-window"));
        assert_eq!(get("veld:window:shows"), json!(false));
        assert_eq!(get("veld:window:drag-begin"), json!(false));
        assert_eq!(get("veld:window:snapshot"), json!(false));
        assert_eq!(get("veld:window:cycle-tab"), Value::Null);
        assert_eq!(get("veld:window:take-adopted"), json!([]));
        assert_eq!(get("veld:app:notify"), json!(false));
        assert_eq!(get("veld:app:set-badge"), json!(false));
    }

    #[test]
    fn drop_out_answers_only_through_the_deferred_path() {
        let d = default_dispatch();
        let p = Value::Null;
        let call = Call {
            window_id: 2_000_098,
            payload: &p,
        };
        // Not callable as a plain handler: nothing could answer for it.
        assert!(d.invoke("veld:window:drop-out", &call).is_none());
        let answered = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot = answered.clone();
        let ok = d.invoke_async(
            "veld:window:drop-out",
            &call,
            Box::new(move |r| *slot.borrow_mut() = Some(r)),
        );
        assert!(ok.is_ok());
        assert_eq!(
            answered.borrow().clone(),
            Some(Ok(json!({"moved": false, "opened": false})))
        );
    }
}
