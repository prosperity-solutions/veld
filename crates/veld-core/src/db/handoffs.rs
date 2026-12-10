//! Worktrees an agent handed off to a human, and the agent pane each one is
//! waiting to start.
//!
//! `veld ide worktree new --prompt` is how a coding agent branches a task off into a
//! checkout of its own: the daemon creates the worktree, files it into the
//! rail's "Waiting for you" section ([`HANDOFF_LANE`]), and records a [`Handoff`].
//! The daemon then starts the agent pane itself under the session id recorded
//! here, with the prompt as its first message, and marks it
//! [`Handoff::launch`] `Launching`, then `Running`; the first window to show the
//! worktree attaches to it.
//! With `worktree.autostartHandoffs` off, that first window starts it instead.
//! From then on the human drives it. Nothing reports back to the agent that
//! handed it off.
//!
//! See `migrate_v18_worktree_handoffs` for why the row outlives a window reading
//! it and why it cascades with its worktree.

use rusqlite::{OptionalExtension as _, params};

use super::{Db, DbError, now_str};

/// The `worktrees.lane` value of the rail's "Waiting for you" section.
///
/// Not a lane: there is no row for it in `lanes`, so it cannot be renamed,
/// deleted, reordered or dropped into — `patch_worktree` accepts only lanes that
/// exist, which is what keeps users from filing anything here by hand. What makes
/// it a lane *value* rather than a flag is how a row leaves: every way of moving a
/// worktree writes `lane`, and every lane a user can write differs from this one,
/// so dragging a row out, "Move to lane", and a batch move all take it out of the
/// section without having to know the section exists.
///
/// NUL-prefixed like [`super::UNGROUPED_LANE`], so `valid_lane_name` (which
/// rejects control characters) can never mint a user lane that collides with it.
/// The UI spells the same constant `HANDOFF_LANE` in `model.ts`; the two are one
/// stored value and must stay in step.
pub const HANDOFF_LANE: &str = "\u{0}handoff";

/// The widest title a hand-off may carry, in terminal columns.
///
/// Measured, not chosen: at the rail's default width (236 px) a row showing the
/// hand-off hourglass and its menu has room for 19 columns of the rail's
/// monospace label before it ellipsises, and the one held back is for a status
/// glyph that may sit beside it later. Columns rather than characters because
/// a CJK character or an emoji takes two.
pub const MAX_HANDOFF_NAME_COLUMNS: usize = 18;

/// Why `name` cannot title a hand-off, or `Ok` when it can: it must say
/// something (not blank) and fit the rail ([`MAX_HANDOFF_NAME_COLUMNS`]).
/// Shared by the CLI, which refuses before sending anything, and the daemon,
/// which is the one that has to be right.
pub fn check_handoff_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("give the worktree a title — a few words saying what the task is".to_owned());
    }
    let width = unicode_width::UnicodeWidthStr::width(name);
    if width > MAX_HANDOFF_NAME_COLUMNS {
        return Err(format!(
            "the title \"{name}\" is {width} columns; it has to fit the sidebar, so keep it to \
             {MAX_HANDOFF_NAME_COLUMNS} — say what the task is, e.g. \"Fix login timeout\""
        ));
    }
    Ok(())
}

/// Where the daemon's own start of a hand-off's agent stands — the
/// `worktree_handoffs.started` column (v22), `0`/`1`/`2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffLaunch {
    /// Nothing started: the first window to show the worktree starts it.
    Waiting,
    /// The daemon is spawning it and handing it the prompt. No window may start
    /// or attach to it meanwhile. A row left here by a daemon that stopped
    /// mid-start is given back at the next boot ([`Db::reset_launching_handoffs`]).
    Launching,
    /// The agent is running and has its prompt. The row only tells the first
    /// window which session to attach to; that attach retires it.
    Running,
}

impl HandoffLaunch {
    /// The stored number. Every query on the column binds this rather than
    /// spelling a literal, so a new state is a compiler error everywhere it
    /// matters.
    fn column(self) -> i64 {
        match self {
            Self::Waiting => 0,
            Self::Launching => 1,
            Self::Running => 2,
        }
    }

    /// A number this build does not know reads as `Waiting`: the window then
    /// starts the agent itself, the behaviour before the column existed.
    fn from_column(v: i64) -> Self {
        match v {
            1 => Self::Launching,
            2 => Self::Running,
            _ => Self::Waiting,
        }
    }

    /// Whether the daemon has taken the start on — the rail's hourglass is gone.
    #[must_use]
    pub fn taken(self) -> bool {
        self != Self::Waiting
    }
}

/// An agent pane waiting to be started in a handed-off worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    pub worktree_id: i64,
    /// The terminal session the pane will run under. Chosen by the daemon, so the
    /// window that starts it and the daemon that retires it agree on which
    /// session finishes the hand-off without either trusting the other's memory.
    pub session_id: String,
    /// The declared `ide.panes[].id` to run, or `""` for the agent the user
    /// usually picks in this project — a preference only a client holds.
    pub pane: String,
    /// The first message the agent opens with.
    pub prompt: String,
    pub created_at: String,
    /// Where the daemon's own start of this agent stands
    /// (`worktree.autostartHandoffs`).
    pub launch: HandoffLaunch,
    /// Recorded by the New worktree dialog for the person's own prompt, not
    /// handed off by an agent (v26).
    pub from_dialog: bool,
    /// The daemon's start of this agent was cut off mid-delivery — the daemon
    /// stopped, or the start lost its last write — so nobody can say whether the
    /// agent got the prompt before it was hung up (v26). The window shows it for
    /// review rather than sending it again unasked.
    pub interrupted: bool,
}

/// What a listing needs of a pending hand-off: everything but the prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffSession {
    pub session_id: String,
    pub pane: String,
    /// The daemon took the start on ([`HandoffLaunch::taken`]).
    pub taken: bool,
    /// See [`Handoff::from_dialog`].
    pub from_dialog: bool,
}

impl HandoffSession {
    fn from_row(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Self> {
        Ok(Self {
            session_id: r.get(at)?,
            pane: r.get(at + 1)?,
            taken: r.get::<_, i64>(at + 2)? != 0,
            from_dialog: r.get::<_, i64>(at + 3)? != 0,
        })
    }
}

impl Db {
    /// Record a worktree's pending agent pane, replacing any earlier one.
    ///
    /// **The worktree must exist**: with `foreign_keys=ON` an insert for an unknown
    /// id fails rather than leaving a hand-off for the next checkout to inherit.
    pub fn put_handoff(
        &self,
        worktree_id: i64,
        session_id: &str,
        pane: &str,
        prompt: &str,
    ) -> Result<(), DbError> {
        self.put_handoff_as(worktree_id, session_id, pane, prompt, false)
    }

    /// [`Self::put_handoff`] for the New worktree dialog's own prompt
    /// ([`Handoff::from_dialog`]).
    pub fn put_dialog_handoff(
        &self,
        worktree_id: i64,
        session_id: &str,
        pane: &str,
        prompt: &str,
    ) -> Result<(), DbError> {
        self.put_handoff_as(worktree_id, session_id, pane, prompt, true)
    }

    fn put_handoff_as(
        &self,
        worktree_id: i64,
        session_id: &str,
        pane: &str,
        prompt: &str,
        from_dialog: bool,
    ) -> Result<(), DbError> {
        self.lock().execute(
            "INSERT INTO worktree_handoffs
                 (worktree_id, session_id, pane, prompt, created_at, from_dialog)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(worktree_id) DO UPDATE SET
                 session_id = excluded.session_id,
                 pane = excluded.pane,
                 prompt = excluded.prompt,
                 created_at = excluded.created_at,
                 started = 0,
                 from_dialog = excluded.from_dialog,
                 interrupted = 0",
            params![
                worktree_id,
                session_id,
                pane,
                prompt,
                now_str(),
                i64::from(from_dialog)
            ],
        )?;
        Ok(())
    }

    /// A worktree's pending hand-off, prompt included.
    pub fn handoff(&self, worktree_id: i64) -> Result<Option<Handoff>, DbError> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT worktree_id, session_id, pane, prompt, created_at, started, from_dialog,
                        interrupted
                 FROM worktree_handoffs WHERE worktree_id = ?1",
                params![worktree_id],
                |r| {
                    Ok(Handoff {
                        worktree_id: r.get(0)?,
                        session_id: r.get(1)?,
                        pane: r.get(2)?,
                        prompt: r.get(3)?,
                        created_at: r.get(4)?,
                        launch: HandoffLaunch::from_column(r.get(5)?),
                        from_dialog: r.get::<_, i64>(6)? != 0,
                        interrupted: r.get::<_, i64>(7)? != 0,
                    })
                },
            )
            .optional()?)
    }

    /// A worktree's pending hand-off ([`HandoffSession`]), without the
    /// prompt — what every rail poll carries, where a prompt of up to 64 KiB per
    /// worktree would be paid for on every refresh by a client that only needs
    /// to know there is one.
    pub fn handoff_session(&self, worktree_id: i64) -> Result<Option<HandoffSession>, DbError> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT session_id, pane, started, from_dialog FROM worktree_handoffs
             WHERE worktree_id = ?1",
        )?;
        Ok(stmt
            .query_row(params![worktree_id], |r| HandoffSession::from_row(r, 0))
            .optional()?)
    }

    /// Drop a worktree's pending hand-off, whatever session it names — for a
    /// window that cannot start it (the checkout declares no agent pane), so the
    /// refusal is reported once rather than on every show.
    pub fn drop_handoff(&self, worktree_id: i64) -> Result<bool, DbError> {
        let n = self.lock().execute(
            "DELETE FROM worktree_handoffs WHERE worktree_id = ?1",
            params![worktree_id],
        )?;
        Ok(n > 0)
    }

    /// Every pending hand-off in a repo, by worktree id —
    /// [`Self::handoff_session`] for a whole listing in one query.
    pub fn handoff_sessions(
        &self,
        repo_root: &std::path::Path,
    ) -> Result<std::collections::HashMap<i64, HandoffSession>, DbError> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT h.worktree_id, h.session_id, h.pane, h.started, h.from_dialog
             FROM worktree_handoffs h
             JOIN worktrees w ON w.id = h.worktree_id WHERE w.repo_root = ?1",
        )?;
        let rows = stmt.query_map(params![repo_root.to_string_lossy()], |r| {
            Ok((r.get::<_, i64>(0)?, HandoffSession::from_row(r, 1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The session ids of every hand-off the daemon is starting or started and no
    /// window has attached to yet — sessions the detach reaper must leave alone,
    /// since nobody has had the chance to open them.
    ///
    /// **Not "agents alive"**: a `Running` row can name a session that has since
    /// died. `GET /api/worktrees/{id}/handoff` is what notices and moves it back to
    /// `Waiting`.
    pub fn started_handoff_sessions(&self) -> Result<Vec<String>, DbError> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare_cached("SELECT session_id FROM worktree_handoffs WHERE started IN (?1, ?2)")?;
        let rows = stmt.query_map(
            params![
                HandoffLaunch::Launching.column(),
                HandoffLaunch::Running.column()
            ],
            |r| r.get(0),
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Move a hand-off from `from` to `to`, matched on its session too so it can
    /// never touch a later hand-off that replaced this one. `pane`, when given, is
    /// the agent the daemon actually picked, which the window's tab has to name.
    /// Returns whether it did.
    pub fn set_handoff_launch(
        &self,
        worktree_id: i64,
        session_id: &str,
        from: HandoffLaunch,
        to: HandoffLaunch,
        pane: Option<&str>,
    ) -> Result<bool, DbError> {
        let n = self.lock().execute(
            "UPDATE worktree_handoffs SET started = ?4, pane = COALESCE(?5, pane)
             WHERE worktree_id = ?1 AND session_id = ?2 AND started = ?3",
            params![worktree_id, session_id, from.column(), to.column(), pane],
        )?;
        Ok(n > 0)
    }

    /// Give back every hand-off a previous daemon left mid-start: its delivery
    /// died with that daemon, so nobody knows whether the agent got the prompt.
    /// Returns them as `(worktree_id, session_id)` so the caller can hang up any
    /// agent still running under them; the next window starts each one afresh.
    pub fn reset_launching_handoffs(&self) -> Result<Vec<(i64, String)>, DbError> {
        let conn = self.lock();
        let (launching, waiting) = (
            HandoffLaunch::Launching.column(),
            HandoffLaunch::Waiting.column(),
        );
        let mut stmt = conn
            .prepare("SELECT worktree_id, session_id FROM worktree_handoffs WHERE started = ?1")?;
        let rows: Vec<(i64, String)> = stmt
            .query_map(params![launching], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        conn.execute(
            "UPDATE worktree_handoffs SET started = ?2, interrupted = 1 WHERE started = ?1",
            params![launching, waiting],
        )?;
        Ok(rows)
    }

    /// Mark a hand-off whose start was cut off mid-delivery ([`Handoff::interrupted`]),
    /// matched on its session like [`Db::set_handoff_launch`]. Returns whether it did.
    pub fn mark_handoff_interrupted(
        &self,
        worktree_id: i64,
        session_id: &str,
    ) -> Result<bool, DbError> {
        let n = self.lock().execute(
            "UPDATE worktree_handoffs SET interrupted = 1
             WHERE worktree_id = ?1 AND session_id = ?2",
            params![worktree_id, session_id],
        )?;
        Ok(n > 0)
    }

    /// Replace a pending hand-off's prompt with the one its reviewer edited, so a
    /// window that reloads before the agent starts sends the edit, not the
    /// original. Matched on the session too, so it can never rewrite a later
    /// hand-off that replaced the one reviewed. Returns whether it did.
    pub fn set_handoff_prompt(
        &self,
        worktree_id: i64,
        session_id: &str,
        prompt: &str,
    ) -> Result<bool, DbError> {
        let n = self.lock().execute(
            "UPDATE worktree_handoffs SET prompt = ?3 WHERE worktree_id = ?1 AND session_id = ?2",
            params![worktree_id, session_id, prompt],
        )?;
        Ok(n > 0)
    }

    /// Retire a hand-off because its session has been spawned. Returns whether
    /// there was one for exactly that worktree and session.
    ///
    /// Matched on both, so a session that merely *runs in* a handed-off worktree —
    /// a shell the user opened beside it — cannot retire the agent pane's launch.
    pub fn finish_handoff(&self, worktree_id: i64, session_id: &str) -> Result<bool, DbError> {
        let n = self.lock().execute(
            "DELETE FROM worktree_handoffs WHERE worktree_id = ?1 AND session_id = ?2",
            params![worktree_id, session_id],
        )?;
        Ok(n > 0)
    }

    /// File a worktree into the rail's "Waiting for you" section.
    ///
    /// Written directly rather than through `patch_worktree`, which accepts only
    /// lanes that exist in `lanes` — the property that keeps a user from filing a
    /// row here, and so the one this, the daemon's own hand-off path, must
    /// bypass. Clears `sort_position` the way any lane change does.
    pub fn file_into_handoffs(&self, worktree_id: i64) -> Result<bool, DbError> {
        let n = self.lock().execute(
            "UPDATE worktrees SET lane = ?2, sort_position = NULL WHERE id = ?1",
            params![worktree_id, HANDOFF_LANE],
        )?;
        Ok(n > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{WorktreePatch, test_db};

    fn seed_worktree(db: &Db, root: &str, path: &str) -> i64 {
        let conn = db.lock();
        conn.execute(
            "INSERT OR IGNORE INTO repos (root, name, created_at)
             VALUES (?1, 'repo', '2026-01-01T00:00:00.000000Z')",
            params![root],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO worktrees (repo_root, path, branch, alias, is_main, created_at)
             VALUES (?1, ?2, 'feat', ?2, 0, '2026-01-01T00:00:00.000000Z')",
            params![root, path],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    #[test]
    fn a_handoff_is_retired_only_by_the_session_it_names() {
        let (_dir, db) = test_db();
        let wt = seed_worktree(&db, "/r", "/r/_wt/a");
        db.put_handoff(wt, "sess-1", "claude", "fix the thing")
            .unwrap();
        assert_eq!(
            db.handoff_session(wt).unwrap(),
            Some(HandoffSession {
                session_id: "sess-1".to_owned(),
                pane: "claude".to_owned(),
                taken: false,
                from_dialog: false,
            })
        );
        assert!(!db.finish_handoff(wt, "a-shell-beside-it").unwrap());
        assert!(db.handoff(wt).unwrap().is_some());
        assert!(db.finish_handoff(wt, "sess-1").unwrap());
        assert_eq!(db.handoff(wt).unwrap(), None);
        assert!(!db.finish_handoff(wt, "sess-1").unwrap());
    }

    #[test]
    fn a_listing_reads_its_repos_handoffs_in_one_go() {
        let (_dir, db) = test_db();
        let a = seed_worktree(&db, "/r", "/r/_wt/a");
        let _quiet = seed_worktree(&db, "/r", "/r/_wt/b");
        let other = seed_worktree(&db, "/s", "/s/_wt/c");
        db.put_handoff(a, "sess-a", "claude", "p").unwrap();
        db.put_handoff(other, "sess-c", "", "p").unwrap();
        let got = db.handoff_sessions(std::path::Path::new("/r")).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[&a].session_id, "sess-a");
        assert_eq!(got[&a].pane, "claude");
        assert!(!got[&a].taken && !got[&a].from_dialog);
    }

    /// The dialog's row says so, and an agent's hand-off recorded over it later
    /// does not inherit the mark: the review it would skip is the agent's.
    #[test]
    fn a_dialog_handoff_is_marked_and_an_agents_replaces_the_mark() {
        let (_dir, db) = test_db();
        let wt = seed_worktree(&db, "/r", "/r/_wt/a");
        db.put_dialog_handoff(wt, "sess-1", "claude", "my own prompt")
            .unwrap();
        assert!(db.handoff(wt).unwrap().unwrap().from_dialog);
        assert!(db.handoff_session(wt).unwrap().unwrap().from_dialog);
        assert!(db.handoff_sessions(std::path::Path::new("/r")).unwrap()[&wt].from_dialog);
        db.put_handoff(wt, "sess-2", "claude", "an agent's task")
            .unwrap();
        assert!(!db.handoff(wt).unwrap().unwrap().from_dialog);
    }

    /// A start the daemon lost mid-delivery is remembered as such, so the next
    /// window asks before sending the prompt again; a later hand-off starts clean.
    #[test]
    fn an_interrupted_start_is_remembered_until_the_row_is_replaced() {
        let (_dir, db) = test_db();
        let wt = seed_worktree(&db, "/r", "/r/_wt/a");
        db.put_dialog_handoff(wt, "sess-1", "claude", "my own prompt")
            .unwrap();
        assert!(!db.handoff(wt).unwrap().unwrap().interrupted);
        assert!(
            db.set_handoff_launch(
                wt,
                "sess-1",
                HandoffLaunch::Waiting,
                HandoffLaunch::Launching,
                None
            )
            .unwrap()
        );
        assert_eq!(
            db.reset_launching_handoffs().unwrap(),
            vec![(wt, "sess-1".to_owned())]
        );
        let back = db.handoff(wt).unwrap().unwrap();
        assert_eq!(back.launch, HandoffLaunch::Waiting);
        assert!(back.interrupted && back.from_dialog);
        db.put_dialog_handoff(wt, "sess-2", "claude", "again")
            .unwrap();
        assert!(!db.handoff(wt).unwrap().unwrap().interrupted);
        assert!(!db.mark_handoff_interrupted(wt, "sess-1").unwrap());
        assert!(db.mark_handoff_interrupted(wt, "sess-2").unwrap());
        assert!(db.handoff(wt).unwrap().unwrap().interrupted);
    }

    /// Declared twice, here and as `HANDOFF_LANE` in the UI's `model.ts`, with
    /// nothing generating one from the other; a drift is silent (the rows fall into
    /// the ungrouped section). `model.test.ts` holds the twin.
    #[test]
    fn the_handoff_lane_is_the_bytes_the_ui_reads() {
        assert_eq!(HANDOFF_LANE.as_bytes(), b"\0handoff");
    }

    /// Neither lane operation may reach the section: rename would move its rows
    /// into a real lane, delete would empty it into the ungrouped section.
    #[test]
    fn the_handoff_section_cannot_be_renamed_or_deleted() {
        let (_dir, db) = test_db();
        let wt = seed_worktree(&db, "/r", "/r/_wt/a");
        db.file_into_handoffs(wt).unwrap();
        let root = std::path::Path::new("/r");
        assert!(!db.delete_lane(root, HANDOFF_LANE).unwrap());
        assert!(!db.rename_lane(root, HANDOFF_LANE, "mine").unwrap());
        assert_eq!(db.get_worktree(wt).unwrap().unwrap().lane, HANDOFF_LANE);
    }

    #[test]
    fn a_handoff_title_must_say_something_and_fit_the_sidebar() {
        assert!(check_handoff_name("Fix login timeout").is_ok());
        assert!(check_handoff_name(&"x".repeat(MAX_HANDOFF_NAME_COLUMNS)).is_ok());
        assert!(check_handoff_name(&"x".repeat(MAX_HANDOFF_NAME_COLUMNS + 1)).is_err());
        // Surrounding spaces are not part of the title.
        assert!(
            check_handoff_name(&format!("  {}  ", "x".repeat(MAX_HANDOFF_NAME_COLUMNS))).is_ok()
        );
        for blank in ["", "   "] {
            assert!(check_handoff_name(blank).is_err(), "{blank:?}");
        }
        // Wide characters count double: nine of them fill the 18 columns.
        assert!(check_handoff_name(&"漢".repeat(9)).is_ok());
        assert!(check_handoff_name(&"漢".repeat(10)).is_err());
    }

    #[test]
    fn a_reviewed_prompt_replaces_only_its_own_handoff() {
        let (_dir, db) = test_db();
        let wt = seed_worktree(&db, "/r", "/r/_wt/a");
        db.put_handoff(wt, "sess-1", "", "original").unwrap();
        assert!(!db.set_handoff_prompt(wt, "sess-0", "stale").unwrap());
        assert!(db.set_handoff_prompt(wt, "sess-1", "edited").unwrap());
        assert_eq!(db.handoff(wt).unwrap().unwrap().prompt, "edited");
    }

    #[test]
    fn a_second_handoff_replaces_the_first() {
        let (_dir, db) = test_db();
        let wt = seed_worktree(&db, "/r", "/r/_wt/a");
        db.put_handoff(wt, "sess-1", "", "one").unwrap();
        db.put_handoff(wt, "sess-2", "codex", "two").unwrap();
        let h = db.handoff(wt).unwrap().unwrap();
        assert_eq!(
            (h.session_id.as_str(), h.pane.as_str(), h.prompt.as_str()),
            ("sess-2", "codex", "two")
        );
    }

    /// The rowid-reuse hazard the cascade exists for: a hand-off must not survive
    /// its checkout and start an agent in whichever worktree takes the id next.
    #[test]
    fn a_handoff_goes_with_its_worktree() {
        let (_dir, db) = test_db();
        let wt = seed_worktree(&db, "/r", "/r/_wt/a");
        db.put_handoff(wt, "sess-1", "", "prompt").unwrap();
        db.lock()
            .execute("DELETE FROM worktrees WHERE id = ?1", params![wt])
            .unwrap();
        let next = seed_worktree(&db, "/r", "/r/_wt/b");
        assert_eq!(next, wt, "the test relies on SQLite reusing the rowid");
        assert_eq!(db.handoff(next).unwrap(), None);
    }

    #[test]
    fn a_handoff_cannot_name_a_worktree_that_does_not_exist() {
        let (_dir, db) = test_db();
        assert!(db.put_handoff(4242, "sess-1", "", "prompt").is_err());
    }

    /// The section is left by writing any lane a user can write — including `''`,
    /// which is what makes "drag it into the ungrouped section" a real move rather
    /// than a no-op the client would skip.
    #[test]
    fn the_handoff_section_is_left_by_any_lane_write_and_never_entered_by_one() {
        let (_dir, db) = test_db();
        let wt = seed_worktree(&db, "/r", "/r/_wt/a");
        assert!(db.file_into_handoffs(wt).unwrap());
        assert_eq!(db.get_worktree(wt).unwrap().unwrap().lane, HANDOFF_LANE);

        let refused = db.patch_worktree(
            wt,
            WorktreePatch {
                lane: Some(HANDOFF_LANE),
                ..Default::default()
            },
        );
        assert!(
            refused.is_err(),
            "a user write must not file into the section"
        );

        db.patch_worktree(
            wt,
            WorktreePatch {
                lane: Some(""),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(db.get_worktree(wt).unwrap().unwrap().lane, "");
    }
}
