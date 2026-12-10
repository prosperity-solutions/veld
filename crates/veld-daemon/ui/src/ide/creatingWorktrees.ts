/**
 * Worktrees this window has asked the daemon to create and is still waiting on.
 *
 * **The New worktree dialog closes on the click, not on the answer.** A create
 * is a `git fetch`, a `git worktree add` or a git-cow clone (whose template
 * warm alone can take minutes), a post-checkout hook, a carry-over and an
 * outfit pin — and the dialog used to sit on a spinning button through all of
 * it, holding the whole window modal for a job that needed nothing more from
 * the person. Now the dialog hands the request over and goes; what is left of
 * the create runs in `App`, and this module holds the rules for showing it.
 *
 * Three of them:
 *
 * - **One row per create, from the click to the answer.** The rail draws a
 *   placeholder where the checkout is going — the top of the section the "＋"
 *   was clicked in — so the click has an immediate, visible result. The real
 *   row arrives on the 5s poll as soon as git registers the checkout, which is
 *   long before the create is done; it is held out of the rail
 *   ([`hideCreating`]) until then, or the section would show the same checkout
 *   twice, and the real half of the pair would be one a click could open before
 *   its hook or its outfit had run.
 * - **A row that existed before the click is never held back.** The match is
 *   on the branch, which is the one identity the client knows before anything
 *   exists — but a create from an existing local branch names a branch that a
 *   checkout may already hold (git refuses that, quickly, and the daemon says
 *   so). Hiding that checkout for the length of the request would make an
 *   unrelated row blink out of the rail, so the rows on screen at the click are
 *   recorded and exempt.
 * - **What is in flight is taken.** The next dialog can open before this one's
 *   checkout is on the rail, and its name generator must not hand out the alias
 *   this one is about to make.
 */

import type { CreatePhase, CreateWorktreeSource } from "../api";
import { MAX_DRAFT_CHARS } from "./promptDraft";
import { isPastable, launchPrompt } from "../panes/terminalPaste";

/** One create in flight, as the rail and the next dialog need to know it. */
export interface CreatingWorktree {
  /** This window's own id for the create — never sent anywhere. */
  key: string;
  repoRoot: string;
  /** The section the create files into; `""` for ungrouped. */
  lane: string;
  branch: string;
  alias: string;
  /** What the placeholder row says: the name as the dialog showed it. */
  label: string;
  emoji: string;
  markerColor: string;
  /** The prompt the create carries, or `""` — see [`draftForNewDialog`]. */
  prompt: string;
  /** Ids of this repo's rows at the click; see the module note. */
  existingIds: ReadonlySet<number>;
  /** The token the request carries, for `api.createProgress`. */
  progressKey: string;
  /** `Date.now()` at the click, for the elapsed time the view shows. */
  startedAt: number;
  /** The steps this create is expected to go through — see [`createSteps`]. */
  steps: CreateStep[];
  /** Where it starts from, as a phrase: "from origin's main", "from Fix login". */
  origin: string;
  /** The agent that starts on the prompt once it exists, by its label. */
  agentLabel: string | null;
  /** The names of the files that go with the prompt. */
  attachmentNames: string[];
}

/** The few fields of a listed worktree these rules read. */
interface ListedRow {
  id: number;
  repo_root: string;
  branch: string;
}

/**
 * The listing without the checkouts that are still being created.
 *
 * Returns the same array when nothing is in flight, so a memo keyed on it does
 * not churn on every poll for the common case.
 */
export function hideCreating<W extends ListedRow>(
  rows: W[],
  creating: readonly CreatingWorktree[],
): W[] {
  if (creating.length === 0) return rows;
  return rows.filter(
    (w) =>
      !creating.some(
        (c) =>
          c.repoRoot === w.repo_root &&
          c.branch === w.branch &&
          !c.existingIds.has(w.id),
      ),
  );
}

/** The placeholders one section draws, newest first — the order a run of
 *  creates would leave the real rows in, since each one is placed at the top.
 *  The caller passes one project's creates; a lane name means nothing across
 *  projects. */
export function creatingIn(
  creating: readonly CreatingWorktree[],
  lane: string,
): CreatingWorktree[] {
  return creating.filter((c) => c.lane === lane).reverse();
}

/** Aliases a new dialog must treat as taken: the listed ones plus every alias
 *  an in-flight create of the same project is about to make. */
export function takenWhileCreating(
  listed: readonly string[],
  creating: readonly CreatingWorktree[],
  repoRoot: string,
): string[] {
  const extra = creating.filter((c) => c.repoRoot === repoRoot).map((c) => c.alias);
  return extra.length === 0 ? [...listed] : [...listed, ...extra];
}

/**
 * The prompt draft a newly opened dialog starts from.
 *
 * The draft is cleared when the agent it was for is **handed it**, not when
 * Create is clicked: a window that reloads mid-create must still find the
 * prompt the dialog was closed on. The cost of that is this function. Between
 * the click and that hand-off — the create still running, or finished and its
 * agent waiting for the person to open the checkout — the stored draft is a
 * prompt already on its way, and a second dialog opening on it would offer to
 * send the same paragraph twice. So a draft that is exactly such a prompt reads
 * as empty. `onItsWay` is the in-flight creates plus the agents still waiting.
 */
export function draftForNewDialog(
  stored: string,
  onItsWay: Iterable<{ repoRoot: string; prompt: string }>,
  repoRoot: string,
): string {
  if (stored.trim() === "") return stored;
  for (const c of onItsWay) {
    if (c.repoRoot === repoRoot && isDraftOf(stored, c.prompt)) return "";
  }
  return stored;
}

/**
 * Whether a stored draft is the prompt that was sent from it. Not plain
 * equality: the dialog stores the field as typed (a trailing newline and all,
 * capped by `ide/promptDraft.ts`) but sends it trimmed. A draft the cap cut
 * short is the start of what was sent.
 */
function isDraftOf(stored: string, sent: string): boolean {
  const draft = stored.trim();
  const prompt = sent.trim();
  if (draft === "" || prompt === "") return false;
  return draft === prompt || (prompt.length > draft.length && prompt.startsWith(draft) && stored.length >= MAX_DRAFT_CHARS);
}

/**
 * Whether handing an agent its prompt should clear the stored draft.
 *
 * Only when the draft is still the prompt it carried. A second dialog opened
 * while this create ran may have written a new one, and that one is unspent.
 */
export function clearsDraft(stored: string, carried: string): boolean {
  return isDraftOf(stored, carried);
}

/**
 * [`clearsDraft`] for a message as `agentStartMessage` built it: the text, then
 * a blank line and the files' `@"path"` mentions. The draft holds only the text,
 * so the mentions are taken off before comparing.
 */
export function launchClearsDraft(stored: string, message: string): boolean {
  const withFiles = /^([\s\S]*?)\n\n(@"[^"]*")(?: @"[^"]*")*$/.exec(message);
  return isDraftOf(stored, withFiles ? (withFiles[1] ?? "") : message);
}

/**
 * A step the view lists: every phase but the daemon's last, `finishing`. That
 * one records the checkout and applies the dialog's name and marker — a
 * fraction of a second the user has no reason to watch, under a name
 * ("adding it to the rail") that is not even true from where they sit: the
 * row has been on the rail since the click. While the daemon is in it, every
 * listed step shows as done.
 */
export type CreateStep = Exclude<CreatePhase, "finishing">;

/**
 * The steps a create will go through, in the daemon's order (`CreatePhase` in
 * `desktop.rs`), worked out from what the dialog sent — so the view can list
 * what is still to come, not only the step the daemon reports now.
 *
 * A fetch happens for a remote branch, and for a new branch with no start
 * point when the `git.createFrom` setting is `origin`; a picked start point is
 * used as it is. The carry-over runs only for a spin-off that asked for it,
 * the outfit step only with a profile. A step the daemon reports that this did
 * not expect is still shown — see [`stepsShown`].
 */
export function createSteps(
  source: CreateWorktreeSource | undefined,
  opts: { createFromOrigin: boolean; outfit: boolean },
): CreateStep[] {
  const fetches =
    source?.kind === "remote_branch" ||
    (source?.kind === "new_branch" && !source.start_point && opts.createFromOrigin);
  const carries = source?.kind === "worktree" && source.carry_over === true;
  return [
    "checking",
    ...(fetches ? (["fetching"] as const) : []),
    "checking_out",
    ...(carries ? (["carrying_over"] as const) : []),
    ...(opts.outfit ? (["outfit"] as const) : []),
  ];
}

/**
 * Each phase's place in the order the daemon reaches them. A `Record`, so a
 * phase added to `CreatePhase` (api.ts, mirroring `desktop.rs`) fails to
 * typecheck until it is given its place here; a list would accept it and then
 * read every step as done or none as active.
 */
const PHASE_RANK: Record<CreatePhase, number> = {
  checking: 0,
  fetching: 1,
  checking_out: 2,
  carrying_over: 3,
  outfit: 4,
  finishing: 5,
};
const PHASE_ORDER = (Object.keys(PHASE_RANK) as CreatePhase[]).sort(
  (a, b) => PHASE_RANK[a] - PHASE_RANK[b],
);

/**
 * The steps to list: the expected ones plus the one the daemon reports, if it
 * was not expected (a setting changed under the dialog), in the daemon's order.
 */
export function stepsShown(
  expected: readonly CreateStep[],
  reported: CreatePhase | null,
): CreateStep[] {
  return PHASE_ORDER.filter(
    (p): p is CreateStep => p !== "finishing" && (expected.includes(p) || p === reported),
  );
}

/**
 * Where one step stands. Before the first report nothing is done and the first
 * step is the one under way — the request has been sent, so it is.
 */
export function stepState(
  step: CreatePhase,
  reported: CreatePhase | null,
): "done" | "active" | "pending" {
  const at = PHASE_RANK[reported ?? "checking"];
  const i = PHASE_RANK[step];
  return i < at ? "done" : i === at ? "active" : "pending";
}

/**
 * The further on of two reports. Polls are not answered in order — one sent
 * while an earlier one is still out can come back first — so the view keeps
 * the furthest step it has heard of rather than the last answer.
 */
export function laterPhase(cur: CreatePhase | null, next: CreatePhase): CreatePhase {
  return cur !== null && PHASE_RANK[cur] > PHASE_RANK[next] ? cur : next;
}

/** What each step is called on screen. */
export const STEP_LABEL: Record<CreateStep, string> = {
  checking: "Checking the name and branch",
  fetching: "Fetching from the remote",
  checking_out: "Checking out the files",
  carrying_over: "Carrying over uncommitted changes",
  outfit: "Applying the outfit profile",
};

/** A short, readable elapsed time: `4s`, `1m 05s`. */
export function elapsedLabel(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  if (total < 60) return `${total}s`;
  const m = Math.floor(total / 60);
  const sec = String(total % 60).padStart(2, "0");
  return `${m}m ${sec}s`;
}

/**
 * Where a create starts from, as the view says it: "from origin's main", "from
 * the branch fix/login".
 */
export function originPhrase(
  source: CreateWorktreeSource | undefined,
  opts: { createFromOrigin: boolean; spinOffLabel?: string },
): string {
  switch (source?.kind) {
    case "new_branch":
      if (source.start_point) return `from ${shortRef(source.start_point)}`;
      return opts.createFromOrigin
        ? "from the remote's default branch"
        : "from the main checkout";
    case "local_branch":
      return "on its existing branch";
    case "remote_branch":
      return `from ${shortRef(source.remote_ref)}`;
    case "worktree":
      return `spun off ${opts.spinOffLabel ?? "another worktree"}${source.carry_over ? ", with its changes" : ""}`;
    default:
      return "";
  }
}

/** `refs/remotes/origin/main` → `origin/main`; anything else as it is. */
function shortRef(ref: string): string {
  return ref.replace(/^refs\/(heads|remotes|tags)\//u, "");
}

/**
 * A token for `progress_key`: random, so two windows' creates cannot read each
 * other's progress by accident. `crypto.randomUUID` needs a secure context,
 * which the dev server over plain http is not — hence the fallback.
 */
export function newProgressKey(): string {
  const c = globalThis.crypto;
  if (c && typeof c.randomUUID === "function") return c.randomUUID();
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 12)}`;
}

/** What [`agentStartMessage`] needs from the daemon, passed in so it can be tested. */
export interface StartUploads {
  /** `api.ptyReserveUploads`: let files go up for a session not started yet. */
  reserve: (sessionId: string) => Promise<void>;
  /** `api.ptyPasteFile`: write one, and answer where it landed. */
  upload: (sessionId: string, file: Blob, name: string) => Promise<string>;
}

/**
 * The first message for the daemon to start the dialog's agent on
 * (`agent_start` on the create), or `null` to leave the start to the window.
 *
 * The files have to be on disk before the create, because their paths are part
 * of the message: those the shell knows a path for go as they are, the rest are
 * uploaded against `sessionId`, the session the daemon will start. **All or
 * nothing:** a file that cannot go up, or a path no message can carry, answers
 * `null`, and the window starts the agent itself when the worktree is first
 * shown, retrying the uploads and saying which failed — as it did before the
 * daemon could start it.
 */
export async function agentStartMessage(
  prompt: string,
  files: readonly { file: File; path: string | null }[],
  sessionId: string,
  io: StartUploads,
): Promise<string | null> {
  if (prompt.trim() === "") return null;
  const paths: string[] = [];
  try {
    if (files.some((f) => f.path === null)) await io.reserve(sessionId);
    for (const f of files) {
      paths.push(f.path ?? (await io.upload(sessionId, f.file, f.file.name)));
    }
  } catch (e) {
    console.warn("veld: could not upload the new worktree's files; its agent starts when it is opened", e);
    return null;
  }
  if (!paths.every(isPastable)) return null;
  return launchPrompt(prompt, paths);
}
