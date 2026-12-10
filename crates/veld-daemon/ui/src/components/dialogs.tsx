import {
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  type HTMLAttributes,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import {
  ActionIcon,
  Alert,
  Autocomplete,
  Badge,
  Button,
  Checkbox,
  FileButton,
  Group,
  Loader,
  Menu,
  Modal as MantineModal,
  Radio,
  ScrollArea,
  SegmentedControl,
  Select,
  SimpleGrid,
  Stack,
  Text,
  Textarea,
  TextInput,
  Tooltip,
  VisuallyHidden,
} from "@mantine/core";
import {
  api,
  MAX_LANE_NAME_LEN,
  type ClaudeModCheck,
  type CreateWorktreeSource,
  type DbHealth,
  type DirtyFile,
  type EmojiHolder,
  type PaneSpec,
  type Repo,
  type RepoBranches,
  type Worktree,
  type WorktreeGitStatus,
} from "../api";
import { describeAge } from "../dbhealth/model";
import {
  type GitCreateFrom,
  hasMarkerColor,
  type MarkerStyle,
  type WorktreeNewMode,
} from "../shared/settings";
import { pixelPattern } from "../shared/markerPixels";
import { PixelGrid } from "./PixelMark";
import { FeatureHighlight } from "../highlights/FeatureHighlight";
import {
  aliasCollides,
  DEFAULT_WORKTREE_NAME,
  deriveAlias,
  deriveBranch,
  deriveDisplayName,
  nameFromPrompt,
  takenExcluding,
  uniqueName,
  worktreeLabel,
} from "../shared/worktreeName";
import { randomMarker } from "../shared/markerPick";
import { IconChevronDown, IconPaperclip, IconShirt, IconX } from "@tabler/icons-react";
import {
  initialOutfitChoice,
  outfitForCreate,
  outfitOptions,
  outfitReady,
} from "../outfit/model";
import { useOutfitState } from "../outfit/useOutfitState";
import { clipboardImageIndex, clipboardImageName, isFileDrop } from "../panes/terminalPaste";
import {
  addAttachments,
  extensionOf,
  formatSize,
  type IncomingFile,
  isTemporaryPath,
  type PromptAttachment,
  STRIP_FADE_LABEL,
  STRIP_FADE_MIN,
  snapshotIncoming,
  stripFade,
} from "../ide/promptAttachments";

/**
 * Shared dialog shell on Mantine's Modal (scrim, esc, focus trap, a11y) —
 * kept as a local wrapper so call sites stay stable and the design-token
 * offset/size match the handoff.
 */
export function Modal(props: {
  title: string;
  onClose: () => void;
  /**
   * Width, for the one dialog that is not a form. 560 is the handoff's dialog
   * width and stays the default; settings opts out because it is a two-column
   * surface, where 560 leaves a group panel narrower than the help text under
   * every control. Mantine caps this at the viewport, so a wide value degrades
   * to a full-width modal on a small screen rather than overflowing.
   */
  size?: number | string;
  /**
   * For a dialog that owns its scrolling. By default the modal itself scrolls
   * once it reaches its viewport cap, which is right for a plain form. A dialog
   * with its own scroll region inside would then scroll twice, so this makes
   * the content a flex column instead: the header keeps its height and the
   * body gets whatever is left, as a height its children can shrink into
   * (`minHeight: 0` all the way down) rather than overflow. The caller has to
   * supply that chain; without it, nothing here takes effect except the offset.
   * Such a dialog spends less on that offset when the window is short, since
   * every pixel of margin there is a pixel taken from the one thing that
   * scrolls.
   */
  ownsScroll?: boolean;
  /**
   * Handlers and attributes for the dialog's own surface — the panel, header
   * included, but not the scrim around it.
   *
   * **Why this is composed from `Modal.Root` and not the one-piece `Modal`.**
   * The one-piece component forwards its extra props to the root, which wraps
   * the scrim as well, and offers nothing that reaches the panel. A drop target
   * that is "the whole dialog" has to be the panel: the scrim is the part you
   * click to dismiss, and catching a drop there would make it a second, invisible
   * target.
   *
   * Style it by a `data-*` attribute, not a `className`: `Modal.Content` copies
   * its className onto the full-viewport wrapper around the panel as well, so a
   * class rule meant for the panel lands on both.
   */
  surfaceProps?: HTMLAttributes<HTMLElement> & { [data: `data-${string}`]: string | boolean | undefined };
  /** Rendered over the whole panel, on top of the body — the file-drop veil. */
  veil?: ReactNode;
  children: ReactNode;
}) {
  return (
    <MantineModal.Root
      opened
      onClose={props.onClose}
      yOffset={props.ownsScroll ? "clamp(16px, 10dvh, 88px)" : 88}
      size={props.size ?? 560}
      radius="lg"
      styles={
        props.ownsScroll
          ? {
              content: { display: "flex", flexDirection: "column" },
              body: {
                display: "flex",
                flexDirection: "column",
                minHeight: 0,
              },
            }
          : undefined
      }
    >
      <MantineModal.Overlay backgroundOpacity={0.42} />
      <MantineModal.Content radius="lg" {...props.surfaceProps}>
        <MantineModal.Header>
          <MantineModal.Title>{props.title}</MantineModal.Title>
          <MantineModal.CloseButton />
        </MantineModal.Header>
        <MantineModal.Body>{props.children}</MantineModal.Body>
        {props.veil}
      </MantineModal.Content>
    </MantineModal.Root>
  );
}

/** Shared submit plumbing: disables the button, surfaces the API error. */
function useSubmit(action: () => Promise<void>, initialError: string | null = null) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(initialError);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setBusy(false);
    }
  };
  return { busy, error, submit };
}

function ErrorText(props: { error: string | null }) {
  if (!props.error) return null;
  return (
    <Text size="sm" c="red" style={{ whiteSpace: "pre-wrap" }}>
      {props.error}
    </Text>
  );
}

export function ImportRepoDialog(props: {
  onImport: (path: string) => Promise<void>;
  onClose: () => void;
}) {
  const [path, setPath] = useState("");
  const [pickError, setPickError] = useState<string | null>(null);
  const [picking, setPicking] = useState(false);
  const { busy, error, submit } = useSubmit(() => props.onImport(path.trim()));

  const browse = async () => {
    setPicking(true);
    setPickError(null);
    try {
      const picked = await api.pickDirectory();
      if (picked) setPath(picked);
    } catch (e) {
      setPickError(e instanceof Error ? e.message : String(e));
    } finally {
      setPicking(false);
    }
  };

  return (
    <Modal title="Import repository" onClose={props.onClose}>
      <form onSubmit={submit}>
        <Stack gap="sm">
          <Group gap="xs" align="end">
            <TextInput
              label="Repository directory"
              placeholder="/Users/you/git/my-project"
              value={path}
              onChange={(e) => setPath(e.currentTarget.value)}
              style={{ flex: 1 }}
              styles={{ input: { fontFamily: "var(--mantine-font-family-monospace)" } }}
              data-autofocus
            />
            <Button variant="default" onClick={browse} loading={picking}>
              Browse…
            </Button>
          </Group>
          <Text size="xs" c="dimmed">
            Any directory inside the repo works — the main checkout and
            existing worktrees are discovered automatically.
          </Text>
          <ErrorText error={pickError} />
          <ErrorText error={error} />
          <Button
            type="submit"
            loading={busy}
            disabled={picking || !path.trim()}
          >
            Import
          </Button>
        </Stack>
      </form>
    </Modal>
  );
}

/**
 * What veld knows about its own database, and the one button that puts a backup
 * back.
 *
 * **This dialog's job is to be honest about the cost.** Restoring is not a
 * repair — it replaces the live file with an older copy, so everything veld
 * learned since that copy was taken is gone: worktrees created, lanes arranged,
 * settings changed, run history. The age of the candidate is therefore the most
 * important thing on the screen, and it is stated in the button's own sentence
 * rather than buried in prose above it.
 */
export function DatabaseHealthDialog(props: {
  health: DbHealth;
  /** The command that brings this daemon back, when nothing will do it for you.
   *  Named here as well as in the toast: this is the screen where somebody
   *  decides whether to go ahead. */
  restartHint?: string;
  /** `undefined` when the action is not being offered — either there is nothing
   *  restorable, or the fault does not call for it (a failing backup schedule
   *  over a healthy database). The two produce different copy below, because
   *  telling somebody no copy passed its check when one did is a lie. */
  onRestore?: () => Promise<void>;
  onClose: () => void;
}) {
  const { busy, error, submit } = useSubmit(() => props.onRestore?.() ?? Promise.resolve());
  const { database, backups, restore } = props.health;
  const candidate = restore?.candidate ?? null;

  return (
    <Modal title="Veld's database" onClose={props.onClose} size={620}>
      <Stack gap="sm">
        {database.state !== "ok" && (
          <Alert color="red" variant="light" p="sm">
            <Text size="sm">
              SQLite reports this database as damaged. Veld keeps working for
              everything that does not touch the damaged part, which is why this
              can go unnoticed — but writes that reach it fail, and the next
              thing to fail may be one you care about.
            </Text>
            <Text size="sm" mt={6}>
              While it reads as damaged, Veld stops pruning old logs and stops
              reclaiming free pages: that housekeeping relocates pages, and this
              file's page map can no longer be trusted. Running environments
              keep writing their logs, so the database may grow until you
              restore it.
            </Text>
          </Alert>
        )}

        <Stack gap={2}>
          <Text size="xs" c="dimmed">
            Database
          </Text>
          <Text size="xs" ff="monospace">
            {database.path || "unknown"}
          </Text>
        </Stack>

        {database.detail && (
          <Stack gap={2}>
            <Text size="xs" c="dimmed">
              What SQLite said
            </Text>
            <Text size="xs" ff="monospace" style={{ whiteSpace: "pre-wrap" }}>
              {database.detail}
            </Text>
            {database.firstSeen && (
              <Text size="xs" c="dimmed">
                First seen {describeAge(database.firstSeen)}
                {database.hits > 1 ? ` · ${database.hits} occurrences since` : ""}
              </Text>
            )}
          </Stack>
        )}

        <Stack gap={2}>
          <Text size="xs" c="dimmed">
            Backups
          </Text>
          <Text size="sm">
            {backups.lastOk
              ? `Last successful backup taken ${describeAge(backups.lastOk)}`
              : backups.newest
                ? `Newest copy on disk taken ${describeAge(backups.newest.takenAt)}`
                : "No backups have been written"}
            {backups.state === "off" ? " · switched off in settings" : ""}
          </Text>
          {backups.lastError && (
            <Text size="xs" c="red" style={{ whiteSpace: "pre-wrap" }}>
              {backups.lastError}
            </Text>
          )}
        </Stack>

        <ErrorText error={error} />

        {candidate && props.onRestore ? (
          <form onSubmit={submit}>
            <Stack gap="xs">
              <Text size="sm">
                Restoring replaces the database with the copy taken{" "}
                <strong>{describeAge(candidate.takenAt)}</strong>. Anything veld
                learned since then — worktrees, lanes, settings, run history — is
                lost. The database that is there now is kept, renamed, not
                deleted.
              </Text>
              {/* Verified against a real artifact: a backup carries `runs`,
                  `nodes` and `environments`, so this is not just history. A run
                  started after that copy was taken has no row in it, and its
                  processes keep going while veld no longer knows about them —
                  which is a leak the user can avoid by stopping first, and
                  cannot avoid if nobody tells them. */}
              <Text size="sm">
                <strong>Stop your running environments first.</strong> A run
                started since that copy was taken is not in it, so veld would
                lose track of one that is still running.
              </Text>
              <Text size="xs" c="dimmed">
                Your machine will ask you to confirm in a dialog of its own —
                replacing the database is not something a page is allowed to do
                on its own.{" "}
                {restore.restartsAutomatically
                  ? "Veld's daemon restarts itself afterwards; your terminals are left alone."
                  : props.restartHint
                    ? `Nothing is managing this daemon, so it will not come back on its own — start it again afterwards with \`${props.restartHint}\`.`
                    : // A dev instance. Deliberately no command: the daemon here is
                      // a node of a veld run, and the presets that start it often
                      // recreate this database (`dev-db:fresh`, `dev-db:from-real`),
                      // which would replace the copy being restored right now.
                      "This daemon is part of a veld run, so the run stops with it. Start that run again the way you started it — and check its selections first: `dev-db:fresh` and `dev-db:from-real` recreate this database, which would undo the restore."}
              </Text>
              <Button type="submit" color="red" variant="light" loading={busy}>
                Restore the backup from {describeAge(candidate.takenAt)}
              </Button>
            </Stack>
          </form>
        ) : candidate ? (
          // **A candidate exists and the action is still withheld**, which is a
          // different sentence from "there is nothing to restore". This is the
          // backups-failing state: the live database is fine, so putting an old
          // copy over it would *lose* state rather than recover any. Saying
          // "none of the copies passed their integrity check" here — which the
          // single fallback used to say — is simply false, and one of them is
          // sitting in `candidate`.
          <Text size="sm" c="dimmed">
            Nothing here needs restoring — the database itself is intact. The
            newest usable backup was taken {describeAge(candidate.takenAt)}; use{" "}
            <Text span ff="monospace" size="sm">
              veld self backup restore
            </Text>{" "}
            if you deliberately want to go back to it.
          </Text>
        ) : backups.newest ? (
          <Text size="sm" c="dimmed">
            There is no backup that can be restored — none of the copies on disk
            passed their integrity check. Copy the database aside before doing
            anything else, then see <Text span ff="monospace" size="sm">veld self backup list</Text>.
          </Text>
        ) : (
          // **"No copy passed the check" is false when there is no copy.** Every
          // attempt failing since install (an unwritable `backup.dir`) leaves
          // `newest` empty and `candidate` empty, which landed on the sentence
          // above and blamed a check that never ran — the same false-claim class
          // the branch above this one was added to remove.
          <Text size="sm" c="dimmed">
            There are no backups to restore from — none has been written yet. Copy
            the database aside before doing anything else, then see{" "}
            <Text span ff="monospace" size="sm">
              veld self backup list
            </Text>{" "}
            for why the schedule is not producing any.
          </Text>
        )}
      </Stack>
    </Modal>
  );
}

export function RemoveRepoDialog(props: {
  repo: Repo;
  onRemove: () => Promise<void>;
  onClose: () => void;
}) {
  const { busy, error, submit } = useSubmit(() => props.onRemove());
  return (
    <Modal title={`Remove ${props.repo.name}?`} onClose={props.onClose}>
      <form onSubmit={submit}>
        <Stack gap="sm">
          <Text size="sm" c="dimmed">
            Removes the project (and its worktree list) from Veld Desktop only
            — nothing on disk is touched. You can re-import it anytime.
          </Text>
          <Text size="xs" c="dimmed" ff="monospace">
            {props.repo.root}
          </Text>
          <ErrorText error={error} />
          <Button type="submit" color="red" variant="light" loading={busy}>
            Remove project
          </Button>
        </Stack>
      </form>
    </Modal>
  );
}

/**
 * Create a worktree, name first.
 *
 * The field you land in is the **name** — what this checkout is called in the rail —
 * and the alias and branch are derived from it (`shared/worktreeName.ts`). That is
 * the inversion §20 asked for: the old dialog led with the branch and treated the
 * name as an optional afterthought, which is backwards for the way this app is used.
 * Most checkouts here are "the thing I'm working on", not "a ref".
 *
 * Both derived names are rendered **before** anything is created, because both
 * derivations are lossy — the alias cannot hold a space, the branch cannot hold two
 * consecutive slashes — and a field that silently renames what you typed is a field
 * you stop trusting. The branch stays editable: it follows the name until you touch
 * it, and clearing it hands it back to the derivation.
 *
 * What the name *itself* becomes is no longer lossy, though: it is stored as the
 * worktree's `display_name` and the rail renders it verbatim. The slug is still
 * derived and still shown, because it is the identifier the run name and hostname
 * are built from — but it is now a receipt for something happening underneath
 * rather than the only name the checkout will ever have. Before this, typing
 * "Hello test" produced a rail row reading `hello-test` and no way to get the
 * capital or the space back.
 *
 * The marker is picked here too, rather than being a second trip through the context
 * menu after the checkout exists. A free colour and glyph are drawn at random when the
 * dialog opens and **sent explicitly**, so the checkout wears what the dialog showed;
 * the daemon's own assignment is now only the fallback for the frame before the choice
 * lists resolve. Picking nothing is still a valid way to use this — it just means
 * accepting the draw rather than reaching a different code path.
 */
/** Which of the four sources a create is using. */
export type SourceMode = CreateWorktreeSource["kind"];

/**
 * The `default` arm of every switch over [`SourceMode`], and it exists to make
 * that arm **unreachable**.
 *
 * `never` is what forces it: add a fifth variant to `CreateWorktreeSource` and
 * every switch that has not grown a case for it stops compiling here, because
 * the un-handled mode is no longer assignable. A plain
 * `default: return { kind: "new_branch" }` compiled fine and shipped the wrong
 * thing — the dialog would show "Tag" selected and cut a branch from
 * `origin/<default>` instead, with tests green. The daemon holds itself to a
 * `422` on an unknown `kind`; this is the frontend's half of the same bar.
 *
 * It throws rather than returning a fallback, so a variant that somehow reaches
 * it at runtime is loud instead of quietly wrong.
 */
function unhandledMode(mode: never): never {
  throw new Error(`unhandled worktree source mode: ${String(mode)}`);
}

/**
 * The branch a create will use — the one derivation in this dialog that is
 * genuinely mode-dependent, and therefore the one worth a test.
 *
 * - `local_branch` — the picker *is* the branch. Nothing is derived, because
 *   `deriveBranch` would slug `feature/JIRA-12` into a different ref that does
 *   not exist.
 * - `remote_branch` — a **new** local branch, defaulting to the picked remote's
 *   own short name (`origin/feat/x` → `feat/x`) and editable from there.
 * - `new_branch` / `worktree` — derived from the Name, as it always was.
 *
 * `branchEdit` is `null` while the field still follows its derivation, and a
 * string once the user has typed — including `""`, which is why it is a
 * nullable string and not an empty-means-untouched one.
 */
export function branchForMode(input: {
  mode: SourceMode;
  derivedBranch: string;
  branchEdit: string | null;
  localBranch: string;
  remoteLocalName: string | null;
}): string {
  switch (input.mode) {
    case "local_branch":
      return input.localBranch;
    case "remote_branch":
      return input.branchEdit ?? input.remoteLocalName ?? "";
    case "new_branch":
    case "worktree":
      return input.branchEdit ?? input.derivedBranch;
    default:
      return unhandledMode(input.mode);
  }
}

/**
 * The `source` value sent on the wire, built from the mode in **one** place so
 * the union's shape is decided once.
 *
 * The spin-off source travels as a **path**, not as `Worktree.id`: that id is a
 * SQLite rowid and gets reused, and this dialog can sit open for minutes.
 */
export function sourceForMode(input: {
  mode: SourceMode;
  /** The base a new branch is cut from, or `""` for the default. */
  startPoint: string;
  remoteRef: string;
  fromPath: string | null;
  carryOver: boolean;
}): CreateWorktreeSource {
  switch (input.mode) {
    case "new_branch":
      // Omitted rather than `""` for the default: absent means the base the
      // `git.createFrom` setting names.
      return input.startPoint === ""
        ? { kind: "new_branch" }
        : { kind: "new_branch", start_point: input.startPoint };
    case "local_branch":
      return { kind: "local_branch" };
    case "remote_branch":
      return { kind: "remote_branch", remote_ref: input.remoteRef };
    case "worktree":
      return {
        kind: "worktree",
        // `""` when nothing is picked. `ready` already blocks the submit in
        // that state, and a request that somehow escaped it must 404 rather
        // than resolve to some other checkout.
        from_path: input.fromPath ?? "",
        carry_over: input.carryOver,
      };
    default:
      return unhandledMode(input.mode);
  }
}

/**
 * The spin-off source a dialog is pointing at, resolved from the live list.
 *
 * **Keyed on the path, and that is the whole function.** `worktrees.id` is a
 * SQLite rowid with no `AUTOINCREMENT`, so a permanent delete frees it and the
 * next checkout created takes it — while this dialog can sit open for minutes
 * with `sources` refreshing underneath it on the 5s poll. Keyed on the id, the
 * selection silently re-resolved to whichever row inherited the number, and
 * *that* row's path is what got sent.
 *
 * It is a one-line `find`, lifted out anyway: re-keying it on `w.id` is a
 * type-valid change that compiles and passes every other test in this file, so
 * the rule needs a test of its own rather than a reviewer's attention. It had
 * neither, and shipped wrong once.
 */
export function spinOffSource<T extends { id: number; path: string }>(
  sources: T[],
  fromPath: string,
): T | null {
  if (fromPath === "") return null;
  return sources.find((w) => w.path === fromPath) ?? null;
}

/** The base picker's value for the default base. A colon cannot appear in a
 *  git ref, so this cannot collide with a branch of the same spelling. */
export const DEFAULT_BASE = ":default";
/** The base picker's value for a source chosen some other way — "Spin off…",
 *  or a manual-mode pick of an existing or remote branch. */
export const CURRENT_SOURCE = ":current";

/**
 * What a default create starts from, named the way the daemon will resolve it.
 *
 * - `origin` mode with a default branch on origin → `origin/<default>`,
 *   fetched first.
 * - `origin` mode with a default branch only this repo has (no `origin`, or
 *   never pushed) → `<default>`, flagged `localOnly`: the daemon's fetch has
 *   nothing to bring, and naming it `origin/…` would claim one.
 * - `local` mode → the main checkout's HEAD, named by the branch it is on
 *   (`HEAD` when detached). Named by *that* branch rather than the default,
 *   because that is where the create really lands: a main checkout parked on
 *   a feature branch must read as that feature branch here.
 * - `origin` mode with **no** default branch (no `origin/HEAD`, `main` or
 *   `master`) → the same main-checkout HEAD, which is the daemon's last
 *   fallback — flagged as `fallback`, because it is not what the setting asked
 *   for and the dialog says so.
 *
 * `null` branches means the list (which carries the default) has not arrived,
 * or — with `failed` — never will. Either way the dialog cannot name the base,
 * and says so instead of guessing.
 *
 * `ref` is the default's full refname where one names it, so the picker can
 * leave that exact ref out of its other groups.
 */
export function defaultBase(input: {
  createFrom: GitCreateFrom;
  branches: RepoBranches | null;
  /** The main checkout's branch; `""` (detached) and `null` (unknown) both
   *  read as `HEAD`. */
  mainBranch: string | null;
  /** The branch list failed to load. */
  failed: boolean;
}): {
  label: string;
  ref: string | null;
  fallback: boolean;
  loading: boolean;
  failed: boolean;
  localOnly: boolean;
} {
  const none = { ref: null, fallback: false, loading: false, failed: false, localOnly: false };
  const head = { label: input.mainBranch || "HEAD", ref: input.mainBranch ? `refs/heads/${input.mainBranch}` : null };
  if (input.createFrom === "local") return { ...none, ...head };
  if (input.branches === null) {
    return input.failed
      ? { ...none, label: "default branch", failed: true }
      : { ...none, label: "Loading…", loading: true };
  }
  const d = input.branches.default_branch;
  if (!d) return { ...none, ...head, fallback: true };
  return input.branches.remote.some((r) => r.refname === `refs/remotes/origin/${d}`)
    ? { ...none, label: `origin/${d}`, ref: `refs/remotes/origin/${d}` }
    : { ...none, label: d, ref: `refs/heads/${d}`, localOnly: true };
}

/**
 * The "Starts from" picker's options: the default base first, then every local
 * branch, then every remote-tracking one.
 *
 * **The default is first and always present**, including while the branch list
 * is still loading or failed to load: it is the base almost every create wants,
 * and the one somebody who started from the wrong place is looking for.
 *
 * **Values are full refnames** (`refs/heads/x`, `refs/remotes/origin/x`), and
 * that is what the daemon is sent: a short name is ambiguous once a tag or a
 * branch shares it, and `git worktree add` refuses an ambiguous start point.
 * Labels stay short, under their group.
 *
 * The branch the default already is (`origin/main`, or in local mode the main
 * checkout's own) is not listed a second time.
 */
export function baseBranchOptions(input: {
  /** The default option's label — see [`defaultBase`]. */
  defaultLabel: string;
  /** The default's own full refname, left out of the other groups. */
  defaultRef: string | null;
  branches: RepoBranches | null;
  /** The branch the dialog is on when it is not a new branch — shown as its
   *  own first group, so the picker can say where that is. */
  current: string | null;
}): { group: string; items: { value: string; label: string }[] }[] {
  const groups: { group: string; items: { value: string; label: string }[] }[] = [];
  if (input.current !== null) {
    groups.push({ group: "Current", items: [{ value: CURRENT_SOURCE, label: input.current }] });
  }
  groups.push({
    group: "Default",
    items: [
      {
        value: DEFAULT_BASE,
        label: input.defaultLabel,
      },
    ],
  });
  const local = (input.branches?.local ?? [])
    .map((b) => ({ value: b.refname, label: b.name }))
    .filter((o) => o.value !== input.defaultRef);
  if (local.length > 0) groups.push({ group: "Local branches", items: local });
  const remote = (input.branches?.remote ?? [])
    .map((r) => ({ value: r.refname, label: r.name }))
    .filter((o) => o.value !== input.defaultRef);
  if (remote.length > 0) groups.push({ group: "Remote branches", items: remote });
  return groups;
}

/**
 * Everything standing between the dialog and a create that would succeed.
 *
 * One function rather than a chain of inline `&&`s because the two branch
 * clashes each need to be *rendered* next to the field they belong to as well
 * as counted here — and because the second of them shipped wrong once already
 * (it only fired while the branch field still held the picked remote's own
 * name, so typing over it with another existing branch name went quiet and
 * reached git).
 *
 * Both clash checks are silent while `branches` is `null`: an unknown answer
 * must never block a create, least of all the default one.
 */
export function createBlockers(input: {
  mode: SourceMode;
  alias: string;
  branch: string;
  aliasCollides: boolean;
  localBranch: string;
  remoteRef: string;
  fromPath: string | null;
  branches: RepoBranches | null;
}): {
  /** The checkout already holding the picked local branch, or `null`. */
  localTaken: string | null;
  /** The picked/typed new branch name already exists locally. */
  branchExistsLocally: boolean;
  ready: boolean;
} {
  const localTaken =
    input.mode === "local_branch"
      ? (input.branches?.local.find((b) => b.name === input.localBranch)
          ?.checked_out_in ?? null)
      : null;
  const branchExistsLocally =
    input.mode !== "local_branch" &&
    input.branch !== "" &&
    (input.branches?.local.some((b) => b.name === input.branch) ?? false);
  const ready =
    input.alias !== "" &&
    input.branch !== "" &&
    !input.aliasCollides &&
    localTaken === null &&
    !branchExistsLocally &&
    (input.mode !== "local_branch" || input.localBranch !== "") &&
    (input.mode !== "remote_branch" || input.remoteRef !== "") &&
    (input.mode !== "worktree" || input.fromPath !== null);
  return { localTaken, branchExistsLocally, ready };
}

/**
 * The name the create will actually use, and whether the dialog picked it.
 *
 * **The Name field is optional now, and this is what makes that true.** The
 * dialog leads with a prompt, because "start an agent on this" is what most
 * creates here are — and a person who has just described a task in a sentence
 * has already said what the checkout is for. Asking them to name it as well is
 * the ceremony this whole dialog was rearranged to remove.
 *
 * Three cases, in order:
 *
 * - **Typed.** Returned untouched, and `auto: false` — the derivations and every
 *   error message stay exactly what they were, because a name somebody chose is
 *   theirs and a collision in it is worth reporting rather than working around.
 * - **Borrowed from the prompt** ([`nameFromPrompt`]). `Fix the login redirect
 *   loop` beats `Workspace 4` by enough to be worth the derivation.
 * - **[`DEFAULT_WORKTREE_NAME`]**, when there is no prompt — or when the prompt
 *   yields a name the *alias* cannot hold. A prompt written in Cyrillic slugs to
 *   `""`, which would disable Create on a field the user was told they could
 *   leave alone.
 *
 * A generated name is moved out of the way of anything that would refuse it
 * ([`uniqueName`]) rather than reported as a clash: the user did not choose it,
 * so there is nothing for them to resolve.
 */
export function effectiveName(input: {
  /** The Name field, verbatim. */
  typed: string;
  prompt: string;
  /** Whether a generated name is usable — see the dialog, which asks both about
   *  the sibling aliases and about the branch it would cut. */
  isFree: (name: string) => boolean;
}): { name: string; auto: boolean } {
  if (input.typed.trim() !== "") return { name: input.typed, auto: false };
  const borrowed = nameFromPrompt(input.prompt);
  const base = deriveAlias(borrowed) === "" ? DEFAULT_WORKTREE_NAME : borrowed;
  return { name: uniqueName(base, (n) => !input.isFree(n)), auto: true };
}

/**
 * The mode the dialog actually renders, which is not always the one chosen.
 *
 * **`prompt` needs something to prompt.** The mode is a *user* preference and
 * the agents are a *project* fact, so the two disagree the moment somebody who
 * picked "Start with a prompt" opens the dialog in a repo that declares no agent
 * panes — which is most repos. Rendering the chosen mode there produced a dialog
 * with a mode switch, a Create button and **nothing else**: the prompt column is
 * gated on having agents and the fields only render in `manual`, so the body was
 * empty. Falling through to `manual` is the answer rather than an empty prompt
 * column, because `manual` always works and the checkout is what the user came
 * for.
 *
 * `ask` when nothing has been chosen yet — the chooser is a state, not an
 * absence.
 *
 * A function, and exported, because it is the whole of that rule and the UI
 * suite has no way to render a component: gating written inline in the JSX is
 * untestable here by construction, which is how the empty dialog got written.
 */
export function effectiveMode(input: {
  chosen: "prompt" | "manual" | null;
  hasAgents: boolean;
}): "prompt" | "manual" | "ask" {
  if (input.chosen === null) return "ask";
  if (input.chosen === "prompt" && !input.hasAgents) return "manual";
  return input.chosen;
}

/**
 * Which pane the prompt goes to: the user's pick, else the project's first.
 *
 * **Resolved on every render rather than seeded into state**, because the agent
 * list is rebuilt from the 5s poll and can change under an open dialog — a
 * `veld.json` edit, or a `requires_bin` that finishes installing and flips
 * `available`. A mount-time snapshot got both ends of that wrong: a dialog
 * opened before the list resolved kept `null`, so the prompt column rendered,
 * the user typed, Create succeeded and *nothing started* with no error; and a
 * pick that later left the list left the `Select` blank with a dead id still on
 * its way to the daemon.
 *
 * A function rather than an inline expression for the reason [`effectiveName`]
 * and `panes/model.ts`'s `promptStep` are: it decides which program is handed
 * the user's words, the inline version of it shipped wrong once already, and a
 * one-line fallback chain is exactly the shape a later edit breaks silently.
 */
export function chooseAgent(
  agents: { id: string }[],
  picked: string | null,
): string | null {
  // `find`, not `picked` straight through: a stale pick falls back to the first
  // offered pane rather than to nothing.
  return agents.find((a) => a.id === picked)?.id ?? agents[0]?.id ?? null;
}

/** The least of the prompt field a short window squeezes it to: about three rows. */
const PROMPT_FLOOR = "5rem";

/**
 * Everything the New worktree dialog holds, as it was at the click.
 *
 * The dialog closes on the click and the create finishes behind it (see
 * `ide/creatingWorktrees.ts`), so a refusal that used to land under the button
 * — a branch that already exists, an alias another window just took — now
 * arrives after the dialog is gone. This is what reopens it on the same
 * answers, files included, with the refusal where it always was. The raw state,
 * not the body sent: a name the dialog generated stays generated, so a retry
 * renumbers it instead of insisting on the one that clashed.
 */
export interface NewWorktreeFields {
  name: string;
  prompt: string;
  attachments: PromptAttachment[];
  agent: string | null;
  chosenMode: "prompt" | "manual" | null;
  mode: SourceMode;
  localBranch: string;
  remoteRef: string;
  startPoint: string;
  fromPath: string;
  carryOver: boolean;
  branchEdit: string | null;
  marker: { emoji: string; color: string };
  outfitPick: string | null;
}

/** What the New worktree dialog asks for: the daemon's create body, plus the
 *  agent, prompt and files this client opens once the checkout exists. */
export interface NewWorktreeRequest {
  branch: string;
  create_branch: boolean;
  source: CreateWorktreeSource;
  alias?: string;
  display_name?: string;
  name_chosen?: boolean;
  emoji?: string;
  marker_color?: string;
  /** The outfit profile to pin it to; absent follows the clone's. */
  outfit?: string;
  /** The `ide.panes[].id` to open in the new checkout, or absent for none.
   *  Only ever sent alongside a `prompt` — see the dialog's own note. */
  agent?: string;
  /** What to type into that pane once it is ready. Absent when the user left
   *  the field empty, which is the "just give me the checkout" case. */
  prompt?: string;
  /** Files to paste after the prompt, as paths — see `ide/promptAttachments.ts`.
   *  Like `prompt`, an instruction to this client and never sent to the daemon. */
  attachments?: IncomingFile[];
}

export function NewWorktreeDialog(props: {
  /**
   * Start the create. **Returns once it is under way, not once it is done** —
   * the dialog closes on that, and `fields` is how the caller reopens it if the
   * create fails later (`restore`). Throws only for a create it could not start.
   */
  onCreate: (body: NewWorktreeRequest, fields: NewWorktreeFields) => void;
  /**
   * A create this dialog started that failed after it closed: reopen on the
   * answers it was sent with and say why. Absent for every fresh open.
   */
  restore?: { fields: NewWorktreeFields; error: string };
  /** The repo whose branches the source picker lists. */
  repoRoot: string;
  /**
   * The repo's live checkouts, as spin-off sources. Trashed rows are excluded
   * by the caller: a checkout on its way off the disk is a race, and the
   * daemon refuses it anyway.
   */
  sources: Worktree[];
  /**
   * Preselected spin-off source — the ⋯ menu's "Spin off…" arriving with the
   * row it was opened on. Absent for every other way in, which is what keeps
   * "a new branch from the latest origin" the default the dialog opens on.
   */
  spinOffFrom?: Worktree;
  /** The repo's existing aliases, for the collision check. Courtesy only — the
   *  daemon's transaction is the authority (see `aliasCollides`). */
  takenAliases: string[];
  /**
   * The project's terminal panes, as things that can pick up a prompt.
   *
   * Filtered by the caller to the ones that are *available* — a pane whose
   * `requires_bin` is missing cannot run, and offering it here would move the
   * refusal to after the checkout exists. Empty for a project that declares no
   * panes at all, which is what turns the prompt half of this dialog off: there
   * would be nothing to hand the text to.
   */
  agents: PaneSpec[];
  /**
   * Which half of the dialog opens, from `worktree.newMode`.
   *
   * `ask` is the first-run state and is not a missing value — it renders the two
   * modes side by side with what each one does, and nothing else, so the first
   * choice is an informed one. Picking either records it through
   * [`onNewModeChange`], which is why this is a *setting* rather than dialog
   * state: it is a preference, and the next create should open on it.
   */
  newMode: WorktreeNewMode;
  /** Record the mode the user is working in, so the next create opens on it. */
  onNewModeChange: (mode: "prompt" | "manual") => void;
  /** The agent this project was last created with, or `""` — see `ide/lastAgent.ts`. */
  rememberedAgent: string;
  /**
   * The prompt this project was in the middle of when the dialog last closed.
   *
   * Read once, at mount, into the field's own state — see `ide/promptDraft.ts`
   * for why a prompt is the one thing in here worth keeping and what clears it.
   */
  promptDraft: string;
  /** Record what is in the prompt field, or clear it with `""`. Called on every
   *  keystroke, because the gestures this protects against (a tab closing, a
   *  browser dying) never reach an `onClose` handler. */
  onPromptDraft: (text: string) => void;
  /** Remember the agent a create actually used, for this project's next one. */
  onAgentPicked: (agentId: string) => void;
  /**
   * A dropped or picked file's absolute path, where the shell can tell — the
   * desktop's `pathForFile`, `null` in a browser tab. A prop rather than an
   * import because `shell.ts` reads `window` as it loads, and this module is
   * imported by tests that run without one.
   */
  pathOf: (file: File) => string | null;
  /** Which rail section the "＋" was clicked in — `""` for ungrouped. Shown, not
   *  editable: the click already chose it, and a second control saying the same
   *  thing is one more thing to disagree with. */
  lane: string;
  usedBy: Record<string, EmojiHolder[]>;
  colorUsedBy: Record<string, EmojiHolder[]>;
  /** Which marker face the rail renders, so the grids can label it. */
  markerStyle: MarkerStyle;
  /** Switch the rail's marker face — a settings change, offered right in the
   *  dialog so a user who sees one face never has to find Settings to reach the
   *  other (the first test's confusion). */
  onStyleChange: (style: MarkerStyle) => void;
  /** Where a new branch is cut from (`git.createFrom`) — shown so the create
   *  states where the worktree starts, rather than leaving it a guess. */
  createFrom: GitCreateFrom;
  onClose: () => void;
}) {
  /** The answers a failed create was sent with, read once at mount like every
   *  other seed below. */
  const restored = props.restore?.fields;
  const [name, setName] = useState(restored?.name ?? "");
  /**
   * outfit's state for the repo, read fresh at open — never the remembered answer
   * the top bar uses, since `required` and `default` decide what is sent. Only
   * `ready` renders the picker; loading and a failed read are the same silence,
   * and send nothing.
   */
  const { state: outfitState, loading: outfitLoading } = useOutfitState(props.repoRoot, false);
  /** The profile picked, or `null` until the user touches it — the preselection
   *  is derived from the state, so it cannot be stale when the state lands. */
  const [outfitPick, setOutfitPick] = useState<string | null>(restored?.outfitPick ?? null);
  const outfitChoice =
    outfitPick ?? (outfitReady(outfitState) ? initialOutfitChoice(outfitState) : null);
  /**
   * What the chosen agent should start on, and the field this dialog now leads
   * with.
   *
   * Empty is a first-class answer: it means "just make me the checkout", which
   * is what this dialog did before it grew a prompt, and nothing is launched —
   * see [`launch`].
   */
  const [prompt, setPrompt] = useState(restored?.prompt ?? props.promptDraft);
  /**
   * The draft this dialog opened on, frozen at mount.
   *
   * **Frozen, and compared against rather than the live prop.** `props.promptDraft`
   * is re-read from storage on every parent render and the field writes to that
   * storage on every keystroke, so the prop catches up with what was typed — and
   * a note gated on `prompt === props.promptDraft` came back on the next 5s poll
   * to tell the user their own sentence had been "kept from last time". What the
   * note is about is how this dialog *opened*, which is a value, not a
   * comparison against a moving one.
   */
  // Not on a reopen: the prompt is the one just sent, not one kept from last
  // time, and the refusal under the button already says why it is back.
  const [openedWith] = useState(restored ? "" : props.promptDraft);
  const restoredDraft = openedWith.trim() !== "";
  /** Files going with the prompt — see `ide/promptAttachments.ts`. Not drafted. */
  const [attachments, setAttachments] = useState<PromptAttachment[]>(
    // Re-keyed, so the counter below cannot mint an id one of them holds.
    () => restored?.attachments.map((a, i) => ({ ...a, id: `r${i}` })) ?? [],
  );
  /** The row of files' height, which the prompt's box adds to its floor. */
  const [stripHeight, setStripHeight] = useState(0);
  /** Why the last add left some files out, said under the list until the next
   *  add or remove. */
  const [refused, setRefused] = useState<string[]>([]);
  const nextAttachmentId = useRef(0);
  /** The list as of the last render, for an add that finishes after a read. */
  const attachmentsNow = useRef(attachments);
  attachmentsNow.current = attachments;
  const attach = (files: readonly File[]) => {
    if (files.length === 0) return;
    const incoming = files.map((file) => ({ file, path: props.pathOf(file) }));
    const add = (ready: readonly IncomingFile[]) => {
      // Computed from the current list rather than inside a state updater: the
      // refusals are a second piece of state, and an updater may run twice.
      const { next, refused: why } = addAttachments(
        attachmentsNow.current,
        ready,
        () => `a${nextAttachmentId.current++}`,
      );
      attachmentsNow.current = next;
      setAttachments(next);
      setRefused(why);
    };
    // A temporary file is read now, in the drop's own turn, because it may not
    // outlast the gesture (`snapshotIncoming`). Everything else is added at once.
    if (!incoming.some((f) => f.path !== null && isTemporaryPath(f.path))) {
      add(incoming);
      return;
    }
    void Promise.all(incoming.map(snapshotIncoming)).then(add);
  };
  const detach = (id: string) => {
    setAttachments((list) => list.filter((a) => a.id !== id));
    setRefused([]);
  };
  /**
   * Whether a file is being dragged over the dialog, as a depth count.
   *
   * **A count, not a flag.** `dragenter` and `dragleave` fire for every child the
   * pointer crosses, and a leave from one child arrives *after* the enter into
   * the next — so a flag cleared on leave flickers the veil off and on across
   * every field. The count returns to zero only when the pointer has left the
   * panel itself.
   */
  const [dragDepth, setDragDepth] = useState(0);
  const resetFilePicker = useRef<() => void>(null);
  /**
   * Which pane the prompt goes to.
   *
   * Defaults to the project's **first** available pane rather than to nothing.
   * The order is `ide.panes`' own, which is the order the project wrote them
   * in — so the default is the project's stated preference, and a dialog that
   * opened on "pick one" would make the common case a click it does not need.
   */
  const [agent, setAgent] = useState<string | null>(restored?.agent ?? null);
  /**
   * The mode being worked in, or `null` while the chooser is up.
   *
   * Seeded from the setting and then owned locally, so switching mode inside an
   * open dialog is instant rather than waiting on a settings round trip — the
   * setting is written alongside (see `pickMode`) but is not what this reads.
   */
  const [chosenMode, setChosenMode] = useState<"prompt" | "manual" | null>(
    restored ? restored.chosenMode : props.newMode === "ask" ? null : props.newMode,
  );
  /** Switch mode, and record it as this user's default for the next create. */
  const pickMode = (next: "prompt" | "manual") => {
    setChosenMode(next);
    props.onNewModeChange(next);
  };
  /** See [`effectiveMode`], which owns the rule. What renders reads this; what
   *  the segmented control shows reads `chosenMode`, so a preference that this
   *  project cannot honour is still visibly the user's preference. */
  const shownMode = effectiveMode({
    chosen: chosenMode,
    hasAgents: props.agents.length > 0,
  });
  /**
   * Which of the four sources the checkout comes from.
   *
   * **`new_branch` is the default and stays the default.** Cutting a fresh
   * branch from the latest `origin/<default>` is what almost every create is,
   * and it is the one this dialog has always done — the other three are there
   * for the cases it cannot express, not to make the common case a choice.
   * The one exception is arriving from "Spin off…", which has already named
   * its source.
   */
  const [mode, setMode] = useState<SourceMode>(
    restored?.mode ?? (props.spinOffFrom ? "worktree" : "new_branch"),
  );
  /** The chosen local branch (`local_branch`), exactly as git has it. */
  const [localBranch, setLocalBranch] = useState(restored?.localBranch ?? "");
  /** The chosen remote-tracking ref (`remote_branch`), e.g. `origin/feat/x`. */
  const [remoteRef, setRemoteRef] = useState(restored?.remoteRef ?? "");
  /** The ref a `new_branch` is cut from, or `""` for the default base. */
  const [startPoint, setStartPoint] = useState(restored?.startPoint ?? "");
  /**
   * The chosen spin-off source's **path**, which is also what goes on the wire.
   *
   * Not its id, and that is the whole point: `worktrees.id` is a SQLite rowid
   * with no `AUTOINCREMENT`, so a permanent delete frees it and the next
   * worktree created takes it. This dialog can sit open for minutes while the
   * 5s poll refreshes `props.sources` underneath it — so an id-keyed selection
   * silently re-resolved to whatever row inherited the number, and the path
   * *that* row carries is what would have been sent. Keying on the path makes
   * the client trust the same identity the daemon does (`worktrees.path` is
   * `UNIQUE`), so the two cannot disagree.
   */
  const [fromPath, setFromPath] = useState(
    restored?.fromPath ?? props.spinOffFrom?.path ?? "",
  );
  /**
   * Whether a spin-off reproduces the source's uncommitted work.
   *
   * On by default: "spin this off" almost always means "and let me keep
   * working from where it is", and the branch already carries the commits — so
   * leaving the working state behind is the surprising half, not carrying it.
   */
  const [carryOver, setCarryOver] = useState(restored?.carryOver ?? true);
  /** A branch the user typed, or `null` while it still follows the name. */
  const [branchEdit, setBranchEdit] = useState<string | null>(restored?.branchEdit ?? null);
  const loaded = useMarkerChoices();
  const { branches, loadError: branchesError } = useRepoBranches(props.repoRoot);
  /**
   * The marker: drawn once, when the choice lists arrive, and then owned by the user.
   *
   * Drawn in an effect rather than computed during render, because the draw is
   * **random** — a value recomputed on every render would reshuffle the selection
   * while the cursor is on it, and `usedBy` changes identity on every 5s poll, so
   * "memoise it" would only have narrowed the window. Empty until then, which reads
   * as nothing picked and leaves the daemon's own assignment in charge if the fetch
   * never resolves.
   */
  const [marker, setMarker] = useState<{ emoji: string; color: string }>(
    restored?.marker ?? { emoji: "", color: "" },
  );
  // A reopen keeps the marker it was sent with — the user saw it, and may have
  // picked it — unless the lists had not arrived then and nothing was drawn.
  const drawn = useRef(restored !== undefined && restored.marker.emoji !== "");
  useEffect(() => {
    if (drawn.current || !loaded.choices || !loaded.colors) return;
    drawn.current = true;
    setMarker(
      randomMarker(loaded.choices, loaded.colors, props.usedBy, props.colorUsedBy),
    );
    // Deliberately keyed on the lists alone: `usedBy` is a fresh object per poll, and
    // depending on it would re-run this — the `drawn` guard already makes that safe,
    // but the honest statement is that the draw happens once per dialog.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded.choices, loaded.colors]);
  const chosen = marker;

  /** The alias this dialog has just submitted. The caller adds an in-flight
   *  create's alias to `takenAliases` (so the *next* dialog cannot hand it out
   *  again), and this dialog may render once more before it unmounts — without
   *  this, that last frame would flash a collision against its own creation.
   *  Cleared if the create could not start and the dialog stays open. */
  const [pendingAlias, setPendingAlias] = useState<string | null>(null);
  const taken = takenExcluding(props.takenAliases, pendingAlias);
  /**
   * Whether a name the dialog is about to generate would actually create.
   *
   * Both refusals, because either one would leave Create disabled on a field
   * the user was told to ignore: a sibling already holding the alias, and — for
   * the modes that cut a branch from the name — a local branch of that name
   * already existing. `local_branch` and `remote_branch` take their branch from
   * a picker, so the name cannot clash there and pretending otherwise would
   * renumber a checkout for no reason.
   */
  const nameIsFree = (candidate: string) => {
    if (aliasCollides(deriveAlias(candidate), taken)) return false;
    // **Both halves, in every mode, and that is the point.** The name's derived
    // branch is unused when the branch comes from a picker or the user has typed
    // one, so numbering the name over a clash it will not have is unnecessary —
    // and skipping the check there was tried and is worse. `uniqueName` runs on
    // every render, so a condition that changes mid-dialog changes the *name*
    // mid-dialog: typing in the Branch field flipped `Fix login 2` back to `Fix
    // login`, and switching Start-from flipped it again, with the "identified
    // as" receipt following it around. An unnecessary number costs nothing; a
    // name that changes while you read it is the failure `uniqueName`'s
    // deterministic bound exists to prevent.
    //
    // Compared case-insensitively, unlike the *typed*-branch check in
    // `createBlockers`: git refs are case-sensitive but a macOS `.git` is not,
    // so `Fix-Login` and `fix-login` cannot both exist here, and for a generated
    // name over-renumbering is free while under-renumbering fails the create.
    const branch = deriveBranch(candidate).toLowerCase();
    return !(branches?.local.some((b) => b.name.toLowerCase() === branch) ?? false);
  };
  /** See [`effectiveName`], which owns the rule.
   *
   *  **The prompt only counts in the mode that shows one.** The typed prompt
   *  survives a switch to "Fill in the details" — which is right, switching back
   *  should not lose it — but a Name placeholder derived from text that is no
   *  longer on screen is a name with no visible source. In manual mode the
   *  generated name is the numbered fallback, which is what "you did not name
   *  it" honestly looks like there. */
  const { name: chosenName, auto: autoNamed } = effectiveName({
    typed: name,
    prompt: shownMode === "prompt" ? prompt : "",
    isFree: nameIsFree,
  });
  const alias = deriveAlias(chosenName);
  const displayName = deriveDisplayName(chosenName);
  const derivedBranch = deriveBranch(chosenName);
  /** The remote-tracking ref currently selected, resolved to its row. */
  const remote = branches?.remote.find((r) => r.name === remoteRef) ?? null;
  /** See [`branchForMode`], which owns the rule. */
  const branch = branchForMode({
    mode,
    derivedBranch,
    branchEdit,
    localBranch,
    remoteLocalName: remote?.local_name ?? null,
  });
  const collides = aliasCollides(alias, taken);
  /** See [`spinOffSource`], which owns the identity rule. */
  const from = spinOffSource(props.sources, fromPath);
  /**
   * A checkout path as the rail names it.
   *
   * git reports the *path* of the worktree holding a branch, and a path is what
   * the user least recognises — the rail shows them names. Falls back to the
   * last path segment for a checkout veld has not registered (one made with a
   * bare `git worktree add` since the last poll).
   */
  const labelForPath = (path: string) => {
    const w = props.sources.find((s) => s.path === path);
    return w ? worktreeLabel(w) : (path.split("/").pop() || path);
  };
  /** See [`createBlockers`], which owns the rules and their reasons. */
  const { localTaken, branchExistsLocally, ready } = createBlockers({
    mode,
    alias,
    branch,
    aliasCollides: collides,
    localBranch,
    remoteRef,
    fromPath: from?.path ?? null,
    branches,
  });
  /** See [`sourceForMode`]. */
  const source = sourceForMode({
    mode,
    startPoint,
    remoteRef,
    fromPath: from?.path ?? null,
    carryOver,
  });

  /** See [`chooseAgent`], which owns the rule. This project's remembered pick
   *  stands in for a local one until the user touches the field, so the fallback
   *  chain is: what they just chose, then what they chose here last time, then
   *  the project's first declared pane. */
  const agentId = chooseAgent(props.agents, agent ?? props.rememberedAgent);
  /**
   * The pane to open in the new checkout and the text to hand it — or `null`.
   *
   * **Both, or neither.** A prompt with no agent has nowhere to go, and an agent
   * with no prompt is not what this field is for: the maintainer's rule for the
   * empty prompt is that the dialog does exactly what it did before, which is
   * open the checkout on its pane chooser. So the agent picker is a statement
   * about *this* prompt, not a per-checkout setting, and leaving the prompt
   * empty is how you say "no thanks" without also having to say it twice.
   */
  /** What the prompt column would hand an agent: its text, its files, or both.
   *  Files alone count — "look at this screenshot" can be the whole ask, and
   *  the text field is not the only way to say it. */
  const hasPayload = prompt.trim() !== "" || attachments.length > 0;
  const launch =
    shownMode === "prompt" && hasPayload && agentId !== null
      ? { agent: agentId, prompt: prompt.trim(), attachments }
      : null;
  /**
   * A prompt with no agent left to run it.
   *
   * Only reachable by the list emptying *under* an open dialog — the viewed
   * checkout being trashed, or its `veld.json` losing its agent panes, both of
   * which ride the 5s poll. The prompt column unmounts with it, so without this
   * the typed text disappears and Create quietly makes a checkout that starts
   * nothing: the same silent outcome `chooseAgent` was written to remove, one
   * step further along. Blocked and said out loud instead, in the footer, which
   * is the one part of the dialog that cannot unmount.
   */
  const promptHasNoAgent =
    shownMode === "prompt" && hasPayload && agentId === null;
  const formRef = useRef<HTMLFormElement>(null);
  const { busy, error, submit } = useSubmit(async () => {
    // Recorded at submit, not on every keystroke in the picker: what is worth
    // remembering is the agent a create actually used.
    if (launch !== null) props.onAgentPicked(launch.agent);
    setPendingAlias(alias);
    try {
      props.onCreate(
        {
          branch,
          // Still sent, and derived from the mode rather than from its own
          // checkbox: it is the whole wire contract of a daemon older than
          // `source`, and every mode but `local_branch` creates the branch.
          create_branch: mode !== "local_branch",
          source,
          // Always explicit, never left to the daemon's branch-derived default: the name
          // is the primary field, so a checkout must end up called what the dialog said
          // it would be. It also means a collision is a 409 that created nothing rather
          // than a silent `-2` suffix.
          alias,
          // What the rail will show. Sent even when it happens to equal the alias:
          // "the name is what you typed" is one rule, and a dialog that silently
          // stops storing it once you type something already slug-shaped is two.
          display_name: displayName,
          // A typed name is the user's, and no agent renames it; a borrowed one is
          // there until the agent names the checkout after its task.
          name_chosen: !autoNamed,
          // Always sent when a list resolved, so the checkout wears what the dialog
          // showed. Empty only while the fetch is in flight, where the daemon's own
          // assignment is the honest fallback.
          emoji: chosen.emoji || undefined,
          marker_color: chosen.color || undefined,
          // Absent unless a profile is chosen: that key is what pins the checkout.
          outfit: outfitForCreate(outfitState, outfitChoice),
          // See `launch`: the pane and the text travel together or not at all.
          agent: launch?.agent,
          prompt: launch?.prompt,
          attachments: launch?.attachments.map((a) => ({ file: a.file, path: a.path })),
        },
        {
          name,
          prompt,
          attachments,
          agent,
          chosenMode,
          mode,
          localBranch,
          remoteRef,
          startPoint,
          fromPath,
          carryOver,
          branchEdit,
          marker,
          outfitPick,
        },
      );
    } catch (e) {
      // Only a create that could not even start lands here — the dialog is
      // still open on it. Everything later is the caller's to report.
      setPendingAlias(null);
      throw e;
    }
  }, props.restore?.error ?? null);

  /** See [`defaultBase`]. */
  const base = defaultBase({
    createFrom: props.createFrom,
    branches,
    mainBranch: props.sources.find((w) => w.is_main)?.branch ?? null,
    failed: branchesError !== null,
  });
  /** The source the base picker last replaced, so a misclick can be undone: the
   *  ⋯ menu's "Spin off…" carries a choice (and its carry-over) that the picker
   *  otherwise has no way back to. Cleared by the manual-mode source picker. */
  const [pickedOver, setPickedOver] = useState<SourceMode | null>(null);
  const sourceShown = mode !== "new_branch" ? mode : pickedOver;
  /** What the dialog starts from when it is not a new branch, as a branch name —
   *  only in prompt mode, which has no source picker of its own to say it. A
   *  detached spin-off source has no branch, so it goes by its rail name. */
  const currentSource =
    shownMode !== "prompt"
      ? null
      : sourceShown === "worktree"
        ? from && (from.branch || worktreeLabel(from))
        : sourceShown === "local_branch"
          ? localBranch
          : sourceShown === "remote_branch"
            ? remoteRef
            : null;
  const baseIsDefault = mode === "new_branch" && startPoint === "";
  /**
   * The one-line note under "Starts from", written to finish the sentence the
   * label and the pick begin: "Starts from · origin/main · fetched first when
   * online." Short enough for one line in the half-width column.
   */
  const baseNote = baseIsDefault
    ? base.failed
      ? "branch list failed to load."
      : base.fallback
        ? "no default branch found."
        : base.localOnly
          ? "local only, not on origin."
          : props.createFrom === "origin"
            ? "fetched first when online."
            : "the main checkout's HEAD."
    : mode === "new_branch"
      ? props.createFrom === "origin" &&
        branches?.default_branch &&
        startPoint === `refs/heads/${branches.default_branch}`
        ? "not fetched, may be behind."
        : startPoint.startsWith("refs/remotes/")
          ? "as of the last fetch."
          : "as it is locally."
      : mode === "worktree"
        ? carryOver
          ? "plus its uncommitted changes."
          : "its last commit."
        : mode === "local_branch"
          ? "checked out as it is."
          : "tracking it.";
  /**
   * Where the checkout starts, as a searchable list of every branch with the
   * default first.
   *
   * **Shown in both modes and tinted whenever it is not the default.** A
   * checkout started from the wrong base is only noticed once the work is on
   * top of it, so the base is stated where the create happens, and the way back
   * to the default is the first option rather than a trip to the other mode.
   */
  const baseSelect = (
    <Select
      label="Starts from"
      searchable
      allowDeselect={false}
      nothingFoundMessage="No branch of that name"
      // Rendered-count cap, as for the other branch pickers.
      limit={200}
      data={baseBranchOptions({
        defaultLabel: base.label,
        defaultRef: base.ref,
        branches,
        current: currentSource || null,
      })}
      value={
        mode === "new_branch"
          ? startPoint === ""
            ? DEFAULT_BASE
            : startPoint
          : currentSource
            ? CURRENT_SOURCE
            : null
      }
      onChange={(v) => {
        if (!v) return;
        if (v === CURRENT_SOURCE) {
          if (pickedOver !== null) {
            setMode(pickedOver);
            setPickedOver(null);
            setBranchEdit(null);
          }
          return;
        }
        if (mode !== "new_branch") setPickedOver(mode);
        setMode("new_branch");
        setStartPoint(v === DEFAULT_BASE ? "" : v);
        setBranchEdit(null);
      }}
      // Under the field and held to one line, so nothing moves when the pick
      // changes the note — the field sits beside the agent picker, and a note
      // that grew a line pushed the select down mid-choice.
      inputWrapperOrder={["label", "input", "description", "error"]}
      styles={{
        input: {
          fontFamily: "var(--mantine-font-family-monospace)",
          ...(baseIsDefault && !base.fallback ? {} : { borderColor: "var(--mantine-color-orange-6)" }),
        },
        description: {
          marginTop: 4,
          whiteSpace: "nowrap",
          overflow: "hidden",
          textOverflow: "ellipsis",
          ...(baseIsDefault && !base.fallback ? {} : { color: "var(--mantine-color-orange-6)" }),
        },
      }}
      description={<span title={baseNote}>{baseNote}</span>}
    />
  );

  /**
   * The outfit profile picker, or nothing: only a `ready` outfit is worth a
   * field, and it is the same field in both modes.
   */
  const outfitData = outfitReady(outfitState) ? outfitOptions(outfitState) : null;
  const outfitSelect = outfitData ? (
    <Select
      label="Outfit"
      leftSection={<IconShirt size={14} />}
      allowDeselect={false}
      data={outfitData}
      // The field truncates a long name; the full one is a hover away.
      title={outfitData.find((o) => o.value === outfitChoice)?.label}
      value={outfitChoice}
      onChange={(v) => v && setOutfitPick(v)}
      renderOption={({ option }) => (
        <Text size="sm" truncate="end" title={option.label} miw={0}>
          {option.label}
        </Text>
      )}
    />
  ) : null;

  /**
   * Everything the dialog used to ask for, as one block.
   *
   * Lifted into a variable rather than left inline because it is rendered two
   * ways: bare, for a project with no panes to offer (where there is no prompt
   * half above it and an "Options" header would be a heading over the whole
   * dialog), and inside a collapsed disclosure otherwise. Two copies of forty
   * lines of fields would drift.
   */
  /**
   * What each mode is for — written to be read *under its own segment*.
   *
   * Second person and starting with a verb, so each one reads as a description
   * of the button above it rather than as a section of the form. The first
   * version gave each a bold heading repeating the segment's label, which turned
   * a switch into what looked like two panes to fill in.
   */
  const MODE_BLURBS = {
    prompt:
      "You type what needs doing; one of the project's agents starts on it. Veld picks the name, branch and marker.",
    manual:
      "You name it, choose where it starts from and pick its marker. Nothing is run.",
  } as const;

  /**
   * The mode switch, and — on a first create — the only thing in the dialog.
   *
   * **The chooser is a real state, not an empty one.** A dialog that opened on
   * whichever mode happened to be wired first would teach the wrong half of the
   * feature to everybody who never went looking for the other one, and this is
   * the single moment where explaining both is cheap: nothing has been typed
   * yet, so there is nothing to lose by asking. Picking either records it
   * (`worktree.newMode`) and the next create opens straight into it.
   *
   * The control stays on screen afterwards, because a mode is not a decision
   * somebody should have to visit Settings to revise — and switching re-records,
   * so the default follows what you actually use.
   */
  const modeControl = (
    <Stack gap={chosenMode === null ? "xs" : 6} pb={chosenMode === null ? 0 : "xs"}>
      {/* **The control needs a question over it, or it reads as a form.** Two
          segments with prose underneath look like two things to fill in unless
          something says they are alternatives — which is exactly how the first
          version of this read. The question does that in four words, and it is
          asked only while it is open: once a mode is chosen the control is a
          switch whose current position is visible, and a standing question over
          it would imply the choice had not been made. */}
      {chosenMode === null && (
        <Text size="sm" fw={600}>
          How do you want to start?
        </Text>
      )}
      <SegmentedControl
        fullWidth
        // `""` while nothing is chosen: Mantine renders no selected segment, so
        // the control reads as a question rather than as an answer already given.
        value={chosenMode ?? ""}
        onChange={(v) => pickMode(v as "prompt" | "manual")}
        // **Both labels start "Start with a…", and that is the point.** The
        // parallel construction is what makes two segments read as two doors
        // into one act rather than as two things to fill in — which is how
        // "Describe the task"/"Fill in the details" read, because neither half
        // said what it was an alternative *to*. Each also names the first field
        // its mode actually asks for, so the label is a promise the body keeps.
        data={[
          { value: "prompt", label: "Start with a prompt" },
          { value: "manual", label: "Start with a name" },
        ]}
        data-autofocus={chosenMode === null || undefined}
      />
      {chosenMode === null && (
        <>
          {/* **Under the segment each one describes, in two columns.** The
              mapping is the explanation: a blurb sitting under its own button
              cannot be mistaken for a section of the form, and neither needs a
              heading because the button above it is the heading. Stacked blocks
              with bold titles is what this replaced. */}
          <SimpleGrid cols={2} spacing="lg" verticalSpacing="xs">
            <Text size="xs" c="dimmed">
              {MODE_BLURBS.prompt}
              {props.agents.length === 0 &&
                " This project declares no agent panes yet, so there is nothing to hand a prompt to."}
            </Text>
            <Text size="xs" c="dimmed">
              {MODE_BLURBS.manual}
            </Text>
          </SimpleGrid>
          <Text size="xs" c="dimmed">
            Either one creates a worktree — this is just which questions the
            dialog asks. Your pick becomes the default, and you can change it
            here or in Settings → Git.
          </Text>
        </>
      )}
    </Stack>
  );

  const options = (
    <Stack gap="sm">
      <TextInput
        label="Name"
        placeholder={autoNamed ? chosenName : "Checkout V2"}
        description={
          autoNamed
            ? prompt.trim() === ""
              ? "Optional. Left empty, the checkout is numbered for you."
              : "Optional. Left empty, it is taken from your prompt until the agent names it."
            : "Kept as you typed it — no agent renames it."
        }
        value={name}
        onChange={(e) => setName(e.currentTarget.value)}
        /* Both blocking states go on `error`, not only the collision. An
           unusable name disables Create exactly as a collision does, so
           rendering it as dimmed prose below the field made the one thing
           stopping you the quietest thing on screen. */
        error={
          collides
            ? "This repo already has a checkout with that name"
            : name.trim() !== "" && alias === ""
              ? "Nothing in that name can be used as an identifier — add a letter or a digit"
              : null
        }
        /* The prompt takes the focus when there is one; this field is the
           landing place only for a project with no panes to offer. Mantine's
           focus trap takes the first `data-autofocus` in the DOM, so leaving
           both would be decided by source order rather than deliberately. */
        data-autofocus={props.agents.length === 0 || undefined}
      />
      {/* The receipt for the lossy derivation. The rail shows the name you
          typed, verbatim — but the *identifier* underneath it cannot hold a
          space or a capital (it defaults the run name, which becomes a
          hostname), so it is still worth showing before anything is created.
          Monospace because it is an identifier. */}
      {alias !== "" && (
        <Text size="xs" c="dimmed">
          {autoNamed ? "Will be shown as " : "Shown as "}
          <b>{displayName}</b>; identified as{" "}
          <Text span ff="monospace">
            {alias}
          </Text>
          {/* Why the two differ, on the screen where they first differ. The
              old single-name receipt carried this and dropping it left a
              first-time creator watching their name change with no reason
              given — the rule now lives only in the *rename* dialog, which
              is a different screen they have not seen yet. */}
          {alias !== displayName ? " (letters, digits and dashes only)" : ""}
        </Text>
      )}
      {/* Where it lands. Stated rather than assumed: the create was started
          from one specific rail section and a dialog that says nothing about
          it makes the destination a thing you have to remember clicking. */}
      {props.lane !== "" && (
        <Text size="xs" c="dimmed">
          Filed under <b>{props.lane}</b>.
        </Text>
      )}
      {/* The source. A `Select`, not a checkbox pair: there are four
          answers now, and the previous "create the branch?" checkbox could
          only express two of them. `new_branch` sits first and is the
          default — see `mode`. */}
      <Select
        label="Start from"
        data={[
          { value: "new_branch", label: "A new branch" },
          { value: "local_branch", label: "An existing local branch" },
          { value: "remote_branch", label: "A remote branch" },
          {
            value: "worktree",
            label: "Another worktree (spin-off)",
            // Nothing to branch off when this is the repo's only checkout.
            disabled: props.sources.length === 0,
          },
        ]}
        value={mode}
        allowDeselect={false}
        onChange={(v) => {
          if (!v) return;
          setMode(v as SourceMode);
          setPickedOver(null);
          // The branch override was a guess against the *previous* mode's
          // rules — a derived new-ref name means nothing once the branch
          // comes from a picker, and vice versa. Hand it back to the mode's
          // own derivation rather than carrying a stale ref across.
          setBranchEdit(null);
        }}
      />
      {/* The receipt for what the chosen source actually does. Each of the
          four starts the checkout somewhere different, and a picker whose
          consequences are not written down is a picker you guess at. */}
      {mode === "new_branch" && baseSelect}
      {mode === "local_branch" && (
        <Text size="xs" c="dimmed">
          Checked out as it is. No branch is created, and a branch already
          checked out somewhere else cannot be checked out again.
        </Text>
      )}
      {mode === "remote_branch" && (
        <Text size="xs" c="dimmed">
          The remote is fetched first, then a new local branch is created
          tracking it — so the checkout starts at what the remote has now.
        </Text>
      )}
      {mode === "worktree" && (
        <Text size="xs" c="dimmed">
          A new branch is cut from that checkout's HEAD, so its commits —
          including the ones it has never pushed — come along.
        </Text>
      )}
      {/* One error line for the whole picker. The lists are only needed by
          three of the four modes, so a failed fetch must not stop the
          default create working. */}
      {branchesError !== null && mode !== "new_branch" && (
        <Text size="xs" c="red">
          Could not read this repo's branches: {branchesError}
        </Text>
      )}
      {mode === "local_branch" && (
        /* **An `Autocomplete`, not a `Select`, and that is the whole
           finding.** Before this dialog had a source picker, an existing
           branch was checked out by typing its name into a plain text box —
           which needed no daemon call and accepted any commit-ish
           `validate_branch` allows, so a tag or a SHA produced a
           detached-HEAD checkout. A `Select` fed from `refs/heads` took
           both of those away: the tag became unreachable, and a branch-list
           fetch that failed *or never settled* (there is no request
           timeout) left the only control disabled on "Loading…" — turning
           an improvement into "you cannot check out an existing branch at
           all". An `Autocomplete` is the old text box with the list
           offered on top of it: everything that worked still works, and
           the suggestions are a help rather than a gate. */
        <Autocomplete
          label="Local branch"
          placeholder="feat/checkout-v2"
          description={
            branchesError !== null
              ? "The branch list could not be read, so type the name exactly as git has it."
              : "Pick one, or type any ref git has — a tag or a commit gives a detached checkout."
          }
          // Rendered-count cap: a repo can have thousands of branches and
          // Mantine's Combobox does not virtualise. Filtering runs over the
          // whole list first, so typing still reaches every branch.
          limit={200}
          data={(branches?.local ?? []).map((b) => ({
            value: b.name,
            // The holder is named, not just flagged: "in use" with no
            // answer to "by what?" sends you to the rail to work it out.
            label:
              b.checked_out_in === null
                ? b.name
                : `${b.name} — checked out in ${labelForPath(b.checked_out_in)}`,
          }))}
          value={localBranch}
          onChange={(v) => {
            setLocalBranch(v);
            // One-time fill, not a follow-forever rule: an empty Name is
            // the common case here and typing the branch again is pure
            // ceremony, but a name already typed is the user's.
            if (v !== "" && name.trim() === "") setName(v);
          }}
          styles={{ input: { fontFamily: "var(--mantine-font-family-monospace)" } }}
          error={
            localTaken !== null
              ? `Already checked out in ${labelForPath(localTaken)} — git allows one checkout per branch`
              : null
          }
        />
      )}
      {/* A `Select` here, unlike the local picker above, and deliberately:
          a remote-tracking ref has no pre-existing typed-entry behaviour to
          preserve, and the daemon refuses a ref this repo does not have —
          so free text could only ever produce a 400. When the list is
          unreadable `new_branch` already covers "cut a branch", and the
          error line above says why this picker is empty. */}
      {mode === "remote_branch" && (
        <Select
          label="Remote branch"
          placeholder={branches ? "Pick a branch" : "Loading…"}
          searchable
          nothingFoundMessage="No branch of that name"
          disabled={!branches}
          // Rendered-count cap, as above.
          limit={200}
          description="As of the last fetch. origin refreshes about every five minutes; another remote's branches appear once you have fetched it. The checkout itself always fetches first."
          data={(branches?.remote ?? []).map((b) => ({
            value: b.name,
            label: b.has_local ? `${b.name} — local branch exists` : b.name,
          }))}
          value={remoteRef === "" ? null : remoteRef}
          onChange={(v) => {
            setRemoteRef(v ?? "");
            // The branch field follows the newly picked ref rather than
            // keeping the previous one's short name.
            setBranchEdit(null);
            const picked = branches?.remote.find((r) => r.name === v);
            if (picked && name.trim() === "") setName(picked.local_name);
          }}
          styles={{ input: { fontFamily: "var(--mantine-font-family-monospace)" } }}
        />
      )}
      {mode === "worktree" && (
        <Select
          label="Branch off"
          placeholder="Pick a worktree"
          searchable
          nothingFoundMessage="No worktree of that name"
          data={props.sources.map((w) => ({
            value: w.path,
            label: `${worktreeLabel(w)} — ${w.branch}`,
          }))}
          value={fromPath === "" ? null : fromPath}
          onChange={(v) => setFromPath(v ?? "")}
          // The picked source can disappear underneath an open dialog —
          // binned, or a permanent delete — and `data` is rebuilt from the
          // live list every render, so the field would otherwise go blank
          // with Create greyed out and nothing saying why.
          error={
            fromPath !== "" && from === null
              ? "That worktree is no longer available — pick another"
              : null
          }
        />
      )}
      {mode === "worktree" && (
        <>
          <Checkbox
            label="Carry over uncommitted changes"
            checked={carryOver}
            onChange={(e) => setCarryOver(e.currentTarget.checked)}
          />
          <Text size="xs" c="dimmed">
            Staged, unstaged and untracked files are reproduced in the new
            checkout, staging and all. {from ? <b>{worktreeLabel(from)}</b> : "The source"} is
            not modified, and ignored files — build output,{" "}
            <Text span ff="monospace">
              node_modules
            </Text>{" "}
            — are left where they are.
          </Text>
        </>
      )}
      {/* The branch field, for the modes that create one. `local_branch`
          has none: its branch *is* the picker above, and a second box
          showing the same value is one more thing to disagree with. */}
      {mode !== "local_branch" && (
        <TextInput
          label="New branch"
          placeholder={branch || "feat/checkout-v2"}
          description={
            branchEdit !== null
              ? "Custom. Clear the field to go back to the derived name."
              : mode === "remote_branch"
                ? "Taken from the remote branch. Type here to use something else."
                : "Derived from the name. Type here to use something else."
          }
          value={branch}
          onChange={(e) => setBranchEdit(e.currentTarget.value)}
          onBlur={() => {
            // An empty box means "follow the derivation again" rather than
            // "create a branch called nothing".
            if (branchEdit !== null && branchEdit.trim() === "") {
              setBranchEdit(null);
            }
          }}
          error={
            branchExistsLocally
              ? "A local branch of that name already exists — pick another name, or start from that local branch instead"
              : null
          }
          styles={{ input: { fontFamily: "var(--mantine-font-family-monospace)" } }}
        />
      )}
      <Stack gap={6}>
        <Text size="xs" fw={600} c="dimmed" tt="uppercase">
          Marker
        </Text>
        <MarkerGrids
          emoji={chosen.emoji}
          color={chosen.color}
          usedBy={props.usedBy}
          colorUsedBy={props.colorUsedBy}
          style={props.markerStyle}
          onStyleChange={props.onStyleChange}
          // Local until the worktree exists, so nothing is ever in flight.
          busy={null}
          loaded={loaded}
          onPick={(patch) =>
            setMarker((m) => ({
              emoji: patch.emoji ?? m.emoji,
              color: patch.marker_color ?? m.color,
            }))
          }
        />
        <Text size="xs" c="dimmed">
          A free one is picked at random — change it, or leave it. The other
          face is saved too, so it is there if you switch.
        </Text>
      </Stack>
    </Stack>
  );

  /**
   * The panel as a file-drop target, while the prompt column is on screen.
   *
   * Only then: the files go with the prompt, so a drop with no prompt field to
   * attach them to has nowhere honest to land. Outside it nothing here calls
   * `preventDefault`, and `guardStrayFileDrops` (`panes/terminalHost.ts`)
   * swallows the drop at the window as it does anywhere else — which is also
   * why accepting one *must* call it: that guard steps aside only for a drop
   * something has already claimed.
   */
  const acceptsFiles = shownMode === "prompt";
  const takesDrag = (e: DragEvent) =>
    acceptsFiles && isFileDrop([...e.dataTransfer.types]);
  const surfaceProps = {
    "data-drop-surface": true,
    onDragEnter: (e) => {
      if (!takesDrag(e)) return;
      e.preventDefault();
      setDragDepth((d) => d + 1);
    },
    onDragOver: (e) => {
      if (!takesDrag(e)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
    },
    onDragLeave: (e) => {
      if (!takesDrag(e)) return;
      setDragDepth((d) => Math.max(0, d - 1));
    },
    onDrop: (e) => {
      if (!takesDrag(e)) return;
      e.preventDefault();
      setDragDepth(0);
      attach([...e.dataTransfer.files]);
    },
  } satisfies HTMLAttributes<HTMLElement> & { "data-drop-surface": boolean };
  /**
   * A pasted screenshot becomes an attachment rather than nothing.
   *
   * The decision is the terminal's own (`clipboardImageIndex`): any plain text on
   * the clipboard wins, so pasting a sentence copied from a web page that also
   * carried an image still pastes the sentence.
   */
  const pasteImage = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const items = [...e.clipboardData.items];
    const index = clipboardImageIndex(items.map((i) => ({ kind: i.kind, type: i.type })));
    if (index === -1) return;
    const file = items[index].getAsFile();
    if (!file) return;
    e.preventDefault();
    attach([file.name ? file : new File([file], clipboardImageName(file.type), { type: file.type })]);
  };
  const agentLabel = launch
    ? (props.agents.find((a) => a.id === launch.agent)?.label ?? launch.agent)
    : "";

  return (
    <Modal
      title="New worktree"
      surfaceProps={surfaceProps}
      veil={
        acceptsFiles && dragDepth > 0 ? (
          <div className="new-worktree-drop-veil" aria-hidden>
            <IconPaperclip size={22} stroke={1.6} />
            <span>Drop to attach to the prompt</span>
          </div>
        ) : null
      }
      // One width for every state, because the width must not change under a
      // mode switch — a dialog that resizes when you press a segment reads as a
      // different dialog. 680 rather than the 560 default: one mode is a prompt
      // composer that wants a paragraph on a line, the other is a column of
      // fields plus two marker grids that were cramped at 560, and neither
      // needs the 940 the two-column version did.
      size={680}
      ownsScroll
      onClose={props.onClose}
    >
      <form
        onSubmit={submit}
        ref={formRef}
        style={{ display: "flex", flexDirection: "column", minHeight: 0 }}
      >
        {/* **Exactly one thing scrolls, and the footer is never it.** The glyph
            grid is 64 animals and pushed the Create button below the fold on a
            laptop, so the dialog's only action was reachable exactly when you had
            stopped scrolling to look for it. The fix used to be a fixed cap here
            (`min(70vh, 620px)`) plus a row cap on the prompt, and neither knew
            about the modal's own viewport cap: a long paste got three scrollbars
            side by side and Create was cut off anyway. Now nothing below has a
            height cap of its own. The modal hands down what the viewport leaves
            (`ownsScroll`), this region shrinks into it, and what scrolls depends
            on the mode: the prompt in prompt mode, the region in manual mode, and
            nothing in ask mode, which has no fields to scroll. In
            prompt mode the textarea gives way first, down to its floor; only a
            window too short for even that (under about 450px, below the desktop
            window's 540px minimum) scrolls the region as well. */}
        <div
          style={{
            display: "flex",
            flexDirection: "column",
            minHeight: 0,
            overflowY: "auto",
            // Keeps the focus ring of a field flush against the scrollbar from being
            // clipped, and stops the grids touching the edge.
            paddingRight: 8,
            marginRight: -8,
          }}
        >
        {modeControl}
        {/* One mode is on screen at a time, so this grid now holds a single
            child and lays it out full width. It is kept rather than replaced by
            a plain `Stack` because `auto-fit` is what makes that true *without*
            a query: the track is measured against the grid's own width, so a
            future mode that wants two columns gets them by rendering two
            children, and a narrow window still folds instead of scrolling
            sideways. `minColWidth` is `min(360px, 100%)` and not `360` for that
            second reason — `minmax(360px, 1fr)` cannot shrink below its
            minimum, so a modal capped to a narrow viewport would scroll the
            fields rather than stack them. */}
        <SimpleGrid
          // `min(360px, 100%)`, not `360`: `minmax(360px, 1fr)` cannot shrink
          // below its minimum, so a modal narrower than that (a small window,
          // where Mantine caps the modal at the viewport) would scroll the
          // fields sideways instead of stacking them. Mantine passes a string
          // through to the custom property verbatim.
          minColWidth="min(360px, 100%)"
          autoFlow="auto-fit"
          spacing="xl"
          verticalSpacing="sm"
          // Prompt mode passes the bounded height on to the textarea: the grid
          // may shrink, and its row with it (`minmax(0, 1fr)` rather than the
          // implicit `auto`, which cannot go below its content). Manual mode
          // must not, or the fields would be squeezed instead of scrolled; ask
          // mode renders an empty grid, so either branch would do.
          style={
            shownMode === "prompt"
              ? { minHeight: 0, gridTemplateRows: "minmax(0, 1fr)" }
              : { flexShrink: 0 }
          }
        >
          {shownMode === "prompt" && (
            <Stack gap="sm" mih={0}>
              {/* The agent, then the prompt, in that order — it is the order the
                  sentence goes in ("give Claude this") and it puts the smaller
                  control above the bigger one. A `Select` even for a project
                  with a single pane: what is about to run is worth stating, and
                  a disabled-looking field with one option reads as a choice
                  already made rather than as an absence. */}
              <SimpleGrid cols={2} spacing="sm">
                <Select
                  label="Agent"
                  description="Terminal panes this project declares (ide.panes)."
                  // Same layout as "Starts from" beside it, so the two inputs
                  // sit on one line.
                  inputWrapperOrder={["label", "input", "description", "error"]}
                  styles={{
                    description: {
                      marginTop: 4,
                      whiteSpace: "nowrap",
                      overflow: "hidden",
                      textOverflow: "ellipsis",
                    },
                  }}
                  data={props.agents.map((a) => ({ value: a.id, label: a.label }))}
                  value={agentId}
                  allowDeselect={false}
                  onChange={(v) => setAgent(v)}
                />
                {baseSelect}
              </SimpleGrid>
              {outfitSelect}
              {/* **The field this dialog is now for.** A `Textarea`, not a
                  `TextInput`: prompts are sentences and often several, and a
                  one-line box that scrolls sideways makes re-reading what you
                  typed impossible. Autosized so a short prompt does not leave a
                  hole, and grown with the dialog until the window runs out —
                  then this, and only this, scrolls. */}
              <Textarea
                label="Prompt"
                placeholder="Fix the login redirect loop for expired sessions"
                autosize
                // Sized to be the surface the dialog is for, not a field on it:
                // ten rows is a paragraph of instructions without scrolling.
                // No `maxRows`: a row count cannot know how tall the window is,
                // which is how a 20-row cap ended up taller than the space left
                // for it. The bound is the dialog's instead — autosize asks for
                // the full height, and the flex chain below shrinks the field
                // to what the modal has left.
                minRows={10}
                styles={{
                  // No box of its own, so the label and `.prompt-composer` are
                  // items of the `Stack` itself. A floor only holds on a flex
                  // item whose container cannot shrink it past that floor —
                  // and a root in between, needing `minHeight: 0` to pass the
                  // squeeze down at all, would be one: it collapsed under the
                  // box and the hint text below landed on the field. The
                  // label cancels the gap it now gets, to sit on the box as
                  // every other label in the dialog sits on its field.
                  root: { display: "contents" },
                  label: { marginBottom: "calc(var(--stack-gap) * -1)" },
                  wrapper: {
                    display: "flex",
                    flexDirection: "column",
                    minHeight: 0,
                  },
                  // About three rows: a short window squeezes the field to
                  // something still usable and only then scrolls the region.
                  // Three, not five, because five already overflowed a 560px
                  // window with the field empty. `overflowY` because autosize
                  // without `maxRows` sets `--input-overflow: hidden`,
                  // expecting never to clip.
                  input: { minHeight: PROMPT_FLOOR, overflowY: "auto", border: 0, background: "transparent" },
                }}
                // The box is drawn around the field *and* its files, so they
                // read as part of the prompt rather than something under it:
                // the field gives up its own border to `.prompt-composer`.
                //
                // The box's floor is the field's plus the row of files plus its
                // own border, stated rather than left to the browser: in a
                // column, a flex item's automatic minimum is its full content
                // height, which is the autosized ten rows, so the floor has to
                // be a number. Without it the row of files stayed put while the
                // field under it gave way, and the tiles covered the text.
                inputContainer={(field) => (
                  <div
                    className="prompt-composer"
                    style={{
                      minHeight: `calc(${PROMPT_FLOOR} + 2 * var(--prompt-composer-border) + ${
                        attachments.length > 0 ? stripHeight : 0
                      }px)`,
                    }}
                  >
                    {field}
                    {attachments.length > 0 && (
                      <AttachmentStrip attachments={attachments} onRemove={detach} onHeight={setStripHeight} />
                    )}
                  </div>
                )}
                value={prompt}
                onChange={(e) => {
                  setPrompt(e.currentTarget.value);
                  props.onPromptDraft(e.currentTarget.value);
                }}
                onKeyDown={(e) => {
                  // Enter is a newline in a prompt, so the keyboard submit has
                  // to be the chord — the same one every composer uses. Shift
                  // and Alt are excluded rather than ignored: ⌘⇧Enter is the
                  // run's start/stop (`shortcuts/registry.ts`), and it is the
                  // one Enter variant `terminalKeys.ts` deliberately hands to
                  // the page, so answering it here would claim a chord that
                  // already means something else.
                  if (e.key !== "Enter" || e.shiftKey || e.altKey) return;
                  if (!(e.metaKey || e.ctrlKey)) return;
                  e.preventDefault();
                  // Guarded here, not by the button: `requestSubmit()` with no
                  // submitter submits the form whether or not a submit button
                  // is disabled, so the chord would otherwise reach a create
                  // the click cannot make — and land on the daemon's refusal
                  // instead of on the error already rendered next to the field.
                  if (!ready || busy || promptHasNoAgent || outfitLoading) return;
                  formRef.current?.requestSubmit();
                }}
                onPaste={pasteImage}
                data-autofocus
              />
              {/* Once for the strip, not on every tile: in a browser tab it is
                  true of every file, so per tile it would be the same sentence
                  twenty times. */}
              {attachments.some((a) => a.path === null && a.copiedFrom === null) && (
                <Text size="xs" c="dimmed">
                  This browser tab can't see where files live, so the agent gets a
                  copy of each.
                </Text>
              )}
              {refused.map((why) => (
                <Text key={why} size="xs" c="red">
                  {why}
                </Text>
              ))}
              {/* The control for anyone who does not drag — and the one that
                  says dragging works at all. `resetRef` clears the input after
                  each pick, so a file removed from the list can be picked again:
                  an input still holding it fires no `change` for the same file. */}
              <Group gap="xs" wrap="nowrap">
                <FileButton
                  multiple
                  onChange={(files) => {
                    attach(files);
                    resetFilePicker.current?.();
                  }}
                  resetRef={resetFilePicker}
                >
                  {(picker) => (
                    <Button
                      {...picker}
                      variant="subtle"
                      size="compact-sm"
                      leftSection={<IconPaperclip size={14} />}
                    >
                      Add files
                    </Button>
                  )}
                </FileButton>
                <Text size="xs" c="dimmed">
                  or drop them anywhere on this dialog, or paste a screenshot.
                </Text>
              </Group>
              {/* What this create will do, as one line: the name it decided on
                  the user's behalf (the thing they did not type), what the agent
                  is handed, and where text nobody just typed came from. One line
                  so the column ends on a sentence rather than a stack of notes;
                  the full text is on hover if a narrow window clamps it. */}
              {(() => {
                const line = [
                  `Named '${displayName}'.`,
                  launch === null
                    ? null
                    : launch.attachments.length === 0
                      ? `Opens ${agentLabel} with this prompt.`
                      : launch.prompt === ""
                        ? `Opens ${agentLabel} with the files.`
                        : `Opens ${agentLabel} with this prompt and the files.`,
                  restoredDraft && prompt === openedWith ? "Prompt kept from last time." : null,
                ]
                  .filter((part) => part !== null)
                  .join(" ");
                return (
                  <Text size="xs" c="dimmed" lineClamp={1} title={line}>
                    {line}
                  </Text>
                );
              })()}
            </Stack>
          )}
          {shownMode === "manual" && (
            <Stack gap="sm">
              {/* The one case where the mode on screen is not the mode on the
                  control: say so, or the preference looks broken. */}
              {chosenMode === "prompt" && (
                <Text size="xs" c="dimmed">
                  This project declares no agent panes, so there is nothing to
                  hand a prompt to — these are the details instead.
                </Text>
              )}
              {outfitSelect}
              {options}
            </Stack>
          )}
        </SimpleGrid>
        </div>
        <Stack
          gap="sm"
          pt="sm"
          mt="sm"
          style={{ borderTop: "1px solid var(--border)" }}
        >
          {shownMode === "ask" && (
            <Text size="xs" c="dimmed">
              Pick one above to get started.
            </Text>
          )}
          {promptHasNoAgent && (
            <Text size="xs" c="red">
              This project no longer offers an agent that could run your prompt.
              {attachments.length > 0
                ? " Clear the prompt and remove its files to create the checkout on its own."
                : " Clear the prompt to create the checkout on its own."}
            </Text>
          )}
          <ErrorText error={error} />
          {/* No Create until a mode is chosen: there is nothing on screen to
              create *from* yet, and a button that worked anyway would make the
              chooser look like something to dismiss. */}
          {shownMode !== "ask" && (
            <Button
              type="submit"
              loading={busy}
              // A fast submit while outfit is still answering would skip a
              // required profile choice; once it answers (or fails) this clears.
              disabled={!ready || promptHasNoAgent || outfitLoading}
            >
              Create worktree
            </Button>
          )}
        </Stack>
      </form>
    </Modal>
  );
}

/**
 * One attached file as a tile: what it is, how big, and a way to take it back.
 *
 * Tiles rather than rows, the way Claude Desktop shows a composer's files: a
 * row per file cost a line of dialog height each, and the prompt field above is
 * what gives way when the dialog runs short. They sit in one sideways-scrolling
 * row, `AttachmentStrip`, inside the prompt's box.
 *
 * An image is shown as itself, with its type and size on a chip — the name is
 * still there for a screen reader, and on hover. Anything else leads with its
 * name, because that is what the user recognises, then its size, then a chip
 * with its extension. The size is on every tile, in every state. Where the file
 * is — the path the agent is handed, or that a temporary file goes as a copy —
 * no longer fits and is in the tooltip; a browser tab's files have no path, and
 * the note saying why is under the prompt's box, once (see `ide/promptAttachments.ts`).
 *
 * The remove button is revealed on hover but is never `display: none`: it stays
 * in the tab order and shows on focus, and it is always visible where there is
 * no hover at all (`styles.css`, `.prompt-attachment`).
 */
function AttachmentTile(props: { attachment: PromptAttachment; onRemove: () => void }) {
  const { attachment: a } = props;
  const thumb = useThumbnail(a);
  const size = formatSize(a.file.size);
  const ext = extensionOf(a.name).toUpperCase();
  const where =
    a.path !== null ? a.path : a.copiedFrom !== null ? `Copied from a temporary file: ${a.copiedFrom}` : null;
  return (
    <li
      className={thumb === null ? "prompt-attachment" : "prompt-attachment is-image"}
      title={[a.name, size, where].filter((line) => line !== null).join("\n")}
    >
      {thumb !== null ? (
        <>
          <img className="prompt-attachment-thumb" src={thumb.url} alt="" onError={thumb.broke} />
          <VisuallyHidden>{a.name}</VisuallyHidden>
          <span className="prompt-attachment-chip">{ext === "" ? size : `${ext} · ${size}`}</span>
        </>
      ) : (
        <>
          <Text size="sm" fw={500} lineClamp={2} className="prompt-attachment-name">
            {a.name}
          </Text>
          <Text size="xs" c="dimmed">
            {size}
          </Text>
          {ext !== "" && <span className="prompt-attachment-chip">{ext}</span>}
        </>
      )}
      <ActionIcon
        className="prompt-attachment-remove"
        variant="default"
        radius="xl"
        size="sm"
        aria-label={`Remove ${a.name}`}
        onClick={props.onRemove}
      >
        <IconX size={12} />
      </ActionIcon>
    </li>
  );
}

/**
 * The attached files: one row of tiles inside the prompt's box, scrolling
 * sideways once there are more than fit.
 *
 * **One row, whatever the count.** Wrapping put eleven files on three lines and
 * pushed the field the dialog is for out of view; a row is the same height for
 * one file or twenty. What does not fit is said by a fade over the row's right
 * end, with how many files are behind it — see `stripFade` for how it shrinks
 * as you scroll and why it is gone at the end.
 *
 * A vertical wheel scrolls the row while it has somewhere to go, because a
 * mouse without a sideways wheel otherwise needs Shift to reach anything past
 * the fade. At either end the wheel is left alone, so the dialog still scrolls.
 */
function AttachmentStrip(props: {
  attachments: PromptAttachment[];
  onRemove: (id: string) => void;
  /** The row's height, scrollbar included, for the floor of the box it sits in. */
  onHeight: (px: number) => void;
}) {
  const ref = useRef<HTMLUListElement>(null);
  const [fade, setFade] = useState({ width: 0, more: 0, gutter: 0, height: 0 });
  const measure = useCallback(() => {
    const el = ref.current;
    if (el === null) return;
    // `offsetLeft` is against the list itself, which is positioned for this.
    const tiles = Array.from(el.children, (child) => {
      const tile = child as HTMLElement;
      return { left: tile.offsetLeft, right: tile.offsetLeft + tile.offsetWidth };
    });
    // A classic scrollbar takes height from the row; the fade stops above it.
    const next = {
      ...stripFade(el, tiles),
      gutter: el.offsetHeight - el.clientHeight,
      height: el.offsetHeight,
    };
    setFade((prev) =>
      prev.width === next.width &&
      prev.more === next.more &&
      prev.gutter === next.gutter &&
      prev.height === next.height
        ? prev
        : next,
    );
  }, []);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a file added or removed moves every tile after it
  useLayoutEffect(measure, [measure, props.attachments]);
  const { onHeight } = props;
  useLayoutEffect(() => onHeight(fade.height), [onHeight, fade.height]);
  useEffect(() => {
    const el = ref.current;
    // jsdom has none, and a fade that never re-measures is still a fade.
    if (el === null || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [measure]);
  useEffect(() => {
    const el = ref.current;
    if (el === null) return;
    // Not React's `onWheel`: that listener is passive, and this one has to be
    // able to keep the dialog from scrolling too.
    const onWheel = (e: WheelEvent) => {
      if (Math.abs(e.deltaY) <= Math.abs(e.deltaX)) return;
      // Firefox reports a mouse wheel in lines (about 3 a notch), which taken as
      // pixels barely moves the row.
      const unit =
        e.deltaMode === WheelEvent.DOM_DELTA_LINE ? 40 : e.deltaMode === WheelEvent.DOM_DELTA_PAGE ? el.clientWidth : 1;
      const max = el.scrollWidth - el.clientWidth;
      // At the end it is heading for, the wheel is the dialog's. Within half a
      // pixel, not exactly: at a fractional zoom `scrollLeft` can sit just past
      // the rounded end, and an exact test would hold the wheel there.
      if (e.deltaY > 0 ? el.scrollLeft >= max - 0.5 : el.scrollLeft <= 0.5) return;
      const to = Math.min(max, Math.max(0, el.scrollLeft + e.deltaY * unit));
      e.preventDefault();
      el.scrollLeft = to;
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);
  return (
    <div className="prompt-attachments-frame">
      <ul ref={ref} className="prompt-attachments" aria-label="Attached files" onScroll={measure}>
        {props.attachments.map((a) => (
          <AttachmentTile key={a.id} attachment={a} onRemove={() => props.onRemove(a.id)} />
        ))}
      </ul>
      {/* Hidden from a screen reader, which has the whole list already. The
          label fades with the fade, which is narrower than it soon after the
          row starts to move. */}
      {fade.more > 0 && (
        <div
          className="prompt-attachments-fade"
          style={{ width: fade.width, bottom: fade.gutter }}
          aria-hidden
        >
          <span
            style={{
              opacity: Math.min(1, Math.max(0, (fade.width - STRIP_FADE_MIN) / (STRIP_FADE_LABEL - STRIP_FADE_MIN))),
            }}
          >
            {fade.more === 1 ? "1 more file" : `${fade.more} more files`}
          </span>
        </div>
      )}
    </div>
  );
}

/**
 * The file itself where Chromium can draw it, as an object URL — or `null`, and
 * the tile shows the file's name instead.
 *
 * An object URL rather than a data URL: it is a reference to bytes already in
 * memory, not a second base64 copy of a screenshot. Revoked with the tile, so a
 * dialog that attached and removed twenty images does not hold twenty of them.
 * A file that claims an image type and then fails to decode calls `broke`, and
 * falls back to the named tile instead of a broken-image box.
 */
function useThumbnail(attachment: PromptAttachment): { url: string; broke: () => void } | null {
  const { file, image } = attachment;
  const [url, setUrl] = useState<string | null>(null);
  const [broken, setBroken] = useState(false);
  useEffect(() => {
    if (!image) return;
    const made = URL.createObjectURL(file);
    setUrl(made);
    return () => URL.revokeObjectURL(made);
  }, [file, image]);
  if (url === null || broken) return null;
  return { url, broke: () => setBroken(true) };
}

/**
 * The colour and glyph grids of a worktree marker, without a dialog around them.
 *
 * Shared by the change-marker dialog (where a pick is written immediately) and the
 * create dialog (where it is held until the worktree exists), because the grids
 * carry more decisions than they look like they do — the choices come from the
 * daemon, "in use" is scoped to one repo, a taken glyph stays selectable — and two
 * copies would eventually disagree about one of them.
 *
 * A marker has two faces: a colour and a glyph, with `worktree.markerStyle` deciding
 * which the rail renders. Both are always shown here, because both are stored — a
 * user who prefers colours can still choose their glyph, and switching the setting
 * later is then lossless rather than a re-pick.
 *
 * The choices come from `/api/worktree-emoji` rather than a TypeScript copy, because
 * that list is the server-side allowlist. Glyphs and colours already used by another
 * checkout of the same repo stay selectable — the assigner avoids duplicates, but an
 * explicit choice is the user's to make — and are only marked, so the ambiguity is
 * visible before it is created.
 */
/**
 * The repo's local and remote-tracking branches, fetched once per dialog open.
 *
 * A hook here rather than state in App, for the same reason
 * [`useMarkerChoices`] is one: the lists are only needed while a create dialog
 * is open. Not on the 5s poll either — re-reading them every five seconds would
 * spawn git for nothing.
 *
 * **Freshness is `origin`'s only.** The repo poll's throttled fetch
 * (`maybe_fetch`, every five minutes per repo) runs `git fetch origin` and nothing
 * else, while the endpoint lists every remote — so a second remote's branches
 * are as fresh as the last time somebody fetched it by hand. The *create* path
 * fetches whichever remote the chosen ref belongs to, so the checkout is
 * current even when this list was not.
 */
export function useRepoBranches(root: string): {
  branches: RepoBranches | null;
  loadError: string | null;
} {
  const [branches, setBranches] = useState<RepoBranches | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void api
      .repoBranches(root)
      .then((b) => {
        if (cancelled) return;
        // A malformed payload would otherwise leave both pickers disabled with
        // a "Loading…" placeholder and no error — the same failure mode
        // `useMarkerChoices` guards against.
        if (Array.isArray(b?.local) && Array.isArray(b?.remote)) setBranches(b);
        else setLoadError("The daemon returned an unexpected branch list.");
      })
      .catch((e: unknown) => {
        if (!cancelled) {
          setLoadError(e instanceof Error ? e.message : String(e));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [root]);

  return { branches, loadError };
}

/**
 * The marker choices the daemon offers: the glyph allowlist and the colour palette.
 *
 * A hook rather than state inside `MarkerGrids`, because the create dialog needs the
 * lists *before* it renders them — it preselects a free colour and glyph, and a
 * preselection cannot be computed from lists only the grid can see.
 *
 * Fetched once per open, not on the 5s poll: both lists are compile-time constants
 * on the daemon side.
 */
export function useMarkerChoices(): {
  choices: string[] | null;
  colors: string[] | null;
  loadError: string | null;
} {
  const [choices, setChoices] = useState<string[] | null>(null);
  const [colors, setColors] = useState<string[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void api
      .worktreeEmoji()
      .then((r) => {
        if (cancelled) return;
        // A malformed payload would otherwise store `undefined` and leave the
        // Loader spinning forever with no error and no way out.
        if (Array.isArray(r?.emoji)) setChoices(r.emoji);
        else setLoadError("The daemon returned an unexpected emoji list.");
        // The palette comes from the daemon for the same reason the glyphs do: it
        // is the set the server offers, and a TypeScript copy would drift. A
        // malformed payload leaves the colour grid out rather than rendering
        // swatches with no fill.
        if (Array.isArray(r?.colors)) setColors(r.colors);
      })
      .catch((e: unknown) => {
        if (!cancelled) {
          setLoadError(e instanceof Error ? e.message : String(e));
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);

  return { choices, colors, loadError };
}

export function MarkerGrids(props: {
  /** The selected glyph, or `""` for "none picked". */
  emoji: string;
  /** The selected colour, or `""`. */
  color: string;
  /** emoji → the repo's siblings holding it. Scoped to one repo because the
   *  assigner is: a glyph repeating across repos is expected, not a collision, and
   *  the rail only ever renders one repo. */
  usedBy: Record<string, EmojiHolder[]>;
  /** The same, for the colour face — so both halves of a marker warn alike. */
  colorUsedBy: Record<string, EmojiHolder[]>;
  /** Which worktree to exclude from "in use", or `undefined` when it does not exist
   *  yet. Compared by id, not alias: aliases are unique only within one repo. */
  worktreeId?: number;
  /** Which face the rail is currently rendering, so the labels can say which half of
   *  the choice is the one being shown. Both stay editable regardless. */
  style: MarkerStyle;
  /** The choice currently being written, for its spinner, or `null` when a pick is
   *  local and instant. Non-null also disables the whole grid. */
  busy: string | null;
  /** The lists from [`useMarkerChoices`], hoisted so a caller can preselect. */
  loaded: ReturnType<typeof useMarkerChoices>;
  /** Switch the rail's marker face — a settings change, offered *inside* the picker
   *  so a user who sees one face never has to find the setting to reach the other. */
  onStyleChange: (style: MarkerStyle) => void;
  onPick: (patch: { emoji?: string; marker_color?: string }) => void;
}) {
  const busy = props.busy;
  const { choices, colors, loadError } = props.loaded;

  // In the Pixels face a marker is the *pair*, so a sibling only collides with a
  // candidate when it also holds the other half as currently chosen: the same
  // pattern in another colour is still told apart at a glance. The other two faces
  // render one half each, so there each half collides on its own.
  const pairedWith = (half: EmojiHolder[] | undefined) =>
    props.style === "pixels" ? new Set((half ?? []).map((h) => h.id)) : null;
  const colourPartners = pairedWith(props.usedBy[props.emoji]);
  const patternPartners = pairedWith(props.colorUsedBy[props.color]);

  const pick = (patch: { emoji?: string; marker_color?: string }) =>
    props.onPick(patch);

  const colourGrid = colors !== null ? (
    <>
      <Text size="xs" fw={600} c="dimmed">
        Colour
      </Text>
      <div className="swatch-grid">
        {colors.map((color) => {
          const isCurrent = color === props.color;
          // Same treatment as the glyph grid. It matters more here: eight
          // colours against a repo that can hold more checkouts than that
          // means a within-repo duplicate is likely, and within-repo is the
          // only scope where distinctness is claimed.
          const others = (props.colorUsedBy[color] ?? []).filter(
            (h) =>
              h.id !== props.worktreeId &&
              (colourPartners === null || colourPartners.has(h.id)),
          );
          const taken = others.map((h) => h.label).join(", ");
          return (
            <button
              key={color}
              type="button"
              className={`swatch-cell${isCurrent ? " current" : ""}`}
              disabled={busy !== null}
              aria-pressed={isCurrent}
              aria-label={
                taken
                  ? `Colour ${color} — in use by ${taken}`
                  : `Colour ${color}${isCurrent ? " — current" : ""}`
              }
              title={
                [
                  isCurrent ? "Current" : color,
                  taken ? `In use by ${taken}` : "",
                ]
                  .filter(Boolean)
                  .join(" · ") || undefined
              }
              onClick={() => pick({ marker_color: color })}
            >
              {busy === color ? (
                <Loader size={14} />
              ) : (
                /* Classed, not styled by position. `.swatch-cell > span`
                   also matched the `.marker-taken` marker below and — being
                   the more specific selector — inflated that 4px dot to a
                   16px circle. */
                <span className="swatch-dot" style={{ background: color }} />
              )}
              {taken && <span className="marker-taken" />}
            </button>
          );
        })}
      </div>
    </>
  ) : null;

  const emojiGrid = choices ? (
    <>
      <Text size="xs" fw={600} c="dimmed">
        Glyph
      </Text>
      <div className="emoji-grid">
        {choices.map((e) => {
          const isCurrent = e === props.emoji;
          // Every holder that isn't this worktree. Compared by id, not
          // alias, and covering all holders rather than the first: a
          // collision with another project's identically-named worktree
          // is precisely what the picker exists to surface.
          const others = (props.usedBy[e] ?? []).filter(
            (h) => h.id !== props.worktreeId,
          );
          const taken = others.map((h) => h.label).join(", ");
          return (
            <button
              key={e}
              type="button"
              className={`emoji-cell${isCurrent ? " current" : ""}`}
              disabled={busy !== null}
              aria-pressed={isCurrent}
              aria-label={taken ? `${e} — in use by ${taken}` : e}
              title={
                [
                  isCurrent ? "Current" : "",
                  taken ? `In use by ${taken}` : "",
                ]
                  .filter(Boolean)
                  .join(" · ") || undefined
              }
              onClick={() => pick({ emoji: e })}
            >
              {busy === e ? (
                <Loader size={14} />
              ) : (
                <span aria-hidden="true">{e}</span>
              )}
              {taken && <span className="marker-taken" />}
            </button>
          );
        })}
      </div>
    </>
  ) : null;

  // The pixel face picks its pattern by glyph, so its grid is the glyph grid drawn
  // as patterns: one cell per allowlisted animal, in the colour chosen above it.
  // Picking a pattern writes the glyph — there is nothing else to write — and the
  // tooltip names the animal, so the coupling is visible rather than a surprise
  // the first time somebody switches to Emoji.
  const patternColor = hasMarkerColor(props.color) ? props.color : "var(--muted)";
  const patternGrid = choices ? (
    <>
      <Text size="xs" fw={600} c="dimmed">
        Pattern
      </Text>
      <div className="emoji-grid">
        {choices.map((e) => {
          const isCurrent = e === props.emoji;
          const others = (props.usedBy[e] ?? []).filter(
            (h) =>
              h.id !== props.worktreeId &&
              (patternPartners === null || patternPartners.has(h.id)),
          );
          const taken = others.map((h) => h.label).join(", ");
          return (
            <button
              key={e}
              type="button"
              className={`emoji-cell${isCurrent ? " current" : ""}`}
              disabled={busy !== null}
              aria-pressed={isCurrent}
              aria-label={
                taken ? `Pattern ${e} — in use by ${taken}` : `Pattern ${e}`
              }
              title={
                [isCurrent ? "Current" : "", `Same as ${e}`, taken ? `In use by ${taken}` : ""]
                  .filter(Boolean)
                  .join(" · ")
              }
              onClick={() => pick({ emoji: e })}
            >
              {busy === e ? (
                <Loader size={14} />
              ) : (
                <PixelGrid
                  color={patternColor}
                  mask={pixelPattern(e, choices)}
                  className="pixel-swatch"
                />
              )}
              {taken && <span className="marker-taken" />}
            </button>
          );
        })}
      </div>
    </>
  ) : null;

  return (
    <>
      {loadError && <ErrorText error={loadError} />}
      {/* The two faces, switchable right here. The first user test confused the
          two marker types when both grids sat in one dialog, so only the face
          the rail renders is shown — and the other face is switched to by
          changing the setting in place, so nobody has to go find Settings. */}
      <SegmentedControl
        size="xs"
        fullWidth
        // Held while a pick is written: whether Change marker… closes after it is
        // decided by the face, so the face must not move under an in-flight pick.
        disabled={busy !== null}
        value={props.style}
        onChange={(v) => props.onStyleChange(v as MarkerStyle)}
        data={[
          { value: "color", label: "Colour" },
          { value: "emoji", label: "Emoji" },
          {
            value: "pixels",
            // Anchored on the segment's own label, not the whole control: pinned
            // to the control, the arrow landed on its centre — on Emoji.
            label: (
              <FeatureHighlight slug="pixel-markers" position="bottom">
                <span>Pixels</span>
              </FeatureHighlight>
            ),
          },
        ]}
      />
      <Text size="xs" c="dimmed">
        {props.style === "color"
          ? "This is what the rail shows. The glyph is still saved, so it is there if you switch."
          : props.style === "emoji"
            ? "This is what the rail shows. The colour is still saved, so it is there if you switch."
            : "A pattern in your colour — the easiest to tell apart in a collapsed rail. Each pattern stands for one of the emoji, so switching keeps both."}
      </Text>
      {props.style === "color" && colourGrid}
      {props.style === "emoji" && emojiGrid}
      {props.style === "pixels" && (
        <>
          {colourGrid}
          {patternGrid}
        </>
      )}
      {props.style !== "color" && !choices && !loadError && (
        <Group justify="center" py="lg">
          <Loader size="sm" aria-label="Loading emoji" />
        </Group>
      )}
      <Text size="xs" c="dimmed">
        {props.style === "pixels"
          ? "A dot marks a colour or pattern that would give this checkout the same marker as another one in this repo."
          : "A dot marks a colour or glyph another checkout of this repo already uses."}{" "}
        Picking it is allowed — the rail just won&apos;t identify them apart.
      </Text>
    </>
  );
}

/**
 * Change an existing worktree's marker.
 *
 * Every pick writes immediately — there is no Save button, because a marker is one
 * value and a dialog that made you confirm a swatch would be a worse version of
 * clicking it. It closes on the pick too, except in the Pixels face, where the
 * marker is a colour *and* a pattern and both are offered at once.
 */
export function ChangeMarkerDialog(props: {
  current: string;
  currentColor: string;
  /** The worktree's rendered name (`worktreeLabel`), for the dialog title. */
  label: string;
  worktreeId: number;
  usedBy: Record<string, EmojiHolder[]>;
  colorUsedBy: Record<string, EmojiHolder[]>;
  style: MarkerStyle;
  /** Switch the rail's marker face — see `MarkerGrids`. */
  onStyleChange: (style: MarkerStyle) => void;
  onPick: (patch: { emoji?: string; marker_color?: string }) => Promise<void>;
  onClose: () => void;
}) {
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  // What has been written so far in this open, over the values it opened with —
  // the dialog outlives a pick in the Pixels face, and `props` is the snapshot
  // taken when it opened.
  const [written, setWritten] = useState<{ emoji?: string; marker_color?: string }>({});
  const loaded = useMarkerChoices();

  const pick = async (patch: { emoji?: string; marker_color?: string }) => {
    // The key the grid spins is the value being written, whichever face it is.
    setBusy(patch.emoji ?? patch.marker_color ?? "");
    setError(null);
    try {
      await props.onPick(patch);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setBusy(null);
      return;
    }
    // One grid, one pick, done — except in the Pixels face, which shows two grids
    // because its marker *is* the pair. Closing there after the colour would
    // leave the pattern unreachable without reopening the dialog.
    if (props.style !== "pixels") {
      props.onClose();
      return;
    }
    setWritten((w) => ({ ...w, ...patch }));
    setBusy(null);
  };

  return (
    <Modal title={`Marker for ${props.label}`} onClose={props.onClose}>
      <Stack gap="sm">
        <MarkerGrids
          emoji={written.emoji ?? props.current}
          color={written.marker_color ?? props.currentColor}
          usedBy={props.usedBy}
          colorUsedBy={props.colorUsedBy}
          worktreeId={props.worktreeId}
          style={props.style}
          onStyleChange={props.onStyleChange}
          busy={busy}
          loaded={loaded}
          onPick={(patch) => void pick(patch)}
        />
        <ErrorText error={error} />
        <Text size="xs" c="dimmed">
          Both halves are always saved, so the one you aren&apos;t currently
          showing is waiting if you switch the face up top.
        </Text>
      </Stack>
    </Modal>
  );
}

/**
 * Edit a worktree's two names, and bin it.
 *
 * Two fields because a worktree has two names and they answer different
 * questions. **Name** is what the rail shows and is free text; **Alias** is the
 * identifier — it defaults the run name, so it reaches a hostname, and the daemon
 * bounds it to `[A-Za-z0-9._-]` and refuses one a sibling already holds.
 *
 * The Name field is clearable, and clearing it is a real operation rather than a
 * no-op: an empty name takes the row back to rendering its alias, which is the
 * state every checkout created before v13 is already in and the only way back to
 * it. The placeholder says which alias it would fall back to, so "empty" never
 * looks like "nameless".
 */
/**
 * One file that would stop `git worktree remove`, with a stable label.
 *
 * Used by both the trash confirmation and the delete confirmation, so the two
 * surfaces cannot drift apart in how they present the same list.
 */
function DirtyFileList(props: { files: DirtyFile[] }) {
  return (
    <ScrollArea.Autosize mah={150} type="hover" scrollbarSize={6}>
      <Stack gap={2}>
        {props.files.map((f) => (
          <Group key={f.path} gap={8} wrap="nowrap" align="center">
            <Badge
              size="xs"
              variant="light"
              color={kindColor(f.kind)}
              style={{ flex: "none" }}
            >
              {f.kind}
            </Badge>
            <Text
              size="xs"
              style={{
                fontFamily: "var(--mantine-font-family-monospace)",
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }}
            >
              {f.path}
            </Text>
          </Group>
        ))}
      </Stack>
    </ScrollArea.Autosize>
  );
}

/** Colour the change kind so untracked throwaways read differently from edits. */
function kindColor(kind: string): string {
  switch (kind) {
    case "modified":
    case "deleted":
      return "red";
    case "untracked":
      return "orange";
    case "added":
      return "blue";
    case "renamed":
    case "copied":
      return "teal";
    case "conflicted":
      return "grape";
    default:
      return "gray";
  }
}

/**
 * The destructive confirm for deleting a *trashed* worktree that is dirty.
 *
 * Deletion is where the dirty state actually bites: `git worktree remove`
 * refuses on uncommitted files, so today the user only found out *after* the
 * attempt failed and the row came back with `trash_error`. This surfaces the
 * files up front and turns the refusal into a choice — delete and discard, or
 * revert first and delete cleanly.
 */
export function ConfirmDeleteWorktreeDialog(props: {
  /** The rail label, so the dialog says which worktree it means. */
  label: string;
  status: WorktreeGitStatus;
  onClose: () => void;
  /** Delete now, discarding the uncommitted changes (`git worktree remove --force`). */
  onDeleteDiscard: () => Promise<void>;
  /** Revert the changes, then delete the now-clean worktree. */
  onRevertThenDelete: () => Promise<void>;
}) {
  const discard = useSubmit(props.onDeleteDiscard);
  const revert = useSubmit(props.onRevertThenDelete);
  const count = props.status.files.length;
  const error = discard.error ?? revert.error;
  return (
    <Modal title="Delete worktree" onClose={props.onClose}>
      <Stack gap="md">
        <Alert color="yellow" variant="light" p="sm">
          <Text size="sm" fw={600}>
            “{props.label}” has {count} uncommitted change
            {count === 1 ? "" : "s"} a delete would discard.
          </Text>
          <Text size="xs" c="dimmed" mt={2}>
            These files are not saved to git yet.
          </Text>
          <div style={{ marginTop: 8 }}>
            <DirtyFileList files={props.status.files} />
          </div>
        </Alert>
        <Text size="sm" c="dimmed">
          How do you want to proceed?
        </Text>
        <Group>
          <Tooltip
            label="Deletes the worktree now and discards these uncommitted changes. This cannot be undone."
            multiline
            w={260}
          >
            <Button
              color="red"
              loading={discard.busy}
              onClick={(e) => {
                e.preventDefault();
                void discard.submit(e);
              }}
            >
              Delete and discard changes
            </Button>
          </Tooltip>
          <Tooltip
            label="Reverts these changes first (reset to the last commit, remove untracked files), then deletes the worktree."
            multiline
            w={260}
          >
            <Button
              color="yellow"
              variant="light"
              loading={revert.busy}
              onClick={(e) => {
                e.preventDefault();
                void revert.submit(e);
              }}
            >
              Revert, then delete
            </Button>
          </Tooltip>
        </Group>
        <ErrorText error={error} />
      </Stack>
    </Modal>
  );
}

/**
 * Warn before fast-forwarding main over a dirty repo root.
 *
 * `merge --ff-only` refuses on uncommitted changes the same way
 * `git worktree remove` does, so this mirrors the trash flow's dirty confirm:
 * show what is in the way and let the user revert first instead of hitting
 * the daemon's refusal blind. There is no "update anyway" — reverting is the
 * only path that makes the fast-forward possible, unlike the trash flow's
 * discard-and-proceed option.
 */
export function UpdateMainDirtyDialog(props: {
  status: WorktreeGitStatus;
  onClose: () => void;
  /** Revert the repo root's changes, then fetch and fast-forward main. */
  onRevertThenUpdate: () => Promise<void>;
}) {
  const revert = useSubmit(props.onRevertThenUpdate);
  const count = props.status.files.length;
  return (
    <Modal title="Update main" onClose={props.onClose}>
      <Stack gap="md">
        <Alert color="yellow" variant="light" p="sm">
          <Text size="sm" fw={600}>
            The main checkout has {count} uncommitted change
            {count === 1 ? "" : "s"} a fast-forward would refuse on.
          </Text>
          <Text size="xs" c="dimmed" mt={2}>
            These files are not saved to git yet.
          </Text>
          <div style={{ marginTop: 8 }}>
            <DirtyFileList files={props.status.files} />
          </div>
        </Alert>
        <Text size="sm" c="dimmed">
          Revert these changes and update main, or cancel and handle them
          yourself first.
        </Text>
        <Group>
          <Tooltip
            label="Reverts these changes (reset to the last commit, remove untracked files), then fetches and fast-forwards main. This cannot be undone."
            multiline
            w={260}
          >
            <Button
              color="yellow"
              variant="light"
              loading={revert.busy}
              onClick={(e) => {
                e.preventDefault();
                void revert.submit(e);
              }}
            >
              Revert changes, then update main
            </Button>
          </Tooltip>
          <Button variant="default" onClick={props.onClose}>
            Cancel
          </Button>
        </Group>
        <ErrorText error={revert.error} />
      </Stack>
    </Modal>
  );
}

/**
 * Review the prompt an agent handed off (`veld ide worktree new`) before its agent
 * starts — shown when the user opens such a worktree and
 * `worktree.reviewHandoffs` is on.
 *
 * The prompt is editable, because the most likely reason to stop here is that it
 * is nearly right. **Start** is a split button: its face starts the agent the
 * hand-off resolved to, and its menu offers the checkout's other agent panes —
 * the other models — for when the prompt is right but the agent is not.
 * **Not now** leaves the hand-off waiting (clicking the row again asks again);
 * **Move to trash** moves the worktree to the trash with its prompt, so
 * restoring it brings the review back. The checkbox turns the review off for
 * every later hand-off — the "I trust my agents" answer — and is applied only
 * together with a start, so ticking it cannot by itself do anything to this one.
 */
export function HandoffReviewDialog(props: {
  worktree: string;
  /** The label of the agent pane that will start. */
  agent: string;
  /** The checkout's other agent panes, offered in Start's menu. */
  others?: readonly { id: string; label: string }[];
  /** Set when the hand-off asked for a pane this checkout cannot start. */
  substitutedFor?: string;
  /** The person's own prompt from the New worktree dialog, whose agent stopped
   *  before anyone opened it — not a task an agent handed off. */
  fromDialog?: boolean;
  prompt: string;
  /** `other` is the id of a pane picked from Start's menu, unset for Start itself. */
  onStart: (prompt: string, always: boolean, other?: string) => void;
  onDiscard: () => Promise<void>;
  onClose: () => void;
}) {
  const [text, setText] = useState(props.prompt);
  const [always, setAlways] = useState(false);
  const discard = useSubmit(props.onDiscard);
  const empty = text.trim() === "";
  const others = props.others ?? [];
  return (
    <Modal title={`Start ${props.agent} in ${props.worktree}?`} onClose={props.onClose} size="lg">
      <Stack gap="sm">
        <Text size="sm" c="dimmed">
          {props.fromDialog
            ? "You created this worktree with the prompt below, and its agent stopped before you opened it. Starting sends the prompt again — edit it first if it is not quite right."
            : "An agent handed this worktree to you with the prompt below. Starting sends it as written here — edit it first if it is not quite right."}
        </Text>
        {props.substitutedFor !== undefined && (
          <Alert color="yellow" variant="light" p="xs">
            <Text size="xs">
              The hand-off asked for the "{props.substitutedFor}" pane, which this checkout
              cannot start — {props.agent} will start instead.
            </Text>
          </Alert>
        )}
        <Textarea
          value={text}
          onChange={(e) => setText(e.currentTarget.value)}
          autosize
          minRows={4}
          maxRows={16}
          aria-label="Prompt"
          data-autofocus
        />
        {!props.fromDialog && (
          <Checkbox
            checked={always}
            onChange={(e) => setAlways(e.currentTarget.checked)}
            label="Start prompts from agents without asking"
            description="Turns this review off for every later hand-off. You can turn it back on in Settings › Git."
          />
        )}
        <Group justify="space-between">
          <Group gap="xs">
            {/* The two halves join only as direct children of the group — its
                CSS squares the inner corners by :first-child/:last-child.
                Menu.Target adds no element; a Box or Tooltip wrapper would
                round them again. */}
            <Button.Group>
              <Button disabled={empty} onClick={() => props.onStart(text, always)}>
                Start {props.agent}
              </Button>
              {others.length > 0 && (
                <Menu position="bottom-end" withinPortal>
                  <Menu.Target>
                    <Button
                      disabled={empty}
                      px={8}
                      aria-label="Start with another agent"
                      // The seam between the two halves; a filled button's own
                      // border is its fill colour, so the group alone shows none.
                      style={{ borderInlineStart: "1px solid var(--mantine-color-body)" }}
                    >
                      <IconChevronDown size={16} />
                    </Button>
                  </Menu.Target>
                  <Menu.Dropdown>
                    {others.map((o) => (
                      <Menu.Item key={o.id} onClick={() => props.onStart(text, always, o.id)}>
                        Start {o.label}
                      </Menu.Item>
                    ))}
                  </Menu.Dropdown>
                </Menu>
              )}
            </Button.Group>
            <Button variant="default" onClick={props.onClose}>
              Not now
            </Button>
          </Group>
          <Tooltip
            label="Moves the worktree to the trash, prompt included — restore it to get the prompt back."
            multiline
            w={240}
          >
            <Button
              color="red"
              variant="subtle"
              loading={discard.busy}
              onClick={(e) => {
                e.preventDefault();
                void discard.submit(e);
              }}
            >
              Move to trash
            </Button>
          </Tooltip>
        </Group>
        <ErrorText error={discard.error} />
      </Stack>
    </Modal>
  );
}

/**
 * The one-time offer to run Claude Code on Veld's mod instead of its wrapper —
 * `terminal.claudeIntegration`, asked just before a Claude pane starts, which
 * waits for the answer. See `ide/claudeModOffer.ts`.
 *
 * It asks the daemon first whether the person's Claude Code can load the mod, and
 * offers the switch only when nothing it found says the switch would leave Claude
 * reporting nothing: a Claude Code that refuses the mod, or a plugin-folder list in
 * their Claude settings that would replace the terminal's.
 */
export function ClaudeModOfferDialog(props: {
  /** Closed without choosing. Still an answer: it is not asked again. */
  onClose: () => void;
  onKeep: () => void;
  /** Saves `terminal.claudeIntegration = mod`. */
  onSwitch: () => Promise<void>;
}) {
  const [check, setCheck] = useState<ClaudeModCheck | null>(null);
  const [checkError, setCheckError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    api
      .claudeModCheck()
      .then((result) => {
        if (live) setCheck(result);
      })
      .catch((err: unknown) => {
        if (live) setCheckError(err instanceof Error ? err.message : String(err));
      });
    return () => {
      live = false;
    };
  }, []);
  const switching = useSubmit(props.onSwitch);
  const version = check?.version ? ` ${check.version}` : "";
  const blocked =
    check !== null && (check.support === "refused" || check.settings_plugin_dirs !== null);
  return (
    <Modal title="Claude Code in Veld terminals" onClose={props.onClose}>
      <Stack gap="md">
        <Text size="sm">
          Veld can now hear from Claude Code through a Claude Code mod, instead of
          through a wrapper script in front of <code>claude</code>. An interrupted turn
          stops spinning straight away, and a question it asks you stays waiting until
          you answer it. Nothing in your Claude settings changes. On a Team or
          Enterprise plan, a question from an MCP server is the one thing it does not
          see, unless your organization allows it.
        </Text>
        {check === null && checkError === null && (
          <Group gap="xs">
            <Loader size="xs" />
            <Text size="sm" c="dimmed">
              Checking whether your Claude Code can load it…
            </Text>
          </Group>
        )}
        {check?.settings_plugin_dirs != null && (
          <Alert color="yellow" variant="light" p="sm">
            <Text size="sm">
              Your Claude settings set <code>CLAUDE_CODE_PLUGIN_DIRS</code>, which takes
              the place of the one a Veld terminal sets, so the mod would never load. Add{" "}
              <code>{check.mod_dir}</code> to it first.
            </Text>
          </Alert>
        )}
        {check?.support === "refused" && (
          <Alert color="yellow" variant="light" p="sm">
            <Text size="sm">
              Your Claude Code{version} cannot load it yet: {check.reason}. Run{" "}
              <code>claude update</code>, then switch under Settings → Activity; this pane starts
              on the wrapper.
            </Text>
          </Alert>
        )}
        {check?.support === "loads" && check.settings_plugin_dirs === null && (
          <Text size="sm" c="dimmed">
            Your Claude Code{version} can load it.
          </Text>
        )}
        {(check?.support === "no_claude" || check?.support === "unknown" || checkError) && (
          <Text size="sm" c="dimmed">
            Veld could not check your Claude Code
            {check?.reason ? ` (${check.reason})` : checkError ? ` (${checkError})` : ""}. You
            can still switch; <code>veld self doctor</code> says whether it took.
          </Text>
        )}
        <Text size="xs" c="dimmed">
          The Claude pane you are opening starts the way you choose here. Codex CLI and Pi keep
          their wrappers. Change it any time under Settings → Activity.
        </Text>
        <Group>
          <Button
            loading={switching.busy}
            disabled={blocked || (check === null && checkError === null)}
            onClick={(e) => void switching.submit(e)}
          >
            Switch to the mod
          </Button>
          <Button variant="default" onClick={props.onKeep}>
            Keep the wrapper
          </Button>
        </Group>
        <ErrorText error={switching.error} />
      </Stack>
    </Modal>
  );
}

/**
 * Edit a worktree's name and alias. Purely editing — trashing/deletion has its
 * own dialog ([`TrashWorktreeDialog`]), so a rename action can never
 * accidentally read as a delete, and the trash flow is never buried under a
 * rename form.
 */
export function RenameWorktreeDialog(props: {
  currentAlias: string;
  /** The stored `display_name`, `""` when the row renders its alias. */
  currentName: string;
  /** Only the fields the user actually changed; an absent key is "leave it". */
  onRename: (patch: {
    alias?: string;
    display_name?: string;
  }) => Promise<void>;
  onClose: () => void;
}) {
  const [alias, setAlias] = useState(props.currentAlias);
  const [name, setName] = useState(props.currentName);
  const rename = useSubmit(() => {
    // **Only the fields that changed.** Both values are a snapshot taken when
    // the dialog opened, and this app runs up to eight windows against one
    // daemon — so sending both unconditionally means opening Edit here, renaming
    // in another window, then changing only the Alias reverts the other window's
    // rename with a value that was already stale when it was read. Omitting an
    // untouched field turns that into the no-op it should be, because the
    // daemon's `COALESCE` leaves an absent column alone.
    const patch: { alias?: string; display_name?: string } = {};
    if (alias.trim() !== props.currentAlias) patch.alias = alias.trim();
    const derived = deriveDisplayName(name);
    if (derived !== props.currentName) patch.display_name = derived;
    // An empty patch is a 400 ("nothing to update"), and it is also just a Save
    // with nothing typed — close rather than report a rejection for it.
    if (patch.alias === undefined && patch.display_name === undefined) {
      props.onClose();
      return Promise.resolve();
    }
    return props.onRename(patch);
  });
  return (
    <Modal title="Edit worktree" onClose={props.onClose}>
      <form onSubmit={rename.submit}>
        <Stack gap="sm">
          <TextInput
            label="Name"
            description="What the rail shows. No agent renames it after you do; clear it to show the alias and let the next agent name it."
            placeholder={props.currentAlias}
            value={name}
            onChange={(e) => setName(e.currentTarget.value)}
            data-autofocus
          />
          <TextInput
            label="Alias"
            description="The identifier: letters, digits, '-', '_', '.'. Defaults the run name, so it ends up in a hostname."
            value={alias}
            onChange={(e) => setAlias(e.currentTarget.value)}
            styles={{ input: { fontFamily: "var(--mantine-font-family-monospace)" } }}
          />
          <ErrorText error={rename.error} />
          <Button type="submit" loading={rename.busy} disabled={!alias.trim()}>
            Save
          </Button>
        </Stack>
      </form>
    </Modal>
  );
}

/**
 * The dedicated trash confirmation, split out of the edit dialog.
 *
 * Opens straight into the decision (no collapsed button): it exists to be shown
 * when the user chooses to trash a checkout, so it fetches the dirty state on
 * mount and turns the refusal the user would otherwise hit later into a choice
 * now — trash anyway, or revert first.
 */
export function TrashWorktreeDialog(props: {
  /** The row's id, to fetch this worktree's git dirty state on demand. */
  worktreeId: number;
  /** Fetch the worktree's git dirty state (the files blocking deletion). */
  onStatus: (id: number) => Promise<WorktreeGitStatus>;
  /** Discard the worktree's uncommitted changes; returns the new status. */
  onRevert: (id: number) => Promise<WorktreeGitStatus>;
  /** Bin the worktree, or with `force` delete it outright. */
  onTrash: (force: boolean) => Promise<void>;
  /**
   * Why the last deletion failed, or `""`.
   *
   * Load-bearing, not decoration. Deletion happens later than the click — on the
   * retention sweep or from the trash — so git's refusal arrives on the row and can
   * never land in this dialog's own `useSubmit` error. Gating the force checkbox on
   * that error made `?force=true` unreachable: click → 202 → dialog closes →
   * reopening gives a fresh, empty error. This is the durable record of the refusal,
   * and it is what keeps forcing an answer to something the user has been shown
   * rather than a checkbox offered up front.
   */
  trashError: string;
  onClose: () => void;
}) {
  const [force, setForce] = useState(false);
  const [dirty, setDirty] = useState<WorktreeGitStatus | null>(null);
  const [statusLoading, setStatusLoading] = useState(true);
  useEffect(() => {
    let cancelled = false;
    props
      .onStatus(props.worktreeId)
      .then((s) => {
        if (!cancelled) setDirty(s);
      })
      // An unavailable status (git error, checkout gone) must not block the
      // trash: binning is non-destructive, so the panel degrades to the plain
      // "Move to trash" flow and any refusal surfaces later on the row.
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setStatusLoading(false);
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.worktreeId]);

  const del = useSubmit(() => props.onTrash(force));
  // Either source of a refusal: this attempt's own (a 4xx from the forced path, or
  // a rejected precondition) or the last background attempt's.
  const refusal = del.error ?? (props.trashError || null);

  // Discard the worktree's changes, then bin it. Destructive by nature, which
  // is exactly what the tooltip on the button spells out — see the button below.
  const revertAndTrash = useSubmit(async () => {
    await props.onRevert(props.worktreeId); // throws on failure; dialog stays open
    await props.onTrash(false); // bin the now-clean worktree
  });

  const dirtyFiles = dirty && dirty.dirty ? dirty.files : [];
  return (
    <Modal title="Move to trash" onClose={props.onClose}>
      <Stack gap="sm">
        <Text size="sm" c="dimmed">
          Moves the checkout to the trash. Trashing deletes nothing yet — it stays on
          disk and you can restore it from the rail. It is deleted for good when
          its retention period runs out (Settings → General, off by default) or
          when you delete it from the trash. The branch itself is always kept.
          After a while in the trash its large gitignored files — dependencies,
          build output, local data — are deleted to free the space (Settings → General).
          {force
            ? " Forcing deletes it right now and discards uncommitted changes; it will not start if an environment is still running."
            : ""}
        </Text>

        {statusLoading && (
          <Group gap="xs">
            <Loader size="xs" />
            <Text size="sm" c="dimmed">
              Checking for uncommitted changes…
            </Text>
          </Group>
        )}

        {!statusLoading && dirtyFiles.length > 0 && (
          <Alert color="yellow" variant="light" p="sm">
            <Text size="sm" fw={600}>
              {dirtyFiles.length} uncommitted change
              {dirtyFiles.length === 1 ? "" : "s"} would block a permanent
              delete
            </Text>
            <Text size="xs" c="dimmed" mt={2}>
              Trashing keeps these on disk — you can still change your mind.
              But a later permanent delete will refuse until they are reverted
              or discarded.
            </Text>
            <div style={{ marginTop: 8 }}>
              <DirtyFileList files={dirtyFiles} />
            </div>
          </Alert>
        )}

        <ErrorText error={refusal} />
        {refusal && (
          <Checkbox
            color="red"
            label="Delete now, discarding uncommitted changes"
            checked={force}
            onChange={(e) => setForce(e.currentTarget.checked)}
          />
        )}

        {!statusLoading && dirtyFiles.length > 0 && (
          <Tooltip
            label="Discards this worktree's uncommitted changes: tracked files are reset to the last commit and untracked files are removed. This cannot be undone — but it is what lets a later delete succeed cleanly."
            multiline
            w={280}
          >
            <Button
              color="yellow"
              variant="light"
              loading={revertAndTrash.busy}
              onClick={(e) => {
                e.preventDefault();
                void revertAndTrash.submit(e);
              }}
            >
              Revert changes, then trash
            </Button>
          </Tooltip>
        )}
        {revertAndTrash.error && <ErrorText error={revertAndTrash.error} />}

        <Button
          color="red"
          variant="light"
          loading={del.busy}
          onClick={(e) => {
            e.preventDefault();
            void del.submit(e);
          }}
        >
          {force
            ? "Delete permanently"
            : dirtyFiles.length > 0
              ? "Trash anyway"
              : "Move to trash"}
        </Button>
      </Stack>
    </Modal>
  );
}

/**
 * Create or rename a rail lane.
 *
 * One component for both because the only difference is the initial value and
 * the button label — and because the collision rule has to be identical in
 * both, which two components would eventually get wrong.
 *
 * The taken-name check here is a courtesy, not the enforcement: `create_lane`
 * and `rename_lane` decide inside their transaction, so two windows creating
 * "review" at once still resolve correctly. Checking here only means the user
 * finds out before pressing the button.
 */
export function LaneNameDialog(props: {
  title: string;
  confirmLabel: string;
  initial: string;
  /** Existing lane names, excluding the one being renamed. */
  taken: string[];
  onSubmit: (name: string) => Promise<void>;
  onClose: () => void;
}) {
  const [name, setName] = useState(props.initial);
  const trimmed = name.trim();
  // Case-insensitive, matching the daemon: two rail headers differing only in
  // case is a mistake every time.
  const collides = props.taken.some(
    (n) => n.toLowerCase() === trimmed.toLowerCase(),
  );
  const { busy, error, submit } = useSubmit(() => props.onSubmit(trimmed));
  return (
    <Modal title={props.title} onClose={props.onClose}>
      <form onSubmit={submit}>
        <Stack gap="sm">
          <TextInput
            label="Group name"
            placeholder="review"
            value={name}
            maxLength={MAX_LANE_NAME_LEN}
            onChange={(e) => setName(e.currentTarget.value)}
            error={collides ? "This repo already has a lane with that name" : null}
            data-autofocus
          />
          <Text size="sm" c="dimmed">
            Groups organise the worktrees in the rail. They are yours, not the
            repository&apos;s — nothing is written to the project&apos;s config, so
            your groups never show up in someone else&apos;s checkout.
          </Text>
          <ErrorText error={error} />
          <Button type="submit" loading={busy} disabled={!trimmed || collides}>
            {props.confirmLabel}
          </Button>
        </Stack>
      </form>
    </Modal>
  );
}

// ---------------------------------------------------------------------------
// Batch actions on a whole rail section
// ---------------------------------------------------------------------------

/**
 * The picker value meaning "no destination chosen yet".
 *
 * The batch move has no preselected target on purpose — moving a whole group
 * somewhere is not a gesture that should have a default sitting under the cursor
 * — and `""` is a *real* value here (ungrouped), so "nothing chosen" cannot be
 * spelled with an empty string. A leading NUL can never be a lane name
 * (`valid_lane_name` rejects control characters), the same argument the rail's
 * own sentinel lanes make, so this can never collide with a destination.
 */
const NO_TARGET = "\u0000none";

/** The picker value for "make a new group and move them into that". */
const NEW_TARGET = "\u0000new";

/** How many `git status` calls the trash confirmation runs at once. */
const STATUS_CONCURRENCY = 4;

/**
 * How long the trash confirmation's submit waits for those calls.
 *
 * A gate, **not** a give-up: the checks carry on past it and their results keep
 * landing, so the badge list only ever gains rows. That is what makes a short
 * value safe — and a give-up was the wrong shape twice over. `api.request` has no
 * timeout, so one hung `git status` (an `index.lock` a dead rebase left behind, a
 * stale network mount) must not hold the batch hostage; but abandoning the check
 * on a fixed deadline made a *large* group — the case where the warning matters
 * most, and the slowest to answer — the one that quietly stopped getting it.
 */
const STATUS_GATE_MS = 5000;

/**
 * Freeze a derived list for as long as an action on it is in flight.
 *
 * Both batch dialogs render a list their caller re-derives from live state on
 * every 5s poll — which is what makes a checkout added while the dialog is open
 * appear in it. That is right up until the batch actually runs: the poll then
 * shrinks the list *underneath the request that is emptying it*, so the dialog
 * swapped to "the last worktree left while this was open" halfway through the
 * batch doing exactly that, and the loading button unmounted with it — a long
 * batch looked idle and then looked like it had never run.
 *
 * A render-phase ref write, deliberately: this is a cache of the last value seen
 * while idle, not state anything renders differently, so there is nothing to
 * schedule and an effect would land one render too late.
 */
function useLatched<T>(value: T, frozen: boolean): T {
  const held = useRef(value);
  if (!frozen) held.current = value;
  return held.current;
}

/** The scroll box both batch dialogs show their "what is about to happen" list in. */
function BatchList(props: { children: ReactNode }) {
  return (
    <ScrollArea.Autosize mah={168} type="auto">
      <Stack gap={4}>{props.children}</Stack>
    </ScrollArea.Autosize>
  );
}


/** What a batch move is aimed at: an existing group, or one to be created. */
export type BatchMoveTarget = { lane: string } | { newLane: string };

/**
 * Move every worktree in one rail section into another group.
 *
 * What will move is listed before anything happens, for the same reason
 * `NewWorktreeDialog` renders its derived names: a batch action whose size you
 * learn afterwards is one you stop using. The caller reads that list from live
 * state, so a checkout the 5s poll adds while this is open appears here too —
 * and if the poll empties the section entirely, the dialog says so and offers no
 * button rather than a "Move 0 worktrees" that does nothing.
 *
 * **"New group…" is one of the destinations**, mirroring the single-row *Move to
 * group* submenu. Without it the batch refused exactly the repo it is most useful
 * in: one that has never defined a group, and therefore has nothing to offer as
 * an existing target.
 */
export function MoveLaneWorktreesDialog(props: {
  /** Header text of the section the worktrees are leaving. */
  from: string;
  /** Exactly what will move, in rail order. */
  worktrees: Array<{ id: number; label: string }>;
  /** Existing destinations, in rail order — see `bulkMoveTargets`. May be empty. */
  targets: Array<{ value: string; label: string }>;
  /** Every lane name in the repo — the collision check for a new group. */
  taken: string[];
  onMove: (target: BatchMoveTarget) => Promise<void>;
  onClose: () => void;
}) {
  const [to, setTo] = useState(NO_TARGET);
  const [newName, setNewName] = useState("");
  const making = to === NEW_TARGET;
  const trimmed = newName.trim();
  // Case-insensitive, matching the daemon and `LaneNameDialog`: two rail headers
  // differing only in case is a mistake every time. A courtesy check — the
  // daemon decides inside its transaction.
  const collides = props.taken.some(
    // Not `n`: that names the row count a few lines down, and a later read of it
    // inside this callback would silently get a lane name instead.
    (taken) => taken.toLowerCase() === trimmed.toLowerCase(),
  );
  const { busy, error, submit } = useSubmit(() =>
    props.onMove(making ? { newLane: trimmed } : { lane: to }),
  );
  const rows = useLatched(props.worktrees, busy);
  const n = rows.length;
  // `bulkMoveTargets` offers "No group" only when the source *is* a group, so on
  // the ungrouped section — the one most repos live in — there is no such
  // destination and the copy must not advertise one.
  const canUngroup = props.targets.some((t) => t.value === "");
  const ready =
    n > 0 &&
    (making
      ? trimmed !== "" && !collides
      : // Not merely "something is selected": `targets` is recomputed from live
        // lanes on every poll, so another window deleting or renaming the chosen
        // destination leaves `to` naming a lane that is no longer offered. The
        // radio then renders nothing selected while the button stayed enabled,
        // and every PATCH answered 400 `no such lane in this repo`.
        props.targets.some((t) => t.value === to));
  return (
    <Modal
      title={`Move everything in ${props.from}`}
      /* A no-op while the batch runs: Escape, the scrim and the ✕ all land here,
         and the loop firing the requests lives in the app rather than in this
         component — so closing would read as a cancel while every remaining
         request kept going. */
      onClose={busy ? () => {} : props.onClose}
    >
      <form onSubmit={submit}>
        <Stack gap="sm">
          {n === 0 ? (
            <Text size="sm" c="dimmed">
              There is nothing in {props.from} any more — the last worktree left
              it while this was open.
            </Text>
          ) : (
            <>
              <Text size="sm" c="dimmed">
                Moves {n === 1 ? "this worktree" : `all ${n} worktrees`}{" "}
                somewhere else in the rail — into another group
                {canUngroup ? ", or out of any group" : ""}. Nothing is created,
                deleted or checked out; only where the rows sit changes. Each one loses the
                position you dragged it to, because a position only means
                something inside one group.
              </Text>
              <Radio.Group value={to} onChange={setTo} label="Move to">
                <Stack gap={6} mt={6}>
                  {props.targets.map((t) => (
                    <Radio key={t.value} value={t.value} label={t.label} />
                  ))}
                  <Radio value={NEW_TARGET} label="New group…" />
                </Stack>
              </Radio.Group>
              {making && (
                <TextInput
                  label="Group name"
                  placeholder="review"
                  value={newName}
                  maxLength={MAX_LANE_NAME_LEN}
                  onChange={(e) => setNewName(e.currentTarget.value)}
                  error={
                    collides ? "This repo already has a group with that name" : null
                  }
                  /* `autoFocus`, not `data-autofocus`: this field mounts when
                     "New group…" is picked, long after the modal's focus trap has
                     already chosen where to land, so the trap's marker would
                     never fire for it. */
                  autoFocus
                />
              )}
              <Text size="xs" c="dimmed">
                {n === 1 ? "Moving:" : `Moving ${n}:`}
              </Text>
              <BatchList>
                {rows.map((w) => (
                  /* Keyed by id, not by the label: a display name is free text
                     with no uniqueness constraint, so two rows can render the
                     same string. */
                  <Text key={w.id} size="xs" c="dimmed">
                    {w.label}
                  </Text>
                ))}
              </BatchList>
            </>
          )}
          <ErrorText error={error} />
          {n > 0 && (
            <Button type="submit" loading={busy} disabled={!ready}>
              {n === 1 ? "Move 1 worktree" : `Move ${n} worktrees`}
            </Button>
          )}
        </Stack>
      </form>
    </Modal>
  );
}

/**
 * Move every worktree in one rail section to the trash.
 *
 * Confirmed, unlike the Detached lane's "trash all" button beside it: that lane
 * holds throwaways by definition, and a group holds whatever the user filed into
 * it.
 *
 * The uncommitted-changes check is why this is more than a yes/no. Binning never
 * refuses — `DELETE /api/worktrees/{id}` without `force` marks the row and
 * returns, leaving the checkout on disk — so a dirty worktree bins silently, and
 * the single-row flows in this app deliberately never let that happen. The
 * statuses are fetched while the dialog is open and reported per row, and **the
 * button waits for them**: a group large enough for the fan-out to be slow is
 * exactly the one where binning before the badges arrive loses the warning this
 * dialog exists to give.
 */
export function TrashLaneWorktreesDialog(props: {
  /** Header text of the section being emptied. */
  from: string;
  /** Exactly what will be binned — `bulkTrashable`, so main is already out. */
  worktrees: Array<{ id: number; label: string }>;
  /** Whether the section also holds the main checkout, which is never binned. */
  mainExcluded: boolean;
  /** Fetch one worktree's git dirty state (the files blocking a later delete). */
  onStatus: (id: number) => Promise<WorktreeGitStatus>;
  onTrash: () => Promise<void>;
  onClose: () => void;
}) {
  const [dirty, setDirty] = useState<ReadonlySet<number>>(new Set());
  const [checking, setChecking] = useState(true);
  /** Past the gate, with checks still outstanding — see [`STATUS_GATE_MS`]. */
  const [pending, setPending] = useState(false);
  const { busy, error, submit } = useSubmit(() => props.onTrash());
  const rows = useLatched(props.worktrees, busy);
  // The ids as a stable dependency: `props.worktrees` is derived by the caller on
  // every render, so depending on the array itself would refetch forever. Read
  // off the latched rows, so a batch in flight cannot re-arm the whole check
  // against checkouts it is currently binning.
  const idKey = rows.map((w) => w.id).join(",");
  useEffect(() => {
    let cancelled = false;
    const ids = idKey === "" ? [] : idKey.split(",").map(Number);
    setChecking(true);
    setPending(false);
    setDirty(new Set());
    const found = new Set<number>();
    // Bounded, not `Promise.allSettled` over the whole list. Each call runs git
    // in a checkout on a machine that is already running this project's
    // environments, and a thirty-worktree group would start thirty at once — the
    // same contention argument that keeps the write loop in `App.tsx` sequential.
    let next = 0;
    const worker = async () => {
      while (next < ids.length && !cancelled) {
        const id = ids[next++];
        try {
          const status = await props.onStatus(id);
          if (status.dirty) {
            found.add(id);
            // Published as each answer lands, not only at the gate and at
            // completion. This is what makes the gate a gate: with one checkout
            // git is slow to answer for, the other workers drain the queue and
            // their findings still reach the list. Publishing only on settle
            // froze the badges at the gate's snapshot while the notice below
            // promised more were coming.
            if (!cancelled) setDirty(new Set(found));
          }
        } catch {
          // An unavailable status (git error, checkout gone) must not block a
          // bin, which is non-destructive anyway. That row simply carries no
          // badge — the same degradation `TrashWorktreeDialog` takes for one.
        }
      }
    };
    const all = Promise.all(
      Array.from({ length: Math.min(STATUS_CONCURRENCY, ids.length) }, worker),
    );
    // Two publishes, not a `Promise.race` picking one. The gate expiring only
    // *unblocks the button* — it must not stop the dialog reporting what the
    // remaining checks find, which is what a race did: it published `found` once
    // and left the workers filling a set nothing would ever render again, so a
    // badge learned a second later was known and hidden.
    // The gate only ungates — the badges are published by the workers above as
    // they land, so there is nothing for it to snapshot.
    const gate = setTimeout(() => {
      if (cancelled) return;
      setChecking(false);
      setPending(true);
    }, STATUS_GATE_MS);
    void all.then(() => {
      if (cancelled) return;
      clearTimeout(gate);
      // One last publish. Redundant while every dirty answer publishes itself
      // above — kept as the backstop for the case that stops being true, since
      // the failure it guards against (a badge known and never shown) is silent.
      setDirty(new Set(found));
      setChecking(false);
      setPending(false);
    });
    return () => {
      cancelled = true;
      clearTimeout(gate);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [idKey]);

  const n = rows.length;
  return (
    <Modal
      title={
        n === 0
          ? `Nothing left in ${props.from}`
          : n === 1
            ? `Move 1 worktree from ${props.from} to the trash?`
            : `Move ${n} worktrees from ${props.from} to the trash?`
      }
      /* A no-op while the batch runs — see the same guard on the move dialog. */
      onClose={busy ? () => {} : props.onClose}
    >
      <form onSubmit={submit}>
        <Stack gap="sm">
          {n === 0 ? (
            <Text size="sm" c="dimmed">
              {props.mainExcluded
                ? "Only the main checkout is left here, and that is the repository itself — it is never trashed."
                : "There is nothing left to trash here — the last worktree left this section while the dialog was open."}
            </Text>
          ) : (
            <>
              <Text size="sm" c="dimmed">
                Trashing deletes nothing. Every checkout stays on disk and can be
                restored from the trash in the rail. They are deleted for good
                when the retention period runs out (Settings → General, off by
                default) or when you delete them from the trash. The branches are
                always kept. After a while in the trash their large gitignored
                files — dependencies, build output, local data — are deleted to free the
                space (Settings → General).
              </Text>
              {props.mainExcluded && (
                <Text size="sm" c="dimmed">
                  The main checkout stays where it is — it is the repository
                  itself, so it is never trashed.
                </Text>
              )}
              {checking && (
                <Group gap="xs">
                  <Loader size="xs" />
                  <Text size="sm" c="dimmed">
                    Checking for uncommitted changes…
                  </Text>
                </Group>
              )}
              {pending && (
                /* A yellow Alert, the same weight as the warning it stands in
                   for: a dimmed line reporting an incomplete check is quieter
                   than the finding it stands in for, which is backwards. */
                <Alert color="yellow" variant="light" p="sm">
                  <Text size="sm" fw={600}>
                    Still checking the rest for uncommitted changes
                  </Text>
                  <Text size="xs" c="dimmed" mt={2}>
                    You can go ahead — nothing is deleted either way, and more
                    badges will appear below as the checks finish.
                  </Text>
                </Alert>
              )}
              {!checking && dirty.size > 0 && (
                <Alert color="yellow" variant="light" p="sm">
                  <Text size="sm" fw={600}>
                    {dirty.size} of these {dirty.size === 1 ? "has" : "have"}{" "}
                    uncommitted changes
                  </Text>
                  <Text size="xs" c="dimmed" mt={2}>
                    Trashing keeps them — nothing is lost now. But a later
                    permanent delete refuses until those changes are reverted or
                    discarded, so the rows sit in the trash until you deal with
                    them.
                  </Text>
                </Alert>
              )}
              <BatchList>
                {rows.map((w) => (
                  <Group key={w.id} gap={6} wrap="nowrap">
                    <Text size="xs" c="dimmed">
                      {w.label}
                    </Text>
                    {dirty.has(w.id) && (
                      <Badge size="xs" color="yellow" variant="light">
                        uncommitted changes
                      </Badge>
                    )}
                  </Group>
                ))}
              </BatchList>
            </>
          )}
          <ErrorText error={error} />
          {n > 0 && (
            <Button
              type="submit"
              color="red"
              variant="light"
              loading={busy}
              /* Waits for the statuses. Binning before the badges land is
                 binning without the warning, and the slowest fan-out is the
                 biggest group — the case where it matters most. */
              disabled={checking}
            >
              {n === 1
                ? "Move 1 worktree to trash"
                : `Move ${n} worktrees to trash`}
            </Button>
          )}
        </Stack>
      </form>
    </Modal>
  );
}
