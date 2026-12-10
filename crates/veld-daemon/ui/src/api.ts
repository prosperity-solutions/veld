// Typed client for the daemon's management + desktop APIs (same origin).

// The one import this module has, and a type-only one: the settings catalog's wire
// shape lives beside the code that renders from it, and erasing at compile time
// means api.ts still has no runtime dependency on anything.
import type { SettingsCatalog } from "./shared/catalog";

export type RunStatus =
  | "starting"
  | "running"
  | "recovering"
  | "stopping"
  | "stopped"
  | "failed"
  /** The run's processes died without anyone asking them to. Never live. */
  | "crashed";

export interface ActionInfo {
  name: string;
  label: string;
}

/**
 * One of a node's ports.
 *
 * `url` present means the port is routed (`protocol: "http"`) and can be opened;
 * absent means a raw `tcp` port, reachable at `hostname:port` and nowhere else.
 * Never synthesise a URL for one — a scheme in front of a raw port produces a
 * link that looks right and reaches nothing.
 */
export interface EndpointInfo {
  name: string;
  hostname: string;
  url?: string | null;
  port: number;
  /** The node's primary port — the one {@link NodeInfo.url} repeats. */
  primary: boolean;
}

export interface NodeInfo {
  name: string;
  variant: string;
  status: string;
  url?: string | null;
  /**
   * Every port the node claimed, primary first. Omitted by the daemon when
   * empty, and absent entirely from runs recorded before per-port endpoints —
   * so a client must fall back to {@link NodeInfo.url}, not assume a list.
   */
  endpoints?: EndpointInfo[];
  pid?: number | null;
  recovery_count?: number;
  consecutive_failures?: number;
  last_liveness_error?: string | null;
  actions?: ActionInfo[];
}

export interface HistoryNode {
  name: string;
  variant: string;
  status: string;
  /** Serialized as a string by the backend ("Exit code where observable"). */
  exit_code?: string | null;
}

export interface HistoryEntry {
  run_id: string;
  short_id: string;
  status: RunStatus;
  outcome?: string | null;
  created_at: string;
  ended_at?: string | null;
  /**
   * What that run was started from. Carried per history entry, not inherited
   * from the environment: an earlier run of the same name may well have come
   * from a different preset or from explicit tokens.
   */
  started_from?: StartOrigin | null;
  nodes: HistoryNode[];
}

export interface RunInfo {
  /** Environment name (what `--name` addresses). */
  name: string;
  /** Status of the environment's latest run. */
  status: RunStatus;
  /**
   * Whether the latest run occupies the live slot. History runs (stopped,
   * crashed) keep their status but are not live — never treat them as
   * running, and their URLs are stripped server-side.
   */
  live: boolean;
  run_id: string;
  short_id: string;
  outcome?: string | null;
  /** When this environment's latest run started (RFC 3339). */
  created_at: string;
  ended_at?: string | null;
  urls: Record<string, string>;
  nodes: NodeInfo[];
  /**
   * What this run was started from. Absent for runs recorded before the daemon
   * kept the record — absent means "not known", never "started from nothing".
   */
  started_from?: StartOrigin | null;
  history?: HistoryEntry[];
}

/**
 * The invocation a run came from: a preset name, plus the `node:variant`
 * expansion that name meant **at start time**.
 *
 * Both halves matter. Presets are re-read from disk on every use, so the name
 * alone can become false while the run is live; comparing `selections` against
 * the current expansion (`Preset.expanded`) is what lets a surface say
 * `redefined since start` instead of asserting something stale. `preset: null`
 * with tokens present is an explicit-selection start, which is a fact about the
 * run rather than missing data.
 */
export interface StartOrigin {
  preset?: string | null;
  selections: string[];
}

export interface ProjectInfo {
  name: string;
  project_root: string;
  runs: RunInfo[];
}

export interface EnvironmentList {
  projects: ProjectInfo[];
}

/**
 * One file that stops `git worktree remove` from succeeding.
 *
 * `kind` is a stable short label — `modified`, `untracked`, `deleted`,
 * `added`, `renamed`, `conflicted`, `copied` — rendered beside the path so
 * the user can tell a throwaway untracked file from real work.
 */
export interface DirtyFile {
  path: string;
  kind: string;
}

/**
 * The git dirty state of a worktree, as reported by
 * {@link api.worktreeGitStatus}.
 */
export interface WorktreeGitStatus {
  /** Whether `git worktree remove` would refuse this checkout right now. */
  dirty: boolean;
  files: DirtyFile[];
}

/**
 * What git says about one checkout, carried on every {@link Worktree} row.
 *
 * **Independent facts, deliberately not a state enum.** The daemon sends what it
 * measured and the rail folds it into one glyph in `rowstate/rowState.ts` — so
 * adding a
 * conflicted, mid-rebase or behind state later is a UI change rather than a
 * protocol change, and the two surfaces can disagree about presentation without
 * disagreeing about facts.
 *
 * Every field is nullable and `null` means **not known**, which is a different
 * fact from `0` or `false`: an unmounted volume, a repo with no remote, and a
 * worktree the dirty sweep has not reached yet are all *unknown*, not clean. Same
 * distinction `CarryOverReport.files` makes, for the same reason.
 *
 * Today that distinction has no visual consequence — a clean row renders no glyph
 * either, because absence is the rail's word for "nothing to see" (the maintainer
 * declined an untouched-worktree glyph on exactly those grounds). It is kept
 * because it stops anything here *asserting* clean off a reading that never
 * happened, which is the bug the moment a future surface does render that state.
 *
 * Not to be confused with {@link WorktreeGitStatus}, which is the on-demand
 * *file list* the delete and trash flows fetch for one worktree. This is the
 * cheap always-there summary; that is the expensive detail.
 */
export interface WorktreeGitSignals {
  /**
   * Uncommitted work — staged, unstaged or untracked — that exists in this
   * checkout and nowhere else. The same question `git worktree remove` asks
   * before it refuses.
   *
   * `null` while the daemon's sweep has not reached this worktree, which is what
   * a freshly opened window sees for about one poll.
   */
  dirty: boolean | null;
  /** The branch's upstream as git spells it (`origin/feat-x`), or `null`. */
  upstream: string | null;
  /**
   * Commits this branch has that its upstream does not — the "not pushed yet"
   * half. `null` when there is no upstream to compare against.
   */
  ahead: number | null;
  /** The mirror image. Carried because it is free; no glyph renders it today. */
  behind: number | null;
  /**
   * The branch has an upstream whose remote-tracking ref is **gone** — git's own
   * `[gone]`, which appears once a `fetch --prune` has seen the remote branch
   * disappear.
   *
   * **Nothing renders this, and it is still load-bearing.** A merged glyph was
   * built for it and then removed on maintainer instruction: a squash-merge and
   * branch delete leaves exactly this state, and so does a pull request closed
   * without merging and then deleted, so a mark would be confidently wrong for a
   * reader whose whole use for it is confidence. Real pull-request state holds a PR
   * number and belongs to an `ide.extensions` badge.
   *
   * Its one consumer is the **tooltip**, where "the branch you pushed to is gone"
   * is the most useful sentence about such a checkout — reachable when a dirty
   * tree or an activity glyph holds the row's slot. A tooltip may be probabilistic
   * where a glyph may not, which is the whole distinction here.
   */
  upstream_gone: boolean;
}

/**
 * One local branch of a repo, from {@link api.repoBranches}.
 *
 * `checked_out_in` is the field the picker cannot do without: git refuses
 * `git worktree add` for a branch already checked out somewhere, so a list that
 * cannot say which branches are taken offers choices that fail on click.
 */
export interface LocalBranch {
  /** Short name (`feat/x`), exactly as git has it — never slugged. */
  name: string;
  /** `refs/heads/feat/x`, what a start point is sent as. Not derivable from
   *  `name`, which git disambiguates (`heads/main`) when a tag shares it. */
  refname: string;
  /** The checkout holding it, or `null` when the branch is free. */
  checked_out_in: string | null;
  /** `origin/feat/x`, or `null` for a branch that tracks nothing. */
  upstream: string | null;
}

/** One remote-tracking branch, from {@link api.repoBranches}. */
export interface RemoteBranch {
  /** `origin/feat/x` — the start point git is given, except where git has
   *  disambiguated it (`remotes/origin/x`); `refname` is always exact. */
  name: string;
  /** `refs/remotes/origin/feat/x` — see {@link LocalBranch.refname}. */
  refname: string;
  /** `feat/x` — the local branch name offered by default. */
  local_name: string;
  /**
   * Whether a local branch called `local_name` already exists. Such a branch
   * cannot be *created* from the remote ref, so the picker steers to the
   * local-branch source instead of letting the create fail.
   */
  has_local: boolean;
}

/**
 * The branches a worktree can be created from.
 *
 * Reading it does not fetch, deliberately: it is a GET. So the remote half is
 * as fresh as the last fetch, and **only `origin` is kept fresh for you** — the
 * repo poll's throttled fetch runs `git fetch origin`, while this lists every
 * remote. A branch pushed seconds ago may not be listed yet either way; the
 * create path fetches the chosen ref's own remote, so the checkout is current
 * even when this list was not.
 */
export interface RepoBranches {
  local: LocalBranch[];
  remote: RemoteBranch[];
  /**
   * What a default create cuts from in `git.createFrom = "origin"` mode:
   * `origin/HEAD`'s branch, else `main`, else `master` — never the main
   * checkout's current branch. `null` when the repo
   * has none of those. Optional for a daemon that predates it.
   */
  default_branch?: string | null;
}

/**
 * What a spin-off's carry-over did, on the create response.
 *
 * Present only when a spin-off asked for it. The worktree is created — and
 * about to be registered — *before* the carry-over runs, so `error` being set
 * means the checkout exists without the changes, which is the one outcome a
 * caller must not report as a plain success. `files` can be non-zero alongside
 * `error`: that is a partial apply, and the two are reported separately so a
 * caller can say so rather than denying work that did arrive.
 */
export interface CarryOverReport {
  /**
   * How many paths the new checkout has uncommitted afterwards, or **`null`
   * when it could not be counted**.
   *
   * `null` is not zero and must not be rendered as it: zero says nothing
   * arrived, `null` says something may well have and the daemon cannot tell
   * you how much. Collapsing the two made a carry-over that *succeeded* — the
   * apply fine, the status read after it not — arrive as `files: 0` with no
   * `error`, which fell through every branch of the report and told the user
   * nothing at all.
   */
  files: number | null;
  /**
   * The source's `git status` changed while it was being read, so what arrived
   * mixes two moments — an agent or a build writing the source mid-request.
   */
  drifted: boolean;
  /** Why it did not happen. The worktree exists either way. */
  error?: string;
}

/**
 * A step of a create the daemon is still working on, in the order it reaches
 * them (`CreatePhase` in `desktop.rs`). `checking_out` is `git worktree add`, the
 * project's post-checkout hook included — usually the long one.
 */
export type CreatePhase =
  | "checking"
  | "fetching"
  | "checking_out"
  | "carrying_over"
  | "outfit"
  | "finishing";

/** {@link api.createProgress}'s answer. */
export interface CreateProgress {
  /** `null` once the create has answered, or before it has started. */
  phase: CreatePhase | null;
}

/** {@link api.createWorktree}'s response: the worktree, plus its carry-over. */
export interface CreatedWorktree extends Worktree {
  carry_over?: CarryOverReport;
  /**
   * Present when the create asked for an outfit profile. `error` set means the
   * worktree exists but follows the clone's default profile — outfit's own
   * sentence, fix included.
   */
  outfit?: { profile: string; error?: string };
  /**
   * Present when git-cow was used (`worktree.gitCow`). `template` is the one it
   * was pointed at, absent when the repo's own `cow.base` chose it.
   * `fallback` set means git-cow could not clone and ran plain
   * `git worktree add` itself: the worktree exists, as a full checkout.
   * `post_checkout_error` set means the repo's `post-checkout` hook failed after
   * the clone; the worktree exists either way.
   */
  git_cow?: { template?: string; fallback?: string; post_checkout_error?: string };
}

/**
 * Whether outfit is in play for a checkout. Only `"ready"` means the rest of
 * this type is worth rendering; every other value is a reason to show nothing.
 */
export type OutfitStatus =
  | "ready"
  | "off"
  | "absent"
  | "no_profiles"
  | "broken";

/** One profile outfit offers: a personal copy of a few tracked files. */
export interface OutfitProfile {
  name: string;
  tier: "builtin" | "committed" | "local";
  /** What it swaps. Empty means the team's own files. Not shown: a name is enough to pick by. */
  files: string[];
}

/** `POST /api/outfit/state` and `/api/outfit/use`'s answer. */
export interface OutfitState {
  status: OutfitStatus;
  reason?: string;
  fix?: string;
  /** Whether an agent's `veld ide worktree new` must name a profile here
   *  (`ide.outfit.required`, overridden by the `outfit.required` setting). The
   *  dialog drops its "follow the clone" option when it is set. */
  required: boolean;
  /** The project's `ide.outfit.default`, when it names an offered profile: what
   *  the dialog preselects. */
  default?: string;
  /** `pinned`: this checkout was set to it, rather than following the clone. */
  current?: { name: string; pinned: boolean };
  profiles: OutfitProfile[];
}

/**
 * Where a new worktree's checkout comes from.
 *
 * A discriminated union, mirroring the daemon's tagged enum, so the
 * combinations that mean nothing — a remote ref on a local checkout, a
 * carry-over with no worktree to carry from — cannot be built by mistake.
 */
export type CreateWorktreeSource =
  /**
   * Cut the branch fresh, per the `git.createFrom` setting. The default.
   *
   * `start_point` cuts it from that ref instead, as a full refname
   * (`refs/heads/x`, `refs/remotes/origin/x`) — used as given, with no fetch.
   */
  | { kind: "new_branch"; start_point?: string }
  /** Check out the existing local branch named by `branch`. */
  | { kind: "local_branch" }
  /** Create `branch` from a remote-tracking ref, tracking it. */
  | { kind: "remote_branch"; remote_ref: string }
  /**
   * Cut `branch` from another checkout of the same repo. Unpushed commits come
   * along for free; `carry_over` adds its staged, unstaged and untracked work.
   *
   * **`carry_over` omitted means `false` on the wire**, which is the opposite
   * of the create dialog's own default — the dialog ticks it and sends it
   * explicitly. A caller that wants the work carried has to say so.
   *
   * The source is named by `from_path`, never by `Worktree.id`: that id is a
   * SQLite rowid and gets reused, so a dialog left open across a delete and a
   * create could point at a checkout nobody picked.
   */
  | { kind: "worktree"; from_path: string; carry_over?: boolean };

/**
 * `GET /api/worktrees/{id}/handoff`. `starting` while the daemon is still handing
 * the agent its prompt; `relaunch` when an agent the daemon started died before
 * anyone opened it, or its start was cut off mid-delivery, so this prompt may
 * already have run once in the checkout.
 */
export type HandoffRead =
  | { starting: true }
  | (WorktreeHandoff & { starting: false; prompt: string; relaunch?: boolean });

/** A pending agent pane, as a worktree row carries it. See [`Worktree.handoff`]. */
export interface WorktreeHandoff {
  session_id: string;
  pane: string;
  /** The daemon took the start on (`worktree.autostartHandoffs`): on a rail row,
   *  starting or running, so no hourglass; from `GET …/handoff`, running — the
   *  window attaches to `session_id` and neither reviews nor types the prompt. */
  started: boolean;
  /** The New worktree dialog's own prompt, not a task an agent handed off: the
   *  daemon started it for the person who pressed Create, and this row is what
   *  is left when that start failed. Started on open without the hand-off
   *  review; absent from a daemon that predates it. */
  from_dialog?: boolean;
}

/** Mirrors `veld_core::db::WorktreeLink`. A link an agent pinned to a worktree
 *  with `veld ide link set`. Read through `normalizeLink`, which is lenient about
 *  kinds and tones a newer daemon may add. */
export interface WorktreeLink {
  id: string;
  /** `"pr" | "preview" | "issue" | "doc" | "link"`; anything else reads as `"link"`. */
  kind: string;
  url: string;
  /** At most 60 characters, never empty. */
  label: string;
  /** `null` means the kind's default glyph. */
  icon: PaneIcon | null;
  /** `"neutral" | "info" | "success" | "warning" | "danger"`; anything else reads as neutral. */
  tone: string;
  /** `""` means none. */
  tooltip: string;
  /** The worktree's branch when the link was set; `""` when unknown. */
  branch: string;
  /** RFC 3339. */
  updated_at: string;
}

export interface Worktree {
  id: number;
  repo_root: string;
  path: string;
  branch: string;
  /** Links agents pinned here. Absent when there are none. */
  links?: WorktreeLink[];
  /**
   * How many terminals here have a shell still running. Absent at zero. The
   * rail badges the marker of a row that has any.
   */
  live_terminals?: number;
  /**
   * The identifier: `[A-Za-z0-9._-]`, unique among the repo's checkouts, and the
   * default run name — which is why it is bounded, since the run name reaches a
   * hostname. Use it as a key, not as a label; `worktreeLabel(w)` is the label.
   */
  alias: string;
  /**
   * What the rail renders, or `""` to render the `alias` instead.
   *
   * Free text — this is the thing the user actually typed into the create
   * dialog's Name field, spaces and capitals intact, while the alias is the
   * lossy slug derived from it. Not unique, deliberately: two rows sharing a
   * label collide in nothing, and the branch renders beside it.
   *
   * **Optional because it can genuinely be absent, not as a convenience.** A
   * daemon older than schema v13 has no such column and sends no such key, and
   * `just dev-ui` proxies `/api` to whatever daemon is *installed* — so the dev
   * loop is exactly that pairing. Typed as required, `w.display_name.trim()`
   * compiled clean and crashed there; the `?` is what makes the type checker ask.
   *
   * Read it through `worktreeLabel(w)` rather than testing it inline, so
   * "which name does this surface show" has exactly one answer, and so the
   * absent case is handled in one place instead of at every call site.
   */
  display_name?: string;
  /**
   * One-glyph identifier from a curated animal set. Unique *when assigned*
   * — the picker lets the user choose a glyph another worktree already holds,
   * so never treat it as an identity: several worktrees can share one. (An
   * emoji-keyed index is fine as long as its values are collections.)
   */
  emoji: string;
  /**
   * The colour half of the marker: a literal `#rrggbb`, or `""` when it has not
   * been assigned yet (a row from before the column existed, filled in on the next
   * sync).
   *
   * The marker is a composite and the `worktree.markerStyle` setting picks which
   * face renders — so this and `emoji` are both always present and neither is
   * cleared by changing the style. Rendering reads one; the picker edits both.
   * Like `emoji`, it is not an identity: two worktrees of different repos routinely
   * share a colour.
   */
  marker_color: string;
  is_main: boolean;
  created_at: string;
  /**
   * The rail lane this worktree is grouped under, or `""` for ungrouped.
   *
   * The lane's **name**, not an id — see the v10 migration. A name this repo has
   * no lane for renders as ungrouped rather than as an error.
   */
  lane: string;
  /**
   * Manual position within the lane, or `null` for "the user has not placed this
   * one", which sorts to an alias-ordered tail rather than to position 0. A newly
   * discovered worktree is always `null`.
   */
  sort_position: number | null;
  /**
   * When this checkout was moved to the trash, or `""` if it is not in the trash.
   *
   * A timestamp rather than a flag because it is also the retention clock: the
   * checkout stays on disk until `worktree.trashRetentionDays` elapses from here, or
   * until the user deletes it explicitly. Nothing has been deleted while this is set.
   */
  trashed_at: string;
  /**
   * Why the last deletion attempt failed, or `""`. Set together with clearing
   * `trashed_at`, so a worktree carrying this is *out* of the trash and back in the
   * rail — the failure is neither silent nor still pending.
   */
  trash_error: string;
  /**
   * When the trash cleanup ran since this checkout was last moved to the trash
   * (kept after a restore, so the IDE can tell the user what is missing), or `""`.
   * Binning resets it. Optional only so an older daemon reads as "never cleaned".
   */
  trash_cleaned_at?: string;
  /** One line on what the trash cleanup removed, for a human. Never parsed. */
  trash_cleaned?: string;
  /**
   * Whether the rail lists this worktree among the user's own. `false` for a
   * checkout the daemon discovered by itself — made outside Veld, typically by a
   * coding agent — that nobody has adopted yet; the rail keeps those in its
   * "Discovered" section. Optional only so a daemon older than the field reads as
   * "everything adopted", which is what it would have shown.
   */
  adopted?: boolean;
  /**
   * Who chose `display_name`: `""` nobody (borrowed from a create prompt, or
   * none), `"user"`, `"agent"`, or `"agent:<session>"`. A chosen name is one
   * `veld ide worktree name` refuses to replace. Optional for the reason
   * `display_name` is.
   */
  named_by?: string;
  /**
   * The agent pane a hand-off left here — `veld ide worktree new --prompt` — or
   * absent when there is none: waiting for a window to start it, or (`started`)
   * started by the daemon and waiting for a window to attach. `session_id` is the
   * tab id the pane runs under; `pane` the declared agent, or `""` for this
   * project's usual one. The prompt is read separately ([`api.worktreeHandoff`])
   * by the window that starts it, so a rail poll does not carry it.
   */
  handoff?: WorktreeHandoff;
  /**
   * Whether this checkout's removal is past the point of no return — it is not
   * in the trash any more, it is actively being deleted and cannot be restored.
   *
   * Backed by the daemon's in-memory deletion guard, not a column: it is only
   * true while `git worktree remove` is actually running. A row that has merely
   * been *queued* for removal still reports `trashed_at` (and no `deleting`), so
   * that the user can undo it up to the moment the removal starts.
   */
  deleting: boolean;
  has_veld_config: boolean;
  /**
   * Presets in display order, as resolved by the daemon.
   *
   * **`null` = the config could not be read; `[]` = it declares no presets.**
   * `has_veld_config` says only that the file exists. The nullability is the
   * enforcement: comparing a run's recorded preset against an empty list concludes
   * the preset was *deleted*, so a mid-edit `veld.json` made every healthy run in
   * that worktree read "preset dev (no longer defined)" — which shipped once. A
   * boolean beside an always-present array let a caller not notice; a nullable type
   * makes the compiler ask. Pass it straight to `startOriginLabel`, which takes
   * `null` to mean "cannot compare".
   */
  presets: Preset[] | null;
  /** Startable nodes (hidden excluded) for custom selections. */
  nodes: NodeOption[];
  /**
   * How many vars this checkout's config declares machine-overridable.
   *
   * **`null` means the config could not be read**, like `presets` — not zero.
   * Treating the two the same would disable the one control able to show the
   * reader why their config is broken.
   */
  machine_vars: number | null;
  /**
   * Git's view of this checkout — see {@link WorktreeGitSignals}.
   *
   * **Optional on the wire**, not merely nullable: the daemon omits the key
   * entirely when it knows nothing, so an older bundle and a newer daemon (and the
   * reverse) both read `undefined` here rather than a struct of nulls that has to
   * be told apart from a real answer.
   */
  git?: WorktreeGitSignals;
  /**
   * The interpreted `ide` section of the checkout's config. Always sent, with
   * arrays that may be empty — a worktree with no config gets empty ones rather
   * than the key being omitted.
   */
  ide: IdeSection;
}

/**
 * The settings document as the daemon sends it: a flat map of dotted keys to
 * JSON values — scalars, except `browser.externalOrigins`, which is a list of
 * origin patterns.
 *
 * Deliberately **not** a struct with one field per setting. The daemon preserves
 * keys it does not recognise so a preference written by a newer build survives a
 * downgrade, and a closed TypeScript interface would drop exactly those on the
 * next write. `settings.ts` is where keys get their types, at the point of use.
 */
export type SettingsDoc = Record<string, string | number | boolean | string[]>;

/**
 * What `terminal.shell` can be set to on this machine — see `GET /api/shells`.
 *
 * Not part of [`SettingsDoc`] because it is not a setting: it is what the machine
 * has, it changes when a shell is installed rather than when a preference is
 * saved, and it must not be re-probed on every settings read.
 */
export interface ShellList {
  /** What `"auto"` resolves to right now, so the picker can name it. */
  auto: string;
  shells: { path: string; name: string }[];
}

/**
 * Whether `open`/`xdg-open` are actually caught in the chosen shell — measured by
 * the daemon spawning that shell, not inferred from its name.
 *
 * `works: null` means the shell could not be asked, which is deliberately not
 * `false`: "we do not know" must not be rendered as "this is broken".
 */
export interface ShellIntercept {
  shell: string;
  name: string;
  /** False when the feature is switched off, in which case `works` says nothing. */
  enabled: boolean;
  works: boolean | null;
  /** What `open` resolved to, for the case where a human wants to see why. */
  resolved: string | null;
  /** Present only when it would help: the file to edit and the line to add. */
  hint: { file: string; line: string } | null;
}

/** Mirrors `claude_mod_report` in `crates/veld-daemon/src/settings.rs`. */
export interface ClaudeModCheck {
  /**
   * What `claude plugin validate` said of Veld's mod: `loads`, `refused` (a Claude
   * Code too old for mods, most likely), `no_claude` (none on the terminals' PATH),
   * or `unknown` (it could not be asked).
   */
  support: "loads" | "refused" | "no_claude" | "unknown";
  version: string | null;
  /** Claude's own first finding for `refused`; what went wrong for `unknown`. */
  reason: string | null;
  /** The folder a terminal names in `CLAUDE_CODE_PLUGIN_DIRS`. */
  mod_dir: string;
  /**
   * The person's own `CLAUDE_CODE_PLUGIN_DIRS` from their Claude settings, when it
   * leaves `mod_dir` out — it replaces the terminal's, so the mod would never load.
   */
  settings_plugin_dirs: string | null;
}

/** Mirrors `IdeView` in `crates/veld-daemon/src/desktop.rs`. */
export interface IdeSection {
  quicklinks: Quicklink[];
  /**
   * Permission pre-answers for browser panes. Only the desktop app can act on
   * these; the browser build has no panes and ignores them.
   */
  permissions: PermissionRule[];
  /**
   * Pane types the project adds to the pane menu.
   *
   * **No commands here, and no token.** The renderer names a pane by `id` and
   * the daemon resolves what that means from the project's own config, so
   * nothing the client holds can change what gets run.
   */
  panes: PaneSpec[];
  /**
   * Badges, buttons and menus the project contributes to the IDE chrome.
   *
   * **No commands here either**, for the reason `panes` carries none. Optional
   * in the type so an older daemon that omits it reads as "declares none".
   */
  extensions?: ExtensionSpec[];
  /** The project's staleness-sensitivity multiplier for the "update main"
   *  pill (`ide.git.stalenessSensitivity`, default 1). Optional in the type so
   *  a fixture or an older daemon that omits it falls back to the default. */
  staleness_sensitivity?: number;
}

/** Mirrors `ExtensionView` in `crates/veld-daemon/src/desktop.rs`. */
export interface ExtensionSpec {
  id: string;
  label: string;
  description?: string;
  icon?: PaneIcon;
  kind: "status" | "action" | "menu";
  /** The slot it renders in. Absent means it is only reachable by reference —
   *  from a menu's `items`, or from a status value's `actions`. */
  slot?: string;
  align: "start" | "end";
  /** False when something in `requires_bin` is not installed. */
  available: boolean;
  missing?: string[];
  when_missing: "hide" | "disable" | "hint";
  hint?: { text: string; href?: string };
  /** A menu's members, in order — ids of `action` extensions. */
  items?: string[];
  /** How often a `status` extension wants re-evaluating. */
  refresh_seconds?: number;
  /** A `status` extension's declared `display` — lets a pre-first-value
   *  placeholder (loading, disabled) match the width the value it is about to
   *  replace will render at, rather than narrowing from a label to a glyph the
   *  moment the first run answers. Absent for the other kinds. */
  display?: "text" | "icon";
  /** An `action`'s declared `accepts` — the click-time context it wants. Absent
   *  for an action that takes none, which is what a top-bar button clicks. A
   *  file click offers exactly the actions whose `accepts` is `"file"`.
   *
   *  **Hand-mirrored from `veld_core::ide::EXTENSION_ACCEPTS`, with no check tying
   *  the two.** The Rust side is an exhaustive enum, so a new variant compiles only
   *  once every `match` handles it — and then stops, because this union is a
   *  string literal the compiler is perfectly happy with. Widen it here in the same
   *  change, or the new kind exists on the wire and the UI never offers it. */
  accepts?: "file";
}

/** Mirrors `StatusView` in `crates/veld-daemon/src/extensions.rs`. */
export interface ExtensionStatus {
  id: string;
  /** A glyph the command's *output* asked for, from the same allowlist
   *  `veld.json` uses — so a badge can change its glyph with its state. */
  icon?: PaneIcon;
  /**
   * `empty` is not a failure — a command that exits 0 with no output is saying
   * "nothing to show for this worktree", and the badge is simply not rendered.
   */
  state: "ok" | "empty" | "failed" | "timeout" | "unavailable";
  text?: string;
  /** Whether the badge renders `text` or `icon` alone. Resolved server-side —
   *  already falls back to `"text"` when there is no icon to show. */
  display: "text" | "icon";
  tone: "neutral" | "info" | "success" | "warning" | "danger";
  tooltip?: string;
  href?: string;
  /** Where `href` goes. `system` is the default because a badge's link is a
   *  provider's authenticated page, not a localhost dev server. */
  open_in: "system" | "pane";
  /** Actions this value offers, **already resolved against the config** by the
   *  daemon — the client may only ever activate one of these. */
  actions?: { id: string; label: string }[];
  refresh_seconds: number;
  /** Age of the value. Non-zero when another window's recent run was reused. */
  age_seconds: number;
}

/** Mirrors `PaneView` in `crates/veld-daemon/src/desktop.rs`. */
export interface PaneSpec {
  id: string;
  label: string;
  description?: string;
  icon?: PaneIcon;
  /** Which runtime pane kind this spec produces. Only `terminal` today. */
  kind: "terminal";
  /** False when a `requires_bin` executable is missing. Listed anyway, so the
   *  menu can explain the absence rather than silently omitting an entry the
   *  repo declares. */
  available: boolean;
  /** Whether the pane declares a resume command at all. */
  can_resume: boolean;
  /** Whether the pane declares a `sessions` lister — i.e. whether it can offer
   *  earlier sessions to adopt. A flag, not the rows: the rows cost a project
   *  command run, so they come from `paneSessionOptions` and only when the pane
   *  chooser is actually on screen. */
  has_sessions: boolean;
  /** The project's explicit `agent` answer for this pane, or absent when it gave
   *  none — see `paneTakesPrompt`, which owns what absent means. Optional in the
   *  type for that reason *and* because an older daemon omits the key entirely. */
  agent?: boolean;
  /** The agent the pane's `argv` runs directly (`claude`, `codex`, `pi`), from its
   *  first word; absent for a `shell` spec, any other command, or an older daemon. */
  agent_tool?: "claude" | "codex" | "pi";
  /** Whether a restored pane whose shell is gone may resume without a click. */
  auto_resume: boolean;
  /** Whether a clean (status 0) exit closes the pane. Never applies to a
   *  non-zero exit, which keeps the pane so the error stays readable. */
  close_on_exit: boolean;
  /** Whether the tab is pinned to the pane's `label`, ignoring any OSC 0/2
   *  title its process sets. A plain terminal always adopts its title; this
   *  is how a config pane opts out. */
  fixed_label: boolean;
  /** The `requires_bin` executables that were not found. Omitted when empty.
   *  The pane's id is not a substitute — `claude-yolo` needs `claude`. */
  missing?: string[];
}

/** Mirrors `veld_core::ide::PaneIcon`. */
export type PaneIcon =
  | { kind: "name"; value: string }
  | { kind: "emoji"; value: string };

/** A project link that is not veld's own, shown on a browser pane's start page. */
export interface Quicklink {
  label: string;
  url: string;
}

/** Mirrors `veld_core::ide::PermissionRule`. */
export interface PermissionRule {
  origin: OriginPattern;
  allow: PermissionId[];
  deny: PermissionId[];
}

/**
 * An origin, already split by the daemon so the matcher never re-parses it.
 *
 * `port: null` means "any port" — written as `*` in the config. An omitted port
 * is normalised to the scheme's default before it gets here, so `null` never
 * means "unspecified".
 */
export interface OriginPattern {
  raw: string;
  scheme: string;
  /** The host, or — when `wildcard` — the suffix it must sit under, with the
   *  leading `*.` already removed. */
  host: string;
  /** A leading `*.` on the host: any subdomain, at any depth. Omitted by the
   *  daemon when false, so a missing field means no wildcard. */
  wildcard?: boolean;
  port: number | null;
}

/**
 * Veld's permission ids. The list is the `$defs.permissionId` enum in
 * `schema/v3/veld.schema.json`; `veld_core::ide::PERMISSION_IDS` and the desktop
 * app's mapping table are both gated against it by tests.
 */
export type PermissionId =
  | "camera"
  | "clipboard-read"
  | "clipboard-write"
  | "display-capture"
  | "file-system"
  | "fullscreen"
  | "geolocation"
  | "hid"
  | "idle-detection"
  | "keyboard-lock"
  | "microphone"
  | "midi"
  | "notifications"
  | "open-external"
  | "pointer-lock"
  | "protected-media"
  | "serial"
  | "speaker-selection"
  | "storage-access"
  | "usb"
  | "window-management";

/**
 * A preset with its key assigned. Mirrors `veld_core::presets::ResolvedPreset`.
 *
 * `key` is the stable number the CLI picker shows for the same preset — it is
 * assigned by the daemon, not by this list's position, so the two surfaces
 * cannot disagree about which number means which preset.
 */
export interface Preset {
  name: string;
  key: number;
  /** Whether `key` was pinned in veld.json (an unpinned key can move). */
  pinned: boolean;
  label?: string | null;
  when_to_use?: string | null;
  group?: string | null;
  selections: string[];
  /**
   * What the daemon can say about what this preset expands to *right now* — three
   * states, because collapsing any two of them makes a surface state something
   * false.
   *
   * `ok` carries the sorted `node:variant` set, directly comparable to
   * `RunInfo.started_from.selections` (and **not** the same as `selections`, which
   * is the raw config entries with `@preset` refs unexpanded and default variants
   * unfilled). An empty `tokens` is a real `ok`: a preset whose selections are `[]`
   * expands to nothing.
   *
   * `failed` is a preset that exists and does not expand — the state `veld orchestrator status`
   * calls "cannot be expanded — see `veld orchestrator lint`", and lint does report it.
   *
   * `skipped` is a preset this *listing* did not expand (past its per-poll cap).
   * Nothing is wrong with it, so a surface must not send the reader to `veld orchestrator lint`;
   * treat it exactly like an unreadable config — cannot compare.
   */
  expansion:
    | { state: "ok"; tokens: string[] }
    | { state: "failed" }
    | { state: "skipped" };
  /** Whether this is the project's `default_preset`. */
  is_default: boolean;
}

/**
 * A worktree holding a given emoji — id, because names repeat across repos.
 *
 * `label` is the rendered name (`worktreeLabel`), not the alias: this exists to
 * be printed in "already used by …", and printing a slug the user has never seen
 * beside the name they chose reads as a different worktree.
 */
export interface EmojiHolder {
  id: number;
  label: string;
}

export interface NodeOption {
  name: string;
  variants: string[];
  default_variant?: string | null;
}

export interface Repo {
  root: string;
  name: string;
  created_at: string;
  /**
   * Manual position in the project column, or `null` for "not placed by hand".
   *
   * **The list is already in this order** — the daemon sorts placed projects
   * first and the rest by name — so nothing has to sort by it; it is here so the
   * column can tell a deliberate order from the alphabetical default.
   *
   * Optional because it can genuinely be absent: a daemon older than schema v16
   * has no such column and sends no such key, and `just dev-ui` proxies `/api` to
   * whatever daemon is *installed*. Same reason `display_name` carries a `?`.
   */
  sort_position?: number | null;
  /**
   * False when the repo can't be listed on disk right now (moved/deleted, or
   * git failing on it).
   *
   * **Not about the database.** It used to also go false when the daemon's
   * reconciling write failed, which meant a damaged SQLite page showed a healthy
   * repo as `repository unavailable` and hid its start/stop controls. The
   * daemon's own health is one global condition — see `DbHealth` — because one
   * broken file is not N broken repositories.
   */
  available: boolean;
  worktrees: Worktree[];
  /**
   * The repo's lane rows, in their own order — the user's groups **plus** the
   * reserved row holding the ungrouped section's place, if this repo has one.
   * See {@link Lane}; pass it through `realLanes` for anything but ordering.
   *
   * Sent with the repo rather than fetched separately so the rail never has a
   * frame where a worktree's `lane` names a group it has not heard of.
   */
  lanes: Lane[];
  /**
   * How far the repo's main checkout has drifted from its remote — the data
   * behind the top bar's "update main" control. `null` until the next CSRF-
   * gated `refreshRepos` poll computes it (the plain GET must not spawn git).
   */
  git: RepoGitStatus | null;
  /**
   * `ide.news` from this repo's **main** checkout — what the project tells its
   * own team.
   *
   * On the repo and not on a worktree, because news belongs to the project and
   * only what has landed on main counts: the daemon takes it from the main
   * checkout and discards every other worktree's copy, so a card being drafted
   * in a worktree cannot prompt anybody. It is the main *checkout*, not the
   * default branch: a card on a branch in the primary clone is live. Always
   * present, possibly empty,
   * and bounded by `MAX_NEWS_ITEMS` in `veld_core::ide` — which is what makes it
   * safe on an endpoint every window polls.
   */
  news: ProjectNewsItem[];
}

/**
 * One `ide.news` entry, as `GET /api/repos` sends it — see `NewsItem` in
 * `crates/veld-core/src/ide.rs`.
 *
 * **Already validated by the daemon.** `veld_core::ide::parse_news` enforces the
 * copy caps, the glyph, the `YYYY-MM-DD` day, the id grammar and the
 * per-project item cap, and reports each breach through `veld orchestrator lint` — because
 * that is the process that reads `veld.json` and therefore the only one that can
 * tell an author their headline ran long. What the bundle still owns is
 * namespacing the id and deciding what any of it means; see
 * `promotions/model.ts`.
 */
export interface ProjectNewsItem {
  /** The author's kebab-case slug. Namespaced per project before it is stored. */
  id: string;
  /** The day it was written, `YYYY-MM-DD`. Required, and it gates the card. */
  since: string;
  eyebrow: string;
  headline: string;
  body: string;
  /** One of `GLYPH_NAMES`; an unknown name falls back to `inbox` client-side. */
  glyph: string;
}

/**
 * Git-derived staleness for one repo's main checkout — see `RepoGitStatus` in
 * `crates/veld-daemon/src/desktop.rs`. `None`/`null` fields mean "cannot be
 * computed" (no remote, or `origin/<default>` never fetched); `0` is a real,
 * current answer.
 */
export interface RepoGitStatus {
  default_branch: string | null;
  /** Commits in `origin/<default>` not in the local `<default>`. */
  behind: number | null;
  /** Unix seconds of the newest commit the main checkout is missing — mixed
   *  with `behind` to colour the staleness pill. */
  latest_commit: number | null;
}

/**
 * Longest lane name the daemon accepts.
 *
 * Mirrors `MAX_LANE_NAME_LEN` in `crates/veld-core/src/db/worktrees.rs`. Nothing
 * pins the pair, and it does not need pinning: this only stops the input
 * accepting a name the daemon would reject, and the daemon is the enforcement. If
 * it drifts low the field truncates early; if it drifts high the user gets the
 * server's error, which is the behaviour without this constant at all.
 */
export const MAX_LANE_NAME_LEN = 32;

/**
 * A row of the daemon's `lanes` table. Identified by `(repo root, name)` — there
 * is no id.
 *
 * **Not always a user-defined group.** One reserved row per repo may carry the
 * name `UNGROUPED_LANE` (`model.ts`), which is not a lane at all: it records
 * where the ungrouped "Worktrees" section sits in the rail order. Only
 * `railGroups`/`railOrder` want it; everything that lists the groups a repo has
 * must read `realLanes` first, or it offers the user a group whose label is an
 * invisible control character.
 */
export interface Lane {
  repo_root: string;
  name: string;
  position: number;
  created_at: string;
}

export interface RepoList {
  repos: Repo[];
}

export interface GatewayPublicUrl {
  node: string;
  hostname: string;
  public_url: string;
  access?: string | null;
}

export interface ShareConnectionInfo {
  node_id: string;
  label?: string | null;
  transport: "direct" | "relayed" | "none";
  via?: string | null;
  rtt_ms?: number | null;
}

/**
 * A share, **after normalisation** — see {@link normalizeShare}.
 *
 * The arrays are declared as always-present because that is what consumers get,
 * not because that is what the daemon sends: `veld_core::share::ShareInfo` marks
 * `public_urls` and `connections` `skip_serializing_if = "Vec::is_empty"`, so a
 * peer share with no joiners arrives with neither key. Reading `.length` off those
 * is a TypeError that takes the whole view down, so the client fills them in once,
 * at the boundary, instead of asking every call site to remember.
 */
export interface ShareInfo {
  id: string;
  /** Display only — attach a share to its run via {@link ShareInfo.run_id}. */
  run: string;
  /** Run instance the share was minted from; absent on joins. */
  run_id?: string | null;
  approve?: "first" | "manual" | "auto" | null;
  nodes: string[];
  urls: string[];
  ticket?: string | null;
  join_url?: string | null;
  joiners: number;
  public_urls: GatewayPublicUrl[];
  web_password?: string | null;
  connections: ShareConnectionInfo[];
  /**
   * Raw `host:port` endpoints (unrouted `tcp` ports), separate from `urls`
   * because they are not openable. On a join these are the **local** listener
   * addresses — the origin's port number is not reachable from here.
   */
  addresses: string[];
}

/**
 * Fill in the arrays the daemon omits when they are empty.
 *
 * `joiners` gets the same treatment: it is `#[serde(default)]` on a `usize`, so a
 * `0` is serialised, but a payload from an older daemon that predates the field
 * would otherwise render "undefined connected".
 */
export function normalizeShare(s: ShareInfo): ShareInfo {
  return {
    ...s,
    nodes: s.nodes ?? [],
    urls: s.urls ?? [],
    joiners: s.joiners ?? 0,
    public_urls: s.public_urls ?? [],
    connections: s.connections ?? [],
    addresses: s.addresses ?? [],
  };
}

/** The share list with every entry normalised. */
export function normalizeShares(list: SharesList): SharesList {
  return {
    shares: (list.shares ?? []).map(normalizeShare),
    joins: (list.joins ?? []).map(normalizeShare),
    pending: list.pending ?? [],
  };
}

export interface PendingInfo {
  id: string;
  share_id: string;
  label?: string | null;
  node_id: string;
}

export interface SharesList {
  shares: ShareInfo[];
  joins: ShareInfo[];
  pending: PendingInfo[];
}

export interface NodeLogs {
  node: string;
  variant: string;
  source: string;
  lines: string[];
}

export interface LogResponse {
  nodes: NodeLogs[];
}

/**
 * The page classes a platform may report, `null` where it cannot.
 *
 * `null` means "not measurable here", never zero — Linux reads them from
 * `smaps_rollup`, macOS has no unprivileged equivalent. Render an absent class
 * as unavailable; a 0-height bar claims the node holds no private memory.
 */
export interface MemoryClasses {
  private_clean: number | null;
  private_dirty: number | null;
  shared_clean: number | null;
  shared_dirty: number | null;
  swap: number | null;
  wired: number | null;
}

export interface NodeStats extends MemoryClasses {
  cpu: number;
  /** RSS, summed over the tree — double-counts pages shared inside it. */
  mem: number;
  procs: number;
  /** Recent footprint samples, oldest-first. */
  spark: number[];
  /** Summed PSS (Linux) / phys_footprint (macOS) — the figure to display. */
  footprint: number;
  virt: number;
  cpu_seconds: number;
}

/** project_root → run name → "node:variant" → stats */
export interface StatsResponse {
  projects: Record<string, Record<string, Record<string, NodeStats>>>;
}

/** Every memory metric the wire can name. Matches Rust's `MemoryMetric`. */
export type MemoryMetric =
  | "footprint"
  | "resident"
  | "virtual"
  | "private_clean"
  | "private_dirty"
  | "shared_clean"
  | "shared_dirty"
  | "swap"
  | "wired";

/**
 * One aggregated bucket of history.
 *
 * Buckets with no samples are **omitted**, so consecutive entries are not
 * necessarily adjacent in time — a chart must lay them out by `t` and break the
 * line across a gap. Joining them up would invent data.
 */
export interface StatsBucket extends MemoryClasses {
  /** Bucket start, epoch milliseconds. */
  t: number;
  /** Raw samples averaged into this bucket; always ≥ 1. */
  samples: number;
  cpu: number;
  cpu_peak: number;
  procs: number;
  resident: number;
  footprint: number;
  footprint_peak: number;
  virtual: number;
}

export interface ProcessSeries {
  pid: number;
  name: string;
  cmd: string | null;
  buckets: StatsBucket[];
}

export interface ProcessRow extends MemoryClasses {
  pid: number;
  parent_pid: number | null;
  /** Depth below the node's root process. Indent by this — the parent may be
   * absent from the list, since the sampler caps processes recorded per sample. */
  depth: number;
  name: string;
  cmd: string | null;
  cpu: number;
  cpu_seconds: number;
  resident: number;
  footprint: number;
  virtual: number;
  started_at: number | null;
}

export interface StatsHistory {
  /** Window actually served (epoch ms) — the server clamps, so trust this over
   * whatever was requested. */
  start: number;
  end: number;
  bucket_secs: number;
  /** Metrics these samples carry, in picker order. */
  available_metrics: MemoryMetric[];
  buckets: StatsBucket[];
  processes: ProcessSeries[];
  processes_omitted: number;
  tree: ProcessRow[];
  /** How long the daemon keeps node aggregates (seconds). Build window presets
   * from this rather than a local copy — a hardcoded cap silently stops matching
   * the daemon's GC. */
  retention_secs: number;
  /** How long per-process rows are kept (seconds) — shorter than
   * `retention_secs`, so a by-process chart over a longer window is legitimately
   * empty before that boundary. */
  process_retention_secs: number;
}

/** One-shot credential for opening a terminal WebSocket. */
export interface PtyTicket {
  ticket: string;
  expires_in_ms: number;
  /** True when a live session with this id was waiting — i.e. the shell
   *  survived whatever disconnected us, and attaching resumes it. */
  resumed: boolean;
  /**
   * True when the request's `prompt` went to the launch. "Ask before typing
   * it", not "it was sent": the agent's wrapper may still have declined it, so
   * the window claims it with `ptyTakeLaunchPrompt` once the agent is up and
   * types it only if that claim succeeds. False, or absent from an older
   * daemon, means type it.
   */
  prompt_at_launch?: boolean;
}

/**
 * A worktree's stored panes, as the daemon holds them.
 *
 * The daemon never looks inside `layout` — see `migrate_v15_pane_layouts` — so
 * this is `unknown` here too rather than `PaneLayout`: it is data that has been
 * round-tripped through a database and possibly written by a different build,
 * and `parseLayout` is the gate it goes through.
 */
export interface PaneLayoutDoc {
  /** `0` means the worktree has no stored layout. No stored row carries it. */
  version: number;
  /** `null` exactly when `version` is 0. */
  layout: unknown | null;
}

/**
 * What a layout save did.
 *
 * A conflict is not an error and is deliberately not thrown: it is the hand-off
 * case, and it carries the winning document so the loser can adopt it in the
 * same round trip.
 */
export type LayoutSaveResult =
  | { ok: true; doc: PaneLayoutDoc }
  | { ok: false; conflict: PaneLayoutDoc };

/** One local file a pane can be pointed at. See `api.viewableFiles`. */
export interface ViewableFile {
  /** Worktree-relative path — the row's label, and what `fileStat` takes. */
  name: string;
  /** Absolute URL on the file origin, which is **not** this page's origin: the
   *  bytes are served from a host the management API is not on, so a `fetch` of
   *  this URL from here is opaque by design. Only a pane ever loads it. */
  url: string;
  /** Modification time, milliseconds. The list is already sorted by it. */
  mtimeMs: number;
}

export interface ViewableFiles {
  /** False when the daemon cannot serve files (its Caddy route is not up). The
   *  list is then empty for a reason worth showing rather than an empty state. */
  ready: boolean;
  files: ViewableFile[];
  /**
   * The `<origin>/<grant>/` prefix every `url` above is under, or `null` when
   * `ready` is false.
   *
   * This is what lets a pane recognise a file URL it was never handed a path for —
   * a relative link followed inside a deck, or a file the `open` shim pushed — and
   * turn it back into the worktree-relative path `fileStat` takes. It cannot be
   * derived here: the grant is opaque and the file origin is not this page's. See
   * `filePathIn` in `panes/model.ts`.
   *
   * It is a capability, not a label: it reads every *servable* file in the worktree,
   * which is more than the rows above (they are filtered to the *viewable* kinds).
   * Why that is disclosed to a caller of this route is argued where it is answered,
   * in `list_viewable` (`veld-daemon/src/files.rs`).
   */
  root: string | null;
}

/** A watched file's timestamp. See `api.fileStat`. */
export interface FileStat {
  mtimeMs: number;
  size: number;
}

/**
 * A text file the file pane may show, read through the management origin. See
 * `api.fileText`.
 *
 * Read here — on `/ide`'s own origin — rather than from the file origin a browser
 * pane loads, because a file pane *renders* what it reads into this page. The file
 * origin also serves agent-authored HTML, so nothing it returns may ever be trusted
 * with a way back in; this route returns text, and the pane decides how to draw it.
 */
export interface FileMeta {
  /** How the daemon displays it: worktree-relative inside the worktree, absolute
   *  outside. Also the identity a file tab is matched by (`openFileTab`). */
  path: string;
  absPath: string;
  etag: string;
  mtimeMs: number;
  size: number;
  insideWorktree: boolean;
}

export interface FileText extends FileMeta {
  text: string;
}

/**
 * One read of a file pane, as the pane needs to tell the cases apart.
 *
 * Not `request`'s thrown `Error`, because the *status* is the message here: 404 is
 * "not found or not allowed" (one status for every refusal, as the file origin
 * does), 413 is too large and 415 is binary — three different sentences in the
 * pane, which a flattened error string cannot carry.
 */
export type FileTextResult =
  | { kind: "text"; file: FileText }
  | { kind: "unchanged"; etag: string }
  | { kind: "error"; status: number; message: string };

/** One row of the Changed files list. See `api.worktreeChanges`. */
export interface ChangedFile {
  /** Worktree-relative. */
  path: string;
  status: "added" | "modified" | "deleted" | "renamed" | "untracked";
  oldPath?: string;
}

export interface WorktreeChanges {
  /** The merge-base the list is relative to, or `null` when no default branch
   *  could be found — then it is only what is uncommitted. */
  base: string | null;
  /** The ref the base was found from (`origin/main`…), when there was one. */
  baseRef?: string | null;
  /** The list was cut at the daemon's row cap. */
  truncated?: boolean;
  files: ChangedFile[];
}

/**
 * A file's changed lines, for the code view's gutter. 1-based, new-side lines;
 * ranges are inclusive. `deleted` names the line each deletion comes *after* —
 * git's `+N,0` — so `0` is a deletion above line 1.
 */
export interface FileLineChanges {
  added: [number, number][];
  modified: [number, number][];
  deleted: number[];
}

/** A file's text at the base its gutter markers are measured from. `base` is the
 *  merge-base sha, `HEAD`, or null in a repository with no commits. */
export interface FileBase {
  base: string | null;
  text: string | null;
}

/** Where a URL from a terminal is going. See `api.ptyOpenUrl`. */
export interface PtyOpenUrl {
  target: "pane" | "system";
  /** Why it is not a pane — the exempt list, the preference, or no attached
   *  window. Absent for `pane`. */
  reason?: string;
}

/**
 * Which command a config-declared pane runs.
 *
 * `fresh` mints a new token and runs the pane's `argv`/`shell`; `resume` runs
 * its `resume` command under the token the pane launched with. The daemon
 * refuses `resume` for a pane that never launched rather than quietly starting
 * a fresh one — a silent fallback would begin a new billable conversation and
 * read to the user as the old one having been lost.
 *
 * `adopt` also runs the pane's `resume` command, but under a token the *user
 * picked* out of `paneSessionOptions` — a session this pane never started. It
 * carries `sessionToken` and is the only mode that does; the daemon validates
 * that value before it reaches a command, because unlike the other two it comes
 * from a request body rather than from veld's own ledger.
 */
export type PaneLaunchMode = "fresh" | "resume" | "adopt";

/** One earlier session a pane could adopt. Mirrors `SessionRow` in
 *  `crates/veld-daemon/src/pane_sessions.rs`. */
export interface PaneSessionRow {
  /** What the daemon substitutes into `${veld.pane.token}`. */
  value: string;
  /** What to show. The script's second tab-separated field, or the value. */
  label: string;
  /** A quieter second line, when the script wrote a third field. */
  detail?: string;
  /** Whether a pane in this worktree currently has this session open. The
   *  daemon computes it — the client is never told a pane's token, so it
   *  cannot — and `resolve_pane` refuses the adopt regardless. This is only so
   *  the row can say so *before* the click. */
  in_use?: boolean;
}

/** One pane's answer from `paneSessionOptions`. Mirrors `PaneSessionsView`. */
export interface PaneSessionsView {
  /** The `ide.panes[].id` this belongs to. */
  id: string;
  /** The picker's entry-point text, from `sessions.label`. */
  label: string;
  /** Whether clicking the pane opens the picker instead of starting fresh
   *  (`sessions.ask_first`, default true). A picker behind a small control is
   *  one most people never find, and "you already have a conversation about
   *  this" is what somebody needs told *before* starting a second one. */
  ask_first: boolean;
  /** `ok` has rows; `empty` ran fine and found none, so offer no picker;
   *  `failed`/`timeout` offer it and explain; `off` means the machine has
   *  project commands turned off. */
  state: "ok" | "empty" | "failed" | "timeout" | "off";
  sessions: PaneSessionRow[];
  /** Why, for the non-`ok` states — and for `ok`, what had to be dropped. */
  message?: string;
}

/**
 * A run address. **The name alone is not one.**
 *
 * Environments are unique per project, not globally: two repos both checked
 * out on `main` each get an environment called `main` (the desktop start
 * endpoint derives the run name from the worktree alias, and aliases are only
 * de-duplicated within one repo). The daemon used to resolve a bare name
 * against every project and take the first hit, so stopping one repo's `main`
 * could tear down another's — it now requires the project and 404s on a
 * mismatch. Every run-addressed call takes this pair.
 *
 * `projectRoot` is the `project_root` of the `/api/environments` project the
 * run was read from — for a desktop worktree, its checkout path (see
 * `runsForWorktree`).
 */
export interface RunRef {
  name: string;
  projectRoot: string;
}

/** `{ name, projectRoot }` for a run listed under a project. */
export function runRef(projectRoot: string, run: { name: string }): RunRef {
  return { name: run.name, projectRoot };
}

/** Path segment for a run's name. */
export const runPath = (run: RunRef) => encodeURIComponent(run.name);

/** The `project_root=…` query string every run-addressed call must carry. */
export const runScope = (run: RunRef) =>
  new URLSearchParams({ project_root: run.projectRoot }).toString();

/**
 * The most useful message a failed response carries.
 *
 * **The daemon has two error shapes**, and reading only one of them threw the
 * actionable half away: the management and desktop routers answer with
 * `{"error": "…"}`, while the share router returns a bare `text/plain` body
 * (`(StatusCode, String)` in `crates/veld-daemon/src/share/api.rs`). Sharing's
 * refusals are exactly the ones worth reading — "run 'x' has no services opted
 * into peer sharing. Add `"share": { "expose": ["peer"] }` …" is the whole fix —
 * and they surfaced as `400 Bad Request`, which reads as a bug in Veld rather than
 * as a config that has not opted in.
 *
 * Read as text once (a body can only be consumed once), then try JSON on it.
 * Anything that looks like a page rather than a message falls back to the status,
 * since a proxy's HTML error page is not something to paste into a toast.
 */
export async function errorMessage(res: Response): Promise<string> {
  const status = `${res.status} ${res.statusText}`.trim();
  let raw = "";
  try {
    raw = (await res.text()).trim();
  } catch {
    return status;
  }
  if (!raw || raw.startsWith("<")) return status;
  try {
    const body = JSON.parse(raw);
    if (body && typeof body.error === "string" && body.error) return body.error;
  } catch {
    // Not JSON: the plain-text shape below.
  }
  // Long enough for the daemon's multi-sentence refusals, capped so a runaway body
  // can't become the whole toast. Backs off a code unit when the cut lands between
  // a surrogate pair — the daemon quotes paths and worktree aliases, and those can
  // hold an emoji, which would otherwise render as U+FFFD.
  if (raw.length <= 600) return raw;
  const cut = /[\uD800-\uDBFF]$/.test(raw.slice(0, 600)) ? 599 : 600;
  return `${raw.slice(0, cut)}…`;
}

/** Where a machine-overridable var's effective value came from. */
export type ConfigVarScope = "project" | "worktree" | "default" | "unset";

/**
 * One machine-overridable var as the daemon reports it.
 *
 * `value` is already **display-safe**: a var declared `secret` arrives as a
 * description (`<secret, from environment variable PGPASS>`), never as the
 * value. There is no endpoint that returns the real one — its only egress is
 * into a child process's environment at run start.
 */
export interface ConfigVar {
  name: string;
  /** Which layer supplied `value`. `unset` means nothing did. */
  from: ConfigVarScope;
  /** Display string, or null when the var has no value at all. */
  value: string | null;
  secret: boolean;
  /** The config's own fallback, display-safe, or null when there is none. */
  default: string | null;
  choices: string[] | null;
  description: string | null;
  prompt: string | null;
}

export interface ConfigVarList {
  /** Identifies the project across all of its worktrees. */
  projectId: string;
  /** The checkout these values were read for. */
  worktree: string;
  vars: ConfigVar[];
}

/** A var a pending start needs and this machine has not answered. */
export interface RequiredConfigVar {
  name: string;
  /** The declared prompt, description, or a generic fallback. */
  question: string;
  choices: string[] | null;
  secret: boolean;
  /** A stored answer exists but the config's `choices` no longer allow it. */
  stale: boolean;
}

export interface SetConfigVarBody {
  project: string;
  name: string;
  value?: string;
  env?: string;
  file?: string;
  shell?: string;
  /** Scope to this checkout instead of every worktree of the project. */
  worktree?: boolean;
}

/**
 * Whether this machine is being held awake, and whether it *can* be.
 *
 * `supported: false` is a fact about the machine, not a failure — a Linux box
 * without `systemd-inhibit` has no way to ask — so `unsupported_reason` carries
 * a sentence the UI can show instead of a control that would fail on click.
 */
export interface CaffeinateState {
  supported: boolean;
  unsupported_reason?: string | null;
  active: boolean;
  started_at?: string;
  /** RFC3339, or `null` for "until I turn it off". Absent when not active. */
  expires_at?: string | null;
  /** Seconds left at the moment the daemon answered. `null` when unlimited. */
  remaining_secs?: number | null;
  /**
   * Which OS the daemon is on. The UI composes its own copy from this rather
   * than being handed a sentence, so "on mains power only" can never be shown to
   * a Linux user, whose lid-closed sleep is already covered unprivileged.
   */
  platform: "macos" | "linux" | "other";
  /**
   * Whether the battery/lid-closed half is *possible* here — macOS with a
   * privileged helper. Always false on Linux, where there is nothing to add.
   */
  battery_capable: boolean;
  /**
   * Whether that half is *in force* right now. Distinct from `battery_capable`
   * on purpose: a lease whose renewals start failing sets this back to false
   * while the machine stays capable, and the difference is exactly what the user
   * needs to know before shutting the lid.
   */
  covers_battery: boolean;
  /**
   * Which reasons are holding the machine awake. `"sharing"` is the automatic
   * one — a live share — and it is the case the copy has to name, because a lit
   * coffee cup nobody lit is the surprise this whole feature has to pay for.
   */
  reason: "manual" | "sharing" | "both" | "none";
  /** Where this machine's power is coming from, measured rather than assumed. */
  power_source: "mains" | "battery";
  /**
   * Whether this machine has a battery at all. A desktop gets no "on battery"
   * settings rows — a control that can never apply is worse than no control.
   */
  has_battery: boolean;
  /** Does a shut lid keep this machine awake right now. */
  covers_lid: boolean;
  /**
   * Why it does not, when it does not — and the reason this is not a boolean.
   * `"no_helper"` is the only one that should ever point at `veld self setup
   * privileged`: `"automatic"` means veld deliberately never asked (one click on
   * a duration buys it), and `"setting"` means it was told not to. Reporting a
   * fault for something never attempted is what these three prevent.
   */
  lid_gap?: "automatic" | "setting" | "no_helper" | null;
  /**
   * Sharing is live, but the automatic hold has had its allowance for this share
   * — the cap ran out, or somebody switched it off. Said rather than left to be
   * inferred from a cup that quietly stopped glowing.
   */
  sharing_spent: boolean;
  /**
   * The inhibitor could not be started at all. Distinct from `sharing_spent`,
   * which is the feature working as configured — this is it not working, and
   * telling somebody their allowance "comes back with the next share" would be
   * reassurance for a machine that is not holding anything.
   */
  hold_failed: boolean;
  /**
   * Whether the automatic hold's deadline is the shares' own expiry rather than
   * the "For at most" cap. Either can be the shorter one: with the default pair
   * (4h peer / 2h web against a 2h mains cap) the cap binds and this is `false`,
   * while a `--ttl`, a project's shorter override, or a raised cap makes it
   * `true`. Copy that attributes the countdown to the cap is wrong whenever it
   * is `true`.
   *
   * **Only meaningful while `reason` is `"sharing"`. Gate on that, not on this
   * field alone.** The daemon also sends `true` under `"both"`, where it still
   * describes the automatic deadline — but `remaining_secs` there is
   * `expires_at()`, the *later* of the manual and automatic deadlines, so it is
   * usually the manual hold's number. Attributing that to the share is the exact
   * mis-attribution this field exists to prevent, and it shipped once already
   * (the sharing panel, caught in review). So no consumer reads this field
   * alone: the two UI ones go through `attributesToShares` in
   * `shared/useCaffeinate.ts`, which is where the rule lives and is tested, and
   * `veld network share` / `veld self doctor` pair it with `reason == "sharing"` in Rust.
   *
   * Also `true` for **any** number of live shares: it is derived from the latest
   * expiry across all of them, which is why the copy says "your shares" rather
   * than naming one.
   */
  sharing_bound_by_share: boolean;
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const mutating = init?.method && init.method !== "GET";
  const res = await fetch(path, {
    ...init,
    headers: {
      ...(init?.body ? { "Content-Type": "application/json" } : {}),
      // CSRF gate: the daemon rejects mutations without this custom header.
      ...(mutating ? { "X-Veld-Request": "1" } : {}),
      ...init?.headers,
    },
  });
  if (!res.ok) throw new Error(await errorMessage(res));
  if (res.status === 204 || res.status === 202) return undefined as T;
  return (await res.json()) as T;
}

/**
 * A backup artifact as the daemon lists it (`veld_core::db::backup::Artifact`).
 */
export interface BackupArtifact {
  path: string;
  takenAt: string;
  schemaVersion: number;
  bytes: number;
  ownerOnly: boolean;
}

/**
 * The health of veld's *own* database, and of the copies it keeps of it.
 *
 * Mirrors `HealthView` in `crates/veld-daemon/src/dbhealth.rs`. Every field a
 * stale daemon might not send is optional, and the states are compared as
 * strings rather than as a union of literals for the same reason: a daemon newer
 * than this bundle may name a state it has never heard of, and the renderer's job
 * is then to say "something is wrong" rather than to crash or to claim health.
 */
export interface DbHealth {
  checkedAt?: string | null;
  database: {
    /** `"ok"` · `"corrupt"` · `"io"` — treat anything but `"ok"` as a fault. */
    state: string;
    detail?: string;
    firstSeen?: string | null;
    lastSeen?: string | null;
    hits: number;
    path: string;
  };
  backups: {
    /** `"ok"` · `"failing"` · `"overdue"` · `"off"` · `"unknown"`. */
    state: string;
    lastOk?: string | null;
    lastError?: string | null;
    lastAttempt?: string | null;
    consecutiveFailures: number;
    newest?: BackupArtifact | null;
    intervalMinutes: number;
  };
  restore: {
    /** What a restore would put back, already deep-checked by the daemon. */
    candidate?: BackupArtifact | null;
    /** Whether the daemon comes back on its own after the restore restarts it. */
    restartsAutomatically: boolean;
    /** The command that brings it back when it will not do so itself. */
    restartHint?: string | null;
  };
  /** Present when nobody has been told about this fault yet. */
  notify?: { id: string; title: string; body: string } | null;
}

export interface RestoreDbResult {
  restoredFrom: string;
  previousMovedTo?: string | null;
  schemaVersion: number;
  restartsAutomatically: boolean;
  /** The command to run when the daemon will not come back on its own. */
  restartHint?: string | null;
}

export const api = {
  environments: () => request<EnvironmentList>("/api/environments"),
  /** Each live terminal's agent, at its latest reported state. */
  agentOverview: () =>
    request<{
      /** When the answering daemon started (RFC 3339). */
      started_at?: string;
      agents: {
        session_id: string;
        worktree_id: number;
        state: string;
        held?: boolean;
        /** When `state`/`held` last changed (RFC 3339). */
        since?: string;
      }[];
    }>("/api/engine/overview"),
  /** Pure read (no reconciliation) — kept for consumers that must not
   *  trigger git; the app itself polls refreshRepos. */
  repos: () => request<RepoList>("/api/repos"),
  /**
   * Reconcile worktree rows with git and return the fresh list — the poll
   * target. A POST (CSRF-gated) because it spawns git server-side; debounced
   * by the daemon, so several clients polling stay cheap.
   */
  refreshRepos: () => request<RepoList>("/api/repos/refresh", { method: "POST" }),
  /**
   * Whether veld's own database is intact and being backed up. A GET, so it
   * keeps answering on a daemon whose database is refusing writes.
   */
  dbHealth: () => request<DbHealth>("/api/db-health"),
  /**
   * Claim a pending fault notification, so several open windows raise one
   * system banner between them rather than one each.
   *
   * `claimed: false` means another window got there first — **do not show the
   * notification**. The daemon settles the race under a lock; the caller's job
   * is to honour the answer.
   */
  markDbHealthNotified: (id: string) =>
    request<{ claimed: boolean }>("/api/db-health/notified", {
      method: "POST",
      body: JSON.stringify({ id }),
    }),
  /**
   * Put the newest restorable backup back. The daemon restarts itself
   * afterwards, so the next few polls are expected to fail — that is the
   * offline notice's job, not an error to report.
   */
  restoreDb: () => request<RestoreDbResult>("/api/db-health/restore", { method: "POST" }),
  importRepo: (path: string) =>
    request<Repo>("/api/repos/import", {
      method: "POST",
      body: JSON.stringify({ path }),
    }),
  removeRepo: (root: string) =>
    request<void>("/api/repos", {
      method: "DELETE",
      body: JSON.stringify({ root }),
    }),
  /**
   * Bring the repo's main checkout up to date with `origin/<default>`: fetch,
   * then fast-forward-only. Human-initiated only — this is the top bar's
   * "update main" action, and the daemon refuses to touch a dirty tree, a
   * repo root not on the default branch, or a root with a live run.
   * Returns the fresh repo, so the staleness badge clears in the same trip.
   */
  updateMain: (root: string) =>
    request<Repo>("/api/repos/update-main", {
      method: "POST",
      body: JSON.stringify({ root }),
    }),
  /**
   * Discard the repo root's uncommitted changes so `updateMain` can
   * fast-forward it: tracked files reset to HEAD, untracked files removed.
   * Returns the post-revert status. Destructive — the UI must ask first.
   */
  revertRepoRoot: (root: string) =>
    request<WorktreeGitStatus>("/api/repos/revert-root", {
      method: "POST",
      body: JSON.stringify({ root }),
    }),
  /**
   * Create a worktree.
   *
   * `emoji`/`marker_color` are the create dialog's marker pick. Sent with the create
   * rather than patched after it so the checkout never appears in the rail carrying
   * the daemon's assigned marker for a poll before changing to the chosen one; omit
   * them and the daemon assigns.
   */
  /**
   * The branches a worktree can be created from — local and remote-tracking.
   *
   * A GET that does not fetch. See {@link RepoBranches}.
   */
  repoBranches: (root: string) =>
    request<RepoBranches>(
      `/api/repos/branches?repo_root=${encodeURIComponent(root)}`,
    ),
  createWorktree: (body: {
    repo_root: string;
    branch: string;
    /**
     * Superseded by `source`, and still sent — but **not for the reason it
     * looks like.** This bundle is compiled into the daemon binary it talks to
     * (`build.rs` → `include_str!` in `management.rs`), so a new UI can never
     * meet an old daemon; the skew that does happen is the reverse, a cached
     * tab against a new daemon, which the *daemon's* fallback handles. What
     * this field buys is a documented contract for anything else POSTing here.
     * `source` wins wherever both are present.
     */
    create_branch: boolean;
    /** Where the checkout comes from. See {@link CreateWorktreeSource}. */
    source?: CreateWorktreeSource;
    alias?: string;
    /** What the rail shows. Omit (or send `""`) to render the alias. */
    display_name?: string;
    /**
     * Whether the user typed `display_name` rather than the dialog borrowing it
     * from the prompt. A typed name is kept: no agent renames the worktree.
     */
    name_chosen?: boolean;
    /**
     * The lane to file it under — sent with the create, not patched after, so a
     * "＋" in a lane header cannot produce a worktree that shows up in the wrong
     * section first (or stays there if the follow-up fails).
     */
    lane?: string;
    emoji?: string;
    marker_color?: string;
    /**
     * The outfit profile to pin it to. **Omit the key** to follow the clone's
     * profile — an empty string is not that, it names a profile.
     */
    outfit?: string;
    /**
     * A token of the caller's choosing, so it can ask
     * `api.createProgress` how far this create has got while the request
     * is still open. Omit it and nothing is recorded.
     */
    progress_key?: string;
    /**
     * The agent for the daemon to start as soon as the checkout exists, on
     * `prompt` — the files' paths already in it. The answer's `handoff` says
     * whether it did (`started`, under `session_id`); absent, the start is the
     * window's.
     */
    agent_start?: { pane: string; session_id: string; prompt: string };
  }) =>
    request<CreatedWorktree>("/api/worktrees", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  /** Where the create sent with `progress_key: key` has got. See {@link CreateProgress}. */
  createProgress: (key: string) =>
    request<CreateProgress>(`/api/worktrees/progress/${encodeURIComponent(key)}`),
  /**
   * Partial update — any combination of alias, display_name, emoji, marker_color
   * and lane.
   *
   * Lane assignment rides here rather than on its own endpoint because
   * `Db::patch_worktree` is the one owner of worktree-row edits. Send `lane: ""`
   * to ungroup, and `display_name: ""` to go back to rendering the alias — for
   * both, omitting the key means "leave it alone" and sending `""` is a change.
   */
  patchWorktree: (
    id: number,
    patch: {
      alias?: string;
      display_name?: string;
      emoji?: string;
      marker_color?: string;
      lane?: string;
    },
  ) =>
    request<Worktree>(`/api/worktrees/${id}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
    }),
  /**
   * What the marker picker may offer: the glyph allowlist and how many hues
   * exist. Served by the daemon rather than duplicated here so the picker and
   * the server-side allowlist can't drift.
   *
   * `colors` are the literal values the picker offers. Not the set of *storable*
   * values — the daemon accepts any `#rrggbb`, so a custom colour is a UI addition
   * rather than a schema change.
   */
  worktreeEmoji: () =>
    request<{ emoji: string[]; colors: string[] }>("/api/worktree-emoji"),
  /**
   * Move a checkout to the trash (202) — or, with `force`, delete it outright.
   *
   * Binning deletes nothing: the checkout stays on disk until its retention expires
   * or it is deleted explicitly, so this returns immediately and restoring is a real
   * undo. Forcing is inline (204/422/409) because it answers a refusal the user has
   * already been shown.
   */
  deleteWorktree: (id: number, force: boolean) =>
    request<void>(`/api/worktrees/${id}?force=${force}`, { method: "DELETE" }),
  /**
   * The git dirty state of a worktree: the files that would stop
   * `git worktree remove` from succeeding. Fetched on demand by the trash and
   * delete flows, not carried on the (polled) listing.
   */
  worktreeGitStatus: (id: number) =>
    request<WorktreeGitStatus>(`/api/worktrees/${id}/status`),
  /**
   * Discard a worktree's uncommitted changes so its deletion can succeed:
   * tracked files (staged and unstaged) are reset to HEAD and untracked files
   * are removed. Ignored files are left alone. Returns the post-revert status,
   * so the caller can confirm the checkout is now clean. Destructive — the
   * UI must ask before calling this.
   */
  revertWorktree: (id: number) =>
    request<WorktreeGitStatus>(`/api/worktrees/${id}/revert`, { method: "POST" }),
  /**
   * Take a worktree out of the trash. Fails with 404 only if an explicit deletion
   * already got there.
   */
  restoreWorktree: (id: number) =>
    request<Worktree>(`/api/worktrees/${id}/restore`, { method: "POST" }),
  /** Move a discovered worktree into the rail proper. */
  adoptWorktree: (id: number) =>
    request<Worktree>(`/api/worktrees/${id}/adopt`, { method: "POST" }),
  /**
   * Delete a trashed worktree now instead of waiting for its retention (202).
   * `409` if it is not in the trash — this is not a shortcut past the confirmation.
   */
  deleteTrashedWorktree: (id: number) =>
    request<void>(`/api/worktrees/${id}/delete`, { method: "POST" }),
  /** Delete every trashed worktree of a repo now. */
  emptyTrash: (repo_root: string) =>
    request<{ queued: number }>(
      `/api/trash?repo_root=${encodeURIComponent(repo_root)}`,
      { method: "DELETE" },
    ),
  /** Clear a recorded deletion failure — the user has read it. */
  dismissTrashError: (id: number) =>
    request<void>(`/api/worktrees/${id}/trash-error`, { method: "DELETE" }),
  /**
   * Rewrite the manual worktree order for a repo.
   *
   * Send the **full order being displayed**, as paths: paths because
   * `worktrees.id` is a reused rowid, and the full list because that makes the
   * write idempotent — omitted paths go back to unplaced.
   */
  reorderWorktrees: (repo_root: string, order: string[]) =>
    request<void>("/api/worktree-order", {
      method: "POST",
      body: JSON.stringify({ repo_root, order }),
    }),
  /**
   * Rewrite the manual project order.
   *
   * Send the **full order being displayed**, as repo roots. Roots the daemon does
   * not recognise are ignored and roots omitted keep their relative order after
   * the listed ones — so a client that polled before a project was imported cannot
   * unplace it, and the answer is always a total order.
   */
  reorderProjects: (order: string[]) =>
    request<void>("/api/repo-order", {
      method: "POST",
      body: JSON.stringify({ order }),
    }),
  createLane: (repo_root: string, name: string) =>
    request<{ lane: Lane }>("/api/lanes", {
      method: "POST",
      body: JSON.stringify({ repo_root, name }),
    }),
  renameLane: (repo_root: string, from: string, name: string) =>
    request<void>(`/api/lanes/${encodeURIComponent(from)}`, {
      method: "PATCH",
      body: JSON.stringify({ repo_root, name }),
    }),
  /** Delete a lane. Its members are ungrouped, never removed. */
  deleteLane: (repo_root: string, name: string) =>
    request<void>(
      `/api/lanes/${encodeURIComponent(name)}?repo_root=${encodeURIComponent(repo_root)}`,
      { method: "DELETE" },
    ),
  reorderLanes: (repo_root: string, order: string[]) =>
    request<void>("/api/lane-order", {
      method: "POST",
      body: JSON.stringify({ repo_root, order }),
    }),
  /**
   * Every setting's **effective** value — the daemon merges its own defaults
   * under whatever is stored, so this is always a complete document and the UI
   * holds no defaults of its own. That is deliberate: a default duplicated in
   * TypeScript is a default that drifts from the Rust one.
   */
  settings: () => request<{ settings: SettingsDoc }>("/api/settings"),
  /**
   * What each setting *is* — its title, its help, the group it belongs to, the
   * shape and the choices a surface should offer. See `shared/catalog.ts`.
   *
   * A separate document from {@link settings} because it answers a different
   * question and changes on a different schedule: values change when a human
   * changes them, descriptions change when the daemon is upgraded. The settings
   * dialog renders from this rather than from hand-written rows, which is what
   * makes adding a setting a Rust-only edit.
   */
  catalog: () => request<SettingsCatalog>("/api/settings/catalog"),
  /**
   * Whether this machine is currently being kept awake.
   *
   * Machine-wide, not per-run or per-client: the thing being held awake is the
   * laptop, so every window sees the same answer and turning it off in one
   * turns it off everywhere.
   */
  caffeinate: () => request<CaffeinateState>("/api/caffeinate"),
  /**
   * Keep this machine awake for `durationSecs`, or indefinitely when `null`.
   *
   * Replaces a running session rather than erroring, so picking a different
   * duration is one click and never leaves a gap in which the machine could
   * suspend. Returns the new state — the countdown shown comes from the daemon,
   * never from a locally-computed deadline.
   */
  startCaffeinate: (durationSecs: number | null) =>
    request<CaffeinateState>("/api/caffeinate", {
      method: "POST",
      body: JSON.stringify({ duration_secs: durationSecs }),
    }),
  /** Let this machine sleep again. Idempotent — turning off what is already off
   *  succeeds, so two windows clicking it don't produce an error in the slower. */
  stopCaffeinate: () =>
    request<CaffeinateState>("/api/caffeinate", { method: "DELETE" }),
  /**
   * Write only the keys given. A patch rather than a replacement, so two windows
   * with the settings surface open cannot revert each other's unrelated edits.
   *
   * Returns the full effective document, which is the point: the daemon clamps
   * out-of-range numbers, and a control that kept showing the requested value
   * would sit at a number the daemon never stored.
   */
  patchSettings: (patch: SettingsDoc) =>
    request<{ settings: SettingsDoc }>("/api/settings", {
      method: "PATCH",
      body: JSON.stringify(patch),
    }),
  /**
   * What this user has done about each promotion, plus when they first opened
   * the IDE.
   *
   * The daemon has no idea what a promotion is — it stores opaque ids against
   * `dismissed`/`read` and hands back the arrival stamp, and every decision made
   * from that (which are unread, which predate the user, which may prompt) is
   * `model.ts`'s. Same split as `pane_layouts`: adding a promotion is a UI-only
   * change, and an older daemon serving a newer bundle still works.
   *
   * A `POST` because it *stamps* `first_use` on first contact, and a safe method
   * with that side effect is reachable from any page via a bare `<img src=…>`.
   */
  promotionState: () =>
    request<{ states: Record<string, "dismissed" | "read">; first_use: string }>(
      "/api/promotions/state",
      { method: "POST" },
    ),
  /**
   * Record a state for promotions. A monotone merge server-side — `read` wins
   * over `dismissed` and neither is undone — so two windows acting on the same
   * card converge instead of one overwriting the other.
   */
  markPromotions: (ids: string[], state: "dismissed" | "read") =>
    request<{ states: Record<string, "dismissed" | "read"> }>("/api/promotions/mark", {
      method: "POST",
      body: JSON.stringify({ ids, state }),
    }),
  /**
   * The shells this machine offers for `terminal.shell`, plus what `"auto"`
   * resolves to. Read once when the settings dialog opens: a client cannot work
   * either out itself — a browser has no `$SHELL`, and Veld Desktop's is
   * Electron's, not the user's terminal's.
   */
  shells: () => request<ShellList>("/api/shells"),
  /**
   * Ask whether the shim actually wins in the chosen shell. Costs a login shell,
   * so it is a separate call from the list and is made only when the settings
   * surface is open.
   *
   * A `POST` even though it reads: it spawns the user's shell, and a safe method
   * with that side effect is reachable from any page the user visits via a bare
   * `<img src=…>`. The method is what makes `request` send `X-Veld-Request`, which
   * is the header the daemon requires. The daemon single-flights it and caches the
   * answer for ten seconds, so pasting the suggested line and reopening the dialog
   * still shows the change.
   */
  shellIntercept: () =>
    request<ShellIntercept>("/api/shells/intercept", { method: "POST" }),
  /**
   * Whether the Claude Code a terminal would run loads Veld's mod — `veld self doctor`'s
   * question, asked before the IDE offers to switch. A `POST` for
   * `shellIntercept`'s reason: it runs `claude`. Cached by the daemon for a minute.
   */
  claudeModCheck: () => request<ClaudeModCheck>("/api/claude-mod/check", { method: "POST" }),
  /**
   * Open the OS folder picker (hosted by the daemon — it runs in the user's
   * GUI session). Resolves to the chosen absolute path, or null on cancel.
   * Throws on: no picker backend (501), backend failure (500), another
   * picker already open (409), or the 10-minute timeout (408).
   *
   * `purpose` selects the dialog's prompt from a small server-known set
   * (`pick_directory_prompt` in `desktop.rs`) — never free text, so a caller
   * cannot inject anything into the native dialog's title.
   */
  pickDirectory: async (
    purpose?: "worktree-storage" | "backup-dir",
  ): Promise<string | null> => {
    const qs = purpose ? `?purpose=${encodeURIComponent(purpose)}` : "";
    const res = await fetch(`/api/pick-directory${qs}`, {
      method: "POST",
      headers: { "X-Veld-Request": "1" },
    });
    if (res.status === 204) return null;
    if (!res.ok) throw new Error(await errorMessage(res));
    return ((await res.json()) as { path: string }).path;
  },
  /**
   * Start a run in a worktree. `run_name` names the environment: the daemon
   * defaults it to the worktree alias when omitted, which is a *silent* choice —
   * every caller here sends it so the name can be shown before the start (see
   * `startRunName`).
   */
  startRun: (
    worktreeId: number,
    start: { preset?: string; selections?: string[]; run_name?: string },
  ) =>
    request<void>(`/api/worktrees/${worktreeId}/start`, {
      method: "POST",
      body: JSON.stringify(start),
    }),
  stopRun: (run: RunRef) =>
    request<void>(`/api/environments/${runPath(run)}/stop?${runScope(run)}`, {
      method: "POST",
    }),
  restartRun: (run: RunRef) =>
    request<void>(`/api/environments/${runPath(run)}/restart?${runScope(run)}`, {
      method: "POST",
    }),
  runAction: (run: RunRef, action: string, node?: string) =>
    request<void>(`/api/environments/${runPath(run)}/action?${runScope(run)}`, {
      method: "POST",
      body: JSON.stringify(node ? { action, node } : { action }),
    }),
  /**
   * Evaluate a worktree's `status` extensions and return what they printed.
   *
   * A POST because it **runs project-declared commands** — the same reason
   * `runAction` is one. The daemon single-flights per extension, so several
   * windows asking at once spend one child process; a call inside an
   * extension's own `refresh_seconds` is answered from that run rather than
   * starting another, with `age_seconds` saying so.
   *
   * Returns an empty list when the machine's `extensions.autoRefresh` setting
   * is off, or when the worktree has no loadable veld.json.
   */
  extensionStatus: (
    worktreeId: number,
    opts?: {
      /** The user asked: ignore the declared interval and re-run. Bounded
       *  server-side by a 3s floor, so click-spam cannot fork a process per
       *  click. */
      force?: boolean;
      /** Force only this extension; the rest answer from what they had. */
      id?: string;
    },
  ) => {
    const q = new URLSearchParams();
    if (opts?.force) q.set("force", "true");
    if (opts?.id) q.set("id", opts.id);
    const qs = q.size > 0 ? `?${q}` : "";
    return request<{ items: ExtensionStatus[] }>(
      `/api/worktrees/${worktreeId}/extensions/status${qs}`,
      { method: "POST" },
    );
  },
  /**
   * Run an `action` extension the user clicked.
   *
   * Only ever sends the **id**; the daemon looks the command up in the
   * project's config. Throws with the tool's own message when the binary is
   * missing or the command fails within its grace window — an editor launcher
   * that is still running when the window closes counts as success.
   */
  activateExtension: (
    worktreeId: number,
    id: string,
    // `file`/`line`: only for an action whose `accepts` is `"file"`. The daemon
    // refuses the mismatch in both directions rather than ignoring it, so do not
    // send these speculatively. `file` may be relative to the worktree root; what
    // the command receives is always the resolved absolute path.
    context?: { file: string; line?: number },
  ) =>
    request<{ state: string }>(
      `/api/worktrees/${worktreeId}/extensions/activate`,
      { method: "POST", body: JSON.stringify({ id, ...context }) },
    ),
  /** Launch the *operating system's* terminal app at a path. Unrelated to the
   *  in-app terminal panes below, which never leave the browser. */
  openTerminal: (path: string) =>
    request<void>("/api/open-terminal", {
      method: "POST",
      body: JSON.stringify({ path }),
    }),
  /**
   * Open the effective worktree-storage directory in the OS file manager.
   * Takes no path — the daemon reads its own `worktree.storageMode`/
   * `worktree.storageDir` settings, the same value `create_worktree` acts on.
   * Throws on: the mode is `"sibling"` (409, no single directory to open
   * there — only each repo's own sibling folder), the configured directory
   * doesn't exist or isn't a directory (404), or the file manager itself
   * failed to launch (500).
   */
  openWorktreeStorageDir: () =>
    request<void>("/api/open-worktree-storage-dir", { method: "POST" }),
  /**
   * outfit's state for a known checkout path. The daemon spawns a process to
   * answer, so ask on demand — never on the poll.
   */
  outfitState: (path: string) =>
    request<OutfitState>("/api/outfit/state", {
      method: "POST",
      body: JSON.stringify({ path }),
    }),
  /**
   * Pin a checkout to `profile`; answers with the new state. A refusal (409,
   * `outfit_failed`) carries outfit's own sentence, fix included, as the
   * thrown message.
   */
  outfitUse: (path: string, profile: string) =>
    request<OutfitState>("/api/outfit/use", {
      method: "POST",
      body: JSON.stringify({ path, profile }),
    }),
  /**
   * Mint a single-use ticket for an in-app terminal in a worktree.
   *
   * The WebSocket that follows cannot carry the `X-Veld-Request` CSRF header
   * (handshakes can't set custom headers), so this CSRF-gated POST is what
   * proves the request came from this page — see `crates/veld-daemon/src/pty.rs`.
   * The ticket is good for one connection and expires in `expires_in_ms`;
   * mint a new one per connect, including every reconnect.
   *
   * `sessionId` names the shell. Passing the id of a session that is still
   * running reattaches to it — that is how a reload gets its terminal back —
   * and any other id starts a new one.
   */
  ptyTicket: (
    worktreeId: number,
    sessionId: string,
    pane?: { spec: string; mode: PaneLaunchMode; sessionToken?: string },
    /** A fresh agent pane's first message, for the daemon to hand the launch —
     *  text for the agent to read, never a command. */
    prompt?: string,
  ) =>
    request<PtyTicket>("/api/pty/tickets", {
      method: "POST",
      body: JSON.stringify({
        worktree_id: worktreeId,
        session_id: sessionId,
        // A pane *name*, never a command: the daemon reads what to run from
        // the project's config. Ignored server-side when the session is
        // already live, since nothing is being spawned.
        ...(pane ? { pane: pane.spec, mode: pane.mode } : {}),
        // Likewise a *value*, never a command — which session the pane's own
        // declared `resume` is pointed at. Only `adopt` reads it.
        ...(pane?.sessionToken ? { session_token: pane.sessionToken } : {}),
        ...(prompt !== undefined ? { prompt } : {}),
      }),
    }),
  /**
   * Let `ptyPasteFile` write for a session that does not exist yet — the New
   * worktree dialog's files go up before its pane is minted, because their paths
   * are part of the first message. Spent by the next ticket for the id.
   */
  ptyReserveUploads: (sessionId: string) =>
    request<void>(`/api/pty/sessions/${encodeURIComponent(sessionId)}/reserve`, {
      method: "POST",
    }),
  /**
   * Claim a launch prompt back from the agent's wrapper. `true` means the
   * window owns it now and must type it; `false` means the agent took it at
   * launch — or there never was one — and typing it would send it twice;
   * `null` means the daemon has no record of it (it restarted since the launch),
   * so nobody can say which.
   */
  ptyTakeLaunchPrompt: async (sessionId: string): Promise<boolean | null> => {
    const r = await request<{ claimed: boolean; staged: boolean }>(
      `/api/pty/sessions/${encodeURIComponent(sessionId)}/launch-prompt/take`,
      { method: "POST" },
    );
    return r.staged ? r.claimed : null;
  },
  /**
   * Mint a single-use ticket for the IDE control socket.
   *
   * Same handshake as `ptyTicket` and for the same reason: a WebSocket upgrade
   * cannot carry the `X-Veld-Request` header, so this CSRF-gated POST is what
   * proves the request came from this page. One ticket per connection,
   * including every reconnect.
   */
  ideTicket: () =>
    request<{ ticket: string; expires_in_ms: number; client_id: string }>("/api/ide/tickets", {
      method: "POST",
    }),
  /**
   * A worktree's panes.
   *
   * `version: 0` with a `null` layout means nobody has arranged this worktree
   * yet, which is the only case in which a client seeds a default. An empty
   * layout is a different answer and is not one of these.
   */
  paneLayout: (worktreeId: number) =>
    request<PaneLayoutDoc>(`/api/worktrees/${worktreeId}/layout`),
  /**
   * A handed-off worktree's waiting agent pane, prompt included. Reading it does
   * not use it up — spawning the session does — so a window that reloads before
   * starting the pane leaves it for the next.
   */
  worktreeHandoff: async (worktreeId: number): Promise<HandoffRead> => {
    const res = await fetch(`/api/worktrees/${worktreeId}/handoff`);
    // The daemon is handing the agent its prompt right now
    // (`worktree.autostartHandoffs`): nothing to start or attach to yet.
    if (res.status === 409) return { starting: true };
    if (!res.ok) throw new Error(await errorMessage(res));
    return { starting: false, ...((await res.json()) as WorktreeHandoff & { prompt: string; relaunch?: boolean }) };
  },
  /** Store the prompt as its reviewer left it, before the agent starts. */
  updateWorktreeHandoff: (worktreeId: number, sessionId: string, prompt: string) =>
    request<void>(`/api/worktrees/${worktreeId}/handoff`, {
      method: "PUT",
      body: JSON.stringify({ session_id: sessionId, prompt }),
    }),
  /** Give up on a hand-off this window cannot start. */
  deleteWorktreeHandoff: (worktreeId: number) =>
    request<void>(`/api/worktrees/${worktreeId}/handoff`, { method: "DELETE" }),
  /**
   * Store a worktree's panes, if `version` is still the current one.
   *
   * Resolves with `{ ok: false, conflict }` when it is not — see
   * [`LayoutSaveResult`]. It does not *reject*, deliberately: a conflict is an
   * outcome to reconcile, not a failure. That is a hand-off, not a merge
   * conflict: one client shows a worktree at a time, so the only way to
   * see this is a debounced save from the client that just let go racing the
   * one that just took it — and the loser must adopt what it is told rather
   * than overwrite it.
   *
   * `layout: null` forgets the worktree's panes, so the next client to open it
   * seeds a default instead of restoring an empty screen.
   */
  putPaneLayout: async (
    worktreeId: number,
    version: number,
    layout: unknown | null,
    clientId: string | null,
  ): Promise<LayoutSaveResult> => {
    const res = await fetch(`/api/worktrees/${worktreeId}/layout`, {
      method: "PUT",
      headers: { "Content-Type": "application/json", "X-Veld-Request": "1" },
      body: JSON.stringify({
        version,
        layout,
        // So the daemon pushes the change to the *other* clients and not back
        // to this one, which already has the answer in this response.
        ...(clientId ? { client_id: clientId } : {}),
      }),
    });
    // Not routed through `request`, which collapses every failure into an
    // `Error` and drops the body — and the body is the whole value of a 409
    // here. Reconciling from it costs no second round trip, and a re-read
    // would race the write that just beat us all over again.
    if (res.status === 409) {
      const body = (await res.json().catch(() => ({}))) as Partial<PaneLayoutDoc>;
      return {
        ok: false,
        conflict: {
          version: typeof body.version === "number" ? body.version : 0,
          layout: body.layout ?? null,
        },
      };
    }
    if (!res.ok) throw new Error(await errorMessage(res));
    return { ok: true, doc: (await res.json()) as PaneLayoutDoc };
  },
  /**
   * Which of a worktree's config-declared panes have a session to resume.
   *
   * The layout says which panes exist; whether a pane ever launched is a
   * separate row in the daemon's database. One request per worktree answers it
   * for every pane at once, so a restored dock can label its buttons before
   * anything connects.
   */
  paneSessions: (worktreeId: number) =>
    request<{ resumable: { session_id: string; pane: string }[] }>(
      `/api/pty/panes/${worktreeId}`,
    ),
  /**
   * The earlier sessions this worktree's panes could adopt.
   *
   * **This runs the project's `sessions` commands**, one child process per pane
   * that declares one, which is why it is a POST behind the CSRF gate and why
   * the caller is the pane chooser mounting rather than a worktree listing.
   * Ask only when some `PaneSpec.has_sessions` is true — a project with no
   * picker must cost neither a request nor a subprocess.
   */
  paneSessionOptions: (worktreeId: number) =>
    request<{ panes: PaneSessionsView[] }>(
      `/api/worktrees/${worktreeId}/panes/sessions`,
      { method: "POST" },
    ),
  /**
   * End a terminal session now.
   *
   * Required, because dropping the socket deliberately does *not* kill the
   * shell (that is what makes a reload survivable). Closing a tab without this
   * leaves the shell running until the daemon's detach grace expires.
   */
  closePtySession: (sessionId: string) =>
    request<void>(`/api/pty/sessions/${encodeURIComponent(sessionId)}`, {
      method: "DELETE",
    }),
  /**
   * Whether a terminal has a foreground job running.
   *
   * The signal the UI uses to decide whether closing the tab warrants a
   * confirmation dialog, and the one a future sidebar rail would poll. It is
   * derived on demand by the holder (`tcgetpgrp` on the master), never stored.
   *
   * A session that cannot be answered (gone, or an old holder that does not
   * speak the query) reports `false`, so a close is never blocked on an unknown.
   */
  ptyBusy: (sessionId: string) =>
    request<{ busy: boolean }>(`/api/pty/sessions/${encodeURIComponent(sessionId)}/busy`),
  /**
   * Ask where a URL a terminal produced should open.
   *
   * The **daemon** decides, not this page, and that is the point: half the exempt
   * list is a setting and half is `ide.externalOrigins` in the project's
   * `veld.json`, which the renderer does not read. A process in the shell reaches
   * the same endpoint through `$BROWSER` → `veld ide open-url`, so a click and a CLI
   * get the same answer from the same code.
   *
   * `pane` means the daemon has already pushed an `open_url` frame down this
   * session's socket — the pane is opened by the frame handler, not by the caller.
   * `system` means this page should open it externally, and `reason` says why.
   */
  /**
   * The worktree's viewable files, newest first.
   *
   * Same-origin on purpose: the *bytes* live on another host, but the question
   * "what is worth opening" is answered here so this page can read the answer.
   */
  viewableFiles: (worktreeId: number) =>
    request<ViewableFiles>(`/api/worktrees/${worktreeId}/viewable-files`, {
      // Explicit, because `request` only adds this for mutations. Both file routes
      // check it even though they are GETs: the listing writes (it mints a grant) and
      // walks a worktree, so it must not be reachable from a page the user merely
      // visited. See `list_viewable` in veld-daemon/src/files.rs.
      headers: { "X-Veld-Request": "1" },
    }),
  /**
   * A watched file's timestamp — what a file pane polls to decide it should reload.
   *
   * `path` is worktree-relative; the daemon confines it to that worktree again, so
   * this cannot be used to stat the rest of the disk.
   */
  fileStat: (worktreeId: number, path: string) =>
    request<FileStat>(
      `/api/worktrees/${worktreeId}/file-stat?path=${encodeURIComponent(path)}`,
      { headers: { "X-Veld-Request": "1" } },
    ),
  /**
   * A text file's contents, for the file pane. `path` is worktree-relative or
   * absolute; the daemon decides whether this worktree may read it (inside it, a
   * `files.extraFolders` entry, or a file the user opened from here before).
   *
   * `etag` makes a poll cheap: the answer is `unchanged` rather than the bytes
   * again. Carries the CSRF header although it is a GET, like the two file routes
   * above and for their reason: it reads files off disk on a page's say-so, so it
   * must not be reachable from a page the user merely visited.
   */
  fileText: async (
    worktreeId: number,
    path: string,
    etag?: string,
  ): Promise<FileTextResult> => {
    const q = `path=${encodeURIComponent(path)}${etag ? `&etag=${encodeURIComponent(etag)}` : ""}`;
    const res = await fetch(`/api/worktrees/${worktreeId}/file-text?${q}`, {
      headers: { "X-Veld-Request": "1" },
    });
    if (!res.ok) {
      return { kind: "error", status: res.status, message: await errorMessage(res) };
    }
    const body = (await res.json()) as Partial<FileText> & { unchanged?: boolean };
    if (body.unchanged === true && typeof body.etag === "string") {
      return { kind: "unchanged", etag: body.etag };
    }
    return { kind: "text", file: body as FileText };
  },
  /**
   * Resolve a path clicked in this worktree's terminal, and let the worktree read
   * it if it lies outside. `path` may be relative or absolute, as printed: the
   * daemon resolves a relative one like a terminal click (against the worktree
   * root, else a unique suffix match among tracked files), writes a grant only for
   * a file outside the worktree, and answers with `path` as the pane displays it —
   * worktree-relative inside, absolute outside. It refuses (404) a path it cannot
   * resolve and anything that is not a regular, text-viewable, non-sensitive file.
   */
  grantFile: (worktreeId: number, path: string) =>
    request<FileMeta>(`/api/worktrees/${worktreeId}/file-grants`, {
      method: "POST",
      body: JSON.stringify({ path }),
    }),
  /** What changed on this branch: against the merge-base with the default branch,
   *  plus anything uncommitted or untracked. */
  worktreeChanges: (worktreeId: number) =>
    request<WorktreeChanges>(`/api/worktrees/${worktreeId}/changes`, {
      // Runs git in the worktree; gated like the other file routes.
      headers: { "X-Veld-Request": "1" },
    }),
  /** One file's changed lines against the same base, for the gutter. */
  fileLineChanges: (worktreeId: number, path: string) =>
    request<FileLineChanges>(
      `/api/worktrees/${worktreeId}/file-changes?path=${encodeURIComponent(path)}`,
      { headers: { "X-Veld-Request": "1" } },
    ),
  /** One file's text at that same base, for the "Show deletions" diff. `text` is
   *  null when there is nothing to diff against (untracked, added, no commits). */
  fileBase: (worktreeId: number, path: string) =>
    request<FileBase>(
      `/api/worktrees/${worktreeId}/file-base?path=${encodeURIComponent(path)}`,
      { headers: { "X-Veld-Request": "1" } },
    ),
  /**
   * Where a click on one of a worktree's links opens — the daemon's answer for a
   * link in that worktree's terminal (`terminal.openUrlsInApp`, the exempt list).
   */
  linkOpenTarget: (worktreeId: number, url: string) =>
    request<{ target: "pane" | "system" }>(`/api/worktrees/${worktreeId}/open-target`, {
      method: "POST",
      body: JSON.stringify({ url }),
    }),
  ptyOpenUrl: (sessionId: string, url: string) =>
    request<PtyOpenUrl>(`/api/pty/sessions/${encodeURIComponent(sessionId)}/open-url`, {
      method: "POST",
      body: JSON.stringify({ url }),
    }),
  /**
   * Write bytes the page has no path for, and get one back.
   *
   * A pty carries bytes, not pictures — so pasting an image into a coding agent
   * universally means typing the *path* of an image file. A clipboard image has
   * no path (it is bytes in the browser), and neither does a file dropped into a
   * plain browser tab, where the File API withholds it. Both therefore have to be
   * written next to the shell that will read them.
   *
   * **The desktop app never calls this for a drop.** Electron hands the renderer
   * a real path (`window.veldDesktop.pathForFile`), and copying a file the user
   * already has would be strictly worse than pointing at it. Only a clipboard
   * image comes here from the desktop.
   *
   * Not `request()`: that helper stamps `Content-Type: application/json` on
   * anything with a body, and this body is a `Blob`.
   */
  ptyPasteFile: async (sessionId: string, file: Blob, name: string): Promise<string> => {
    const q = new URLSearchParams({ name });
    const res = await fetch(
      `/api/pty/sessions/${encodeURIComponent(sessionId)}/paste-file?${q}`,
      {
        method: "POST",
        // CSRF gate, same as every mutating route.
        headers: { "X-Veld-Request": "1" },
        body: file,
      },
    );
    if (!res.ok) throw new Error(await errorMessage(res));
    return ((await res.json()) as { path: string }).path;
  },
  stats: () => request<StatsResponse>("/api/stats"),
  /**
   * Bucketed history for one node. `windowSecs` is clamped server-side to the
   * retention horizon, and `points` bounds the returned bucket count — so the
   * payload stays the same size whether the window is a minute or a day.
   */
  statsHistory: (
    run: RunRef,
    nodeKey: string,
    opts: { windowSecs: number; points?: number; processes?: boolean },
  ) => {
    const q = new URLSearchParams({
      project_root: run.projectRoot,
      run: run.name,
      node: nodeKey,
      window: String(opts.windowSecs),
    });
    if (opts.points) q.set("points", String(opts.points));
    if (opts.processes) q.set("processes", "true");
    return request<StatsHistory>(`/api/stats/history?${q.toString()}`);
  },
  logs: (run: RunRef, opts: { source?: string; runId?: string } = {}) => {
    const q = new URLSearchParams({ lines: "500" });
    q.set("project_root", run.projectRoot);
    if (opts.source && opts.source !== "all") q.set("source", opts.source);
    if (opts.runId) q.set("run_id", opts.runId);
    return request<LogResponse>(`/api/logs/${runPath(run)}?${q.toString()}`);
  },
  shares: async () => normalizeShares(await request<SharesList>("/api/shares")),
  startShare: (run: RunRef, opts: { web?: boolean } = {}) =>
    request<{ join_url?: string }>("/api/shares", {
      method: "POST",
      body: JSON.stringify({
        run: run.name,
        project_root: run.projectRoot,
        ...(opts.web ? { web: true } : { approve: "manual" }),
      }),
    }),
  stopShare: (id: string) =>
    request<void>(`/api/shares/${encodeURIComponent(id)}`, {
      method: "DELETE",
    }),
  setShareMode: (id: string, approve: "auto" | "manual") =>
    request<void>(`/api/shares/${encodeURIComponent(id)}/mode`, {
      method: "POST",
      body: JSON.stringify({ approve }),
    }),
  approveJoin: (requestId: string) =>
    request<void>(`/api/shares/requests/${encodeURIComponent(requestId)}/approve`, {
      method: "POST",
    }),
  denyJoin: (requestId: string) =>
    request<void>(`/api/shares/requests/${encodeURIComponent(requestId)}/deny`, {
      method: "POST",
    }),
  leaveJoin: (joinId: string) =>
    request<void>(`/api/shares/joins/${encodeURIComponent(joinId)}`, {
      method: "DELETE",
    }),

  /**
   * Machine-overridable vars for one project, with each value's scope.
   *
   * `project` is a **registered worktree root**, exactly — the daemon refuses a
   * path it is not tracking, and a subdirectory of one does not resolve even
   * though the config lookup underneath walks upward. The answer is shared by every worktree of the repo unless a var was
   * set with `worktree: true`.
   */
  configVars: (project: string) =>
    request<ConfigVarList>(
      `/api/config/vars?project=${encodeURIComponent(project)}`,
    ),
  /**
   * Store one answer. Pass exactly one of `value` (a literal) or `env`/`file`/
   * `shell` (a pointer resolved at run start).
   *
   * A pointer is how a `secret` var is answered without the secret itself
   * landing in veld's database — the same choice `veld orchestrator vars set` offers.
   */
  setConfigVar: (body: SetConfigVarBody) =>
    request<{ name: string; scope: ConfigVarScope; value: string }>(
      "/api/config/vars",
      { method: "PUT", body: JSON.stringify(body) },
    ),
  /**
   * What *this* start would need and this machine has not answered.
   *
   * Scoped to the plan the given preset/selections expand to, including
   * transitive dependencies — so it asks for exactly the vars the run will
   * reach, and not for the ones it won't.
   */
  configVarsPreflight: (body: {
    project: string;
    preset?: string;
    selections?: string[];
  }) =>
    request<{ needed: RequiredConfigVar[] }>("/api/config/vars/preflight", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  /** Forget one answer, falling back to the next scope and then the default. */
  clearConfigVar: (project: string, name: string, worktree = false) =>
    request<{ name: string; scope: ConfigVarScope; removed: boolean }>(
      `/api/config/vars?project=${encodeURIComponent(project)}&name=${encodeURIComponent(name)}&worktree=${worktree}`,
      { method: "DELETE" },
    ),
};
