import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  api,
  runRef,
  type DbHealth,
  type EmojiHolder,
  type EnvironmentList,
  type ExtensionSpec,
  type Preset,
  type Repo,
  type RepoGitStatus,
  type RepoList,
  type RunInfo,
  type RunRef,
  type SharesList,
  type SettingsDoc,
  type StatsResponse,
  type CreatedWorktree,
  type PaneSpec,
  type Worktree,
  type WorktreeGitStatus,
  type ViewableFile,
} from "./api";
import {
  filesWatchByDefault,
  filesShowDeletions,
  filesSplitDiff,
  filesWrapLines,
  gitCreateFrom,
  worktreeNewMode,
  hideDisabledActions,
  logsTimeZone,
  stalenessHue,
  markerFace,
  markerStyle,
  quickSwitchPrefs,
  runHistoryDays,
  searchUrl,
  terminalPrefs,
  activityPrefs,
  focusPrefs,
  showProjectColumn as showProjectColumnPref,
  focusSuppresses,
  FOCUS_SUPPRESS_BELL,
  FOCUS_SUPPRESS_TOASTS,
  FOCUS_SUPPRESS_OS_NOTIFICATIONS,
  worktreeReviewHandoffs,
} from "./shared/settings";
import { pruneRunHistory } from "./shared/runHistory";
import { recallLastAgent, rememberLastAgent } from "./ide/lastAgent";
import { recallPromptDraft, rememberPromptDraft } from "./ide/promptDraft";
import { CreatingView } from "./components/CreatingView";
import { land, takeOff } from "./ide/flight";
import {
  agentStartMessage,
  clearsDraft,
  createSteps,
  creatingIn,
  draftForNewDialog,
  hideCreating,
  newProgressKey,
  originPhrase,
  takenWhileCreating,
  launchClearsDraft,
  type CreatingWorktree,
} from "./ide/creatingWorktrees";
import {
  applyTerminalPrefs,
  type QueuedFile,
  queueInitialPrompt,
  dropRestart,
  restartAgentPane,
  setBellSuppressed,
  setPaneCloseHandler,
} from "./panes/terminalHost";
import { getTermTitle, subscribeTermTitle } from "./panes/termTitles";
import { StartScreen } from "./promotions/StartScreen";
import { usePromotions } from "./promotions/usePromotions";
import { WhatsNewDialog } from "./promotions/WhatsNew";
import { SettingsDialog } from "./components/SettingsDialog";
import { ShortcutsDialog } from "./shortcuts/ShortcutsDialog";
import { nextIndex, shortcutHint } from "./shortcuts/registry";
import { InboxIcon, activityLines, inboxDescription } from "./inbox/InboxIcon";
import { inbox, notifyKey } from "./inbox/inbox";
import { GitStateIcon, TerminalBadge } from "./rowstate/RowStateIcon";
import { rowBadge, rowDescription, rowTooltip, seenNote } from "./rowstate/rowState";
import { RailGlyphTooltip } from "./shared/RailGlyphTooltip";
import { useInbox } from "./inbox/useInbox";
import { useSettings } from "./shared/useSettings";
import { TopBarControls } from "./components/TopBarControls";
import {
  activeRun,
  attentionStatus,
  bulkMoveTargets,
  bulkTrashable,
  freshRunName,
  insertionTarget,
  laneDropTarget,
  liveRuns,
  moveLane,
  moveWorktree,
  orderKeyOf,
  rankPaletteMatches,
  TRASH_GROUP,
  asLaneRows,
  railOrder,
  realLanes,
  needsAttention,
  parsePendingKey,
  pendingKey,
  pickRun,
  prunePending,
  railGroups,
  runSignatureFor,
  runStatus,
  runStatusLabel,
  runsForWorktree,
  sectionAttention,
  selectorRuns,
  siblingRuns,
  sortRunsForDisplay,
  sortedUrls,
  spinnerAction,
  startRunName,
  UNGROUPED_LABEL,
  worktreeStatus,
  worstStatus,
  DELETING_LANE,
  isDetached,
  isDiscovered,
  isHandedOff,
  DISCOVERED_LANE,
  HANDOFF_LANE,
  TRASH_LANE,
  UNGROUPED_LANE,
  TRASH_PREVIEW,
  trashPreview,
  repoFetchVerdict,
  withLaneOrder,
  withWorktreeMoved,
  withWorktreeTrashed,
  withWorktreeRestored,
  type PendingAction,
  type RailGroup,
  type LaneRows,
  type PendingMap,
  type WorktreeStatus,
} from "./model";
import { startOriginLabel } from "./shared/startOrigin";
import { usePointerDrag } from "./shared/pointerDrag";
import { type Reach, type ReachBox, reachContains, reachPath } from "./ide/trashReach";
import {
  aimReach,
  arrive,
  goneZone,
  leave,
  type Presence,
  presenceGone,
  presenceLook,
  presenceMoving,
  type ReachMotion,
  reachSettled,
  restingMotion,
  shownReach,
  stepPresence,
  stepReach,
} from "./ide/reachMotion";
import { eventLocation } from "./shared/eventLocation";
import { worktreeLabel } from "./shared/worktreeName";
import { nodeRows, type NodeRow } from "./shared/NodeList";
import { NodeActions } from "./shared/NodeActions";
import {
  ActionIcon,
  Badge,
  Button,
  Loader,
  MantineProvider,
  Menu,
  Text,
  Tooltip,
  TextInput,
} from "@mantine/core";
import {
  IconAlertTriangleFilled,
  IconArrowBackUp,
  IconArrowsExchange,
  IconCheck,
  IconChevronDown,
  IconChevronLeft,
  IconChevronRight,
  IconChevronUp,
  IconCirclePlus,
  IconDots,
  IconDotsVertical,
  IconFolderPlus,
  IconHistory,
  IconHourglassEmpty,
  IconKeyboard,
  IconMoon,
  IconPlayerPlayFilled,
  IconPlayerStopFilled,
  IconPlus,
  IconAdjustments,
  IconReload,
  IconRefreshDot,
  IconSettings,
  IconSparkles,
  IconStack2,
  IconBuildingBroadcastTower,
  IconShare,
  IconTrash,
  IconSun,
  IconDeviceDesktop,
  IconExternalLink,
  IconWorld,
  IconTools,
  IconX,
} from "@tabler/icons-react";
import { Notifications } from "@mantine/notifications";
import { ContextMenuProvider, useContextMenu } from "mantine-contextmenu";
import { theme as mantineTheme } from "./theme";
import { RunsMode } from "./runs/RunsMode";
import { PaneArea, type PaneAreaHandle } from "./panes/PaneArea";
import type { RunPaneContext } from "./panes/RunPanes";
import { OutfitMenu } from "./components/OutfitMenu";
import {
  notifyAction,
  notifyDone,
  notifyError,
  notifyRedirect,
  notifyTerminal,
  showSystemNotification,
} from "./shared/notify";
import {
  JoinRequestRow,
  RunSharePanel,
  runOfShare,
  sharesForRun,
} from "./shared/Sharing";
import {
  type BrowserProfile,
  DEFAULT_RATIO,
  type PaneLayout,
  type PaneLayoutUpdate,
  LEGACY_SESSIONS_STORAGE_KEY,
  SESSIONS_STORAGE_KEY,
  type SessionRegistry,
  addSession,
  allSessionJars,
  canAddSession,
  forgetRetiredSessions,
  parseSessionRegistry,
  removeSession,
  renameSession,
  serializeSessionRegistry,
  sessionsInUse,
  suggestSessionName,
  retiredSessions,
  pruneSessionSets,
  activeTab,
  activateTab,
  addTab,
  addTabToFocused,
  adoptTabs,
  allTabs,
  besideDock,
  browserIds,
  browserTab,
  closeTab,
  configPaneTab,
  handoffAgent,
  handoffAlternatives,
  handoffPaneTab,
  startedHandoffTab,
  handoffReviewStart,
  defaultLayout,
  diagTab,
  dockOf,
  fileLabel,
  fileTab,
  fileTabIds,
  findBrowserTab,
  findFileTab,
  focusDock,
  findTab,
  hasTab,
  openBrowserTab,
  openFileTab,
  type PaneTab,
  lastBlankBrowserId,
  loadLayouts,
  newTabId,
  paneTakesPrompt,
  paneTabLabel,
  parseTransferTabs,
  revealDiagPane,
  saveLayouts,
  seedPane,
  sessionSetFor,
  normalizeBrowserUrl,
  terminalIds,
  updateTab,
  urlLabel,
} from "./panes/model";
import { acquireWorktree } from "./ide/acquire";
import { onOpenFileRequest, onOpenUrlRequest } from "./files/openRequests";
import { onRestartPaneRequest } from "./panes/restartRequests";
import { onRevealPaneRequest, type RevealPaneRequest } from "./panes/revealRequests";
import { channel, type ClaimResult, type ClientInfo } from "./ide/channel";
import { CLAUDE_MOD_OFFER_ID, setClaudeModAsker, wantsClaudeModOffer } from "./ide/claudeModOffer";
import {
  DIALOG_NONE,
  escapeClosesDialog,
  isDialogOpen,
  pageChordsBlocked,
} from "./ide/dialogGuards";
import {
  foldedSectionsKey,
  forgetFoldedSection,
  readFoldedSections,
  renameFoldedSection,
  toggleFoldedSection,
} from "./ide/foldedSections";
import {
  lastWorktreeName,
  recallLastWorktree,
  rememberLastWorktree,
  worktreeKeyToReopen,
} from "./ide/lastWorktree";
import { awayNote, openableWorktrees, worktreeSetKey } from "./ide/ownership";
import {
  MAX_PROJECT_SHORTCUTS,
  allProjectWorktreeIds,
  isProjectNews,
  otherProjectWorktreeIds,
  dropTargetIndex,
  projectForShortcut,
  projectHolder,
  projectShortcutDigit,
  projectLabels,
  projectWorktreeIds,
  reorderedRoots,
  toggleTarget,
} from "./shared/projects";
import {
  adoptLegacyLayouts,
  cancelPendingWrite,
  dropLayout,
  flushPendingOnUnload,
  onExternalLayoutChange,
  readLayout,
  refreshLayout,
  syncLayouts,
} from "./ide/layoutStore";
import {
  applyTerminalTheme,
  onTerminalFilePath,
  onTerminalOpenUrl,
  openExternally,
  pruneTerminals,
  noteExpectedResumes,
  releaseTerminal,
  retryStalledTerminals,
} from "./panes/terminalHost";
import {
  onBrowserAccelerator,
  onBrowserClosed,
  onBrowserFocused,
  onBrowserOpenRequest,
  clearBrowserSession,
  popBrowserSuspend,
  pruneBrowsers,
  pushBrowserSuspend,
  reassertVisibility,
  reloadBrowser,
  setBrowserPolicy,
} from "./panes/browserHost";
import { watchOverlays } from "./panes/overlayGuard";
import { DbHealthBanner } from "./dbhealth/Banner";
import { noticeFor } from "./dbhealth/model";
import {
  StartConfig,
  defaultStartSelection,
  parseStartSelection,
  pruneStartSelection,
  resolveStartSelection,
  resolveStoredSelection,
  startBody,
  startSelectionLabel,
  startStorageKey,
} from "./components/StartConfig";
import { ConfigVarsDialog } from "./components/ConfigVars";
import { MarkerOrderProvider, PixelMark } from "./components/PixelMark";
import { HighlightProvider } from "./highlights/FeatureHighlight";
import { TopBarExtensions, useExtensionStatus } from "./components/Extensions";
import { RailPrLinks, WorktreeLinks } from "./components/WorktreeLinks";
import {
  ChangeMarkerDialog,
  ConfirmDeleteWorktreeDialog,
  DatabaseHealthDialog,
  ImportRepoDialog,
  LaneNameDialog,
  Modal,
  MoveLaneWorktreesDialog,
  type BatchMoveTarget,
  NewWorktreeDialog,
  type NewWorktreeFields,
  type NewWorktreeRequest,
  RemoveRepoDialog,
  RenameWorktreeDialog,
  TrashLaneWorktreesDialog,
  TrashWorktreeDialog,
  UpdateMainDirtyDialog,
  HandoffReviewDialog,
  ClaudeModOfferDialog,
} from "./components/dialogs";

import {
  chromeless,
  desktopApp,
  desktopWindow,
  isElectron,
  layoutSlot,
  openSettingsOnBoot,
  pathForFile,
  topbarClass,
  windowRestored,
  windowSeed,
} from "./shell";
import { keepIfEqual } from "./shared/keepIfEqual";
import { POLL_MS, pollDue, pollOnShow } from "./shared/pollCadence";

/**
 * How often the recently-edited file list is refetched while the window is visible.
 *
 * Four times slower than [`POLL_MS`] on purpose: that one drives run health, where a
 * service going down should show up promptly, while this one answers "what did I just
 * make" — a list twenty seconds behind reads as current, and the scan behind it walks
 * a worktree. Paused while the document is hidden, and `focus` refreshes on the spot.
 */
const VIEWABLE_FILES_POLL_MS = 20_000;

/**
 * How this client is described to the others when it is holding a worktree they
 * want.
 *
 * Only ever *rendered* for a browser holder — a desktop window is raised, so
 * there is nothing to tell the user about where it is — and a browser tab is
 * named by its browser, because that is the whole of what can honestly be said
 * about a client nothing can raise. The Electron string exists so the daemon's
 * log and any future surface have something better than an empty field; it is
 * deliberately not `document.title`, which the shell never sets (it sets the
 * *native* title) and which is therefore the same word in every window.
 */
function clientLabel(): string {
  // An Electron window that cannot raise itself is described as the place it is
  // rather than as a window that will come forward — see `clientKind`.
  if (canRaiseSelf()) return "Veld Desktop";
  if (isElectron) return "another Veld Desktop window";
  const ua = navigator.userAgent;
  for (const [name, probe] of [
    ["Firefox", /Firefox\//],
    ["Edge", /Edg\//],
    ["Chrome", /Chrome\//],
    ["Safari", /Safari\//],
  ] as const) {
    if (probe.test(ua)) return name;
  }
  return "a browser tab";
}

/**
 * Whether this client can bring itself to the front when the daemon asks.
 *
 * **A capability, not a platform.** `isElectron` is a URL parameter and is true
 * on any shell, including one older than `focusSelf` — so reporting the kind
 * from it told the daemon a window could be raised when nothing was there to
 * raise it, and the client that was refused promised "switched to it" for a
 * switch that visibly did not happen. Asking what this page can actually do
 * cannot drift from what it does.
 */
function canRaiseSelf(): boolean {
  return typeof desktopWindow?.focusSelf === "function";
}

/** How the daemon should describe this client to the others. */
function clientKind(): "electron" | "browser" {
  return canRaiseSelf() ? "electron" : "browser";
}

/**
 * What to tell someone whose click was refused.
 *
 * The distinction is the point, and it is why the daemon sends the holder's
 * kind rather than just refusing. A desktop window has been raised and is now in
 * front of them, so the notice explains where they went. A **browser tab cannot
 * be raised** — `window.focus()` outside a user gesture is ignored by every
 * browser — so promising "switched to it" there would be a lie about something
 * they can see did not happen. It says where the worktree is instead, and the
 * tab marks itself so it is findable.
 */
function holderNotice(w: Worktree, holder?: ClientInfo): string {
  const label = worktreeLabel(w);
  if (holder?.kind === "browser") {
    const where = holder.label || "a browser tab";
    return `${label} is open in ${where} — switch to it there`;
  }
  return `${label} is open in another window — switched to it`;
}


/**
 * Mark this page as wanted, for a client that cannot raise itself.
 *
 * The title, because it is the one thing a background tab still shows. Cleared
 * on the next interaction rather than a timer: the marker's job is to survive
 * until the person looks, and a timeout that fires while they are in another
 * app is a marker that was never seen.
 */
function flashAttention(): void {
  const original = document.title;
  if (original.startsWith("\u25CF ")) return;
  document.title = `\u25CF ${original}`;
  const clear = () => {
    document.title = original;
    window.removeEventListener("focus", clear);
    window.removeEventListener("pointerdown", clear);
  };
  window.addEventListener("focus", clear);
  window.addEventListener("pointerdown", clear);
}

/** How long an optimistic pending marker survives without an observed run
 *  signature change. Several polls' worth, so a slow `veld orchestrator start` isn't cut
 *  off. */
const PENDING_TTL_MS = 60_000;

/**
 * How long the control socket may be down before the page says so.
 *
 * Long enough to cover a reconnect (the channel's own backoff starts at 300ms)
 * and a daemon restart, so `veld self update` does not flash a warning at everyone;
 * short enough that a page whose upgrade is being *refused* — a scheme the
 * daemon's origin allowlist does not know, a proxy that drops upgrades — says
 * something while the person is still looking at it. That case is why this
 * exists: without arbitration the dashboard loads, polls and renders a rail, and
 * then quietly refuses to open a worktree or attach a terminal.
 */
const CHANNEL_DOWN_NOTICE_MS = 4000;

/**
 * Whether a keystroke landed in something the user is typing into.
 *
 * For the one shortcut that is a plain letter. `contentEditable` as well as the two
 * input elements, because the rename fields and the ⌘K box are not the only places a
 * caret can be.
 */
function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  // xterm's own hidden input (`xterm-helper-textarea`), not a real text field
  // someone is composing in — a terminal's content is a PTY relay, not prose.
  // Every chord guarded by this function used to be one `panes/terminalKeys.ts`
  // let xterm consume first, so `target` here was never actually this element
  // in practice — xterm's own `preventDefault`/`stopPropagation` meant the
  // keydown never reached this listener at all. `isAppShortcutChord` changed
  // that: it explicitly bypasses xterm for the new shortcuts below, which is
  // exactly what makes this exemption load-bearing now rather than dead code
  // — without it, every one of those chords would silently do nothing from a
  // focused terminal, the opposite of what the bypass exists for.
  if (target.classList.contains("xterm-helper-textarea")) return false;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || target.isContentEditable;
}

/**
 * The three theme values, named.
 *
 * A list rather than a cycle, because the bar's overflow menu shows all three at
 * once — "system" especially is a value you have to be able to *ask* for, and a
 * three-step cycle only ever let you arrive at it. `auto` is the stored value's
 * name and stays that way; "System" is what it is called on screen.
 */
const THEME_CHOICES = [
  { value: "auto", label: "System", icon: IconDeviceDesktop },
  { value: "light", label: "Light", icon: IconSun },
  { value: "dark", label: "Dark", icon: IconMoon },
] as const;

/**
 * A worktree's marker, in whichever face the `worktree.markerStyle` setting asks
 * for.
 *
 * One component for every DOM render site, so the rail and the command palette
 * cannot drift into showing different faces — which they did before this existed,
 * because each had its own `{w.emoji && …}`.
 *
 * `settings` may be `null` (nothing loaded yet). `markerFace` handles that by
 * falling back to the glyph, which is also the right answer during the upgrade
 * window: a worktree migrated from before the colour column has no hue until the
 * next sync, and colour is the default style, so a naive renderer would show
 * nothing at all for every existing worktree.
 *
 * Deliberately not used for the OS window title or the native tray menu — those
 * are plain strings handed to the OS, where a CSS custom property means nothing.
 * They take the glyph unconditionally; the rule is stated in `desktop/src/main.js`,
 * where the label is built.
 */
function WorktreeMark(props: {
  settings: SettingsDoc | null;
  worktree: { emoji: string; marker_color: string };
}) {
  const face = markerFace(props.settings ?? {}, props.worktree);
  if (!face) return null;
  if (face.kind === "emoji") {
    return <span className="wt-emoji">{face.emoji}</span>;
  }
  if (face.kind === "pixels") {
    return <PixelMark color={face.color} emoji={face.emoji} />;
  }
  return (
    <span
      className="wt-dot"
      // The stored value is the colour itself, so there is no palette to look it up
      // in and nothing that repaints an existing worktree when the offered set is
      // retuned. Shape-checked by `hasMarkerColor` before reaching here.
      style={{ background: face.color }}
      // Decorative: the alias is rendered right beside it, so announcing a colour
      // would add nothing a screen reader user can act on. That the label is always
      // present is also the colour-vision answer — the swatch is a scanning aid over
      // text, never the identifier.
      aria-hidden
    />
  );
}

function usePersisted(
  key: string,
  initial: string,
): [string, (v: string) => void, (v: string) => void] {
  const [value, setValue] = useState(
    () => window.localStorage.getItem(key) ?? initial,
  );
  // useState's initializer runs once per component, not per key — when the
  // key changes (e.g. the per-worktree preset), re-read the stored value or
  // the previous key's value silently carries over and overwrites.
  useEffect(() => {
    setValue(window.localStorage.getItem(key) ?? initial);
    // `initial` is intentionally not a dependency — only a key switch re-reads.
  }, [key]); // eslint-disable-line react-hooks/exhaustive-deps
  const set = useCallback(
    (v: string) => {
      setValue(v);
      window.localStorage.setItem(key, v);
    },
    [key],
  );
  // The third element adopts a value without writing it back — for a value that
  // another window just wrote, which is already on disk.
  return [value, set, setValue];
}

/**
 * A window's own remembered selection, plus the app-wide one.
 *
 * Two keys, written together and read in that order. The slot-scoped one is what
 * makes several windows work: layouts are already per slot, so without a
 * matching selection every window reopened after a restart read the *same*
 * last-written worktree and showed a layout its panes were not for — a window
 * would come back on the wrong repository with its own terminals sitting
 * unattached. The unscoped one stays as the fallback, and it is the reason `⌘N`
 * opens on what you were just looking at rather than on the first repo in the
 * list: a brand-new slot has nothing of its own yet.
 *
 * A plain browser tab has no slot and therefore only the unscoped key, which is
 * the behaviour it had before windows existed.
 */
/** Removal failures this window has already announced. See the effect that uses it. */
const TRASH_ACK_KEY = "veld.trashAcked";
/** Worktrees whose trash-cleanup summary this machine has already announced. */
const CLEANED_ACK_KEY = "veld.trashCleanedAcked";
/** How old a trash cleanup may be and still be announced when its worktree is back. */
const CLEANED_ANNOUNCE_WINDOW_MS = 7 * 24 * 60 * 60 * 1000;

function selectionKeys(name: string): [string, string] {
  return layoutSlot ? [`${name}.slot.${layoutSlot}`, name] : [name, name];
}

function usePersistedPerWindow(name: string): [string, (v: string) => void] {
  const [scoped, global] = selectionKeys(name);
  const [value, setValue] = useState(
    () => window.localStorage.getItem(scoped) ?? window.localStorage.getItem(global) ?? "",
  );
  const set = useCallback(
    (v: string) => {
      setValue(v);
      try {
        window.localStorage.setItem(scoped, v);
        window.localStorage.setItem(global, v);
      } catch {
        // Storage unavailable: the selection lives in the URL for this session
        // anyway, and losing it costs a default worktree on the next launch.
      }
    },
    [scoped, global],
  );
  return [value, set];
}

/**
 * Which of a worktree's runs this window is bound to.
 *
 * Per worktree **and** per window slot, for the same reason the worktree
 * selection is: layouts are per slot, so two windows open on one directory must
 * be able to watch different runs — otherwise picking a run in one window moves
 * the other window's logs pane out from under its reader. The unscoped key is the
 * seed for a brand-new slot, exactly as `usePersistedPerWindow` uses it.
 *
 * Deliberately **not** in the URL. A run in the query string would make it a
 * navigation coordinate, and then every worktree-keyed surface — pane layouts,
 * browser sessions, terminal PTY sessions — would have to declare whether it sits
 * inside run scope; for terminals and browsers the answer is no (a shell is a
 * shell in a directory). `""` means "no explicit choice", which resolves through
 * `pickRun`, not to an error.
 *
 * **The stored key travels *with* the value, and no effect corrects it.** The
 * obvious shape — `useState(read)` plus an effect that re-reads when the key
 * changes — commits one frame in which the new worktree is bound to the *previous*
 * worktree's run name, so `pickRun` reports `missing` and the control whose entire
 * job is never to misname a run renders "no environment named api here" before the
 * effect fixes it. Staleness has to be impossible in the rendered value, not
 * repaired after the fact.
 */
function useSelectedRun(
  worktreePath: string | undefined,
): [string, (v: string) => void] {
  const name = `veld.run.${worktreePath ?? "_"}`;
  const [scoped, global] = selectionKeys(name);
  const read = useCallback(
    () =>
      window.localStorage.getItem(scoped) ??
      window.localStorage.getItem(global) ??
      "",
    [scoped, global],
  );
  // `key` is what makes the pair self-invalidating: a state entry written for
  // another worktree simply does not apply, and the fallback read happens during
  // this render rather than after it.
  const [choice, setChoice] = useState<{ key: string; value: string }>(() => ({
    key: scoped,
    value: read(),
  }));
  const value = choice.key === scoped ? choice.value : read();
  const set = useCallback(
    (v: string) => {
      setChoice({ key: scoped, value: v });
      try {
        window.localStorage.setItem(scoped, v);
        window.localStorage.setItem(global, v);
      } catch {
        // Storage unavailable: the choice holds for this session and is
        // re-resolved on the next launch. Nothing else depends on it.
      }
    },
    [scoped, global],
  );
  return [value, set];
}

/**
 * Which rail sections this project has folded shut, agreed across windows.
 *
 * The storage shape and the hygiene rules live in `ide/foldedSections.ts`; what
 * is here is the two things that need React.
 *
 * **The held copy carries the project it was read for**, the same self-invalidating
 * pair `useSelectedRun` uses and for the same class of reason: the obvious shape
 * (`useState` plus an effect that re-reads on a key change) commits one frame in
 * which *this* project's rail is folded according to the *previous* project's
 * record — sections visibly snapping shut and open again on every project switch.
 * Staleness has to be impossible in the rendered value, not repaired after it.
 *
 * **A `storage` event is what makes two windows agree.** It fires in every other
 * document of the origin but not in the one that wrote, which is exactly the
 * shape needed: the writer already has the answer in state, and everyone else
 * re-reads. `e.key === null` is `localStorage.clear()`, so it is not filtered out.
 * This is the first listener of its kind in the UI — the other persisted values
 * are per window slot by design, and folds deliberately are not.
 *
 * **One instance per document**, and there is one (`AppInner`), passed down. That
 * same asymmetry is why: a `storage` event is the only thing that re-reads, and it
 * does not fire in the document that wrote, so a second hook in this window would
 * hold a copy nothing ever catches up — folding in one place and stale everywhere
 * else, with no error and nothing in the types to notice. A second surface that
 * needs folds takes them as a prop; if one ever needs to *write* from far away,
 * this has to broadcast within the document too, not grow a second instance.
 */
function useFoldedSections(
  repoRoot: string,
  onRemoteChange: () => void,
): {
  folded: ReadonlySet<string>;
  toggle: (sectionKey: string) => void;
  renameSection: (from: string, to: string) => void;
  forgetSection: (sectionKey: string) => void;
} {
  const read = useCallback(
    () => readFoldedSections(window.localStorage, repoRoot),
    [repoRoot],
  );
  const [held, setHeld] = useState<{ root: string; folded: Set<string> }>(() => ({
    root: repoRoot,
    folded: read(),
  }));
  const folded = held.root === repoRoot ? held.folded : read();
  useEffect(() => {
    const reread = () => setHeld({ root: repoRoot, folded: read() });
    // Catches the held copy up after a project switch. The render above already
    // showed the right answer — this only stops it re-reading every frame.
    reread();
    const onStorage = (e: StorageEvent) => {
      if (e.key !== null && e.key !== foldedSectionsKey(repoRoot)) return;
      reread();
      // The two halves of a lane rename do not travel together. The fold set is
      // shared storage and arrives here at once; the lane's new *name* is daemon
      // state and does not arrive until this window's next poll, up to `POLL_MS`
      // later. In between, the set names a lane this window has never heard of
      // and no longer names the one it is drawing, so a section the user folded
      // shut springs open and stays open for up to five seconds before snapping
      // back — measured at ~1s in a two-window run, and the docs promise that two
      // windows agree. A lane deleted elsewhere does the same thing on its way
      // out. Pulling the poll forward is the whole fix: the fold set is only ever
      // written by a *user* folding something, so this costs one refresh per
      // fold in another window, and only while a second window is open.
      onRemoteChange();
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, [repoRoot, read, onRemoteChange]);
  const commit = useCallback(
    (next: Set<string>) => setHeld({ root: repoRoot, folded: next }),
    [repoRoot],
  );
  return {
    folded,
    toggle: useCallback(
      (sectionKey: string) =>
        commit(toggleFoldedSection(window.localStorage, repoRoot, sectionKey)),
      [commit, repoRoot],
    ),
    renameSection: useCallback(
      (from: string, to: string) =>
        commit(renameFoldedSection(window.localStorage, repoRoot, from, to)),
      [commit, repoRoot],
    ),
    forgetSection: useCallback(
      (sectionKey: string) =>
        commit(forgetFoldedSection(window.localStorage, repoRoot, sectionKey)),
      [commit, repoRoot],
    ),
  };
}

/**
 * Selection state lives in the URL (`?repo=…&wt=…`) so views are addressable:
 * a multi-window Electron layout opens one URL per worktree, browser tabs
 * deep-link, and reload restores the exact view. localStorage is the fallback
 * when the URL carries no selection — per window slot first, see above.
 */
function useUrlSelection(): {
  repo: string;
  wt: string;
  setRepo: (root: string) => void;
  setWt: (key: string) => void;
} {
  const params = new URLSearchParams(window.location.search);
  const [repo, setRepoState] = usePersistedPerWindow("veld.repo");
  const [wt, setWtState] = usePersistedPerWindow("veld.worktree");
  const [urlRepo, setUrlRepo] = useState(params.get("repo") ?? "");
  const [urlWt, setUrlWt] = useState(params.get("wt") ?? "");

  const effectiveRepo = urlRepo || repo;
  const effectiveWt = urlWt || wt;

  return {
    repo: effectiveRepo,
    wt: effectiveWt,
    setRepo: (root) => {
      setUrlRepo(root);
      setRepoState(root);
    },
    setWt: (key) => {
      setUrlWt(key);
      setWtState(key);
    },
  };
}

/**
 * The Runs|IDE switcher, first control in both top bars.
 *
 * It used to hide behind the wordmark and appear on hover. That made the one
 * control that moves between the app's two modes invisible until the pointer
 * happened to cross it — a logo where a button belongs. The wordmark is gone
 * from this bar entirely rather than moved: the bar is dense, and the brand is
 * carried by the favicon, the window/app icon and the daemon's own pages.
 *
 * The swap glyph is shown statically — the discoverability win of showing it
 * on hover is worth more when it is always visible, and there is no brand mark
 * left to trade against it. The tooltip names both halves the glyph cannot:
 * which mode you are in, and which one a click reaches. The word labels are
 * gone: in a bar this dense they read as the loudest text in it, and
 * "IDE"/"Runs" as words carry no information the tooltip and the destination
 * glyph do not. A screen reader still gets the full state + destination from
 * the `aria-label`.
 */
function ModeSwitch(props: {
  mode: string;
  onMode: (m: string) => void;
}) {
  const other = props.mode === "ide" ? "runs" : "ide";
  const modeLabel = (m: string) => (m === "runs" ? "Runs" : "IDE");
  return (
    <Tooltip label={`Switch to ${modeLabel(other)}`}>
      <Button
        size="compact-sm"
        variant="default"
        className="mode-switch"
        aria-label={`${modeLabel(props.mode)}, switch to ${modeLabel(other)}`}
        onClick={() => props.onMode(other)}
      >
        <IconArrowsExchange size={14} />
      </Button>
    </Tooltip>
  );
}

/**
 * How long a failed create's dialog waits after the last dialog closed before
 * it reopens (see the effect that drains `reopenQueue`). Longer than Mantine's
 * Modal exit transition (200ms by default, and no dialog here sets its own),
 * so the closing dialog has unmounted first. Raise it with any longer exit.
 */
const REOPEN_AFTER_CLOSE_MS = 250;

export function App() {
  // Three-state preference: auto (follow OS) → light → dark. Stored values
  // from the two-state era ("dark"/"light") remain valid.
  const [themePref, setThemePref] = usePersisted("veld.theme", "auto");
  const [systemDark, setSystemDark] = useState(
    () => window.matchMedia("(prefers-color-scheme: dark)").matches,
  );
  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);
  const theme =
    themePref === "auto" ? (systemDark ? "dark" : "light") : themePref;
  useEffect(() => {
    document.body.dataset.theme = theme;
    // Pushed from *this* effect, immediately after the attribute above, and
    // not from a child: xterm can't read CSS variables, so it resolves the
    // theme tokens off `document.body` — and React runs child effects before
    // the parent's, so doing this in AppInner read the outgoing palette and
    // left open terminals on the old colours.
    applyTerminalTheme(theme === "light" ? "light" : "dark");
  }, [theme]);
  const cycleTheme = () =>
    setThemePref(
      themePref === "auto" ? "light" : themePref === "light" ? "dark" : "auto",
    );

  // An embedded browser pane is a native view in the desktop shell, so it paints
  // over every menu and dropdown. This hides the panes while one is open; see
  // panes/overlayGuard.ts. Mounted here rather than in IDE mode because it
  // watches the document, and no-op in a plain browser.
  useEffect(watchOverlays, []);

  // Providers live above AppInner so useContextMenu / Mantine hooks work
  // anywhere below; the color scheme follows our own persisted toggle.
  return (
    <MantineProvider
      theme={mantineTheme}
      forceColorScheme={theme === "light" ? "light" : "dark"}
    >
      <ContextMenuProvider borderRadius="md">
        {/* Toasts are the app's one error surface (see shared/notify.ts). Top-right
            rather than the default bottom-right: that is the corner the run
            controls and the Sharing surface sit in, so a failure appears next to
            what was clicked. */}
        <Notifications position="top-right" limit={4} />
        <MarkerOrderProvider>
          <HighlightProvider>
            <AppInner
              theme={theme}
              themePref={themePref}
              onCycleTheme={cycleTheme}
              onSetTheme={setThemePref}
            />
          </HighlightProvider>
        </MarkerOrderProvider>
      </ContextMenuProvider>
    </MantineProvider>
  );
}

/**
 * Which dialog is open, and what it was opened about.
 *
 * Named — rather than left inline on the `useState` below — so that
 * `DialogKind` exists for `ide/dialogGuards.ts`'s tests to be exhaustive
 * against. Those predicates only ever compare a kind to `none`, so they take
 * a bare `string` and this union stays here with its payloads; what the name
 * buys is that adding a variant is a compile error in the test that claims to
 * cover every variant, instead of a silently thinner test.
 */
type DialogState =
  | { kind: "none" }
  | { kind: "import" }
  /** `lane` is where the new checkout is filed — `""` for ungrouped. Carried
   *  on the dialog state because the rail now has one create button per
   *  section, so "which lane" is decided by the click, not by the dialog. */
  /** `spinOffFrom` set means the ⋯ menu's "Spin off…" opened it, so the
   *  dialog starts on that checkout as its source rather than on the default
   *  new-branch create. */
  | {
      kind: "new-worktree";
      lane: string;
      spinOffFrom?: Worktree;
      /** Set when a create failed after the dialog closed: reopen on its
       *  answers, with the refusal under the button. */
      restore?: { fields: NewWorktreeFields; error: string };
    }
  | { kind: "sharing" }
  | { kind: "rename"; worktree: Worktree }
  /**
   * The trash confirmation, split out of the edit dialog: fetches the git
   * dirty state and offers trash-anyway vs revert-first.
   */
  | { kind: "trash"; worktree: Worktree }
  /**
   * A trashed worktree that is dirty, opened by the delete flow instead of
   * enqueueing a removal that would refuse. `status` is the fetched dirty
   * state; the dialog turns it into a choice (discard vs revert first).
   */
  | { kind: "confirm-delete"; worktree: Worktree; status: WorktreeGitStatus }
  /**
   * The top bar's "update main" hit a dirty repo root. `status` is the
   * fetched dirty state; the dialog turns it into a choice (revert first, or
   * cancel) instead of the daemon's refusal landing as a bare toast.
   */
  | { kind: "update-main-dirty"; root: string; status: WorktreeGitStatus }
  /** A handed-off worktree's prompt, held for review before its agent starts. */
  | {
      kind: "handoff-review";
      worktreeId: number;
      worktree: string;
      sessionId: string;
      spec: PaneSpec;
      /** The checkout's other agent panes, which the review offers instead. */
      others: PaneSpec[];
      /** Where a pick from `others` is remembered (`rememberLastAgent`). */
      repoRoot: string;
      prompt: string;
      substitutedFor?: string;
      /** See `HandoffReviewDialog`'s `fromDialog`. */
      fromDialog?: boolean;
    }
  | { kind: "marker"; worktree: Worktree }
  /** `worktree` set means "create it, then move this one into it". */
  | { kind: "new-lane"; worktree?: Worktree }
  | { kind: "rename-lane"; lane: string }
  /**
   * The two batch actions on a whole rail section: move everything in it into
   * another group, or move everything in it to the trash.
   *
   * Only the section is carried, never its members. The members are resolved
   * from live state while the dialog renders and again when it fires, so a
   * checkout the 5s poll adds or removes in between is not acted on from a
   * list captured when the menu opened. `lane` is the section's group key,
   * which for every section that has a menu is also its lane — `""` for the
   * ungrouped section, a lane name for a real one.
   */
  | { kind: "move-lane-worktrees"; lane: string }
  | { kind: "trash-lane-worktrees"; lane: string }
  | { kind: "settings" }
  /** Asked once, just before a Claude pane first starts — `ide/claudeModOffer.ts`. */
  | { kind: "claude-mod-offer" }
  | { kind: "shortcuts" }
  | { kind: "remove-repo"; repo: Repo }
  /** Veld's own database: what is wrong with it, and putting a backup back. */
  | { kind: "db-health" }
  | { kind: "search" }
  /**
   * Values this machine owes the project. `retry` re-fires the start that
   * was held back, so answering and starting is one flow rather than two.
   */
  | { kind: "config-vars"; project: string; retry?: () => void };

/** Just the discriminant of [`DialogState`]. */
export type DialogKind = DialogState["kind"];

function AppInner(props: {
  theme: string;
  themePref: string;
  onCycleTheme: () => void;
  /** Set the theme outright. The overflow menu names all three values, where the
   *  cycle only ever stepped through them. */
  onSetTheme: (value: string) => void;
}) {
  const { theme, themePref, onCycleTheme, onSetTheme } = props;

  // Daemon-owned preferences, shared with every other window and with a plain
  // browser tab against the same daemon. `settings` is null until the first read
  // of either the local mirror or the daemon resolves.
  const {
    settings,
    save: saveSettings,
    saving: savingSettings,
    error: settingsError,
  } = useSettings();

  // The Electron menu's ⌘, and the "opened for settings" boot flag.
  //
  // Both exist because a menu accelerator is the only binding that survives a
  // focused `WebContentsView` swallowing every keystroke; the page's own handler
  // covers a browser tab, where there is no menu.
  useEffect(() => {
    if (openSettingsOnBoot) setDialog({ kind: "settings" });
    return desktopApp?.onOpenSettings(() => setDialog({ kind: "settings" }));
  }, []);

  // Publish terminal preferences to the xterm layer. xterm cannot inherit CSS
  // variables or read the settings document, so this is the only path by which a
  // font or cursor change reaches a live shell — and it re-fits every session,
  // including hidden ones, which keep running and would otherwise render at the
  // old metrics until you next looked at them.
  useEffect(() => {
    if (!settings) return;
    applyTerminalPrefs(terminalPrefs(settings));
    setBellSuppressed(focusSuppresses(focusPrefs(settings), FOCUS_SUPPRESS_BELL));
  }, [settings]);

  // Tell the Electron shell to re-read the keys only its main process can act on:
  // `desktop.menuBarIcon` (only the main process can create or destroy a `Tray`)
  // and `desktop.updateFrequency` (the update schedule lives there too).
  //
  // A nudge, not the value: see `settingsChanged` in `shell.ts`. It is about
  // latency alone — the shell re-reads on its own schedule either way, so without
  // this a change in the settings dialog sits there doing nothing. For the tray
  // that is a ten-second tick; for the update tier it is the check interval,
  // which on the quietest tier is twelve hours, so the nudge matters more there.
  // A no-op in a browser tab and against an older shell.
  //
  // Keyed on those keys' **values**, not on the document's identity, the same
  // narrowing `filePolicyKey` below makes and for a sharper reason: `useSettings`
  // re-reads on every window `focus` and calls `setSettings` with a fresh object
  // even when the document is byte-identical, so a dependency on `settings` sent
  // the shell a fetch (and a whole tray-menu rebuild) every time somebody clicked
  // between two Veld windows — once per open window, forever.
  //
  // A string join rather than an array in the dependency list: a fresh array
  // every render is a fresh dependency every render, which is the bug this
  // narrowing exists to avoid.
  //
  // **Adding a third shell-read setting means editing this line and
  // `desktop/src/main.js`'s handler.** Nothing checks that, and the cost is not
  // symmetric: the tray has an independent ten-second tick to fall back on, so a
  // missed key there is latency, while the update schedule's own interval is up
  // to twelve hours — which is the exact bug this nudge was extended to fix.
  const desktopShellPrefs = `${settings?.["desktop.menuBarIcon"]}\u0000${settings?.["desktop.updateFrequency"]}\u0000${settings?.["desktop.dockBadge"]}`;
  useEffect(() => {
    // Nothing read yet — a daemon older than both keys, or the first paint.
    // Nothing to tell the shell either way, and it converges on its own schedule
    // regardless. `String(undefined)` is what a missing key renders as above.
    if (desktopShellPrefs === "undefined\u0000undefined\u0000undefined") return;
    void desktopApp?.settingsChanged?.();
  }, [desktopShellPrefs]);

  // How much run history the pickers offer. Read here and applied to the polled
  // payload once (see `pruneRunHistory`), so every surface that renders history
  // agrees without each one filtering for itself.
  const historyDays = runHistoryDays(settings ?? {});

  // Whether an inapplicable top-bar action is hidden rather than shown greyed.
  // Read here and threaded to the bar — see shared/settings.ts.
  const hideDisabled = hideDisabledActions(settings ?? {});

  // Which quick switches a browser pane's chrome shows. Read here and threaded,
  // rather than each pane calling `useSettings` — that would be a fetch and a
  // focus listener per pane for one document the app already holds.
  const quickSwitches = quickSwitchPrefs(settings ?? {});

  // Where a pane's address bar sends words that are not an address, `""` for
  // nowhere. Threaded for the same reason as the switches above — one document the
  // app already holds — and read by both a pane's chrome and the new-pane chooser,
  // which only needs to know whether searching is possible at all.
  const searchTemplate = searchUrl(settings ?? {});

  // Whether a pane opened on a local file watches it. Threaded for the same reason
  // as the two above.
  const watchFilesByDefault = filesWatchByDefault(settings ?? {});
  // Whether a file pane wraps long lines — read here and written back by the pane's
  // own toggle, so it holds for the next file and the next window.
  const wrapFileLines = filesWrapLines(settings ?? {});
  // Whether it shows deleted lines as diff rows — the same round trip as wrapping.
  const showFileDeletions = filesShowDeletions(settings ?? {});
  // …and whether that diff is side by side. Same round trip again.
  const splitFileDiff = filesSplitDiff(settings ?? {});

  // Which zone the logs views spell a line's timestamp in. Read here and threaded for
  // the same reason as the two above, and it is the same key `veld orchestrator logs` reads — so the
  // two agree on the *policy*.
  //
  // They do not necessarily agree on the zone, and it would be wrong to claim they do:
  // "local" is resolved twice and independently — `chrono::Local` from the CLI
  // process's environment, this side from the browser. An empty `TZ` makes chrono
  // answer UTC while the browser stays on the machine's zone, and a browser on another
  // host is simply somewhere else. "Local" means *each reader's own clock*, which is
  // the intent — not a promise that two readers share one.
  //
  // A Veld terminal pane is NOT one of those cases: the holder spawns `$SHELL -l` on a
  // tty, so it reads the same startup files a real terminal does. That is the same
  // reason it is the documented exception to AGENTS.md's daemon-`PATH` rule.
  const logsTz = logsTimeZone(settings ?? {});

  // Which of this worktree's config-declared panes the daemon holds a session
  // token for, so a restored pane can offer "Resume" rather than only "Start".
  //
  // **The answer carries the question.** A config pane decides whether to
  // auto-resume at the moment it first mounts, and that mount happens in the
  // same commit that starts this fetch — child effects run before parent ones,
  // so the data is never there yet. A bare `Set` made every restored pane read
  // "nothing to resume", which killed `auto_resume` outright; a *nullable* `Set`
  // fixed the first render but not a worktree switch, where the previous
  // worktree's set is still non-null and reads as an answer. No effect can fix
  // that, because an effect cannot un-render the commit that already mounted
  // the child.
  //
  // So the worktree id travels *with* the set, and `paneAnswerFor` compares it
  // to the worktree being rendered. Nothing clears this on a switch — a stale
  // answer is indistinguishable from no answer by *value*, at render time, with
  // nothing to sequence. Do not "tidy" that back into an effect that resets it:
  // that was the version this replaced, and it cannot work.
  //
  // Fetched once per worktree rather than polled: it only decides what a pane
  // does as it comes into being, and a pane that launches while the window is
  // open records that itself (see `launched` in `terminalHost`).
  const [paneSessions, setPaneSessions] = useState<{
    worktreeId: number;
    resumable: Set<string>;
  } | null>(null);

  // View mode: worktree cockpit ("ide") vs runs management ("runs").
  // Defaults by serving path (the app will also own `/` at v1 parity);
  // `?view=` overrides and persists across navigation.
  const [mode, setModeState] = useState<string>(() => {
    const q = new URLSearchParams(window.location.search).get("view");
    if (q === "runs" || q === "ide") return q;
    return window.location.pathname.endsWith("/ide") ? "ide" : "runs";
  });
  const setMode = (m: string) => {
    setModeState(m);
    const p = new URLSearchParams(window.location.search);
    p.set("view", m);
    window.history.replaceState(null, "", `?${p.toString()}`);
  };

  // ---- polled server state ------------------------------------------------
  const [repoList, setRepoList] = useState<RepoList | null>(null);
  const [envs, setEnvs] = useState<EnvironmentList | null>(null);
  const [shares, setShares] = useState<SharesList | null>(null);
  /** Whether the last `/api/shares` read failed — see `refresh`. */
  const [sharesStale, setSharesStale] = useState(false);
  const [stats, setStats] = useState<StatsResponse | null>(null);
  const [offline, setOffline] = useState(false);
  /** Health of veld's *own* database. `null` until the first answer. */
  const [dbHealth, setDbHealth] = useState<DbHealth | null>(null);
  // Runs mode does its own polling on its own cadence, so the diagnostics reads
  // below are fetched only while IDE mode is the one on screen.
  const wantRunState = mode === "ide";

  // Known, accepted: refreshes are not sequenced against mutations in general.
  // A poll issued before a rename or emoji change but resolving after it writes
  // the pre-mutation payload back, so the change can visibly revert for up to
  // one poll before settling.
  //
  // The rail's drops are the exception, because they paint their result before
  // the write is answered (`optimisticRepos`) and a revert there reads as the
  // row jumping back to where it was picked up. Three rules close that for them:
  // every refresh takes a ticket (`repoTicket`) and only the newest one to
  // *start* may write the repo list (`repoApplied`); while a drop's write is in
  // flight its patch is replayed over whatever a poll brings back
  // (`repoPatches`); and once the write is
  // answered, every refresh issued before that moment is fenced out
  // (`repoFence`), because it may carry the pre-drop list.
  //
  // A fenced refresh asks again rather than returning. Callers `await
  // refresh()` and then act on the list — the import dialog selects the project
  // it just added — so it must not resolve until a list at least as new as the
  // call is on screen. One that lost to a newer applied list has that already.
  const repoTicket = useRef(0);
  const repoApplied = useRef(0);
  const repoFence = useRef(0);
  // The tail of the drops' write queue — see `optimisticRepos`.
  const repoWrites = useRef<Promise<void>>(Promise.resolve());
  const repoPatches = useRef<Array<(list: RepoList) => RepoList>>([]);
  // `historyDays` is a dependency: a change to the horizon must reach the next poll,
  // and re-creating `refresh` is what restarts the interval effect below with it.
  const refresh = useCallback(async () => {
    // Shares and stats ride the same tick, but they are `allSettled` and must not
    // decide the offline banner: the view is built on repos + environments, while
    // a hiccup on either of these two keeps the last known values (the same rule
    // runs mode follows for stats). Issued before the await below so all four
    // requests are in flight together.
    const extras = wantRunState
      ? Promise.allSettled([api.shares(), api.stats()])
      : null;
    // Rides the same tick, `allSettled`-style for the same reason shares and
    // stats do: this must never decide the offline banner, and an older daemon
    // with no such endpoint must leave the rest of the poll intact rather than
    // reading as "the daemon is gone". A rejection keeps the previous value —
    // `null` on a daemon that has never answered, which `noticeFor` treats as
    // "nothing to say".
    const healthRequest = api.dbHealth();
    try {
      // refreshRepos (not the plain GET): reconciles worktree rows with git
      // so out-of-app `git worktree add/remove` appears on the next poll.
      for (;;) {
        const ticket = ++repoTicket.current;
        const [repos, environments] = await Promise.all([
          api.refreshRepos(),
          api.environments(),
        ]);
        const verdict = repoFetchVerdict(
          ticket,
          repoApplied.current,
          repoFence.current,
        );
        if (verdict === "refetch") continue;
        if (verdict === "apply") {
          repoApplied.current = ticket;
          // Patches first, then compare: a queued local patch that changes the
          // list must not be mistaken for "the daemon said nothing new".
          const patched = repoPatches.current.reduce((list, patch) => patch(list), repos);
          setRepoList((cur) => keepIfEqual(cur, patched));
        }
        // Compare the pruned value: the cut-off moves with the clock, so the raw
        // response can be unchanged while what is stored is not (and vice versa).
        const pruned = pruneRunHistory(environments, historyDays, new Date());
        setEnvs((cur) => keepIfEqual(cur, pruned));
        break;
      }
      setOffline(false);
    } catch {
      setOffline(true);
    }
    try {
      const health = await healthRequest;
      setDbHealth((cur) => keepIfEqual(cur, health));
    } catch {
      // Deliberately silent. The offline notice already covers a daemon that is
      // not answering at all, and a daemon too old for this endpoint is not a
      // fault to report.
    }
    if (!extras) return;
    const [sharesResult, statsResult] = await extras;
    if (sharesResult.status === "fulfilled") {
      const next = sharesResult.value;
      setShares((cur) => keepIfEqual(cur, next));
    }
    // Tracked, unlike stats: shares drive a *control* surface, and a panel that
    // says "nothing shared" from a read that never landed invites the user to
    // start a second share of a run that already has one.
    setSharesStale(sharesResult.status !== "fulfilled");
    if (statsResult.status === "fulfilled") {
      const next = statsResult.value;
      setStats((cur) => keepIfEqual(cur, next));
    }
  }, [wantRunState, historyDays]);

  // Tick counter, bumped per poll. Effects that must re-evaluate on a
  // schedule (not only when the payload changes) depend on it — a failed
  // refresh leaves `envs`/`repoList` at the same identity.
  //
  // A hidden window polls once a minute instead of every five seconds (see
  // `shared/pollCadence`): this poll is what kicks the daemon's `git status`
  // sweep, and a minimised window keeping that running was a core's worth of
  // kernel time on a large repo (#400). Showing the window again catches up at
  // once rather than at the next tick.
  const [poll, setPoll] = useState(0);
  useEffect(() => {
    // `performance.now`, not `Date.now`: a wall clock stepped backwards while the
    // window is hidden would otherwise hold every hidden poll off until it caught
    // up again, the database-fault banner included.
    let last = performance.now();
    const run = () => {
      last = performance.now();
      setPoll((n) => n + 1);
      void refresh();
    };
    void refresh();
    const t = window.setInterval(() => {
      if (pollDue(document.hidden, performance.now() - last)) run();
    }, POLL_MS);
    const onVisible = () => {
      if (!document.hidden && pollOnShow(performance.now() - last)) run();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.clearInterval(t);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [refresh]);

  /**
   * Paint `patch` now, run `write`, then refresh — a rail drop's whole life.
   *
   * The patch lands in the same commit as the drag ending, so the row is where it
   * was released rather than back where it started for however long the writes
   * and the refresh after them take. It must be idempotent: it is replayed over
   * any poll that lands while `write` is running, which may already include it.
   *
   * On the way out every refresh already in flight is fenced out (`repoFence`).
   * Those were issued before the write was answered, so any of them can carry the
   * pre-drop list, and with the patch no longer replayed that would be a visible
   * jump back — once, a moment before the refresh below corrects it. A failed
   * write needs nothing special: the refresh is the daemon's truth, and it
   * replaces the patch like any other answer.
   *
   * Writes run one at a time, in drop order. A second drop is computed from the
   * first one's painted list and sends a full order that already includes it —
   * but the first one's own order does not include the second, so if it reached
   * the daemon last it would undo a drop the rail had already shown as done.
   */
  const optimisticRepos = async (
    patch: (list: RepoList) => RepoList,
    write: () => Promise<void>,
  ) => {
    repoPatches.current = [...repoPatches.current, patch];
    setRepoList((cur) => cur && patch(cur));
    const queued = repoWrites.current.then(write);
    repoWrites.current = queued.catch(() => {});
    try {
      await queued;
    } finally {
      repoPatches.current = repoPatches.current.filter((p) => p !== patch);
      repoFence.current = repoTicket.current;
      await refresh();
    }
  };

  /** A patch for [`optimisticRepos`] that rewrites one project and no other. */
  const patchRepo =
    (root: string, fn: (repo: Repo) => Repo) =>
    (list: RepoList): RepoList => ({
      ...list,
      repos: list.repos.map((r) => (r.root === root ? fn(r) : r)),
    });

  // ---- selection ----------------------------------------------------------
  const {
    repo: activeRepoRoot,
    wt: activeWtKey,
    setRepo: setActiveRepoRoot,
    setWt: setActiveWtKey,
  } = useUrlSelection();

  const repos = useMemo(() => repoList?.repos ?? [], [repoList]);
  const repo: Repo | null =
    repos.find((r) => r.root === activeRepoRoot) ?? repos[0] ?? null;
  // Feature promotions, Veld's and the selected project's. Suppressed while the
  // first-run screen is up (or before the first fetch has said whether it will
  // be): a panel thrown over the screen that is trying to get somebody started is
  // the wrong moment, and `repoList === null` is the pre-data state, not "no
  // projects".
  //
  // The *selected* project only, not every imported one. The stored state row
  // grows monotonically and the daemon cannot prune an id it does not understand,
  // so "everything the user has a repo for" is a row that only gets bigger — and
  // the selected project is the one whose news the reader has any context for.
  const promotions = usePromotions({
    suppressAuto: repoList === null || repos.length === 0,
    project:
      repo && {
        root: repo.root,
        name: repo.name,
        created_at: repo.created_at,
        news: repo.news,
      },
    // `settings` itself, not `settings ?? {}`. Every other reader here can take the
    // fallback for one frame and reflow; this one cannot. `showProjectNews`
    // defaults to *true*, so a reader who switched project news off would — on a
    // first load in this browser profile, where there is no localStorage mirror —
    // get their project's cards auto-opened before their answer arrived, and *Got
    // it!* then writes read rows for cards they opted out of. Arriving settings
    // cannot re-close a latched dialog. `null` means "not known yet", and
    // `usePromotions` builds no project cards until it is.
    settings,
  });
  /**
   * New worktrees this window is still waiting on — see
   * `ide/creatingWorktrees.ts` for why the dialog no longer waits with them.
   * State, because the rail draws a row for each.
   */
  const [creating, setCreating] = useState<CreatingWorktree[]>([]);
  /**
   * The project's worktrees **less the ones still being made** (`hideCreating`).
   * Filtered here rather than in the rail so that nothing in the window can
   * reach a checkout whose hook or outfit has not run: the rail, ⌘K and the
   * keyboard's up/down all read this list, and ⌘K filters the other projects'
   * lists the same way. Each in-flight create has its own
   * row and view instead.
   */
  const worktrees = useMemo(
    () => hideCreating(repo?.worktrees ?? [], creating),
    [repo, creating],
  );
  // Mirrored, like `layoutsRef` below, so an effect can read the current list
  // without being *keyed* on it: this list is replaced on every 5s poll, and the
  // claim effect that reads it must not re-run on that cadence. Assigned during
  // render rather than in an effect, for the reason given there.
  const worktreesRef = useRef(worktrees);
  worktreesRef.current = worktrees;
  // Two views of one list, and the split is load-bearing. `laneRows` is what the
  // daemon sent: the repo's groups *plus* the reserved row recording where the
  // ungrouped section sits in the order (`UNGROUPED_LANE`). Only ordering wants
  // that row, so only the three ordering call sites take `laneRows`; every
  // surface that lists "the groups that exist" takes `lanes` and cannot
  // accidentally offer a group whose label is an invisible control character.
  const laneRows = useMemo(() => asLaneRows(repo?.lanes ?? []), [repo]);
  const lanes = useMemo(() => realLanes(laneRows), [laneRows]);
  // The fallbacks skip pending removals: when the worktree you were looking at is
  // being deleted, the app has to land somewhere that still exists rather than
  // opening panes on a vanishing directory. And unadopted discoveries, which are
  // not opened until they are adopted — a remembered `?wt=` or a reopened path
  // can name one, since an agent re-creating a checkout gets a fresh row.
  const selectable = useMemo(
    () => worktrees.filter((w) => !w.trashed_at && !isDiscovered(w)),
    [worktrees],
  );
  const worktree: Worktree | null =
    selectable.find((w) => String(w.id) === activeWtKey) ??
    selectable.find((w) => w.is_main) ??
    selectable[0] ??
    null;


  // ---- The worktree's recently-edited files -------------------------------
  //
  // Fetched here and threaded, like the quick switches and the search template: the
  // list feeds a pane's address bar, a blank pane's start page and the new-pane
  // chooser, and a fetch per surface would be three scans of the same worktree.
  // **Carried with the worktree it is about, never as a bare list.** A bare list
  // plus a refetch effect renders the *previous* worktree's files for the frame
  // between the switch and the response — which is exactly what happened: selecting
  // another worktree showed the one before it. An effect cannot fix that, because an
  // effect runs after the commit and that frame has already been painted; the
  // staleness has to be a property of the value. Same shape, and the same reason, as
  // `paneSessions` below.
  const [filesFor, setFilesFor] = useState<{
    worktreeId: number;
    files: ViewableFile[];
    /** The daemon's own answer about whether it can serve files at all. */
    serving: boolean;
    /** The `<origin>/<grant>/` prefix this worktree's file URLs are under, or null
     *  when the daemon cannot serve files. A pane needs it to recognise the file it
     *  is showing — see `filePathIn`. */
    root: string | null;
  } | null>(null);
  // Which settings the scan's answer depends on, as a stable string. A dependency on
  // the settings *document* would refetch on every unrelated preference write; a
  // dependency on nothing would leave the list stale after somebody switches plain
  // text on and goes looking for the README they just enabled.
  const filePolicyKey = JSON.stringify([
    settings?.["files.viewWebPages"],
    settings?.["files.viewImages"],
    settings?.["files.viewPdfs"],
    settings?.["files.viewPlainText"],
    settings?.["files.viewPatterns"],
  ]);
  useEffect(() => {
    const id = worktree?.id ?? null;
    if (id === null) {
      setFilesFor(null);
      return;
    }
    let live = true;
    const load = () => {
      api
        .viewableFiles(id)
        .then((res) => {
          // Stamped with the worktree it is about, so a response that arrives after
          // the selection moved on is ignored by the render rather than shown.
          if (live)
            setFilesFor({
              worktreeId: id,
              files: res.files,
              serving: res.ready,
              root: res.root,
            });
        })
        // An empty list for *this* worktree, silently. The surfaces that show it
        // have their own empty hint, and a toast for a list nobody asked for is
        // noise. Still stamped: a failure is an answer, and leaving the previous
        // worktree's answer in place is the bug this whole shape prevents.
        .catch(() => {
          // `serving: true` on a failed request, deliberately: the daemon never
          // answered, so "veld cannot serve files" would be a claim about something
          // this client did not learn. An unreachable daemon has louder surfaces.
          //
          // The root this worktree already answered is kept for the same reason, and
          // it matters more: it is what a file pane watches by, and dropping it stops
          // the reload loop until a later poll succeeds — which, with polling skipped
          // while the document is hidden, can be a long time with nothing on screen
          // saying so. Best-effort, and only that: the id compared here is the row's,
          // and row ids are reused when a worktree is deleted and another created
          // (`db/kv.rs`), while the grant is keyed on the worktree's *path*. The
          // window needs a delete of the selected worktree, and `file-stat` confines
          // every path to the row's own worktree server-side, so the worst outcome is
          // a 404 until the next poll answers.
          if (live)
            setFilesFor((prev) => ({
              worktreeId: id,
              files: [],
              serving: true,
              root: prev?.worktreeId === id ? prev.root : null,
            }));
        });
    };
    load();
    // Three triggers, because an agent writes files while nobody is clicking
    // anything and a list that only refreshes on interaction is a list that is
    // wrong exactly when it matters.
    //
    // Coming back to the window is the cheapest one — it is usually the moment an
    // agent has just finished. The interval covers the case that motivated the
    // feature: sitting in the IDE, watching a terminal, while files appear beside
    // it. Twenty seconds because the scan is bounded and cheap (a pruned walk of
    // this repo measures ~14ms) and because the list is "what did I just make" —
    // being up to twenty seconds stale is invisible, and polling faster buys
    // nothing a person would notice.
    //
    // Skipped entirely while the document is hidden: a background tab or a
    // minimised window scanning a worktree every twenty seconds is pure waste, and
    // `focus` re-runs it the instant anyone looks again.
    const tick = () => {
      if (!document.hidden) load();
    };
    window.addEventListener("focus", load);
    const timer = window.setInterval(tick, VIEWABLE_FILES_POLL_MS);
    return () => {
      live = false;
      window.removeEventListener("focus", load);
      window.clearInterval(timer);
    };
  }, [worktree?.id, filePolicyKey]);

  // Read during render, compared against the worktree being rendered. A list that
  // is about another worktree is **not** data — it is "not answered yet", which is
  // why the surfaces get a loading flag rather than an empty list they would render
  // as "no files here".
  const filesReady = filesFor !== null && filesFor.worktreeId === worktree?.id;
  const viewableFiles = filesReady ? filesFor.files : [];
  const viewableFilesLoading = worktree !== null && !filesReady;
  // Assumed available until the daemon says otherwise, so a list that is merely still
  // loading never accuses the helper of being down.
  const viewableFilesServing = filesReady ? filesFor.serving : true;
  // Null until this worktree's list has answered, which is the honest state: a pane
  // showing a file is simply not watching it for the first moment after a restore,
  // and the poll starts as soon as the root arrives. Not carried over from the
  // previous worktree — a grant is per worktree, and the wrong one would make a
  // pane's URL look like an ordinary web page.
  const viewableFilesRoot = filesReady ? filesFor.root : null;

  // Refetched when the selection changes, and cleared first so a pane in the
  // new worktree can never be judged against the previous one's tokens — that
  // would offer a resume for somebody else's conversation.
  const worktreeId = worktree?.id ?? null;
  useEffect(() => {
    if (worktreeId === null) return;
    let live = true;
    api
      .paneSessions(worktreeId)
      .then((res) => {
        if (live) {
          setPaneSessions({
            worktreeId,
            resumable: new Set(res.resumable.map((r) => r.session_id)),
          });
        }
      })
      // A pane that cannot be shown as resumable still starts fresh, which is
      // the safe direction: the alternative is offering a resume we could not
      // confirm. It must still resolve to an *answer*, though — leaving it
      // absent would hold every config pane unmounted forever. Not worth a toast.
      .catch(() => {
        if (live) setPaneSessions({ worktreeId, resumable: new Set() });
      });
    return () => {
      live = false;
    };
  }, [worktreeId]);

  // A config pane that exits cleanly closes itself, and the host is what tells
  // us — not the pane's own component, which is only mounted while its tab is
  // the *active* one. A background tab's session keeps running and keeps
  // receiving frames, so deciding in the renderer deferred the close until the
  // user next clicked that tab, which reads as the click having closed it.
  //
  // Keyed by worktree because a session outlives the selection: the pane that
  // exited may belong to a worktree this window is no longer showing.
  useEffect(() => {
    setPaneCloseHandler((tabId, wtId) => {
      setLayouts((prev) => {
        const current = prev[wtId];
        if (!current) return prev;
        const next = closeTab(current, tabId);
        return next === current ? prev : { ...prev, [wtId]: next };
      });
    });
    return () => setPaneCloseHandler(null);
  }, []);

  /**
   * Worktrees another client is showing, and **which** client each one is in.
   *
   * Only for the rail's benefit — the shell is the authority on who may show
   * what, and `selectWorktree` still asks it. Rendering this is what stops the
   * ownership model reading as a bug: without it, a row simply refuses to open
   * and some other window jumps forward with no stated connection between the
   * two.
   *
   * A map rather than a set of ids, because "somewhere else" and "in Veld
   * Desktop" are different things to be told: the daemon already sends the
   * holder's kind and label with every row (it decides `focus` on the kind), and
   * throwing them away here left the rail with one greyed row and one tooltip
   * for a browser tab and a desktop window alike.
   */
  const [elsewhere, setElsewhere] = useState<Map<number, ClientInfo>>(new Map());

  /**
   * Whether to tell the user the control socket is not up.
   *
   * Reported on a delay rather than on the first drop — see
   * [`CHANNEL_DOWN_NOTICE_MS`] — so a reconnect is silent and a refusal is not.
   * The timer is the flag's only writer towards `true`, which is what keeps a
   * reconnect storm from re-arming it repeatedly.
   */
  const [channelDown, setChannelDown] = useState(false);
  const channelTimer = useRef<number | null>(null);
  const noteChannelDown = () => {
    // Already counting down: the retry that just failed is the same outage, and
    // restarting the timer on every attempt would push the notice past the
    // backoff for as long as the daemon keeps refusing.
    if (channelTimer.current !== null) return;
    channelTimer.current = window.setTimeout(() => {
      channelTimer.current = null;
      setChannelDown(true);
    }, CHANNEL_DOWN_NOTICE_MS);
  };
  const noteChannelUp = () => {
    if (channelTimer.current !== null) {
      clearTimeout(channelTimer.current);
      channelTimer.current = null;
    }
    setChannelDown(false);
  };

  /**
   * Open this client's control socket and keep it open for the life of the page.
   *
   * Deliberately not torn down on a dependency change: the socket **is** this
   * client's membership of the daemon's claim registry, so a lifecycle tied to
   * anything that re-renders would release every claim the page holds. It is
   * closed by the page going away, which is exactly the event a claim should not
   * survive.
   *
   * A detached window has no part in the **arbitration**: its tabs were
   * transferred out of a worktree its origin owns, so it is a satellite of that
   * claim rather than a claimant. It does open a socket, though, and the
   * distinction matters — see the branch below.
   */
  useEffect(() => {
    // **A detached window connects, and claims nothing.** It used to return here
    // instead, and that quietly excluded the one thing this socket now does for
    // every client: `channel.keep` is what stops the daemon collecting a shell
    // whose socket dropped (a slept laptop, a `veld self update`) while its window is
    // still open. A detached window's tabs are named by no other client's layout
    // — they left the origin's in the same step the window was seeded — so
    // staying silent here meant the fix reached every window *except* the one
    // holding a pane somebody deliberately pulled out to watch.
    //
    // Handlers, not a second `start`: it must never be granted a worktree, and
    // `onReady` re-acquiring one is exactly how it would be. No handler here
    // sends anything (focus only raises the window), so the only frames it ever
    // sends are `hello` and `keep`.
    if (chromeless) {
      // `relayInboxEvents: false` restores exactly what a detached window did
      // before it had a socket at all. The daemon relays an agent hook to every
      // connected client and this window renders no rail and shows no worktree,
      // so filing them would put a second native banner on screen — from a window
      // whose whole content is one pane it was handed — for an event somewhere
      // else. Its own panes still speak for themselves through `terminalHost`,
      // which is the channel it has always used.
      channel.start(clientKind(), clientLabel(), {
        onClaims: () => {},
        // Never asked: a yield goes to a client the daemon recorded as holding
        // the worktree, and this one neither claims nor reports `holds`.
        onYield: (_worktreeId, ack) => ack(),
        // A session link whose terminal lives in this window (`push_reveal`): the
        // one request that names a detached window, and all it asks is a raise.
        onFocus: () => {
          void desktopWindow?.focusSelf?.().catch(() => {});
        },
        onLayoutChanged: () => {},
        // The one handler with work to do, and the same work it does in a main
        // window: the daemon answering again is the evidence a terminal whose
        // retry budget is spent has been waiting for. A detached window is
        // usually *the* window with a long-running thing in it.
        onReady: () => retryStalledTerminals(),
        onClosed: () => {},
      }, { relayInboxEvents: false });
      return;
    }
    // Before anything else touches a layout: whichever client still holds the
    // old browser store is the only one that can move it, and the first client
    // to open a worktree creates its row.
    void adoptLegacyLayouts();
    channel.start(clientKind(), clientLabel(), {
      // `mine` is the daemon's per-recipient answer, so the rail never needs to
      // know any client's identity to work out which rows are not its own.
      onClaims: (claims) => {
        setElsewhere(
          new Map(claims.filter((c) => !c.mine).map((c) => [c.worktree_id, c.client])),
        );
      },
      onYield: (worktreeId, ack) => onYield.current(worktreeId, ack),
      onFocus: () => {
        // An Electron window raises itself through its shell. A browser tab
        // **cannot** — `window.focus()` without a user gesture is ignored — so it
        // marks itself instead of pretending, and the client that asked was told
        // the holder is a browser and said so (see `holderNotice`).
        if (desktopWindow?.focusSelf) {
          void desktopWindow.focusSelf().catch(() => {});
          return;
        }
        flashAttention();
      },
      onLayoutChanged: (worktreeId) => {
        // Only for a worktree this client is showing. Anything else is a
        // notification about panes it does not have mounted, and re-reading it
        // would put a layout into state that nothing is attached to.
        if (layoutsRef.current[worktreeId]) void refreshLayout(worktreeId);
      },
      /**
       * **Ask for the worktree back on every connect.**
       *
       * A claim lives on the socket, so a socket that went away took this
       * client's claims with it — including across a daemon restart, where the
       * PTY holder processes keep the shells alive and two clients can each be
       * showing a worktree with nothing arbitrating between them. Re-claiming is
       * what resolves that, and it is why a reconnect is not a no-op.
       *
       * `sameEpoch` is deliberately *not* used to reset the layout store's
       * cached versions. Those describe rows in a database that outlives the
       * daemon, and clearing them made the next save present version 0, lose the
       * check against a row still at N, and adopt the pre-restart document —
       * silently reverting whatever the user had just done, and unmounting (and
       * hanging up) any terminal they had opened in the meantime.
       */
      onReady: (sameEpoch) => {
        noteChannelUp();
        // The daemon is answering again, which is the evidence a terminal whose
        // retry budget is spent has been waiting for. `veld self update` restarts the
        // daemon while pages stay open and takes longer than the eleven seconds
        // that budget covers, so without this the panes come back as dead
        // rectangles over live shells and every one of them needs a click.
        retryStalledTerminals();
        // What to ask for. The worktree this client holds, first. Otherwise the
        // selection — but only when asking again cannot take a worktree off
        // somebody: either this client was never granted anything (the boot
        // claim ran before the socket was up), or the daemon **restarted**, in
        // which case its registry is empty and nobody holds anything. Without
        // the second case a window that had yielded sat empty for good: the boot
        // effect is keyed on a selection that has not changed, and nothing else
        // re-acquires.
        const mayAskAgain = !grantedRef.current || !sameEpoch;
        const wanted = shownRef.current ?? (mayAskAgain ? selectedRef.current : null);
        const target = worktreesRef.current.find((w) => w.id === wanted);
        // Gone from the list between the disconnect and now — a `git worktree
        // remove` in a terminal, say. Nothing to ask for.
        if (!target) return;
        void acquireRef.current(target);
      },
      onClosed: () => {
        // Nobody's claims are knowable now, and rendering the last table would
        // grey out rows whose holders may already be gone.
        setElsewhere(new Map());
        // "Every worktree is open somewhere else" is a claim about a table this
        // client can no longer read, so it must not stay on screen — with the
        // socket down it is indistinguishable from "the arbitration is gone",
        // which the banner below says truthfully.
        setClaimBlocked(false);
        // **Say so on screen.** A page whose channel cannot come up still loads,
        // still polls, and still renders a rail — it simply has no arbitration,
        // so worktrees do not open and terminals do not attach. The only report
        // was a `WebSocket connection failed` in the devtools console, whose
        // status a browser will not show; a dashboard served over plaintext
        // spent a whole session like that. See `channelDown`.
        noteChannelDown();
      },
    });
  }, [chromeless]);

  /**
   * Write anything still sitting in the layout store's debounce before the page
   * goes.
   *
   * `pagehide` rather than `beforeunload`: it fires for a bfcache eviction and on
   * mobile Safari, where `beforeunload` does not, and the whole window being
   * closed is precisely when the last thing the user did (moved a tab, dragged a
   * split) would otherwise be lost.
   */
  useEffect(() => {
    const flush = () => flushPendingOnUnload();
    window.addEventListener("pagehide", flush);
    return () => window.removeEventListener("pagehide", flush);
  }, []);

  // Adopt layouts this client did not write: a save that lost its version check
  // (the hand-off race) and the daemon's push for a worktree it is showing.
  useEffect(() => {
    onExternalLayoutChange((worktreeId, next) => {
      setLayouts((prev) => {
        if (!prev[worktreeId]) return prev;
        if (!next) {
          const without = { ...prev };
          delete without[worktreeId];
          return without;
        }
        noteExpectedResumes(terminalIds(next));
        return { ...prev, [worktreeId]: next };
      });
    });
  }, []);

  /**
   * The create whose row is open in place of a worktree — its key, or `null`.
   * A row being created opens like any other, on a click: it shows what the
   * create is doing, and when it is done the window moves on to the worktree
   * it became. Create itself leaves this alone — the window stays where it was.
   * Any other selection closes it (`selectWorktree`, `switchToProject`).
   */
  const [openCreate, setOpenCreate] = useState<string | null>(null);
  const openCreateRef = useRef(openCreate);
  openCreateRef.current = openCreate;

  /**
   * Show a worktree — or go to the window that already is.
   *
   * A worktree has one set of panes and one window showing them, so this asks
   * the shell first. When another window has it, the shell focuses that window
   * and this one stays put: the rail row becomes "take me to where this
   * already is" rather than a way to grow a second set of terminals nobody can
   * keep track of. In a plain browser there is no shell to ask and no second
   * window to collide with, so the claim is a no-op.
   */
  /**
   * Select a worktree, and report whether the selection actually landed.
   *
   * The boolean exists for callers that do something *to* the worktree they are
   * switching to — today the rail's attention affordance, which opens a Nodes
   * pane. A claim can be refused, and a refusal that still wrote into that
   * worktree's layout would open a pane in a set of panes another window owns.
   */
  const selectWorktree = async (w: Worktree): Promise<boolean> => {
    // The one gate every route into a worktree passes — the rail, ⌘K, stepping,
    // a restore that selects what it restored. A discovered checkout is opened
    // only once it is adopted.
    if (isDiscovered(w)) return false;
    // Already on screen with a hand-off still waiting: the user put it off with
    // **Not now** and is asking for it again.
    if (w.id === shownId && w.handoff) setHandoffAsk((n) => n + 1);
    // A detached window shows one dock of a worktree its origin owns; it is a
    // satellite of that claim and never makes one of its own.
    if (chromeless) {
      setOpenCreate(null);
      setActiveRepoRoot(w.repo_root);
      setActiveWtKey(String(w.id));
      setShownId(w.id);
      return true;
    }
    // A click owns the outcome from here: cancel whatever acquire is running, so
    // a hunt still waiting on somebody's yield cannot land afterwards and move
    // the window off the row that was just picked.
    acquireGenRef.current++;
    // Counted, not just awaited: the re-acquire effect must not start an acquire
    // while this click's own claim is unanswered. See `claimsInFlight`.
    claimsInFlight.current++;
    let result: ClaimResult;
    try {
      result = await channel.claim(w.id);
    } finally {
      claimsInFlight.current--;
    }
    if (!result.ok) {
      // Without this the click reads as ignored: the row does not open, and
      // either a different window comes forward with nothing tying the two
      // together, or — when the holder is a browser tab — nothing visibly
      // happens at all. The notice is in *this* client, which is where the
      // person is looking.
      if (result.reason === "shown_elsewhere") notifyRedirect(holderNotice(w, result.holder));
      // Nothing to say for `superseded` — a later click owns the outcome — but
      // an unreachable daemon has to be said, or the click reads as ignored.
      else if (result.reason === "offline") {
        notifyRedirect("Not connected to the Veld daemon yet — try that again in a moment");
      }
      // **The click cancelled whatever was running, and then failed.** The bump
      // above is pre-emptive by necessity — a hunt has to stop the moment the
      // user picks something, not when the daemon eventually answers — so a
      // refused click can leave this client having cancelled its own acquire and
      // acquired nothing, with the boot effect keyed on a selection that did not
      // change. Re-arm, unless something was granted in the meantime.
      //
      // **Only when somebody else has it.** `superseded` means a *later* request
      // from this client owns the outcome, so re-arming there starts an acquire
      // whose claim outranks the one still in flight — and that one is then
      // refused as superseded, which the UI deliberately says nothing about. The
      // user's second click would vanish, which is the symptom two earlier
      // rounds of this review already removed once.
      if (result.reason === "shown_elsewhere" && shownRef.current === null && worktreeRef.current) {
        void acquireRef.current(worktreeRef.current);
      }
      return false;
    }
    setOpenCreate(null);
    setActiveRepoRoot(w.repo_root);
    setActiveWtKey(String(w.id));
    // Both, and `grantedRef` is not redundant: it is what stops a reconnect
    // asking for a worktree this client *yielded* (where `shownId` is also
    // null), and a click can be the only grant this client ever gets — it
    // supersedes a boot claim without changing the selection.
    grantedRef.current = true;
    setShownId(w.id);
    return true;
  };

  // Self-heal the URL to the RESOLVED selection: a stale/deep-linked
  // `?repo=`/`?wt=` that doesn't resolve falls back (repos[0] / main) for
  // display, and the URL must advertise what is actually shown — otherwise a
  // copied link carries a dead selection. Skipped until the first list load.
  useEffect(() => {
    if (!repoList) return;
    const p = new URLSearchParams(window.location.search);
    if (repo) p.set("repo", repo.root);
    else p.delete("repo");
    if (worktree) p.set("wt", String(worktree.id));
    else p.delete("wt");
    const query = p.toString();
    const next = query ? `?${query}` : "";
    // Every poll produces fresh repo objects; skip the no-op replaceState.
    if (next === window.location.search) return;
    window.history.replaceState(null, "", next || window.location.pathname);
  }, [repoList, repo, worktree]);

  // Optimistic pending markers while 202'd start/stop/restarts take effect,
  // keyed by worktree AND environment name: the rail can fire actions on several
  // rows at once, and a single global slot would let the second overwrite the
  // first's marker and strand its spinner. The environment half matters for the
  // same reason one directory apart — stopping one run while another starts in
  // the same worktree used to collapse into one slot. Each entry clears when
  // THAT environment's run signature moves off the value it had when the action
  // was fired.
  //
  // Declared **above** the derived run state, not beside its helpers below,
  // because the binding depends on it: a chosen environment that does not exist
  // *yet* is only distinguishable from one that is gone by whether this window has
  // a start in flight against that name.
  const [pending, setPending] = useState<PendingMap>({});

  // ---- derived run state --------------------------------------------------
  const runs = worktree ? runsForWorktree(envs, worktree) : [];
  const [selectedRunName, setSelectedRunName] = useSelectedRun(worktree?.path);
  /**
   * The run every surface in this window is bound to, and whether the stored
   * choice still resolves.
   *
   * One resolution point, used by the top bar, the URL launcher, the diagnostics
   * panes, the resource graphs and the Sharing surface. Before this each of them
   * called `activeRun`/`diagnosticsRun` and got whichever run sorted first, so a
   * second environment in the same directory — a coding agent's, typically — was
   * invisible: no dot, no logs, no way to stop it.
   */
  const pick = pickRun(runs, selectedRunName || null);
  /**
   * A chosen environment this window has just asked for and the daemon has not
   * listed yet.
   *
   * It makes the binding **empty rather than fallen-back**, which is the whole
   * point. `pickRun` falls back so a surface always has something to render, but
   * during a start the selector names the new environment while the fallback is a
   * *different, live* run — so the bar read `dev-2` next to a ■ whose tooltip said
   * `Stop dev`, and clicking it stopped a run the user was not looking at. That is
   * the exact defect this whole change exists to remove, reintroduced in the gap
   * between a click and a poll.
   */
  const awaitingStart =
    pick.missing !== null &&
    worktree !== null &&
    pending[pendingKey(worktree.id, pick.missing)]?.label === "start";
  // The selection as of *this* render, readable from a callback that fires later.
  // A start's failure handler needs to know whether the user has since chosen
  // something else, and its closure captured the value at click time. Same pattern
  // `layoutsRef` uses below, for the same reason.
  const selectedRunRef = useRef(selectedRunName);
  selectedRunRef.current = selectedRunName;
  const run = awaitingStart ? null : pick.run;
  const urls = sortedUrls(run);
  const status = runStatus(run);
  /** The worktree's other environments — what the run selector offers. */
  const siblings = siblingRuns(runs, run?.name);
  /**
   * The worst status among the runs the top bar is NOT showing.
   *
   * The selector's counter carries this, so a hidden run that failed or is stuck
   * recovering colours the control the user is already looking at. Reporting the
   * healthiest sibling instead would hide precisely the case this exists for.
   *
   * **Live siblings only.** An environment whose last run failed keeps
   * `status: "failed"` as history with `live: false`, so counting those made the
   * counter permanently red over a run that ended days ago, with no way to dismiss
   * it but to start that environment again — and the rail, one screen away, made
   * the opposite choice (`worstStatus(liveAll)`). Two surfaces disagreeing about
   * "does anything need attention" is worse than either answer.
   */
  const siblingStatus = worstStatus(liveRuns(siblings));

  // The permission policy every browser pane in this window is answered against.
  //
  // Pushed from here because this is what knows both halves: the rules are the
  // selected worktree's `ide.permissions`, and the trusted origins are the URLs
  // veld itself serves for its run — the only origins a pane may capture its own
  // contents at without asking. Re-sent whenever either changes; a no-op in the browser
  // build, which has no panes to govern.
  const permissionRules = worktree?.ide.permissions ?? [];
  /**
   * Every URL this worktree serves, across ALL its runs — not just the selected
   * one.
   *
   * Scoping this to the selected run would mean switching the run selector
   * silently revokes an already-open browser pane's self-capture permission: the
   * pane keeps rendering, its screenshots stop working, and nothing on screen
   * says why. A pane is worktree-scoped, so the trust set is too. The launcher
   * below still lists only the selected run's URLs — that one is a question about
   * a run, this is a property of the directory.
   */
  //
  // Sorted, and that is not cosmetic: `RunInfo.urls` is a Rust `HashMap`, the one
  // collection on that payload the daemon does not sort, so its JSON key order
  // differs between responses. The joined string below is an effect dependency, so
  // an unsorted list republishes every pane's permission policy on every poll —
  // the exact thing the comment under it says must not happen.
  //
  // Byte order, not `localeCompare`: that returns 0 for canonically-equivalent but
  // *unequal* strings (an NFC and an NFD hostname), and `Array.sort` is stable, so
  // those two would keep the HashMap's arbitrary order and the dependency string
  // would still flip between polls. A total order is the requirement here, not a
  // human-readable one — nothing renders this list.
  const trustedOrigins = runs
    .flatMap((r) => Object.values(r.urls))
    .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  useEffect(() => {
    // The daemon's own origin is in the set because veld's UI is served from it,
    // and a pane pointed at a veld surface is still veld's own page.
    setBrowserPolicy(permissionRules, [...trustedOrigins, window.location.origin]);
    // Serialised rather than compared by reference: both are rebuilt on every
    // poll, so an identity dependency would push the policy several times a
    // second and republish every pane's panel with it.
  }, [JSON.stringify(permissionRules), trustedOrigins.join(" ")]);

  // What the diagnostics panes and the Sharing surface read: the bound run, which
  // may be an ended one — logs, last node states and a share left to stop all
  // outlive the run itself, and "what happened to the one I was watching" is the
  // question right after it dies.
  //
  // `pick.run`, deliberately, not the controls' `run`: only the *controls* need the
  // binding emptied while a start is in flight (they must not act on a run they are
  // not naming). Emptying it here too made an open logs pane and the Sharing dialog
  // claim "start the run and its logs appear here" while a run was live in that very
  // worktree and another was starting. Both panes name the run they are showing, so
  // the fallback is legible rather than misleading.
  const diagRun: RunInfo | null = pick.run;
  const diagRef = worktree && diagRun ? runRef(worktree.path, diagRun) : null;
  // The running run's nodes that declare actions, raised to the top bar
  // (shared/NodeActions.tsx). The new-pane chooser used to embed the same buttons as
  // a fourth group; it does not any more — the top bar carries them permanently, and
  // a chooser nobody could read is not improved by putting the same surface on it
  // twice. Only a *live running* run can act:
  // an ended one's actions would spawn against whatever is current. `nodeRows`
  // already nulls historical actions; gating on `running` closes the live-but-
  // not-running case (a run bound but stopped).
  const actionNodes =
    diagRun && diagRun.status === "running"
      ? nodeRows(diagRun, null).filter((n) => n.actions.length > 0)
      : [];
  const nodeActionProps =
    diagRef && actionNodes.length > 0
      ? {
          run: diagRef,
          nodes: actionNodes,
          onChanged: () => void refresh(),
        }
      : null;
  const diagStats =
    worktree && diagRun
      ? stats?.projects?.[worktree.path]?.[diagRun.name]
      : undefined;
  /** Why a worktree has nothing to show — the one wording for every empty pane. */
  const runEmptyHint = !worktree
    ? "Select a worktree."
    : !worktree.has_veld_config
      ? "This worktree has no veld.json, so there is nothing to run."
      : !repo?.available
        ? "Repository directory not found on disk — showing last known state."
        : "Start the run and its logs, nodes and URLs appear here.";

  // Start configuration (preset or explicit node selections), remembered
  // per worktree. Falls back to a sensible default: first preset, else all
  // nodes at their default variants.
  // Reactive copy for the top bar's StartConfig; the rail's context menu
  // reads the same storage through `resolveStartSelection` instead, since a
  // hook can't be called per row.
  const startKey = startStorageKey(worktree?.path ?? "_");
  const [startRaw, setStartRaw] = usePersisted(startKey, "");
  // The user's *deliberate* choice, if any. `null` on a worktree that has never
  // been started here — the point of the first-user-test change: nothing is
  // pre-selected, and the start button offers the picker instead of guessing.
  const storedStart = worktree
    ? pruneStartSelection(worktree, parseStartSelection(startRaw))
    : null;
  const effectiveStart = worktree
    ? (storedStart ?? defaultStartSelection(worktree))
    : null;
  // Whether the Start-configuration modal is open, and whether Done should start
  // (true when it was opened from the ▶ start button on a selection-less worktree).
  const [startConfigOpen, setStartConfigOpen] = useState(false);
  const startAfterDone = useRef(false);

  // Worktrees this window has asked to delete *permanently* and that have not
  // yet vanished. The daemon reports the true point of no return as
  // `worktree.deleting` only once `git worktree remove` is actually running;
  // for the window the user just confirmed from, the intent matters from the
  // click — a long run teardown can leave the row looking like recoverable
  // trash for up to STOP_TIMEOUT, which is exactly the ambiguity this lane
  // exists to remove. So the confirmed ids ride here too, and rendering treats
  // either source identically (see `isDeleting`). The daemon's flag keeps the
  // state honest across windows and for retention sweeps the UI never fired.
  //
  // **Local, optimistic, pruned on every poll.** The same discipline as
  // `pending` — see the effect below.
  const [deletingIds, setDeletingIds] = useState<Set<number>>(new Set());
  const isDeleting = (w: Worktree) => w.deleting || deletingIds.has(w.id);
  // Every loaded worktree, not just the selected repo's: switching projects
  // mid-action must not look like the worktree vanished, or the marker is
  // dropped and the re-enabled control invites a double fire.
  const allWorktrees = useMemo(
    () => repos.flatMap((r) => r.worktrees),
    [repos],
  );
  /**
   * The same list through a ref, for the notification path.
   *
   * Mirrored during render for the reason `worktreesRef` is, and read by
   * `focusPane` and the inbox's `onEvent` subscriber — both of which must resolve a
   * worktree in **any** project. `worktreesRef` is the selected project's list, and
   * looking an event's worktree up there is what made a notification from another
   * project a no-op on click: the lookup missed, the toast's heading fell back to
   * "Veld", and clicking it did nothing at all.
   */
  const allWorktreesRef = useRef(allWorktrees);
  allWorktreesRef.current = allWorktrees;
  /**
   * Settings, and the writer, through refs for the same reason.
   *
   * The file-path subscriber below is registered once and lives as long as the
   * page, so reading `settings` from its closure would pin it to the document as
   * it was at mount — and the one value it cares about is written *by that very
   * handler*, so a stale read would ask the same question forever.
   */
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  // The writer already has a ref further down this component, mirrored the same
  // way; the subscriber below uses that one rather than declaring a second.
  /** Projects through a ref, so the notification path can name the one an event
   *  came from without being keyed on the 5s poll. */
  const reposRef = useRef(repos);
  reposRef.current = repos;
  /** The selected project's root, likewise — the notification heading names a
   *  project only when the event came from a different one. */
  const activeRepoRootRef = useRef(activeRepoRoot);
  activeRepoRootRef.current = repo?.root ?? activeRepoRoot;
  useEffect(() => {
    setPending((cur) =>
      prunePending(cur, Date.now(), (key) => {
        const parsed = parsePendingKey(key);
        if (!parsed) return null;
        const wt = allWorktrees.find((w) => w.id === parsed.worktreeId);
        return wt
          ? runSignatureFor(runsForWorktree(envs, wt), parsed.runName)
          : null;
      }),
    );
    // `poll` is a dependency so the TTL is re-checked on every tick, not only
    // when the payload changes: a failed refresh leaves `envs` identical, and
    // without this a marker could never expire while the daemon is down.
  }, [envs, allWorktrees, poll]);
  // Prune the optimistic deletion set to what is still a trashed worktree. A
  // successful removal drops the row entirely; a failed one comes back
  // *untrashed* (with `trash_error`) so it rejoins the rail; a restore un-trashes
  // it too. In every case `trashed_at` is empty or the id is gone, so keeping
  // only ids that are still trashed is exactly "still on its way out". Without
  // this the set would grow forever with every row ever confirmed for deletion.
  useEffect(() => {
    setDeletingIds((cur) => {
      if (cur.size === 0) return cur;
      const next = new Set<number>();
      for (const id of cur) {
        const wt = allWorktrees.find((w) => w.id === id);
        if (wt && wt.trashed_at) next.add(id);
      }
      return next.size === cur.size ? cur : next;
    });
  }, [allWorktrees]);
  /**
   * Whether ANY action is in flight on this worktree.
   *
   * The rail row and the ⌘K entries act on one worktree without naming a run, so
   * this is the predicate that gates them; the top bar, which is bound to a
   * specific environment, uses `pendingForRun` instead. Keeping both means the
   * rail cannot double-fire while the top bar still reports per-run state
   * correctly.
   */
  const pendingFor = (w: Worktree | null): PendingAction | null => {
    if (!w) return null;
    for (const [key, marker] of Object.entries(pending)) {
      if (parsePendingKey(key)?.worktreeId === w.id) return marker.label;
    }
    return null;
  };
  const pendingForRun = (
    w: Worktree | null,
    runName: string | undefined,
  ): PendingAction | null =>
    w && runName ? (pending[pendingKey(w.id, runName)]?.label ?? null) : null;

  /** Run actions make sense only for a worktree of an on-disk repo. */
  const canRunWorktreeNow = (w: Worktree) =>
    w.has_veld_config && (repo?.available ?? false);

  // The top-bar node-actions button. `nodeActionProps` being null is a *disabled*
  // state, governed by `ui.hideDisabledActions` like the other inapplicable
  // actions: hidden when the setting is on, shown greyed with a reason when off.
  const nodeActionsDisabled = !nodeActionProps;
  const nodeActionsButton =
    worktree &&
    canRunWorktreeNow(worktree) &&
    !(nodeActionsDisabled && hideDisabled) ? (
      <NodeActionsButton
        disabled={nodeActionsDisabled}
        run={nodeActionProps?.run ?? null}
        nodes={nodeActionProps?.nodes ?? []}
        onChanged={() => void refresh()}
      />
    ) : null;

  /**
   * Whether any of the selected worktree's machine vars has a value answered on
   * this machine, plus a tick to force a re-read after the vars dialog closes.
   *
   * Powers the small badge on the variables button: a project whose vars are
   * already answered reads as settled, and one with a gap (or none at all) does not. A
   * var counts as overridden when its scope is `project` or `worktree` — the two
   * values *this* machine supplied — never `default` (the config's own fallback)
   * or `unset`.
   */
  const [configVarsOverridden, setConfigVarsOverridden] = useState(false);
  const [varsTick, setVarsTick] = useState(0);
  /** The "update main" action is in flight (the top bar button spins). */
  const [updatingMain, setUpdatingMain] = useState(false);
  useEffect(() => {
    const path = worktree?.path;
    // No config (or one that declares nothing) cannot be overridden. `null`
    // `machine_vars` (an unreadable config) falls through to the fetch, which
    // errors and reads as not-overridden — the honest answer.
    if (!path || !worktree.has_veld_config || worktree.machine_vars === 0) {
      setConfigVarsOverridden(false);
      return;
    }
    let cancelled = false;
    api
      .configVars(path)
      .then((r) => {
        if (!cancelled) {
          setConfigVarsOverridden(
            r.vars.some((v) => v.from === "project" || v.from === "worktree"),
          );
        }
      })
      .catch(() => {
        if (!cancelled) setConfigVarsOverridden(false);
      });
    return () => {
      cancelled = true;
    };
  }, [worktree?.path, varsTick]);

  /**
   * Whether ▶ can do anything for this worktree. One predicate for every
   * entry point (top bar, context menu, palette — the rail row once had one too) — they disagreed
   * before: some checked "is anything in flight", others "is there anything
   * to start", so one surface offered an enabled button whose click was a
   * silent no-op while another allowed a double-spawned `veld orchestrator start`.
   * Declared after `canRunWorktreeNow` on purpose: it closes over it, and
   * TypeScript does not flag use-before-declaration through a closure.
   */
  const canStartWorktree = (w: Worktree) =>
    canRunWorktreeNow(w) &&
    pendingFor(w) === null &&
    resolveStartSelection(w) !== null;


  /**
   * Fire a run action, marked against the environment it targets.
   *
   * `runName` is required rather than derived: a start's target does not exist
   * yet, so only the caller knows which name the action is about, and marking it
   * under a name the daemon has not created is exactly right — the marker clears
   * when that name appears.
   */
  const act = async (
    w: Worktree,
    runName: string,
    label: PendingAction,
    fn: () => Promise<void>,
    /** Undo whatever the caller changed optimistically alongside the marker. */
    onFailure?: () => void,
  ) => {
    const key = pendingKey(w.id, runName);
    const sigAtSet = runSignatureFor(runsForWorktree(envs, w), runName);
    setPending((cur) => ({
      ...cur,
      [key]: { label, sigAtSet, expiresAt: Date.now() + PENDING_TTL_MS },
    }));
    try {
      await fn();
    } catch (e) {
      setPending((cur) => {
        const next = { ...cur };
        delete next[key];
        return next;
      });
      onFailure?.();
      // Name the worktree: actions fire from the rail, the context menu and the
      // palette on ANY row, so an unattributed message leaves the user guessing
      // which one failed.
      notifyError(`${label} failed on ${worktreeLabel(w)}`, e);
    }
  };

  /**
   * Which run a **worktree-level** surface acts on: the rail row, the context
   * menu, the palette.
   *
   * Still `activeRun`, deliberately. Those surfaces name a worktree and never a
   * run — a rail row cannot ask "which one" — and their ■ appears whenever
   * `worktreeStatus` says something is live. Binding them to the window's *chosen*
   * run instead would silently break that pairing: with an ended run selected and
   * a sibling live, the row would show ■ (a run IS up) and clicking it would do
   * nothing at all.
   *
   * The top bar is the run-level surface and passes its bound run explicitly.
   */
  const targetRun = (w: Worktree): RunInfo | null =>
    activeRun(runsForWorktree(envs, w));
  /** The environment name ▶ will start for a worktree — see `startRunName`. */
  const startNameFor = (w: Worktree): string =>
    worktree && w.id === worktree.id
      ? startRunName(w.alias, runs, run)
      : startRunName(w.alias, runsForWorktree(envs, w), null);

  /**
   * The name an explicit "start **another** run" creates — always a fresh
   * environment.
   *
   * Not `startNameFor`, and the difference is not cosmetic: that one re-runs a
   * *bound ended* environment under its own name, which is right for ▶ ("run that
   * again") and wrong for a command that says "another". With a crashed `dev`
   * selected next to a live `api`, the two answers are `dev` and `dev-2`.
   *
   * `freshRunName`, so history is avoided too — a stopped `dev` in the list makes
   * "another run named `dev`" a false label, not a new environment.
   */
  const anotherNameFor = (w: Worktree): string =>
    freshRunName(w.alias, runsForWorktree(envs, w));

  /**
   * Whether a **second** environment can be started here while another is live.
   *
   * The ▶/■ control is a toggle: once anything is live it shows ■, so all four run
   * surfaces offered "start" only while the worktree was idle. That left a state
   * the product now treats as ordinary — two environments in one directory —
   * reachable from the CLI alone, and made the run selector's "▶ starts a run named
   * `dev-2`" a promise nothing could keep.
   *
   * Gated on `pendingForRun`, deliberately not on `pendingFor`: the point is
   * starting one environment while another is mid-transition, which a
   * worktree-wide "is anything in flight" check forbids outright. The name checked
   * is the one `anotherNameFor` will use, so a double click is still blocked by that
   * name's own marker.
   *
   * Requires something to be **live**, because that is the only state in which
   * "another" means anything: with the whole directory stopped, ▶ is the start
   * affordance and it re-runs the environment you are looking at. Offering both
   * there put two start actions side by side, one of which quietly created a
   * *different* environment than the one on screen.
   */
  const canStartAnother = (w: Worktree) =>
    canRunWorktreeNow(w) &&
    resolveStartSelection(w) !== null &&
    liveRuns(runsForWorktree(envs, w)).length > 0 &&
    pendingForRun(w, anotherNameFor(w)) === null;

  // Run actions for ANY worktree, not just the selected one — the rail rows
  // (■ only; start via their menu), the context menu and the palette all drive these.
  //
  // `name` overrides the default target, which is how "start another run" asks for
  // a fresh environment rather than for whatever ▶ would have started.
  const startWorktree = (w: Worktree, name?: string) => {
    const sel = resolveStartSelection(w);
    if (!sel) {
      // Defence in depth: every start surface gates on `canStartWorktree`,
      // which rejects exactly this case, so this should be unreachable. If a
      // future caller skips the guard, say what's wrong instead of no-opping.
      notifyError(
        `Start ${worktreeLabel(w)}`,
        "nothing to start — no presets or startable nodes in its veld.json.",
      );
      return;
    }
    const body = startBody(sel);
    // The name is computed here and sent explicitly. Leaving it to the daemon's
    // default (the worktree alias) is what minted a *third* environment when an
    // agent already had one live, and it also meant this window could not mark
    // the action against the run it was about.
    const target = name ?? startNameFor(w);
    void (async () => {
      // Ask before starting, not after failing. A daemon-spawned `veld orchestrator start`
      // has no terminal, so its own pre-flight can only refuse — this is the
      // channel that refusal assumes exists.
      //
      // Ahead of the run binding below on purpose: a start held back here never
      // happened, so binding this window to `target` first would point it at a
      // run nothing created.
      try {
        const { needed } = await api.configVarsPreflight({
          project: w.path,
          ...body,
        });
        if (needed.length > 0) {
          setDialog({
            kind: "config-vars",
            project: w.path,
            // Carries `name` through, so retrying a "start another run" still
            // starts *another* one rather than the default.
            retry: () => startWorktree(w, name),
          });
          return;
        }
      } catch {
        // Advisory only. If the check itself fails — an older daemon, a config
        // that no longer parses — start anyway and let `veld orchestrator start` report the
        // real problem. Refusing to start because a *check* broke would be a
        // worse failure than the one it was looking for.
      }
      /**
       * Bind this window to what it just started.
       *
       * Written at the moment of the action, not repaired afterwards by an effect:
       * the intent ("I started this, I am looking at it") exists only here, and a
       * poll-time rule like "select the newest run" would also hijack the selection
       * when the *other* thing in this directory — a coding agent — starts one.
       *
       * Only for the selected worktree: starting a rail row from its menu deliberately does not move
       * the selection, and another worktree's choice is stored under its own key.
       */
      const previous = worktree && w.id === worktree.id ? selectedRunName : null;
      if (previous !== null) setSelectedRunName(target);
      void act(
        w,
        target,
        "start",
        () => api.startRun(w.id, { ...body, run_name: target }),
        // The start never happened, so leave the window bound to what it was
        // looking at rather than to a name nothing created — but only if the user has
        // not picked something else in the meantime. A failure can arrive seconds
        // later, and restoring unconditionally would then yank a selection they made
        // deliberately.
        () => {
          if (previous !== null && selectedRunRef.current === target) {
            setSelectedRunName(previous);
          }
        },
      );
    })();
  };
  // `w.path` is the run's project root — every worktree with a veld.json is
  // its own project (see `runsForWorktree`), and the run name alone would be
  // ambiguous across repos.
  //
  // `target` is how the top bar names the run it is bound to; without it these
  // fall back to the worktree-level answer (see `targetRun`).
  const stopWorktree = (w: Worktree, target?: RunInfo | null) => {
    const r = target ?? targetRun(w);
    if (r) void act(w, r.name, "stop", () => api.stopRun(runRef(w.path, r)));
  };

  /**
   * ▶ from the top bar and ⌘⇧Enter. With a stored choice
   * it starts straight through; with **no** choice yet it selects the worktree
   * and opens the picker, so a first start is "choose, then Done" — not a
   * silent default run of the first preset.
   *
   * Used to be three copies of this same branch (rail, top bar, and the
   * keyboard shortcut below reached in early without it), which is how the
   * keyboard one shipped missing the picker check the other two already had.
   * `resolveStoredSelection`, not the top bar's reactive `storedStart`: the
   * latter is a hook value scoped to whichever worktree is on screen when it
   * renders, and the keyboard chord (fires long after render, off a ref)
   * needs to ask the question fresh for an arbitrary worktree instead.
   */
  const startOrOpenPicker = (w: Worktree) => {
    if (resolveStoredSelection(w)) {
      startWorktree(w);
      return;
    }
    // No deliberate choice yet. Claim the row first (a row another window holds
    // cannot be driven from here), then open the picker for it.
    void (async () => {
      const ok = await selectWorktree(w);
      if (!ok) return;
      startAfterDone.current = true;
      setStartConfigOpen(true);
    })();
  };

  const restartWorktree = (w: Worktree, target?: RunInfo | null) => {
    const r = target ?? targetRun(w);
    if (!r) return;
    void (async () => {
      // Same pre-flight as ▶, and for the more likely case: pulling a commit
      // that adds a machine var with no default, then restarting what is already
      // up. Without it the daemon's headless refusal surfaces as a toast and the
      // dialog that could fix it never opens — the GUI dead end these endpoints
      // exist to remove, reintroduced on the path most likely to hit it.
      try {
        // The run's own nodes, not an empty list: with no selections the daemon
        // resolves an empty plan and every check passes, so the pre-flight would
        // silently never fire. A restart re-runs exactly these.
        const { needed } = await api.configVarsPreflight({
          project: w.path,
          selections: r.nodes.map((n) => `${n.name}:${n.variant}`),
        });
        if (needed.length > 0) {
          setDialog({
            kind: "config-vars",
            project: w.path,
            retry: () => restartWorktree(w, r),
          });
          return;
        }
      } catch {
        // Advisory, as on the start path: a broken check must not block a
        // restart that would otherwise work.
      }
      void act(w, r.name, "restart", () => api.restartRun(runRef(w.path, r)));
    })();
  };

  // ---- run diagnostics ----------------------------------------------------
  // One object rather than six props threaded through PaneArea → DockView: the
  // `logs` and `nodes` panes read the *selected* worktree's run, so every pane
  // re-points on a worktree switch and none of them captures a run of its own.
  //
  // One owner for "land a URL in the focused dock". ⌘K, the URL launcher, a
  // node's URL and an `ide.extensions` badge whose link asks for a pane all go
  // through this, rather than each inventing a placement. Updater form for the
  // reason `showBlankBrowser` uses one: a browser pane writes the layout on its
  // own schedule, so a value computed from this render would drop a navigation
  // that landed in the same commit.
  const openUrlInPane = (url: string, title?: string) =>
    setLayout((prev) => addTabToFocused(prev, browserTab({ url, ...(title ? { title } : {}) })));

  const runCtx: RunPaneContext = {
    ref: diagRef,
    run: diagRun,
    stats: diagStats,
    emptyHint: runEmptyHint,
    onChanged: () => void refresh(),
    // A node's URL, opened beside the terminal instead of in another application.
    // The same action ⌘K and the URL launcher offer, so all three land a pane in
    // the focused dock rather than each inventing a placement.
    onOpenPane: (name, url) => openUrlInPane(url, name),
    logsTz,
  };

  // ---- sharing ------------------------------------------------------------
  // Pending join requests are page-global, not scoped to the selected worktree:
  // someone waiting on a share whose worktree is not on screen must still be
  // visible, so the banner lists all of them and names the run each one is for.
  const pendingJoins = shares?.pending ?? [];
  const runShares = diagRun
    ? sharesForRun(shares?.shares ?? [], diagRun.run_id)
    : { peer: null, web: [] };
  /**
   * Shares of this worktree's *other* runs.
   *
   * A worktree can hold several environments, and a crashed run's shares outlive it
   * until the GC pass releases them — so scoping the Sharing surface to `diagRun`
   * alone hid live shares (possibly a public URL still serving) behind a button
   * that offered to start another one.
   */
  const worktreeShares = (shares?.shares ?? []).filter(
    (s) => s.run_id && runs.some((r) => r.run_id === s.run_id),
  );
  const otherRunShares = worktreeShares.filter((s) => s.run_id !== diagRun?.run_id);
  const sharingActive = worktreeShares.length > 0;
  /**
   * A share mutation fired from the palette.
   *
   * Not tracked as a pending marker: those watch the *run* signature
   * (`PendingAction`), which a share never moves — a marker for one would stay
   * stuck until its TTL. The 5s poll is what confirms it, and a failure surfaces
   * as a toast, like every other action's.
   */
  const shareAction = (label: string, fn: () => Promise<unknown>) => {
    void (async () => {
      try {
        await fn();
        await refresh();
      } catch (e) {
        notifyError(label, e);
      }
    })();
  };

  // ---- dialogs ------------------------------------------------------------
  const [dialog, setDialog] = useState<DialogState>({ kind: DIALOG_NONE });

  // This app's own overlays are not portalled the way Mantine's are, so
  // `overlayGuard` cannot see them — they hide the embedded browser panes from
  // the state that opens them instead. Without this the ⌘K palette opens
  // *behind* a native view (see panes/overlayGuard.ts).
  useEffect(() => {
    // The discriminant, not `dialog` itself, so what this reads and what the dep
    // array lists are the same thing — as they were before this was a named
    // predicate. Hand it the whole object and the effect reads a value its deps
    // do not mention, which invites "fixing" the lint nudge by adding `dialog`;
    // that re-runs on a payload-only re-set that keeps the same kind, and
    // push/pop here is a refcount, so it would leak a suspend per re-set.
    if (!isDialogOpen({ kind: dialog.kind })) return;
    pushBrowserSuspend();
    return popBrowserSuspend;
  }, [dialog.kind]);

  /**
   * emoji → every worktree holding it, across all repos. Keyed by id and
   * carrying ALL holders, not the first alias: aliases are unique only within
   * a repo (`unique_alias` scopes to one `repo_root`), so two projects both
   * checked out on `main` — the default case — would otherwise let the picker
   * mistake another project's glyph for the current worktree's own.
   */
  /**
   * Both marker faces, and which of the *selected worktree's own repo* siblings
   * hold each one.
   *
   * **Scoped to one repo**, which changed with the assigner: `pick_emoji` and
   * `pick_color` probe per repo now, so a glyph repeating across repos is the
   * expected result rather than a collision — `markers_may_repeat_across_repos`
   * pins it for the common two-repos-on-`main` case. Aggregating globally made the
   * picker warn about duplicates the assigner itself manufactures, and which the
   * rail can never show, because the rail renders one repo at a time.
   */
  const markerUsedBy = useMemo(() => {
    const emoji: Record<string, EmojiHolder[]> = {};
    const color: Record<string, EmojiHolder[]> = {};
    const repo = repos.find((r) => r.root === activeRepoRoot);
    for (const w of repo?.worktrees ?? []) {
      const holder = { id: w.id, label: worktreeLabel(w) };
      if (w.emoji) (emoji[w.emoji] ??= []).push(holder);
      if (w.marker_color) (color[w.marker_color] ??= []).push(holder);
    }
    return { emoji, color };
  }, [repos, activeRepoRoot]);

  const { showContextMenu } = useContextMenu();
  /**
   * Open a second full window already pointed at a worktree.
   *
   * The selection rides the URL rather than the new window's own persisted key,
   * because that key is per *slot* and a brand-new slot has nothing in it — the
   * window would open on whatever was last selected app-wide, which is exactly
   * the worktree you did not right-click.
   */
  const openNewWindow = async (payload: { repoRoot: string; worktreeId?: number }) => {
    if (!desktopWindow) return;
    try {
      const result = await desktopWindow.newWindow(payload);
      if (!result?.opened) {
        notifyError(
          "Couldn't open a new window",
          result?.reason === "cap"
            ? "Veld Desktop is at its window limit — close one and try again."
            : "The desktop shell refused the request.",
        );
      }
    } catch (err) {
      notifyError("Couldn't open a new window", err);
    }
  };

  const openWorktreeWindow = async (w: Worktree) => {
    await openNewWindow({ repoRoot: w.repo_root, worktreeId: w.id });
  };

  /**
   * Open a second full window on a *project*, with no worktree named.
   *
   * The window then runs its own acquire hunt and lands on whichever of that
   * project's worktrees is free — which is the right answer for "give me another
   * project to work in" and the reason this is not `openWorktreeWindow` with the
   * worktree left out by the caller: naming one would take it from whoever has it,
   * or be refused, for a request that never cared which.
   *
   * `desktop/src/windows.js`'s `appUrl` already builds `?repo=` without `?wt=`, so
   * the shell needs nothing new for this.
   */
  const openProjectWindow = async (repoRoot: string) => {
    if (desktopWindow) {
      await openNewWindow({ repoRoot });
      return;
    }
    // **A browser gets a second tab, not nothing.** A tab takes part in the
    // daemon's ownership arbitration exactly like a window does (that is why the
    // registry moved to the daemon at all), so this is a real second view of
    // another project and not a lesser imitation of one. Built from this page's own
    // URL so it works behind the gateway, on a dev server, and on any base path —
    // and `view` is carried because the new tab should open in the mode this one is
    // in rather than snapping back to the default.
    const url = new URL(window.location.href);
    url.search = "";
    url.searchParams.set("repo", repoRoot);
    const mode = new URLSearchParams(window.location.search).get("view");
    if (mode) url.searchParams.set("view", mode);
    const opened = window.open(url.toString(), "_blank");
    if (!opened) {
      notifyError(
        "Couldn't open a new tab",
        "Your browser blocked the pop-up — allow pop-ups for this site and try again.",
      );
      return;
    }
    // Same origin, so this is hygiene rather than a boundary: nothing in the new
    // tab needs a handle back to this one.
    opened.opener = null;
  };

  /**
   * Whether a second view of a project can be opened at all, and what to call it.
   *
   * Two environments, one action: Veld Desktop opens a window, a browser opens a
   * tab. Naming them differently is the point — "window" in a browser tab is a
   * promise about chrome the page cannot keep.
   */
  const canOpenSecondView = !!desktopWindow || typeof window.open === "function";
  const secondViewLabel = desktopWindow
    ? "Open in a new window"
    : "Open in a new tab";

  /**
   * Move a project to a new position, and tell the daemon.
   *
   * Optimistic on purpose: the column re-renders from `repos`, which is the poll's
   * list, so without this the square springs back to where it was and stays there
   * until the write and a refresh have come back (`optimisticRepos`). The refresh
   * is what makes the daemon's answer the one that survives — including the
   * entries this client did not know about, which `reorder_repos` places for us.
   */
  const reorderProjectsTo = (from: number, to: number) => {
    const order = reorderedRoots(
      reposRef.current.map((r) => r.root),
      from,
      to,
    );
    const patch = (cur: RepoList): RepoList => {
      const listed = order
        .map((root) => cur.repos.find((r) => r.root === root))
        .filter((r): r is Repo => !!r);
      // **Anything the order did not name keeps its place at the end**, which is the
      // client-side mirror of what `reorder_repos` does server-side. Without it, a
      // project imported by another window and picked up by a poll this render has
      // not seen yet would vanish from the column and the menu until the next
      // refresh landed — dropped by a drag that had no idea it existed.
      const seen = new Set(listed.map((r) => r.root));
      const rest = cur.repos.filter((r) => !seen.has(r.root));
      return { ...cur, repos: [...listed, ...rest] };
    };
    void optimisticRepos(patch, async () => {
      try {
        await api.reorderProjects(order);
      } catch (e) {
        notifyError("Could not reorder projects", e);
      }
    });
  };

  /**
   * The project this window came *from*, for ⌘`.
   *
   * Two refs rather than one: `lastRepoRootRef` is what is on screen now, and the
   * previous value is only promoted when the selection actually moves. Written in
   * an effect keyed on the resolved project, so a *fallback* selection (a stale
   * `?repo=` that did not resolve) is recorded as the place you would go back to —
   * which is where you actually are.
   */
  /** The column toggle, for the key handler registered once at boot. */
  const toggleProjectColumnRef = useRef<() => void>(() => {});
  /** Same shape and same reason as `toggleProjectColumnRef`: the key handler and
   *  the Electron accelerator are registered once at boot, so they reach the
   *  current closure through a ref rather than capturing a stale one. */
  const openPaletteRef = useRef<() => void>(() => {});
  /** "Go to what needs me", likewise — the button and ⌘⇧J are one owner. */
  const goNextRef = useRef<() => void>(() => {});
  const revealRef = useRef<(req: RevealPaneRequest) => void>(() => {});

  const previousRepoRootRef = useRef<string | null>(null);
  const lastRepoRootRef = useRef<string | null>(null);
  useEffect(() => {
    const root = repo?.root ?? null;
    if (!root) return;
    if (lastRepoRootRef.current && lastRepoRootRef.current !== root) {
      previousRepoRootRef.current = lastRepoRootRef.current;
    }
    lastRepoRootRef.current = root;
  }, [repo?.root]);

  /**
   * Go to a project, landing on the worktree it was last on.
   *
   * One function for all six ways to switch project — the column, ⌘1…⌘9, ⌘`, the
   * top bar's selector, the right-click menu and the palette — which previously
   * each spelled out `setActiveWtKey("")` and therefore each had to be found and
   * changed together. `""` is still what a project with no memory gets, so the
   * fallback chain (main checkout, then the first row) is unchanged for a project
   * opened for the first time.
   */
  const switchToProject = (root: string) => {
    const target = reposRef.current.find((r) => r.root === root);
    setOpenCreate(null);
    setActiveRepoRoot(root);
    setActiveWtKey(
      worktreeKeyToReopen(
        target?.worktrees ?? [],
        recallLastWorktree(window.localStorage, selectionKeys(lastWorktreeName(root))),
      ),
    );
  };

  /**
   * Go to the project at a keyboard position, or back to the previous one.
   *
   * Both read the list through `reposRef`, which is the *daemon's* order — the same
   * order the column renders — so ⌘2 means the same project in every window. Held
   * in refs because the key handler is registered once at boot; see the effect that
   * registers it.
   *
   * Selecting a project, not a worktree: `switchToProject` names the one this
   * window was last on there — or nothing, for a project it has never opened, and
   * then the fallback picks the main checkout. Either way the acquire hunt takes it
   * from there, which is what keeps a remembered worktree from fighting whichever
   * window already has it: a refused claim lands on a free one instead.
   */
  const goToProject = (digit: number) => {
    const target = projectForShortcut(reposRef.current, digit);
    if (!target || target.root === lastRepoRootRef.current) return;
    switchToProject(target.root);
  };
  const goToPreviousProject = () => {
    const target = toggleTarget(
      reposRef.current,
      lastRepoRootRef.current,
      previousRepoRootRef.current,
    );
    if (!target) return;
    switchToProject(target.root);
  };

  /** The project column's right-click menu. The same actions the selector offers,
   *  where the pointer already is. */
  const projectMenu = (r: Repo) => (e: React.MouseEvent) => {
    e.preventDefault();
    showContextMenu([
      {
        key: "switch",
        title: `Switch to ${r.name}`,
        icon: <IconArrowsExchange size={14} />,
        onClick: () => switchToProject(r.root),
      },
      ...(canOpenSecondView
        ? [
            {
              key: "new-window",
              title: secondViewLabel,
              icon: <IconExternalLink size={14} />,
              onClick: () => void openProjectWindow(r.root),
            },
          ]
        : []),
      { key: "divider" },
      {
        key: "remove",
        title: `Remove project ${r.name}…`,
        icon: <IconTrash size={14} />,
        color: "red",
        onClick: () => setDialog({ kind: "remove-repo", repo: r }),
      },
    ])(e);
  };

  const worktreeMenu = (w: Worktree) => {
    // A worktree whose removal has passed the point of no return is not in the
    // trash and cannot be restored or re-deleted — it is actively coming off the
    // disk. A menu of actions that would all fail is worse than no menu.
    if (isDeleting(w)) {
      return showContextMenu([
        {
          key: "deleting",
          title: "Being deleted — cannot be restored",
          // Disabled and inert: every action a row usually has (restore, delete,
          // start) would fail against a directory that is coming off the disk.
          disabled: true,
          onClick: () => {},
        },
      ]);
    }
    // Not the user's yet: adopting it is the one thing on offer, and everything
    // else on the menu waits until it has been.
    if (isDiscovered(w)) {
      return showContextMenu([
        {
          key: "adopt",
          icon: <IconCirclePlus size={14} />,
          title: "Adopt into the rail",
          onClick: () => void adoptWorktree(w),
        },
      ]);
    }
    // A worktree on its way out has exactly one useful action. Offering the full
    // menu would put "Remove worktree…" on a row already being removed, and
    // "Start run" on a directory about to disappear.
    if (w.trashed_at) {
      return showContextMenu([
        {
          key: "restore",
          icon: <IconArrowBackUp size={14} />,
          title: "Restore",
          onClick: () => void restoreWorktree(w),
        },
        { key: "trash-divider" },
        {
          key: "delete-now",
          icon: <IconTrash size={14} />,
          title: "Delete permanently",
          color: "red",
          onClick: () => void deleteTrashedWorktree(w),
        },
      ]);
    }
    const running = worktreeStatus(runsForWorktree(envs, w)) !== "stopped";
    // Run entries live here as well as on the row, because the collapsed rail
    // has no space for inline controls and right-click is its only affordance.
    // `pendingFor` gates every entry: `running` lags a fired action by up to
    // one poll, so without it the menu keeps offering "Start run" while a
    // start is already in flight and `veld orchestrator start` gets spawned twice.
    const busy = pendingFor(w) !== null;
    const runItems = canRunWorktreeNow(w)
      ? [
          {
            key: "run",
            title: running ? "Stop run" : "Start run",
            disabled: busy || (!running && !canStartWorktree(w)),
            onClick: () => (running ? stopWorktree(w) : startWorktree(w)),
          },
          {
            key: "restart",
            title: "Restart run",
            disabled: busy || !running,
            onClick: () => restartWorktree(w),
          },
          // Only while something is live: idle, the entry above already says
          // "Start run" and there is no *another* to distinguish it from. This is
          // the collapsed rail's only route to a second environment, since it has
          // no inline controls and no run selector.
          ...(running
            ? [
                {
                  key: "start-another",
                  title: `Start another run (${anotherNameFor(w)})`,
                  disabled: !canStartAnother(w),
                  onClick: () => startWorktree(w, anotherNameFor(w)),
                },
              ]
            : []),
          {
            // Reachable without a blocked start, so an answer can be changed
            // before it bites rather than only when it already has. Disabled on
            // the same condition as the top-bar button — an unreadable config
            // (`null`) still opens, because the dialog is where the reason is.
            key: "config-vars",
            title: "Values for this machine…",
            disabled: w.machine_vars === 0,
            onClick: () => setDialog({ kind: "config-vars", project: w.path }),
          },
          { key: "run-divider" },
        ]
      : [];
    return showContextMenu([
      ...runItems,
      // Electron only: a browser tab has no window manager to open one into.
      // The rail is where you pick a worktree, so it is where "…and put it on
      // the other monitor" belongs — the alternative is opening a window and
      // then navigating it to the worktree you were already pointing at.
      ...(desktopWindow
        ? [
            {
              key: "new-window",
              icon: <IconExternalLink size={14} />,
              title: "Open in a new window",
              onClick: () => void openWorktreeWindow(w),
            },
            { key: "new-window-divider" },
          ]
        : []),
      {
        key: "rename",
        title: "Rename…",
        onClick: () => setDialog({ kind: "rename", worktree: w }),
      },
      {
        key: "emoji",
        title: "Change marker…",
        onClick: () => setDialog({ kind: "marker", worktree: w }),
      },
      // A second checkout of where this one is *now* — a new branch from its
      // HEAD, with its uncommitted work reproduced. It opens the create dialog
      // with this row already chosen rather than being its own dialog: the two
      // differ only in where the branch starts, and everything else a create
      // asks (name, marker, lane) is asked identically.
      //
      // Filed into the same lane, because a spin-off belongs beside the thing
      // it span off from — the alternative puts it in whichever section the
      // rail last created into, which is not a decision the user made.
      {
        key: "spin-off",
        title: "Spin off…",
        onClick: () =>
          // Except out of "Waiting for you", which nothing can be created into: a
          // spin-off of a handed-off row goes where any new worktree goes.
          setDialog({
            kind: "new-worktree",
            lane: w.lane === HANDOFF_LANE ? "" : (w.lane ?? ""),
            spinOffFrom: w,
          }),
      },
      // Lane assignment as a submenu of the *existing* lanes, plus "New lane…".
      // A free-text field here would let two rows sit in "review" and "Review"
      // believing they are together, which is what `create_lane`'s
      // case-insensitive uniqueness exists to prevent.
      {
        key: "lane",
        title: "Move to group",
        items: [
          ...lanes.map((l) => ({
            key: `lane:${l.name}`,
            title: l.name,
            disabled: w.lane === l.name,
            onClick: () => void assignLane(w, l.name),
          })),
          ...(w.lane ? [{ key: "lane-none-divider" }] : []),
          ...(w.lane
            ? [
                {
                  key: "lane-none",
                  title: "Remove from group",
                  onClick: () => void assignLane(w, ""),
                },
              ]
            : []),
          ...(lanes.length > 0 ? [{ key: "lane-new-divider" }] : []),
          {
            key: "lane-new",
            title: "New group…",
            onClick: () => setDialog({ kind: "new-lane", worktree: w }),
          },
        ],
      },
      // The explicit mark-all-read. It lives here rather than on the rail's activity
      // glyph deliberately: that glyph used to be a button that marked the worktree
      // read, which made a click on the row mean two different things depending on
      // which pixel it hit. Selecting the worktree is what a click on a row does, so
      // the deliberate gesture belongs in the deliberate menu.
      //
      // Hidden rather than disabled when there is nothing to read: a greyed entry in a
      // context menu is a row of noise on every worktree that is quiet, which is most
      // of them most of the time.
      ...(inbox.hasUnread(w.id)
        ? [
            {
              key: "mark-read",
              title: "Mark read",
              // Reads the events, never touches what is *running*: `working` is a live
              // state, not something there is to have seen.
              onClick: () => inbox.markWorktreeRead(w.id),
            },
          ]
        : []),
      {
        key: "copy-path",
        title: "Copy path",
        onClick: () => void navigator.clipboard.writeText(w.path),
      },
      {
        key: "copy-branch",
        title: "Copy branch",
        onClick: () => void navigator.clipboard.writeText(w.branch),
      },
      ...(w.trash_error
        ? [
            { key: "trash-error-divider" },
            {
              key: "trash-retry",
              title: "Deletion failed — try again…",
              color: "red",
              // Straight into the confirmation, which now shows the recorded
              // refusal and the force checkbox beside it. Without this entry the
              // only way back to a forced removal was a dialog that no longer
              // knew a removal had been refused.
              onClick: () => setDialog({ kind: "trash", worktree: w }),
            },
            {
              key: "trash-error",
              title: "Dismiss deletion error",
              onClick: () => void dismissTrashError(w),
            },
          ]
        : []),
      { key: "divider" },
      {
        key: "remove",
        icon: <IconTrash size={14} />,
        title: "Move to trash…",
        color: "red",
        disabled: w.is_main,
        onClick: () => setDialog({ kind: "trash", worktree: w }),
      },
    ]);
  };
  const assignLane = async (w: Worktree, lane: string) => {
    try {
      await api.patchWorktree(w.id, { lane });
    } catch (e) {
      notifyError(`Could not move ${worktreeLabel(w)}`, e);
    }
    await refresh();
  };

  /**
   * Move `lane` onto the place `onto` currently holds — the drag's write path,
   * and the ⋮ menu's.
   *
   * One write for both gestures: `moveLane` owns the arithmetic and returns
   * `null` for a move that changes nothing, which a drop on the lane itself is.
   */
  const moveLaneTo = async (lane: string, onto: string) => {
    if (!repo) return;
    const root = repo.root;
    // `railOrder` — not `lanes` — because the ungrouped section is one of the
    // things that can move, and the order sent to the daemon has to name it
    // whether or not this repo has ever stored a position for it.
    const order = moveLane(railOrder(laneRows), lane, onto);
    if (!order) return;
    await optimisticRepos(
      patchRepo(root, (r) => ({ ...r, lanes: withLaneOrder(r.lanes, root, order) })),
      async () => {
        try {
          await api.reorderLanes(root, order);
        } catch (e) {
          notifyError("Could not reorder the groups", e);
        }
      },
    );
  };

  /**
   * Whether a batch action's request loop is running.
   *
   * A **ref**, because the reader is the window-level keydown handler below,
   * which is bound once and closes over nothing. The dialogs' own `busy` state
   * cannot reach it, and that gap was the whole bug: each batch dialog no-ops its
   * `onClose` while busy, but Mantine's Escape listener is not the only one —
   * App's own runs on `window` and called `closeDialog()` unconditionally, so
   * Escape mid-batch unmounted the dialog while every remaining PATCH or DELETE
   * kept firing. Which reads as a cancel, and is not one.
   */
  const batchBusy = useRef(false);

  /**
   * Run a batch action with [`batchBusy`] held for the whole of it — including a
   * create-then-move's create, which is why this wraps the dialog callback
   * rather than sitting inside the two request loops.
   */
  const runBatch = async (work: () => Promise<void>) => {
    batchBusy.current = true;
    try {
      await work();
    } finally {
      batchBusy.current = false;
    }
  };

  /**
   * The live worktrees of one rail section, by its group key.
   *
   * Resolved at the moment an action fires rather than captured when the menu
   * opened: the 5s poll can add or remove a row while a confirm dialog is on
   * screen, and a batch acting on the captured list would miss the newcomer and
   * 404 on the departed.
   */
  const sectionMembers = (key: string): Worktree[] =>
    railGroups(worktrees, laneRows).find((g) => g.key === key)?.worktrees ?? [];

  /** What a section is called on screen — the rail's own header text. */
  const sectionLabel = (lane: string) =>
    lane === "" ? UNGROUPED_LABEL : lane;

  /**
   * How a batch move's *destination* is named in a toast.
   *
   * Not [`sectionLabel`]. Ungrouping is not "moving to Worktrees": the main
   * checkout, which a lane can legitimately hold, leads the rail in a pinned
   * section of its own once it is ungrouped rather than joining that header. The
   * picker's own label makes the same distinction — see `bulkMoveTargets`.
   */
  const destinationLabel = (lane: string, count: number) =>
    lane === ""
      ? `out of ${count === 1 ? "its" : "their"} group`
      : `to ${lane}`;

  /**
   * One toast for a batch's failures, not one per row.
   *
   * The realistic failure is not one bad row: another window deleting the
   * destination lane makes *every* `patch_worktree` fail with `UnknownLane`, and
   * a per-row `notifyError` then stacks twenty red toasts with no summary — which
   * buries both the count and the reason it reports. The rows are named (capped,
   * because a toast is not a list) and the last error carries the reason.
   */
  const notifyBatchFailure = (
    verb: "move" | "trash",
    failed: string[],
    reason: unknown,
  ) => {
    const shown = failed.slice(0, 3).join(", ");
    const rest = failed.length - 3;
    const which = rest > 0 ? `${shown} and ${rest} more` : shown;
    notifyError(
      failed.length === 1
        ? `Could not ${verb} ${which}`
        : `Could not ${verb} ${failed.length} worktrees: ${which}`,
      reason,
    );
  };

  /**
   * Move every worktree in one rail section into another group, in one go.
   *
   * A client-side loop over `patchWorktree`, the same shape the batch trash
   * uses below and for the same reason: `Db::patch_worktree` is the one owner of
   * worktree-row edits, so a bulk endpoint would be a second write path for a
   * gesture that is rare and never larger than one group. Sequential, because
   * the daemon's database is behind a single lock and a burst of parallel PATCHes
   * buys contention rather than speed.
   *
   * Each move clears that worktree's manual position — the daemon does this, and
   * on purpose: a position only means something inside one lane. So the arrivals
   * land label-sorted after whatever the destination already had placed by hand,
   * exactly as the single-row "Move to group" menu already behaves.
   *
   * A failure is reported per row and the loop continues: a batch that stops at
   * the first refusal leaves the user with a half-moved group and no idea which
   * half.
   */
  const moveAllInSection = async (
    key: string,
    to: string,
  ): Promise<{ moved: number; failed: number }> => {
    const members = sectionMembers(key);
    let moved = 0;
    const failed: string[] = [];
    let reason: unknown = null;
    for (const w of members) {
      try {
        await api.patchWorktree(w.id, { lane: to });
        moved += 1;
      } catch (e) {
        failed.push(worktreeLabel(w));
        reason = e;
      }
    }
    if (moved > 0) {
      notifyDone(
        moved === 1
          ? `Moved 1 worktree ${destinationLabel(to, 1)}`
          : `Moved ${moved} worktrees ${destinationLabel(to, moved)}`,
      );
    }
    if (failed.length > 0) notifyBatchFailure("move", failed, reason);
    await refresh();
    // Both halves, because "moved nothing" has two causes and they need opposite
    // things said about them — see the create-then-move caller.
    return { moved, failed: failed.length };
  };

  /**
   * Move every worktree in one rail section to the trash, in one go (revertible).
   *
   * `bulkTrashable` is what keeps the main checkout out of it — see that function
   * — so this loop has no special case of its own, and the count it reports is
   * the same one the confirmation showed.
   */
  const trashAllInSection = async (key: string) => {
    const members = bulkTrashable(sectionMembers(key));
    let trashed = 0;
    const failed: string[] = [];
    let reason: unknown = null;
    for (const w of members) {
      try {
        await api.deleteWorktree(w.id, false);
        trashed += 1;
      } catch (e) {
        failed.push(worktreeLabel(w));
        reason = e;
      }
    }
    if (trashed > 0) {
      notifyDone(
        trashed === 1
          ? "Moved 1 worktree to the trash"
          : `Moved ${trashed} worktrees to the trash`,
      );
    }
    if (failed.length > 0) notifyBatchFailure("trash", failed, reason);
    await refresh();
  };

  /**
   * The ⋮ menu on a rail section header.
   *
   * Two kinds of section reach it, and they get different halves — but the split
   * is no longer a single line. A **real lane** has an identity to rename and
   * delete; the **ungrouped section** has none (see `RailGroup.editable`). Both,
   * however, hold a place in the rail order, so both get the reorder entries —
   * which is the ⋮ half of letting a group be dragged above "Worktrees", and the
   * half a keyboard-only user has.
   *
   * `isLane` therefore gates *identity* only, and the reorder bounds come from
   * `railOrder` rather than from `lanes`. Reading them off `lanes` is what made
   * "Move group up" permanently disabled on the first group: index 0 there is the
   * first *lane*, which is not the top of the rail.
   */
  const laneMenu = (lane: string) => {
    const isLane = lanes.some((l) => l.name === lane);
    const order = railOrder(laneRows);
    // The name this section is stored under in the rail order, or `null` for one
    // that holds no place in it. `lanes` never holds an empty name, so `lane ===
    // ""` is the test for the ungrouped section — but it is deliberately written
    // as that test rather than as "not a real lane, so it must be the bucket",
    // because `""` is **not** unique to the bucket: the pinned main-checkout
    // section carries `lane: ""` too (`railGroups`). What keeps main out of here
    // is `hasMenu` (`editable || bulk`), which it fails on both counts — so the
    // `null` arm is unreachable today and exists so that a section which later
    // gains `bulk` cannot silently inherit a ⋮ that reorders Worktrees.
    const orderKey = isLane ? lane : lane === "" ? UNGROUPED_LANE : null;
    const index = orderKey === null ? -1 : order.indexOf(orderKey);
    // One step is "swap places with that neighbour" — the same thing a drop onto
    // it says, which is why both go through `moveLane` by name. The bounds are
    // the `disabled` flags below; a neighbour that is not there is `undefined`
    // here and `moveLane` refuses it anyway.
    const move = (neighbour: string | undefined) =>
      void (orderKey !== null && neighbour !== undefined && moveLaneTo(orderKey, neighbour));
    const members = sectionMembers(lane);
    return showContextMenu([
      ...(isLane
        ? [
            {
              key: "lane-rename",
              title: "Rename group…",
              onClick: () => setDialog({ kind: "rename-lane", lane }),
            },
          ]
        : []),
      // `order.length > 1`, not `index >= 0`: a repo that has defined no groups has
      // exactly one orderable section — the bucket — and offering it "Move up" and
      // "Move down", both permanently disabled, is two dead entries and a divider
      // in the menu every such repo opens. The file's "disabled rather than hidden"
      // rule is about an action that exists and is momentarily unavailable; here
      // there is no second position to move to at all.
      ...(index >= 0 && order.length > 1
        ? [
            {
              key: "lane-up",
              // "Move group up" is wrong on the ungrouped section for the same
              // reason its ⋮ is labelled "Menu for Worktrees" and not "Menu for
              // group Worktrees": it is not a group, and saying so contradicts
              // the ＋ beside it, which means "not in a group".
              title: isLane ? "Move group up" : "Move up",
              disabled: index <= 0,
              onClick: () => move(order[index - 1]),
            },
            {
              key: "lane-down",
              title: isLane ? "Move group down" : "Move down",
              disabled: index >= order.length - 1,
              onClick: () => move(order[index + 1]),
            },
            { key: "lane-batch-divider" },
          ]
        : []),
      {
        key: "lane-move-all",
        title: "Move all worktrees to…",
        // Only "nothing to move" disables this. Having no *existing* group to
        // move into does NOT: the dialog offers "New group…" as well, so the
        // repo that has never defined a group — the one this is most useful in
        // — is not the one case the action refuses. Disabled rather than hidden,
        // because a menu whose entries come and go teaches nobody that the
        // action exists.
        disabled: members.length === 0,
        onClick: () => setDialog({ kind: "move-lane-worktrees", lane }),
      },
      {
        key: "lane-trash-all",
        title: "Move all worktrees to trash…",
        color: "red",
        // Counted after `bulkTrashable`, so a lane holding only the main
        // checkout offers nothing — which is the honest answer, since main is
        // never binned.
        disabled: bulkTrashable(members).length === 0,
        onClick: () => setDialog({ kind: "trash-lane-worktrees", lane }),
      },
      ...(isLane
        ? [
            { key: "lane-divider" },
            {
              key: "lane-delete",
              title: "Delete group",
              color: "red",
              // No confirm: deleting a lane ungroups its worktrees and removes
              // nothing, so there is nothing to lose and a dialog would only
              // train people to dismiss dialogs.
              onClick: () => void deleteLane(lane),
            },
          ]
        : []),
    ]);
  };

  const deleteLane = async (lane: string) => {
    if (!repo) return;
    try {
      await api.deleteLane(repo.root, lane);
      // A lane is identified by (repo root, name) and has nothing else, so a
      // fold left behind here would be inherited by the next lane somebody
      // creates with this name — a brand-new group that arrives shut.
      foldedSections.forgetSection(lane);
    } catch (e) {
      notifyError(`Could not delete the group "${lane}"`, e);
    }
    await refresh();
  };

  const closeDialog = () => setDialog({ kind: DIALOG_NONE });

  // ---- creates in flight --------------------------------------------------
  // (`creating` itself is declared beside `worktrees`, which it filters.)
  const creatingSeq = useRef(0);
  /** The tail of the creates placing themselves in turn — see `runCreate`. */
  const placeChain = useRef<Promise<void>>(Promise.resolve());
  /**
   * Refused creates whose dialog has yet to come back, oldest first. One
   * reopens as soon as its project is on screen with no dialog open — at once,
   * usually; after the dialog in the way closes, or on the way back to its
   * project, otherwise. A ref, because nothing renders from it; the tick is
   * what makes the effect below look again when one is added.
   */
  const reopenQueue = useRef<{ repoRoot: string; reopen: () => void }[]>([]);
  const [reopenTick, setReopenTick] = useState(0);
  /** The open create, when it belongs to the project on screen. */
  const openCreating =
    openCreate === null
      ? undefined
      : creating.find((c) => c.key === openCreate && c.repoRoot === repo?.root);
  /**
   * The worktree the top bar speaks for: none while a "being created" view is
   * open. `worktree` is still the one from before the row was clicked, and the
   * bar's name, run controls and extensions would otherwise act on a worktree
   * that is no longer on screen.
   */
  const barWorktree = openCreating ? null : worktree;

  /**
   * Hand a create from the dialog to the background: record it, close the
   * dialog, and let [`runCreate`] finish it. Synchronous on purpose — the click
   * is answered in the same frame, and nothing a create does after this needs
   * the dialog, or the person, any more.
   */
  const startCreate = (
    repoRoot: string,
    lane: string,
    spinOffFrom: Worktree | undefined,
    body: NewWorktreeRequest,
    fields: NewWorktreeFields,
  ) => {
    const listed = reposRef.current.find((r) => r.root === repoRoot)?.worktrees ?? [];
    const createFromOrigin = gitCreateFrom(settingsRef.current ?? {}) === "origin";
    const entry: CreatingWorktree = {
      key: `create-${++creatingSeq.current}`,
      repoRoot,
      lane,
      branch: body.branch,
      alias: body.alias ?? body.branch,
      label: body.display_name || body.alias || body.branch,
      emoji: body.emoji ?? "",
      markerColor: body.marker_color ?? "",
      prompt: body.prompt ?? "",
      existingIds: new Set(listed.map((w) => w.id)),
      progressKey: newProgressKey(),
      startedAt: Date.now(),
      steps: createSteps(body.source, { createFromOrigin, outfit: body.outfit !== undefined }),
      origin: originPhrase(body.source, {
        createFromOrigin,
        spinOffLabel: spinOffFrom ? worktreeLabel(spinOffFrom) : undefined,
      }),
      agentLabel:
        body.agent === undefined || body.prompt === undefined
          ? null
          : (worktreeRef.current?.ide.panes.find((p) => p.id === body.agent)?.label ??
            body.agent),
      attachmentNames: (body.attachments ?? []).map((f) => f.file.name),
    };
    // The dialog flies into the row that takes its place (`ide/flight.ts`)
    // and the window stays where it is: the flight is the cue to where the
    // new worktree is, and the person goes there when they choose to — a
    // click on the row opens its "being created" view.
    takeOff(entry.key);
    setCreating((cur) => [...cur, entry]);
    closeDialog();
    // Nothing waits on this promise, so an unexpected throw past the request
    // (a refresh, the reorder, a toast) would otherwise leave its row spinning
    // and its checkout hidden for good.
    runCreate(entry, spinOffFrom, body, fields).catch((e: unknown) => {
      setCreating((cur) => cur.filter((c) => c.key !== entry.key));
      setOpenCreate((cur) => (cur === entry.key ? null : cur));
      notifyError(`Could not finish creating ${entry.label}`, e);
    });
  };

  /**
   * The create itself, from the request to the row in its place.
   *
   * Everything here used to run with the dialog open over it. Now it runs after
   * the dialog has gone, which changes two things about how it ends:
   *
   * - **It moves the window only to a person waiting for it.** Create leaves
   *   the window where it was; a click on the new row opens its "being
   *   created" view, and while that view is still the one open, the worktree
   *   replaces it the moment it exists. Anyone else is working on something
   *   else, and pulling them out of it is the opposite of not blocking them, so
   *   a toast says it is ready and opens it on click.
   * - **A refusal reopens the dialog** with everything it was sent with, the
   *   same way it used to stay open. When another dialog, or another project,
   *   is in the way, it waits for that to clear (`reopenQueue`) — a toast that
   *   faded in five seconds was too thin a thread back to a prompt and its
   *   files.
   */
  const runCreate = async (
    entry: CreatingWorktree,
    spinOffFrom: Worktree | undefined,
    body: NewWorktreeRequest,
    fields: NewWorktreeFields,
  ) => {
    const drop = () => setCreating((cur) => cur.filter((c) => c.key !== entry.key));
    /**
     * Whether the person is watching this create: they opened its view from
     * the row and it is still the one open, in its project. A dialog over it
     * does not count against that — the view said the worktree opens there,
     * and swapping it in behind a dialog disturbs nothing in the dialog.
     */
    const watching = () =>
      activeRepoRootRef.current === entry.repoRoot && openCreateRef.current === entry.key;
    let created: CreatedWorktree;
    // **Split before the spread.** `agent` and `prompt` are instructions
    // to *this client* about what to open once the checkout exists; the
    // daemon has no field for either (its `agent_start`, below, is built
    // from them on purpose). Spreading `body` whole posted them
    // to `/api/worktrees` anyway — TypeScript exempts spread properties
    // from its excess-property check, so nothing complained, and serde
    // dropped them silently because `CreateWorktreeBody` does not
    // `deny_unknown_fields`. That sent the user's prompt to the daemon
    // for no reason, and left a create that would 422 the day anyone
    // added that attribute (as two other bodies in `desktop.rs` already
    // have).
    // `attachments` likewise: they are `File`s for the pane to paste,
    // and a `File` spread into a JSON body serialises as `{}`.
    const { agent, prompt, attachments, ...create } = body;
    // **The daemon starts the agent**, the moment the checkout exists: the
    // person stays where they were, and a window starts one only when it shows
    // the worktree, so a prompt left to it would sit unread until the row was
    // clicked. Its files go up first, against the session it will start,
    // because their paths are part of the message. `null` — nothing to start,
    // or a file that would not go up — leaves the start to the window, below.
    const startId = newTabId();
    const startMessage =
      agent !== undefined && prompt !== undefined
        ? await agentStartMessage(prompt, attachments ?? [], startId, {
            reserve: api.ptyReserveUploads,
            upload: api.ptyPasteFile,
          })
        : null;
    try {
      created = await api.createWorktree({
        repo_root: entry.repoRoot,
        lane: entry.lane,
        ...create,
        progress_key: entry.progressKey,
        ...(agent !== undefined && startMessage !== null
          ? { agent_start: { pane: agent, session_id: startId, prompt: startMessage } }
          : {}),
      });
    } catch (e) {
      // A create can fail *after* `git worktree add` has succeeded — the
      // alias rename losing a race, or the lane vanishing mid-flight. Refresh
      // before the row is released, so what does exist is on screen while the
      // user reads why the rest did not — a retry would otherwise hit
      // "<path> already exists" with no way forward.
      await refresh();
      drop();
      // Its view goes with it; the dialog, or the toast, says why.
      setOpenCreate((cur) => (cur === entry.key ? null : cur));
      const restore = { fields, error: e instanceof Error ? e.message : String(e) };
      // Queued either way; the effect below opens it now if nothing is in the
      // way, and otherwise as soon as nothing is.
      reopenQueue.current.push({
        repoRoot: entry.repoRoot,
        reopen: () => setDialog({ kind: "new-worktree", lane: entry.lane, spinOffFrom, restore }),
      });
      setReopenTick((n) => n + 1);
      const title = `Could not create ${entry.label}`;
      if (activeRepoRootRef.current !== entry.repoRoot) {
        notifyAction({
          color: "red",
          title,
          message: restore.error,
          hint: "Click to go back to its dialog",
          onClick: () => switchToProject(entry.repoRoot),
        });
      } else if (dialogRef.current.kind !== DIALOG_NONE) {
        notifyError(title, `${restore.error} — its dialog reopens when this one closes.`);
      }
      return;
    }
    // **Resolved against the checkout that now exists**, not against the
    // list the dialog offered. Those came from the worktree the user was
    // looking at, and `ide.panes` is read from each checkout's own
    // `veld.json` — a branch that removes the pane, or that lands on a
    // machine missing its `requires_bin`, must not leave the prompt
    // waiting for a pane nothing will open.
    //
    // Anything already waiting under this id is a deleted checkout's whose id
    // SQLite has handed on (`worktrees.id` is a reusable rowid): it is not
    // this one's, whatever this create asks for.
    pendingAgentRef.current.delete(created.id);
    // The daemon took the start on: the row carries the agent it is starting,
    // and showing the worktree attaches to it (`startedHandoffTab`) rather than
    // starting another. Its prompt is spent, so its draft goes now.
    const daemonStarted =
      startMessage !== null &&
      created.handoff?.started === true &&
      created.handoff.session_id === startId;
    if (daemonStarted && prompt !== undefined) {
      if (clearsDraft(recallPromptDraft(window.localStorage, entry.repoRoot), prompt)) {
        rememberPromptDraft(window.localStorage, entry.repoRoot, "");
      }
    } else if (agent !== undefined && prompt !== undefined) {
      const spec = created.ide.panes.find((p) => p.id === agent);
      if (created.outfit?.error || created.git_cow?.post_checkout_error) {
        // Not started, and the draft is kept (see the outfit and hook
        // toasts below): nothing may run in a profile the user did not
        // choose, or in a checkout whose post-checkout hook — the
        // clone's default outfit profile among others — did not run.
        // Keeps the toast owner below as the single report.
      } else if (spec !== undefined && paneTakesPrompt(spec)) {
        pendingAgentRef.current.set(created.id, {
          spec,
          prompt,
          attachments: attachments ?? [],
          repoRoot: entry.repoRoot,
          path: created.path,
        });
      } else {
        // The checkout is made and is perfectly usable; only the agent
        // did not start. Reported, and the create still counts as made.
        notifyError(
          // The label where there is one, the id only when the pane is
          // gone from this checkout's config and there is no label left
          // to name it by.
          `Could not start ${spec?.label ?? agent} in ${worktreeLabel(created)}`,
          new Error(
            spec === undefined
              ? "this checkout's veld.json does not declare that pane"
              : spec.available
                ? "this checkout's veld.json no longer declares it as an agent"
                // The fallback text is unreachable on any payload the
              // daemon actually sends — `available: false` is defined as
              // `missing` being non-empty — and is kept because this is
              // the only place that would otherwise render an empty
              // reason if the two ever disagreed.
              : `needs ${(spec.missing ?? []).join(", ") || "a missing executable"}`,
          ),
        );
      }
    }
    // What the carry-over did, said out loud.
    //
    // **The failure case is the reason this is here at all.** The
    // checkout is created — and about to be registered — before its
    // uncommitted work is reproduced, so a create that returns 200 with
    // `carry_over.error` set is a worktree that exists *without* the
    // changes, and the dialog has already closed on what looks like a
    // plain success. Silence there is the one outcome that loses
    // somebody's work without telling them.
    const carried = created.carry_over;
    // `null` means the count could not be read, which is not zero —
    // see `CarryOverReport.files`. Every message below therefore has a
    // countless form, and the "nothing arrived" case is `0` alone.
    const n = carried?.files ?? null;
    const files = n === null ? null : `${n} file${n === 1 ? "" : "s"}`;
    if (carried?.error) {
      // A non-zero count alongside an error is a **partial** apply: the
      // working-tree pass landed and the staged pass did not, or the
      // first failed midway. The daemon reports the two separately so
      // this message can too — a flat "did not come across" would deny
      // work sitting in the new checkout and send the user to re-do it.
      notifyError(
        n === 0
          ? `${worktreeLabel(created)} was created, but its changes did not come across`
          : files === null
            ? `${worktreeLabel(created)} was created, but its changes may not have come across`
            : `${worktreeLabel(created)} was created, but only ${files} of its changes came across`,
        carried.error,
      );
    } else if (carried?.drifted) {
      // Not a failure: the changes arrived. But something wrote the
      // source while it was being read, so what arrived is a mixture
      // of two moments and the user is the only one who can tell
      // whether that matters.
      notifyRedirect(
        `${files === null ? "Carried the changes" : `Carried ${files}`} across, but the source changed while it was being read — check ${worktreeLabel(created)}`,
      );
    } else if (carried && n !== 0) {
      // `n === null` lands here too, and must: a carry-over that
      // succeeded is worth confirming even without a number.
      notifyDone(
        `Carried ${files ?? "the changes"} across to ${worktreeLabel(created)}`,
      );
    }
    // The worktree exists either way. An `outfit.error` means it follows
    // the clone's profile instead of the one asked for — said out loud,
    // for the same reason as the carry-over above.
    if (created.outfit?.error) {
      notifyError(
        `${worktreeLabel(created)} was created, but outfit could not apply the ${created.outfit.profile} profile; no agent was started`,
        created.outfit.error,
      );
    }
    // git-cow (`worktree.gitCow`): the checkout exists either way. A failed
    // hook is what plain `git worktree add` would have refused the create
    // over; a fallback is a full-size checkout where a clone was expected,
    // which otherwise only the daemon log would know.
    if (created.git_cow?.post_checkout_error) {
      notifyError(
        `${worktreeLabel(created)} was created, but its post-checkout hook failed${agent !== undefined && prompt !== undefined ? "; no agent was started" : ""}`,
        created.git_cow.post_checkout_error,
      );
    } else if (created.git_cow?.fallback) {
      // Its own toast, not a redirect: that slot holds one message, and
      // a drifted carry-over's notice above must stay readable.
      notifyError(
        `${worktreeLabel(created)} is a full checkout, not a copy-on-write clone (Settings → Git → Copy-on-write worktrees: Off stops trying)`,
        created.git_cow.fallback,
      );
    }
    // Newest first, in the section it was created into. Unplaced rows sort
    // last (`WT_ORDER`), so a new checkout used to appear at the bottom of
    // a long lane — furthest from the "＋" that was just clicked, and
    // furthest from the row the user is about to work in. The order is
    // computed from the list *plus* the created row, read fresh from the
    // daemon for the create's own project: by now the window may be showing
    // another, and this render's `worktrees` may predate the create.
    //
    // Only the rows that were **already hand-placed**, plus this one.
    // `moveWorktree` returns the whole repo's order, and writing that
    // would give a `sort_position` to every unplaced row in every
    // section — one click of any "＋" silently freezing the label sort
    // repo-wide, and falsifying the promise that what you have not
    // placed stays alphabetical. `reorder_worktrees` clears the
    // positions it is not given, so the omitted rows stay unplaced,
    // which is exactly the state they should keep.
    //
    // **One create places itself at a time.** `reorder_worktrees` clears the
    // position of every row it is not given, so two creates finishing
    // together would each write an order without the other and the loser
    // would drop to the alphabetical tail; in turn, each reads the order the
    // previous one left.
    const place = async () => {
      // Read fresh, not through `reposRef`: a sibling create placed a
      // moment ago may not have reached this window's list yet, and a row
      // missing from `order` would lose the position it was just given.
      const listed = await api.repos().then(
        (l) => l.repos,
        () => reposRef.current,
      );
      const target = listed.find((r) => r.root === entry.repoRoot);
      const siblings = (target?.worktrees ?? []).filter((w) => w.id !== created.id);
      const placed = new Set(
        siblings.filter((w) => w.sort_position !== null).map((w) => w.path),
      );
      const order = moveWorktree(
        railGroups([...siblings, created], asLaneRows(target?.lanes ?? [])),
        created.path,
        entry.lane,
        0,
      );
      if (order) {
        try {
          await api.reorderWorktrees(
            entry.repoRoot,
            order.order.filter((p) => p === created.path || placed.has(p)),
          );
        } catch (e) {
          // The worktree exists and is usable; only its position is wrong.
          // Reported, and the create still counts as made.
          notifyError("Could not place the new worktree", e);
        }
      }
      await refresh();
    };
    const turn = placeChain.current.then(place, place);
    placeChain.current = turn.catch(() => {});
    await turn;
    drop();
    // A prompt left to the window keeps its draft until then: its agent starts
    // only when the worktree is first shown, which may be after a reload — see
    // `pendingAgentRef`, whose consumer clears it. One the daemon started was
    // cleared above.
    if (watching()) {
      // Batched with `drop` above: the "being created" view hands over to
      // the worktree it became in one frame, with no blank one between.
      setOpenCreate(null);
      setActiveWtKey(String(created.id));
      return;
    }
    const row = created;
    notifyAction({
      color: "green",
      // One at a time: the rows say which others are ready.
      slot: "veld-create-ready",
      title: `${worktreeLabel(created)} is ready`,
      message: daemonStarted
        ? "Its agent is starting on your prompt."
        : pendingAgentRef.current.has(created.id)
          ? "Its agent starts with your prompt when you open it."
          : "The new worktree is in the rail.",
      hint: "Click to open",
      onClick: () => {
        const listed = allWorktreesRef.current.find((w) => w.id === row.id);
        if (listed) void selectWorktreeRef.current(listed);
      },
    });
  };

  // `dialog` is read inside the listener but deliberately not a dependency —
  // rebinding a window listener on every dialog change is wasteful, so the
  // current value comes through a ref instead.
  const dialogRef = useRef(dialog);
  dialogRef.current = dialog;
  // Drains `reopenQueue`, one dialog at a time: the next waits for this one to
  // close, which re-runs the effect.
  //
  // **Never in the turn that closed the last dialog.** A dialog closed by Esc
  // closes in a discrete event whose effects React runs before the event has
  // finished bubbling, so the window's own Esc handler then found the reopened
  // dialog open and closed it again — seen on the dev stack, as a dialog that
  // never came back. Waiting out the closing dialog's exit transition also lets
  // a dialog of the same kind mount afresh, on its restored fields — which is
  // why `REOPEN_AFTER_CLOSE_MS` must stay longer than the modal's exit.
  //
  // What's new and the start-config modal are not `dialog`s but are in the
  // way all the same, so they hold the queue too; the timer's own check looks
  // for any modal at all, whatever state opened it.
  const otherModalUp = promotions.open !== null || startConfigOpen;
  // biome-ignore lint/correctness/useExhaustiveDependencies: `reopenTick` is the "look again" signal, read through the queue it counts
  useEffect(() => {
    if (dialog.kind !== DIALOG_NONE || otherModalUp) return;
    if (!reopenQueue.current.some((r) => r.repoRoot === activeRepoRoot)) return;
    const timer = window.setTimeout(() => {
      // Something opened in the meantime: this effect runs again once it closes.
      if (dialogRef.current.kind !== DIALOG_NONE) return;
      if (document.querySelector(".mantine-Modal-content")) return;
      const i = reopenQueue.current.findIndex((r) => r.repoRoot === activeRepoRoot);
      if (i < 0) return;
      const [next] = reopenQueue.current.splice(i, 1);
      next.reopen();
    }, REOPEN_AFTER_CLOSE_MS);
    return () => window.clearTimeout(timer);
  }, [dialog.kind, otherModalUp, activeRepoRoot, reopenTick]);
  // Key routing with a terminal on screen, since it is not what it looks like:
  // xterm binds keydown on its own textarea and calls preventDefault +
  // stopPropagation for every key it consumes, so for a focused terminal this
  // window listener (bubble phase, no capture) runs *after* xterm's and never
  // sees those keys at all. Consequences, both deliberate:
  //   - Escape reaches the shell, not this handler. vim, less and TUI menus keep
  //     working. The dialog guard below therefore only matters when focus is
  //     outside a terminal.
  //   - Ctrl+K is readline's kill-to-end-of-line and stays with the shell. On
  //     macOS ⌘K still opens the palette from a focused terminal (xterm never
  //     claims meta combos), but on Linux/Windows the palette has no chord
  //     that reaches it from inside a focused terminal — `mod` there is
  //     Ctrl, and Ctrl+K belongs to the shell. Accepted trade-off: it used to
  //     have a Ctrl/⌘+Shift+P second accelerator for exactly this gap; ⌘K
  //     covers every other case.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      // `!e.shiftKey` on the `k` arm is load-bearing, not defensive styling:
      // with Caps Lock on, Shift+K reports `e.key === "k"` (Caps Lock inverts
      // the usual shift-uppercases relationship per the UI Events spec), so
      // without this a Caps-Lock-on ⌘⇧K — the restart-run chord below — would
      // also open the palette on the same press.
      if (mod && e.key === "k" && !e.shiftKey) {
        e.preventDefault();
        openPaletteRef.current();
      }
      // ⌘, / Ctrl+, — the platform convention for preferences. Bound here so a
      // plain browser tab has the shortcut too; the Electron app *also* has it as
      // a menu accelerator, which is what makes it work while a native browser
      // pane has focus and swallows every keystroke the page would otherwise see.
      // `e.key` rather than `e.code`: on a German or French layout comma is not
      // on the key `Comma` names.
      if (mod && !e.shiftKey && !e.altKey && e.key === ",") {
        e.preventDefault();
        setDialog({ kind: "settings" });
      }
      // ⌘/Ctrl+/ — open the Shortcuts overview. The dialog's own reason to
      // exist is discoverability, so it gets the closest thing this app has
      // to a universal "help" chord (Slack, Notion, GitHub all bind it).
      // **Shift is not excluded**, unlike every mod-only chord above: `/` sits
      // behind Shift on German and Spanish layouts (QWERTZ), the same class
      // of layout hazard the comma chord above already documents by name —
      // excluding Shift the way `,` does would make this chord unreachable on
      // exactly those keyboards. **Not in a chromeless window** — it is "a
      // bare dock and nothing else" by design (see its own render branch
      // below) and renders no dialogs at all; setting this state there would
      // be a silent no-op.
      //
      // **`e.code === "Digit7"` is a second, `e.shiftKey`-gated match**, added
      // because `e.key === "/"` alone was reported still broken on German
      // layouts even after Shift stopped being excluded above. On German and
      // Spanish QWERTZ, `/` is physically Shift+7 (code `Digit7`) — the
      // suspected cause is a Chromium-on-macOS behaviour where holding
      // **Cmd** together with Shift+digit reports the unshifted `"7"` instead
      // of the shifted `"/"` for `e.key`, but this has not been confirmed
      // against a live German layout, only inferred from the symptom. This
      // fallback is the mitigation either way: it is gated on `e.shiftKey` so
      // it cannot also fire the shiftless ⌘7 "go to project 7" chord below,
      // and does nothing if `e.key === "/"` was already correct.
      if (mod && !e.altKey && (e.key === "/" || (e.shiftKey && e.code === "Digit7"))) {
        if (chromeless) return;
        e.preventDefault();
        setDialog({ kind: "shortcuts" });
        return;
      }
      // ⌘1…⌘9 / ⌘` — go to a project by position, or back to the last one.
      //
      // **`e.code`, not `e.key`.** On AZERTY and several other layouts the
      // unshifted digit row is punctuation, so ⌘2 arrives with `key === "é"`; the
      // chord people mean is the key with 2 printed on it. `key` stays as the
      // fallback for anything that reports no `code`.
      //
      // Bound here so a plain browser tab has them too — though only ⌘` survives
      // there, since Chrome and Safari reserve ⌘1-9 for their own tabs and a page
      // cannot intercept them. In Veld Desktop both work, and `browserViews.js`
      // forwards them back when a native browser pane has the keyboard.
      if (mod && !e.shiftKey && !e.altKey) {
        const digit = projectShortcutDigit(e.code, e.key);
        if (digit) {
          e.preventDefault();
          goToProject(Number(digit));
          return;
        }
        if (e.key === "`" || e.code === "Backquote") {
          e.preventDefault();
          goToPreviousProject();
          return;
        }
        // ⌘B — show/hide the project column. The near-universal "toggle the
        // sidebar" chord (VS Code, Slack), and free here. **Deliberately not
        // forwarded from a focused browser pane** the way ⌘K and ⌘1…⌘9 are: ⌘B is
        // bold in every rich-text editor, and taking it from a previewed page to
        // reach a toggle you can also click is a worse trade than ⌘F's was.
        // `e.key`, and **deliberately not `e.code`** — the opposite of the digits
        // above, which is why this is not the same test. `code` names the physical
        // key, which is right for a digit (⌘2 means the key with 2 printed on it)
        // and wrong for a letter: on Dvorak the key at QWERTY's `KeyB` prints `x`,
        // so matching `code` here would swallow ⌘X — cut — in every text field.
        if (e.key === "b" || e.key === "B") {
          // **Not while the caret is in a text field.** `mod` is `meta || ctrl`, so
          // this binds Ctrl+B as well — which is what Linux and Windows users will
          // press, and also the Cocoa emacs binding for "back one character" that
          // macOS honours in every editable field. Without the guard, Ctrl+B in the
          // new-worktree name box moved the project column instead of the caret.
          // Terminals are already safe: xterm consumes the key before this listener
          // ever runs (see the note above).
          if (isEditableTarget(e.target)) return;
          e.preventDefault();
          toggleProjectColumnRef.current();
          return;
        }
      }
      /**
       * The navigation family: `⌃Tab`/`⌃⇧Tab` steps tabs, and `⌥Tab`/`⌥⇧Tab`
       * (macOS) or `⌘⇧B`/`⌘⇧N` (elsewhere) steps worktrees.
       *
       * **`preventDefault()` is the load-bearing line.** `Tab` moves DOM focus,
       * and Chromium runs that traversal as the keydown's default action *with
       * the modifiers still held* — so without this the chord tabs through the
       * app's focusable elements instead of navigating. That is exactly how the
       * first attempt at this failed.
       *
       * **Not an Electron menu accelerator, though it was written as one first.**
       * An accelerator would have reached inside a focused browser pane for
       * free, but Chromium's focus manager handles `Tab` before the menu layer,
       * so a `Control+Tab` accelerator never consumes the key — it fires
       * unreliably and the page tabs anyway. Verified the hard way. Panes are
       * served by `browserViews.js` forwarding instead, and terminals by
       * `isAppShortcutChord`.
       *
       * **Why Tab at all**: every modifier+arrow combination is spoken for on
       * every platform — `⌘`+arrow is caret motion (and was a reported terminal
       * bug), `⌘⇧`+arrow is selection, `⌥`+arrow is word motion, `⌃`+arrow is
       * Mission Control, `⌘⌥`+arrow is Rectangle and Magnet, `Ctrl+Alt`+arrow is
       * GNOME/KDE workspaces, `Ctrl+Shift`+arrow is word selection. `Tab`
       * survives, and `⇧` gives the reverse direction for free.
       */
      if (e.key === "Tab" && !isEditableTarget(e.target)) {
        // **Not behind an open dialog.** A menu accelerator cannot be
        // conditional, which is why ⌘T/⌘W guard this in their own handler; these
        // are page-dispatched and can, so they do. The release that ships these
        // chords auto-opens a What's New card *naming them* — without this,
        // reading that card and pressing ⌃Tab cycles the strip invisibly behind
        // it.
        if (
          pageChordsBlocked({
            dialogKind: dialogRef.current.kind,
            promotionsOpen: promotionsOpenRef.current,
          })
        )
          return;
        // Tabs: literal Ctrl on every platform, so the chord is the same
        // everywhere and cannot be confused with `mod`.
        if (e.ctrlKey && !e.metaKey && !e.altKey) {
          // Nothing to cycle with no strip on screen — the Runs view, or a
          // worktree still resolving. Without this the shell's order contains
          // only *other* windows' tabs, so `nextInCycle` lands on one of those
          // and a "next tab" press raises a detached window instead: the chord
          // teleports the user out of the window they pressed it in.
          if (!paneMountedRef.current) return;
          e.preventDefault();
          void stepTab(e.shiftKey ? -1 : 1);
          return;
        }
        // Worktrees, macOS: ⌥Tab rhymes with ⌃Tab one level up and is free here
        // (the OS switcher is ⌘Tab). Off macOS the same chord *is* the window
        // switcher, which is why that platform uses literal Ctrl+Shift+B/N below.
        if (e.altKey && !e.metaKey && !e.ctrlKey) {
          // **Returned before `preventDefault`**, not after: a detached window
          // is a satellite of one worktree and must not move the rail, and
          // swallowing the key there too would leave ⌥Tab dead rather than
          // merely inapplicable.
          if (chromeless) return;
          e.preventDefault();
          stepWorktree(e.shiftKey ? -1 : 1);
          return;
        }
      }

      // ⌘/Ctrl+⇧ + a letter or Enter — the run actions: focus mode, the
      // IDE/Runs view switch, update main, cycling the run selector,
      // start/stop, and restart. One guard for all of them: none means anything
      // to a focused text field, unlike ⌘B's emacs binding above.
      //
      // Navigation is Tab-shaped and lives a few lines up, not in this block.
      if (mod && e.shiftKey && !e.altKey && !isEditableTarget(e.target)) {
        // Focus mode is a plain settings toggle with nothing worktree- or
        // view-specific about it, so it carries no `chromeless`/`mode` guard —
        // it means the same thing everywhere.
        if (e.key === "l" || e.key === "L") {
          e.preventDefault();
          saveSettingsRef.current({ "focus.enabled": !focusPrefsRef.current.enabled });
          return;
        }
        // Go to whatever needs you, in any project — the top bar's Next
        // button from the keyboard, through the same single owner (`goNextRef`).
        //
        // Not in the Tab-shaped navigation block a few lines up, deliberately:
        // those step a list one place and this jumps to a specific destination
        // in a project you may not have selected, which is a different gesture
        // that happens to also move the selection.
        if (e.key === "j" || e.key === "J") {
          // Guarded like the split chord above, and for the same reason: landing
          // on another worktree behind an open modal moves the whole app
          // somewhere the user cannot see, and they close the dialog onto a
          // screen they did not ask for.
          if (
            pageChordsBlocked({
              dialogKind: dialogRef.current.kind,
              promotionsOpen: promotionsOpenRef.current,
            })
          )
            return;
          e.preventDefault();
          // A detached window renders one pane, no rail and no selection, so
          // there is nothing here for this to move.
          //
          // **After `preventDefault`, matching ⌘⇧X below rather than the ⌥Tab arm
          // above.** That arm returns *first*, and says so, because swallowing the
          // key would leave it dead rather than merely inapplicable — but that
          // reasoning is the Tab family's, not this chord's. `handleKeyEvent`
          // hands ⌘⇧J to the window rather than to xterm (`terminalKeys.ts:253`,
          // because `isAppShortcutChord` claims it), so a focused terminal has
          // given the key up before this listener ever runs, and returning early
          // would hand it to nothing but the browser's own binding. Cite ⌘⇧X, not
          // ⌥Tab: same shape, same order, same reason.
          if (chromeless) return;
          goNextRef.current();
          return;
        }
        // Worktrees, **off macOS**: `Ctrl+Shift+B`/`N` — adjacent keys, left is
        // previous and right is next. That platform cannot use the `⌥Tab` this
        // app prefers, because there it is the window switcher. Matched without
        // a platform check: a Mac keyboard produces the same event, and a second
        // way in costs nothing when the *overview* is what promises one chord
        // per action per platform (`KeyCombo.platform`).
        if (
          (e.key === "b" || e.key === "B" || e.key === "n" || e.key === "N") &&
          // **Literal Ctrl, never `mod`.** This is the *non-macOS* spelling; on
          // a Mac the chord is ⌥Tab, and matching `mod` here would make ⌘⇧B/N a
          // second way to do the same thing there — which the registry says
          // does not exist and `combosFor` never shows.
          e.ctrlKey &&
          !e.metaKey
        ) {
          if (chromeless) return;
          e.preventDefault();
          stepWorktree(e.key.toLowerCase() === "b" ? -1 : 1);
          return;
        }
        // Split: move the active tab to the other dock, which creates the split
        // when that dock is empty. **⌘⇧D, not ⌘D**, even though ⌘D is what iTerm
        // and Ghostty use — `mod` includes literal Ctrl, and `Ctrl+D` is EOF in
        // every shell. Adding Shift steps around that on both platforms at once
        // rather than needing a per-platform chord. No `chromeless` guard: a
        // detached window is a dock and can split like any other.
        if (e.key === "d" || e.key === "D") {
          // Guarded like the Tab chords above, and for the same reason: moving a
          // tab between docks behind an open modal is invisible.
          if (
            pageChordsBlocked({
              dialogKind: dialogRef.current.kind,
              promotionsOpen: promotionsOpenRef.current,
            })
          )
            return;
          e.preventDefault();
          paneHandleRef.current?.splitActiveTab();
          return;
        }
        // Switching view is the one worktree-scoped chord that must keep
        // working from *both* views — that is its whole job — so it is
        // guarded on `chromeless` alone, never on `mode`.
        if (e.key === "x" || e.key === "X") {
          e.preventDefault();
          if (chromeless) return;
          setModeRef.current(modeRef.current === "ide" ? "runs" : "ide");
          return;
        }
        // Everything below acts on the IDE cockpit's own selection (a
        // worktree, its run, its rail) and renders its confirmation dialogs
        // only in the IDE-mode return — see `settingsDialog`-style hoisting
        // above for the two that ARE hoisted, and note `update-main-dirty`,
        // the failure path here, is not one of them. Firing from Runs view or
        // a chromeless window would act on state the user cannot see or, for
        // `update-main-dirty`, silently open a dialog nothing renders.
        if (modeRef.current !== "ide" || chromeless) return;
        if (e.key === "u" || e.key === "U") {
          e.preventDefault();
          updateMainRef.current();
          return;
        }
        if (e.key === "o" || e.key === "O") {
          e.preventDefault();
          const wt = worktreeRef.current;
          if (wt && canRunWorktreeNowRef.current(wt)) stepPreset();
          return;
        }
        if (e.key === "Enter") {
          e.preventDefault();
          const wt = worktreeRef.current;
          if (!wt) return;
          // Mirrors `TopBar`'s ▶/■ button exactly: same `disabled` expression,
          // same choice of target by `running || starting`. The start side
          // goes through `startOrOpenPickerRef` rather than starting the
          // worktree directly — a worktree with no stored selection yet needs
          // the picker, the same as the ▶ button already does.
          const pendingAction = pendingActionRef.current;
          const starting = startingRef.current;
          const running = runningRef.current;
          const disabled =
            (pendingAction !== null && !starting) ||
            (!running && !canStartRef.current && !starting);
          if (disabled) return;
          if (running || starting) stopWorktreeRef.current(wt, boundRunRef.current);
          else startOrOpenPickerRef.current(wt);
          return;
        }
        if (e.key === "k" || e.key === "K") {
          e.preventDefault();
          const wt = worktreeRef.current;
          // Mirrors the restart button's own `disabled={!running || pending
          // !== null}` exactly. Not ⌘⇧R: that chord is Electron's own
          // `forceReload` menu accelerator (`desktop/src/main.js`'s Edit menu),
          // which the OS delivers to the menu before this listener ever runs —
          // the shortcut would silently reload the window instead of firing.
          if (wt && runningRef.current && pendingActionRef.current === null) {
            restartWorktreeRef.current(wt, boundRunRef.current);
          }
          return;
        }
      }
      // Not while a batch is mid-flight: closing would read as a cancel and the
      // requests would carry on regardless. See `batchBusy`.
      if (
        escapeClosesDialog({
          key: e.key,
          dialogKind: dialogRef.current.kind,
          batchBusy: batchBusy.current,
        })
      ) {
        closeDialog();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // ---- Panes -------------------------------------------------------------
  // One layout per worktree, restored so a reload comes back to the same tabs —
  // and, because a terminal tab's id is its daemon session id, to the same
  // running shells. In Veld Desktop the layout also survives the app itself
  // restarting (see `layoutSlotKey`), which is the half that makes surviving
  // shells reachable after an app update rather than merely alive. Read with a
  // lazy initialiser rather than in an effect: an empty first render would prune
  // every restored session before the restore landed.
  /** Every worktree is shown by another window, so this one has nothing to
   *  display that is its own. */
  const [claimBlocked, setClaimBlocked] = useState(false);
  /**
   * The worktree this client has actually been **granted**, as opposed to the
   * one it has selected.
   *
   * The two are not the same and conflating them was a real defect: the panes of
   * a worktree name live PTY sessions, and attaching to one *takes it over*, so
   * a client that renders a layout before its claim is answered steals the
   * shells of whichever client legitimately holds it. On boot the gap is wide —
   * the selection is restored from `?wt=`/storage immediately while the claim
   * waits out every other holder's yield — which is exactly when a second client
   * is most likely to be up.
   *
   * So nothing reads a layout until this is set, and only a granted claim sets
   * it. A detached window sets it directly: it is a satellite of its origin's
   * claim and makes none of its own.
   */
  const [shownId, setShownId] = useState<number | null>(null);
  /**
   * Bumped to ask about a waiting hand-off again for the worktree already on
   * screen. The seed effect asks when the shown worktree *changes*; a click on
   * the row that is already shown changes nothing, so after **Not now** that
   * click needs its own trigger.
   */
  const [handoffAsk, setHandoffAsk] = useState(0);
  /** …and through a ref, for the reconnect handler, which is registered once. */
  const shownRef = useRef<number | null>(null);
  shownRef.current = shownId;
  /**
   * Whether this client has ever been granted a worktree.
   *
   * The difference between the two ways `shownId` can be `null`, and they need
   * opposite answers on reconnect. **Never granted** — the boot claim ran while
   * the socket was still connecting and answered `offline` — means the window is
   * showing nothing and must try again, or it stays blank forever with the boot
   * effect keyed on a selection that has not changed. **Granted and then
   * yielded** means another client has it now, and re-claiming on reconnect
   * would take it straight back off them.
   */
  const grantedRef = useRef(false);
  /** Bumped by anything that supersedes a running acquire — a newer acquire, or
   *  a rail click. See `acquireRef`. */
  const acquireGenRef = useRef(0);
  /**
   * How many claims this window is waiting on an answer for.
   *
   * **Read by the re-acquire effect, which must not fire into an open question.**
   * The daemon broadcasts the claims table as soon as it *records* a claim, up to
   * `YIELD_ACK` before it answers the claimer — so the click that wins a worktree
   * changes `freeKey` while `claimBlocked` is still set, and an effect keyed on
   * that alone would start an acquire that supersedes the very click that woke it.
   * A superseded claim is answered with `superseded`, which the UI deliberately
   * says nothing about: the user's click would simply vanish.
   */
  const claimsInFlight = useRef(0);
  /** The selection, for the reconnect handler — see `grantedRef`. */
  const selectedRef = useRef<number | null>(null);
  /** …and the row itself, for the paths that re-acquire it. */
  const worktreeRef = useRef<Worktree | null>(null);
  // Assigned during render, like `layoutsRef`: an acquire started from a socket
  // handler must see the selection this render was built from.
  selectedRef.current = worktree?.id ?? null;
  worktreeRef.current = worktree;
  /** Acknowledgements for yields whose release has been scheduled but not yet
   *  committed. State rather than a ref, because the point is to have something
   *  an effect can run *after* — see the yield handler below. */
  const [yieldAcks, setYieldAcks] = useState<(() => void)[]>([]);

  // Mirrored into a ref, the same idiom `dialogRef` uses above: an effect with `[]`
  // deps closes over the first render's `layouts` forever, and a decision that has to
  // be made *before* a `setLayouts` call cannot come from inside the updater — see the
  // terminal `open_url` handler.
  const layoutsRef = useRef<Record<number, PaneLayout>>({});
  /**
   * An agent pane the create dialog asked for, waiting for its worktree's
   * layout to exist.
   *
   * The New worktree dialog can start an agent on a prompt, and the pane it
   * needs belongs to a worktree that has no layout yet: layouts are seeded
   * when a worktree is first *shown* (the effect below), which happens after
   * the create response, after the claim, and asynchronously. A ref rather
   * than state because nothing renders from it — it is a one-shot fact handed
   * from a click to the next seed, and re-rendering on it would only make the
   * hand-off visible.
   *
   * **Keyed by worktree, not a single slot.** Creates run in the background now
   * (`runCreate`), so two can finish before either checkout is opened, and a
   * finished create no longer opens its checkout when the person has moved on —
   * its agent waits here until they do.
   */
  const pendingAgentRef = useRef(
    new Map<
      number,
      {
        spec: PaneSpec;
        prompt: string;
        attachments: QueuedFile[];
        repoRoot: string;
        /** The checkout it was made for: see the seed effect's check. */
        path: string;
      }
    >(),
  );
  const [layouts, setLayouts] = useState<Record<number, PaneLayout>>(() =>
    loadLayouts(layoutSlot, windowSeed, windowRestored, chromeless),
  );
  const layout = worktree ? layouts[worktree.id] : undefined;

  /**
   * The rail's attention affordance: go to this worktree's node health.
   *
   * Two steps that cannot be collapsed into one. The selection has to land first
   * — a claim can be refused, and `selectWorktree` reports that — and the pane
   * write has to wait for `layouts[id]` to exist, because the effect that seeds a
   * newly selected worktree's layout reads the **shared store** and only when it
   * finds no entry of its own. Writing a layout here would therefore make that
   * effect skip the read and grow a second set of panes for a worktree another
   * window has, which is the failure the shared store exists to prevent.
   *
   * So the request is recorded and drained once the layout is there. Declared
   * above the yield handler because that handler has to be able to abandon it:
   * see the comment there for the interleaving that made it necessary.
   */
  const [diagnoseFor, setDiagnoseFor] = useState<number | null>(null);
  const diagnoseWorktree = async (w: Worktree) => {
    if (!(await selectWorktree(w))) return;
    setDiagnoseFor(w.id);
  };
  useEffect(() => {
    if (diagnoseFor === null) return;
    // The selection went somewhere else (another click, the worktree was
    // forgotten). A request that waits for a layout it will never see would
    // otherwise fire on some later visit instead.
    if (worktree?.id !== diagnoseFor) {
      setDiagnoseFor(null);
      return;
    }
    const l = layouts[diagnoseFor];
    if (!l) return;
    const next = revealDiagPane(l, "nodes");
    setDiagnoseFor(null);
    if (next === l) return;
    setLayouts((prev) =>
      prev[diagnoseFor] === l ? { ...prev, [diagnoseFor]: next } : prev,
    );
  }, [diagnoseFor, worktree?.id, layouts]);

  useEffect(() => {
    // A detached window's panes are its own (`saveLayouts`); a main window's
    // belong to the worktree and go to the daemon, which is what makes them the
    // same panes in a browser tab and in the app.
    saveLayouts(layoutSlot, layouts, chromeless);
    if (!chromeless) syncLayouts(layouts);
  }, [layouts]);

  /**
   * Give a newly selected worktree a layout. New worktrees inherit the split of
   * one already open, so the proportions the user chose carry across instead of
   * snapping back to 50/50 on every new worktree.
   *
   * **Read from the daemon, at the moment of showing it.** A worktree has one
   * set of panes and the database holds it, so this is where a browser tab picks
   * up the very terminals the desktop app has running rather than inventing a
   * second set beside them. Reading it now rather than at boot is the same
   * discipline the shared store needed and for a stronger reason: another
   * *client* may have been using this worktree since, and there is no longer any
   * local copy that could stand in for what it left.
   *
   * **Keyed on the granted claim, never on the selection.** The selection is
   * restored from `?wt=`/storage the moment the worktree list resolves, while
   * the claim is still waiting out other clients' yields — so keying this on
   * `worktree?.id` fetched and mounted the panes first and learned they belonged
   * to somebody else afterwards, by which time this client had already taken
   * over their shells. On boot with a second client up, that is the common case
   * rather than a race.
   */
  /**
   * Start a handed-off worktree's agent pane: the tab under the session id the
   * daemon recorded, the prompt queued for its first launch, the tab seeded into
   * that worktree's layout. Idempotent through `hasTab` — the same session id is
   * the same tab, which is what a reload before the agent started relies on.
   */
  const startHandoff = (worktreeId: number, spec: PaneSpec, sessionId: string, prompt: string) => {
    const tab = handoffPaneTab(spec, sessionId);
    queueInitialPrompt(tab.id, prompt, spec.label);
    setLayouts((prev) => {
      // A worktree this window has no layout for is one it no longer holds (it
      // was yielded or removed while the review was open): starting there would
      // persist a default layout over the real one, so it is left alone.
      const base = prev[worktreeId];
      if (base === undefined || hasTab(base, tab.id)) return prev;
      return { ...prev, [worktreeId]: seedPane(base, tab) };
    });
  };
  const startHandoffRef = useRef(startHandoff);
  startHandoffRef.current = startHandoff;

  useEffect(() => {
    const id = shownId;
    if (id === null) return;
    // A detached window's panes came with it and are not the worktree's.
    if (chromeless) {
      setLayouts((prev) =>
        prev[id]
          ? prev
          : { ...prev, [id]: defaultLayout(Object.values(prev)[0]?.ratio ?? DEFAULT_RATIO) },
      );
      return;
    }
    // The agent pane the create dialog asked for, if this is that worktree.
    // Read once, here, so every branch below agrees about whether there is one.
    //
    // Only if the checkout is still the one it was made for. The agent waits
    // until the worktree is first opened, so the checkout may be deleted
    // first and its id (a reusable SQLite rowid) handed to a new one — from
    // the CLI or an agent, which no create here clears it for. That one must
    // not open on somebody else's prompt.
    const pending = pendingAgentRef.current.get(id);
    const listedAs = allWorktreesRef.current.find((w) => w.id === id);
    if (pending && listedAs && listedAs.path !== pending.path) {
      pendingAgentRef.current.delete(id);
    }
    const wanted = pendingAgentRef.current.get(id) ?? null;
    // Through the ref, not `layouts`: this effect is keyed on the selection
    // alone, so the render's `layouts` can be a commit behind a layout that has
    // just been adopted — and re-fetching one already on screen would restore an
    // older version over the user's last change.
    //
    // **A pending agent pane goes on regardless.** A newly created worktree with
    // a layout already in this window is reachable — `worktrees.id` is a
    // reusable SQLite rowid, so a permanently deleted checkout's layout can
    // still be stored under the number the new one just took — and the answer
    // there is to put the pane into the layout that exists, not to report a
    // failure and not to replace what is on screen. Returning early instead
    // discarded the pane silently, which is the whole class of bug this
    // hand-off keeps producing.
    const alreadyHere = layoutsRef.current[id] !== undefined;
    // An agent pane `veld ide worktree new` left waiting here. The same hand-off as
    // `wanted`, except that it was made by another process and outlives this
    // window: it is the daemon's until the session it names has spawned, so a
    // window that reloads before then reaches it again — and since the tab
    // carries that session id, seeding it again is a no-op for the layout.
    const handed =
      wanted === null
        ? allWorktreesRef.current.find((w) => w.id === id && w.handoff)
        : undefined;
    if (alreadyHere && wanted === null && handed === undefined) return;
    let cancelled = false;
    void (async () => {
      let stored: PaneLayout | null = null;
      if (!alreadyHere) {
        try {
          stored = await readLayout(id);
        } catch {
          // The daemon is unreachable. Seeding a default is the same answer as
          // "nothing stored", and it cannot destroy anything: the first save
          // presents version 0, loses the check against whatever is really
          // there, and adopts it.
        }
      }
      if (cancelled) return;
      // **Before the panes render.** These shells were expected to be running
      // when this client found them, so a terminal that cannot reattach says so
      // instead of quietly opening a fresh prompt — which is exactly what a
      // browser tab used to do for every terminal the app had open.
      if (stored) noteExpectedResumes(terminalIds(stored));
      // Built here rather than inside the updater: `configPaneTab` mints a tab
      // id and records the user's consent to a fresh launch
      // (`markPaneCreated`), and an updater React may call twice would spend
      // both twice.
      let agentTab: PaneTab | null = null;
      if (handed?.handoff) {
        let prompt: string | null = null;
        let started = false;
        let startedPane = "";
        let relaunch = false;
        let starting = false;
        let fromDialog = false;
        try {
          const read = await api.worktreeHandoff(id);
          if (read.starting) {
            starting = true;
          } else {
            prompt = read.prompt;
            started = read.started === true;
            startedPane = read.pane;
            relaunch = read.relaunch === true;
            fromDialog = read.from_dialog === true;
          }
        } catch {
          // Gone (another window started it a moment ago) or unreachable; either
          // way there is nothing to start, and a later show will look again.
        }
        if (cancelled) return;
        // The daemon is still handing the agent its prompt. Look again shortly —
        // this effect only re-runs when asked, and the agent is about to exist.
        if (starting) {
          window.setTimeout(() => {
            if (!cancelled) setHandoffAsk((n) => n + 1);
          }, 2000);
        }
        const resolved =
          prompt === null
            ? null
            : handoffAgent(
                handed.ide.panes,
                handed.handoff.pane,
                recallLastAgent(window.localStorage, handed.repo_root),
              );
        // The daemon already started it (`worktree.autostartHandoffs`): the agent
        // is running with its prompt, so the tab only attaches — no review, no
        // prompt typed a second time. Its attach retires the hand-off.
        // Never the "could not start" path below for a running agent: that one
        // drops the hand-off, and with it the only record of a session no tab names.
        const startedSpec = started
          ? (handed.ide.panes.find((p) => p.id === startedPane) ??
            resolved ?? { id: startedPane, label: "Agent" })
          : null;
        if (prompt !== null && startedSpec) {
          agentTab = startedHandoffTab(startedSpec, handed.handoff.session_id);
          noteExpectedResumes([agentTab.id]);
          // The dialog's own prompt, started by the daemon: `runCreate` clears
          // its draft when the create answers, but a window reloaded while the
          // create ran never saw that answer. The row carries the message as
          // sent — the text, then the files' mentions.
          if (fromDialog) {
            const draft = recallPromptDraft(window.localStorage, handed.repo_root);
            if (launchClearsDraft(draft, prompt)) {
              rememberPromptDraft(window.localStorage, handed.repo_root, "");
            }
          }
        } else if (prompt !== null && resolved === null) {
          // Given up on only when the checkout declares no agent pane at all —
          // then nothing could ever start it, and keeping it would repeat this
          // toast on every show. One that is merely unavailable right now (a
          // `requires_bin` missing, a config mid-edit) stays pending for the
          // next show, and the toast still carries the prompt.
          const declaresAgent = handed.ide.panes.some((p) =>
            paneTakesPrompt({ ...p, available: true }),
          );
          notifyError(
            `Could not start the agent in ${worktreeLabel(handed)}`,
            new Error(
              (declaresAgent
                ? "no agent pane this checkout declares can start right now — it will be tried again next time you open it. The prompt is: "
                : "this checkout declares no agent pane that can take a prompt — its prompt was: ") +
                prompt,
            ),
          );
          if (!declaresAgent) void api.deleteWorktreeHandoff(id).catch(() => {});
        } else if (prompt !== null && resolved !== null) {
          const sessionId = handed.handoff.session_id;
          // Already in the layout means it was already approved here — a reload
          // between Start and the agent spawning — so it is not asked again, and
          // the agent is the one that tab names: the review's menu can have
          // picked another than the one resolved above.
          // Not after a relaunch: that tab attached to an agent the daemon started,
          // which died before anyone opened it — nobody approved anything.
          const approvedTab = relaunch
            ? null
            : findTab(layoutsRef.current[id] ?? stored ?? defaultLayout(), sessionId);
          const approved = approvedTab !== null;
          const spec =
            handed.ide.panes.find((p) => approvedTab !== null && p.id === approvedTab.spec) ??
            resolved;
          const wanted = handed.handoff.pane;
          // Against `resolved`, not `spec`: an approved tab naming another agent
          // was picked from the review's menu, not substituted for a missing one.
          const substituted = wanted !== "" && resolved.id !== wanted && spec === resolved;
          // The dialog's own prompt is the person's, approved when they pressed
          // Create: it starts without the review an agent's task gets — unless
          // it already ran here once and that agent is gone, when re-sending it
          // unasked could repeat work.
          const review = fromDialog ? relaunch : worktreeReviewHandoffs(settingsRef.current ?? {});
          if (!approved && review) {
            // Held for review instead of started. Never over another dialog:
            // the next open of this worktree asks again.
            const review: DialogState = {
              kind: "handoff-review",
              worktreeId: id,
              worktree: worktreeLabel(handed),
              sessionId,
              spec,
              others: handoffAlternatives(handed.ide.panes, spec),
              repoRoot: handed.repo_root,
              prompt,
              substitutedFor: substituted ? wanted : undefined,
              fromDialog,
            };
            setDialog((d) => (d.kind === DIALOG_NONE ? review : d));
          } else {
            if (substituted) {
              notifyRedirect(
                `The "${wanted}" pane the hand-off asked for can't start in ${worktreeLabel(handed)} — started ${spec.label} instead`,
              );
            }
            agentTab = handoffPaneTab(spec, sessionId);
            queueInitialPrompt(agentTab.id, prompt, spec.label);
          }
        }
      }
      if (wanted !== null && pendingAgentRef.current.get(id) === wanted) {
        pendingAgentRef.current.delete(id);
        // **The draft goes when its prompt does**, here and not when the create
        // returned: until this moment the prompt lived only in this map, and a
        // reload in between would have lost it. Only if the draft is still this
        // prompt — a dialog opened meanwhile may have written a newer one. A
        // prompt that never got this far (outfit or hook failed, pane gone)
        // keeps its draft for a retry.
        if (clearsDraft(recallPromptDraft(window.localStorage, wanted.repoRoot), wanted.prompt)) {
          rememberPromptDraft(window.localStorage, wanted.repoRoot, "");
        }
        agentTab = configPaneTab(wanted.spec);
        // Queued before the pane can mount, which is what makes the prompt
        // arrive on this pane's *first* launch rather than on whatever it is
        // doing by the time a later effect gets round to it.
        queueInitialPrompt(agentTab.id, wanted.prompt, wanted.spec.label, wanted.attachments);
      }
      // Idempotent, because a React updater may run twice: `hasTab` makes a
      // second pass a no-op instead of a second copy of the same pane.
      const seed = (layout: PaneLayout) =>
        agentTab === null || hasTab(layout, agentTab.id)
          ? layout
          : seedPane(layout, agentTab);
      setLayouts((prev) => {
        const existing = prev[id];
        // A layout arrived while `readLayout` was in flight — another window
        // yielding this worktree, or a socket frame. It is not replaced: it is
        // the newer one. But the pane the user asked for still belongs in it.
        if (existing) {
          const next = seed(existing);
          return next === existing ? prev : { ...prev, [id]: next };
        }
        return {
          ...prev,
          [id]: seed(stored ?? defaultLayout(Object.values(prev)[0]?.ratio ?? DEFAULT_RATIO)),
        };
      });
    })();
    return () => {
      cancelled = true;
    };
  }, [shownId, chromeless, handoffAsk]);

  /**
   * Let go of one worktree's panes, because another window is taking it.
   *
   * The in-memory half of "one set per worktree". A window keeps the panes of
   * worktrees it has visited — mounted and attached, so switching back is
   * instant rather than a reconnect and a scrollback replay — and gives one up
   * only when somebody else claims it. Releasing on every switch instead was
   * the first version, and it made the common case (one window, switching back
   * and forth) pay for a collision that could not happen.
   *
   * `releaseTerminal`, never `disposeTerminal`: letting go is not closing. The
   * shells keep running, the layout stays in the shared store, and the window
   * that claimed the worktree picks up both. Same distinction detach relies on,
   * and the release must happen *before* the layout leaves state, because
   * `pruneTerminals` ends whatever the layouts no longer name.
   *
   * **And the window that asked is waiting.** It does not attach to these
   * terminals until this window acknowledges, so the ack has to mean the release
   * has happened — not that the message arrived. The release runs inside the
   * `setLayouts` updater, i.e. during the render React schedules from here, so
   * the ack is queued for the effect below and sent after that commit.
   */
  const onYield = useRef<(worktreeId: number, ack: () => void) => void>(() => {});
  useEffect(() => {
    if (chromeless) return;
    onYield.current = (worktreeId: number, ack: () => void) => {
      // A pending "reveal node health" request for this worktree can never be
      // satisfied now, and its own guard cannot see that: a yield deletes the
      // layout without touching the *selection*, so `worktree?.id` still equals
      // `diagnoseFor` while the layout it is waiting for is gone for good —
      // nothing re-seeds it, because the seeding effect is keyed on the selection
      // too. Left set, the request would fire on some later visit and open a
      // Nodes pane nobody asked for then.
      setDiagnoseFor((cur) => (cur === worktreeId ? null : cur));
      // It is not granted to this client any more, so nothing may re-seed it —
      // and a reconnect must not ask for it back.
      setShownId((cur) => (cur === worktreeId ? null : cur));
      // Nor may a save composed before the release still land: it would be sent
      // at a version the *claiming* client has not moved yet, be accepted, and
      // replace the panes this handler just handed over.
      cancelPendingWrite(worktreeId);
      setLayouts((prev) => {
        const giving = prev[worktreeId];
        if (!giving) return prev;
        for (const tab of allTabs(giving)) {
          if (tab.kind === "terminal") releaseTerminal(tab.id);
        }
        const next = { ...prev };
        delete next[worktreeId];
        return next;
      });
      // Batched with the update above into one commit, which is what makes the
      // effect below run *after* the release rather than beside it. Queued even
      // when there was no layout to give up: the claimer is waiting either way,
      // and the answer is "nothing to let go of".
      setYieldAcks((q) => [...q, ack]);
    };
    return () => {
      // Back to a handler that releases nothing, which is what an unmounted app
      // can honestly promise. The daemon waits out its acknowledgement timeout
      // and proceeds — the documented fallback.
      onYield.current = () => {};
    };
  }, [chromeless]);

  /**
   * Answer the yields whose release is now on screen.
   *
   * A passive effect, because that is the first moment the `setLayouts` updater
   * above has actually run: acknowledging from inside the listener would promise a
   * release that React has not performed yet, and the claiming window attaches on
   * the strength of that promise.
   */
  useEffect(() => {
    if (yieldAcks.length === 0) return;
    const sent = new Set(yieldAcks);
    for (const ack of sent) ack();
    // **Filtered, never cleared.** React flushes a passive effect in a later task
    // than the commit it belongs to, so a socket frame can append a yield in
    // between — and `setYieldAcks([])` would discard it. That yield is then never
    // acknowledged at all and its claimer waits out the full acknowledgement
    // timeout for a release that has already happened, which is the one thing
    // this channel exists to avoid. Two review angles found this line
    // independently.
    setYieldAcks((q) => q.filter((ack) => !sent.has(ack)));
  }, [yieldAcks]);

  /**
   * Tell the daemon what this client is holding, so it knows who to ask.
   *
   * Only a main window: a detached one holds tabs transferred out of a worktree
   * its origin owns, and must never be asked to yield them — they are already
   * where they belong.
   */
  useEffect(() => {
    if (chromeless) return;
    channel.holds(Object.keys(layouts).map(Number));
  }, [chromeless, layouts]);

  /**
   * Tell the *shell* which worktree is on screen, which is a different question.
   *
   * The daemon arbitrates ownership; Electron only needs this to route a
   * cross-window tab drop at a window those tabs belong in — a question about
   * its own windows, and the one thing it can still answer better than anyone.
   * A detached window never reports: its worktree is fixed at creation and the
   * shell reads it from the window record.
   */
  useEffect(() => {
    if (chromeless) return;
    // The *granted* worktree, not the selected one: a drop routed at a window
    // that has asked for a worktree but not been given it would put tabs into a
    // set of panes it is about to stop showing.
    void desktopWindow?.showsWorktree?.(shownId).catch(() => {});
  }, [chromeless, shownId]);

  /**
   * Take a worktree, or the next free one — the single path by which this client
   * comes to be showing anything.
   *
   * Shared by boot and by every reconnect, and that sharing is the point. It was
   * two code paths, and the second one was wrong in two ways at once: it refused
   * on one worktree without ever hunting, and it set `claimBlocked` — which
   * replaces the whole workspace, rail included — for a single refusal. Waking a
   * laptop whose worktree somebody had opened in a browser meanwhile left the
   * window with no way back except ⌘K.
   *
   * Held in a ref because the socket's handlers are registered once, at boot, and
   * would otherwise close over the first render's state forever.
   */
  const acquireRef = useRef<(preferred: Worktree) => Promise<void>>(async () => {});
  acquireRef.current = (preferred: Worktree) => {
    const gen = ++acquireGenRef.current;
    return acquireWorktree(preferred, {
      // Counted around the claim itself rather than around the whole acquire, so
      // the window between a granted claim and the next question is not counted as
      // one — see `claimsInFlight`.
      claim: async (id, focusHolder) => {
        claimsInFlight.current++;
        try {
          return await channel.claim(id, focusHolder);
        } finally {
          claimsInFlight.current--;
        }
      },
      release: (id, seq) => channel.release(id, seq),
      // **Openable ones only.** This was the repo's whole list, so a hunt could
      // land on a worktree in the trash or one this window had just confirmed the
      // removal of — opening panes, terminals and a browser rooted at a directory
      // on its way off the disk. The rail already refuses to select those on a
      // click; the hunt reaches the same rows without one.
      candidates: () => openableWorktrees(worktreesRef.current, isDeleting),
      show: (target) => {
        grantedRef.current = true;
        setActiveRepoRoot(target.repo_root);
        setActiveWtKey(String(target.id));
        setShownId(target.id);
        setClaimBlocked(false);
      },
      blocked: () => setClaimBlocked(true),
      // Refused, so this client is not showing it — and `preferred` is the
      // worktree it *was* showing whenever a reconnect asks for it back.
      notGranted: (id) => setShownId((cur) => (cur === id ? null : cur)),
      // **A generation, not a condition about the current state.** The first
      // attempt asked "is anything shown yet", and that was wrong in a way worth
      // recording: nothing nulls `shownId` when the *selection* changes without a
      // claim — switching repo, importing one, creating a worktree — so the
      // acquire for the new selection cancelled itself before it started, the
      // worktree was never claimed, and the workspace rendered empty until the
      // user clicked a rail row. "Has something newer started" is the question,
      // and only a counter answers it without depending on what that newer thing
      // has managed to do yet.
      live: () => acquireGenRef.current === gen,
    });
  };

  /**
   * Claim the worktree this window resolved to on its own, without a click.
   *
   * `selectWorktree` covers the rail; this covers boot, a restored `?wt=`, and
   * the fallback that lands on the first repo — all of which put a worktree on
   * screen without anyone choosing it.
   *
   * **Keyed on the selection, never on the worktree list.** `worktrees` gets a
   * new identity on every 5s poll, so having it in the deps re-claimed the same
   * worktree every five seconds for the life of the window — invisible while a
   * claim was synchronous, and not once a claim could be *superseded*, because
   * the poll's claim then overtook a rail click that was waiting on a holder.
   */
  useEffect(() => {
    if (chromeless || !worktree) return;
    // Already granted, so there is nothing to ask for — this effect re-runs on
    // every selection change, including the one `selectWorktree` has just been
    // granted, and asking again costs a second round trip plus a second yield
    // ask to anyone still listing that worktree. A *skip*, not a cancel: it
    // cannot reproduce the self-cancelling predicate this replaced, because it
    // never starts an acquire that then refuses to act.
    if (shownRef.current === worktree.id) return;
    // No cleanup: a selection change re-runs this effect, and starting a new
    // acquire is itself what cancels the old one.
    void acquireRef.current(worktree);
  }, [chromeless, worktree?.id]);

  /**
   * Each project remembers the worktree it was last on. See `ide/lastWorktree.ts`.
   *
   * **The granted worktree, not the selected one**, which is why this sits here
   * rather than beside `switchToProject`: `shownId` is set only by a claim this
   * client won (`show`, and `selectWorktree`'s success path) and nulled by
   * `notGranted` on a refusal, so this records where the window *is*, not what the
   * switch asked for. A remembered worktree another window holds is refused and the
   * acquire hunt lands on a free one; recording the request would send the next
   * switch straight back into the same refusal — and on the two paths where the
   * hunt ends showing nothing (`blocked`, and a refusal that is not
   * `shown_elsewhere`) it would name a worktree this window was refused.
   *
   * The same test is what stops a *fallback* resolution being recorded before it is
   * real: `repo` is `repos.find(activeRepoRoot) ?? repos[0]`, so a deep link to a
   * root this machine has not imported — or the frame after another window removes
   * the project you are on — resolves to a different project entirely. Nothing is
   * written until that landing has been granted, by which point the window really
   * is there and it is the truth about it.
   *
   * **Never from a detached window.** It is a satellite of its origin's claim
   * rather than a claimant, and it sets `shownId` directly (`selectWorktree`) — so
   * without the `chromeless` guard, detaching a tab would overwrite the unscoped
   * key that every brand-new window slot inherits.
   *
   * One thing the id comparison does *not* prove, so that a reader does not assume
   * it: `shownId` can be **stale and still equal**. Nothing nulls it when the
   * selection moves without a claim (see the acquire effect above), and a rowid is
   * reused table-wide — the hazard the `gone` effect's docstring below describes,
   * which that effect cannot catch either, since its `alive` set spans every repo.
   * Grant a worktree, permanently delete it, let another project's new checkout
   * inherit the number, and this reads as granted. It records the right thing
   * anyway: `worktree` is resolved from the *selected* project's own list, so what
   * lands in the memory is the checkout on screen. The stale id is a real defect in
   * the claim path — that window is displaying panes it never claimed — but it is
   * that path's to fix, not this one's, and this write is true either way.
   *
   * Keyed on the ids and the path, never on `worktree` itself: the 5s poll hands
   * back an equal row in a new object, and an effect keyed on the object re-runs on
   * every one of them (see `worktreeSetKey`).
   */
  useEffect(() => {
    if (chromeless || !worktree || shownId !== worktree.id) return;
    const root = repo?.root;
    if (!root) return;
    rememberLastWorktree(window.localStorage, selectionKeys(lastWorktreeName(root)), worktree);
  }, [chromeless, repo?.root, worktree?.id, worktree?.path, shownId]);

  // Cleared as soon as this window is showing something it owns.
  useEffect(() => {
    if (claimBlocked) setClaimBlocked(false);
  }, [worktree?.id]);

  /**
   * Worktrees no other client is showing — what this window could take.
   *
   * Derived from the claims table rather than asked for: the point is to notice
   * when the answer *changes*, and `freeKey` is what an effect can depend on
   * without re-running on every 5s poll's new object identities.
   */
  const freeWorktrees = openableWorktrees(worktrees, isDeleting, elsewhere);
  const freeKey = worktreeSetKey(freeWorktrees);

  /**
   * Try again when a worktree this window could have appears.
   *
   * **`claimBlocked` was latched.** It is set by a hunt that ran out of
   * candidates, and until this it was cleared only by the selection changing —
   * so a window that opened into a repo whose every worktree was taken sat on
   * the empty state through the other client closing, through a `veld worktree`
   * created in a terminal, and through the row being handed back to it by a
   * yield. The state it reported had stopped being true and nothing was going to
   * look again.
   *
   * Keyed on the free set, which is what makes this terminate: a retry that is
   * refused leaves the set as it was, so this does not re-run until something
   * genuinely changes. A grant clears `claimBlocked` through `show`.
   *
   * **Never while a claim of this window's is unanswered.** The daemon broadcasts
   * the claims table when it *records* a claim, up to `YIELD_ACK` before it
   * answers — so a rail click from this state changes `freeKey` first, and firing
   * here would supersede the click that caused it. The cost of skipping is a
   * retry not taken until the next change, and the claim in flight is already
   * asking the question this effect would ask.
   */
  useEffect(() => {
    if (chromeless || !claimBlocked || claimsInFlight.current > 0) return;
    const target = freeWorktrees[0];
    if (!target) return;
    void acquireRef.current(target);
  }, [chromeless, claimBlocked, freeKey]);

  // Accepts an updater as well as a value: two panes can report a change in the
  // same commit (two browser panes both finishing a navigation), and a value
  // computed from the render's `layout` would silently discard the other write.
  // Kept current on every render, like `dialogRef`. Assigned during render rather
  // than in an effect so a frame arriving between a render and its effects still reads
  // the layouts that render was built from.
  layoutsRef.current = layouts;

  /**
   * The pane area's keyboard/menu entry points — see `PaneAreaHandle`.
   *
   * One ref for both render sites below (the chrome-less branch and the full
   * cockpit): exactly one of them is mounted at a time, so they cannot fight
   * over it, and a second ref would only be a second thing to keep in step.
   */
  const paneHandleRef = useRef<PaneAreaHandle | null>(null);

  /** Whether a `PaneArea` is on screen right now — see its `onMounted`. State,
   *  not a ref, because the tab-strip push has to re-run when it changes; the
   *  ref beside it is for the ⌘W handler, whose effect is `[]`. */
  const [paneMounted, setPaneMounted] = useState(false);
  const paneMountedRef = useRef(paneMounted);
  paneMountedRef.current = paneMounted;
  /** Whether the What's New modal is up — a separate modal from `dialog`, and
   *  the one the ⌘T/⌘W guard most needs, since the release adding those chords
   *  opens it automatically to announce them. */
  const promotionsOpenRef = useRef(false);
  promotionsOpenRef.current = promotions.open !== null;

  // The one-time offer to move Claude Code onto Veld's mod, asked by a Claude pane
  // before it starts (see `ide/claudeModOffer.ts`), which waits on the answer so it
  // starts the way the answer says. Never over another dialog: the pane starts as it
  // is, and the next one asks again.
  const claudeOfferAnswered = useRef<(() => void) | null>(null);
  useEffect(
    () =>
      setClaudeModAsker(async () => {
        if (dialogRef.current.kind !== DIALOG_NONE || promotionsOpenRef.current) return;
        const { states } = await api.promotionState();
        if (!wantsClaudeModOffer(settingsRef.current, states)) return;
        if (dialogRef.current.kind !== DIALOG_NONE) return;
        await new Promise<void>((resolve) => {
          claudeOfferAnswered.current = resolve;
          setDialog({ kind: "claude-mod-offer" });
        });
      }),
    [],
  );
  // However the dialog went away — answered, closed, or replaced by another — the
  // panes waiting on it start.
  useEffect(() => {
    if (dialog.kind === "claude-mod-offer") return;
    claudeOfferAnswered.current?.();
    claudeOfferAnswered.current = null;
  }, [dialog.kind]);

  const setLayout = useCallback(
    (next: PaneLayoutUpdate) => {
      if (!worktree) return;
      setLayouts((prev) => {
        const current = prev[worktree.id];
        const resolved = typeof next === "function" ? current && next(current) : next;
        if (!resolved || resolved === current) return prev;
        return { ...prev, [worktree.id]: resolved };
      });
    },
    [worktree?.id],
  );

  // A `target=_blank` inside a browser pane. It becomes a tab in the *same*
  // dock, carrying the pane's profile so the popup keeps the session it was
  // opened from — the shell denies the native window and defers the placement
  // here, because the layout is the only thing that knows where the pane is.
  // Keyed by the view id rather than by the selected worktree: a pane in a
  // worktree the user has since switched away from is still live.
  useEffect(
    () =>
      onBrowserOpenRequest(({ viewId, url, profile }) => {
        setLayouts((prev) => {
          for (const [key, l] of Object.entries(prev)) {
            const dock = dockOf(l, viewId);
            if (dock === null) continue;
            return { ...prev, [Number(key)]: addTab(l, dock, browserTab({ url, profile })) };
          }
          return prev;
        });
      }),
    [],
  );

  // The other end of that popup: its page called `window.close()`, which is how a
  // sign-in flow finishes. The shell has already lost the view, so the tab goes
  // too — what a browser does with the popup, and here with any tab whose page
  // did it, popup or not (see the `destroyed` listener in the shell's
  // browserViews.js). Keyed by view id across every worktree's layout for the
  // same reason as above.
  useEffect(
    () =>
      onBrowserClosed(({ viewId }) => {
        setLayouts((prev) => {
          for (const [key, l] of Object.entries(prev)) {
            const next = closeTab(l, viewId);
            if (next !== l) return { ...prev, [Number(key)]: next };
          }
          return prev;
        });
      }),
    [],
  );

  // A URL a terminal produced — clicked in its output, or handed to `$BROWSER` by
  // something running in it. It becomes a tab in the dock holding that terminal,
  // for the same reason a `target=_blank` does above: the layout is the only thing
  // that knows where the pane is, and the terminal's session id *is* its tab id.
  //
  // Keyed off the layouts rather than the selected worktree, so a shell in a
  // worktree the user has since switched away from still opens its page in the
  // right place. A session this window does not hold is not ours to answer — the
  // daemon sends the frame only to the socket that is attached, so that case means
  // the tab was released between the request and the frame.
  useEffect(
    () =>
      onTerminalOpenUrl(({ sessionId, url }) => {
        // Decided from the ref **before** touching state, not from a flag set inside
        // the updater. React 19 runs an updater eagerly only when the fiber has no
        // pending work (`dispatchSetStateInternal`); with any update already queued in
        // the same tick — routine here, since terminal status and toasts drive this
        // component — the updater runs during a later render, so the flag would still
        // be false and the URL would open in a pane *and* externally. A double open is
        // the mirror of the dropped-URL defect this fallback exists for.
        const owner = Object.entries(layoutsRef.current).find(
          ([, l]) => dockOf(l, sessionId) !== null,
        );
        if (!owner) {
          // The daemon has already told the caller "this is opening in a pane", so
          // nobody downstream is going to fall back — a tab released between the
          // request and the frame must not become a URL that silently went nowhere.
          // Reported as well as opened: this runs from a socket frame, with no user
          // activation, so a browser tab may block the popup and the toast is then the
          // only way the URL is recoverable.
          notifyRedirect(`Opened ${urlLabel(url)} outside Veld — its terminal pane is gone`);
          openExternally(url);
          return;
        }
        // A URL the daemon accepted that this build's own parser rejects would become a
        // tab with no page and no error (`browserTab` drops it), so it goes out instead.
        if (!normalizeBrowserUrl(url)) {
          notifyRedirect(`Opened ${urlLabel(url)} outside Veld — it is not a page a pane can show`);
          openExternally(url);
          return;
        }
        const [key, layout] = owner;
        const dock = dockOf(layout, sessionId)!;
        setLayouts((prev) => {
          const current = prev[Number(key)];
          // Deliberately **not** re-checking that the dock still holds the terminal.
          // The ref was read a tick earlier, so it could have gone — but a bail here
          // returns `prev` and the URL is lost, which is the very defect this handler's
          // fallback exists to prevent, reintroduced in a narrower window. An updater
          // must stay pure, so it cannot open the URL itself; adding the tab to the dock
          // the terminal was in is both harmless and what the user expects. Only a
          // worktree that has vanished entirely has nowhere to put it.
          if (!current) return prev;
          return { ...prev, [Number(key)]: addTab(current, dock, browserTab({ url })) };
        });
      }),
    [],
  );

  /**
   * Show a file in a worktree's file pane — the one place every "open this file"
   * request lands: `veld ide open`, the `open` shim, a click on a path in a
   * terminal, an absolute path granted first.
   *
   * Decided from `layoutsRef` and written with an updater, the pattern the `open_url`
   * handler above explains. The new tab is minted *here*, outside the updater, so the
   * inbox event below names the same id the layout commits — an updater may run
   * twice, and a second mint would file the event against a tab that never existed.
   *
   * **Never changes which worktree is selected.** A request for a worktree this
   * window holds a layout for but is not showing opens its tab there, quietly; the
   * inbox (with `notify`) is what tells you to go and look, which is the rule the
   * whole IDE follows about other worktrees' news.
   */
  const openFileInWorktree = useCallback(
    (req: {
      worktreeId: number;
      path: string;
      line?: number;
      sessionId?: string;
      focus: boolean;
      notify: boolean;
    }): boolean => {
      const current = layoutsRef.current[req.worktreeId];
      if (!current) return false;
      const beside = besideDock(current, req.sessionId);
      const newTab = fileTab({ path: req.path, line: req.line });
      const tabId = findFileTab(current, req.path)?.id ?? newTab.id;
      setLayouts((prev) => {
        const l = prev[req.worktreeId];
        if (!l) return prev;
        const next = openFileTab(l, {
          path: req.path,
          line: req.line,
          beside,
          focus: req.focus,
          newTab,
        }).layout;
        return { ...prev, [req.worktreeId]: next };
      });
      if (req.notify) {
        inbox.report(tabId, req.worktreeId, {
          type: "opened",
          detail: `Agent opened ${fileLabel(req.path)}`,
        });
      }
      return true;
    },
    [],
  );

  // `open_file` from the daemon — see `files/openRequests.ts` for the two
  // transports. Quiet unless the request says `notify`: an agent showing you its
  // plan beside the terminal must not take the keyboard from you mid-sentence.
  useEffect(
    () =>
      onOpenFileRequest((req) => {
        openFileInWorktree({ ...req, focus: false });
      }),
    [openFileInWorktree],
  );

  // A session link was opened — see `reveal`.
  useEffect(() => onRevealPaneRequest((req) => revealRef.current(req)), []);

  // An agent asked for its own pane to be relaunched (`veld agent restart`, or an
  // outfit switch followed by `veld agent restart`). Only a tab this window holds counts:
  // the daemon addresses the one window showing the worktree, but a layout may
  // not have the tab, and `restartAgentPane` ignores a session it has not mounted.
  useEffect(
    () =>
      onRestartPaneRequest((req) => {
        const layout = layoutsRef.current[req.worktreeId];
        const dock = layout ? dockOf(layout, req.sessionId) : null;
        const tab =
          layout && dock !== null
            ? layout.docks[dock].tabs.find((t) => t.id === req.sessionId)
            : undefined;
        if (tab === undefined) {
          dropRestart("An agent", "its tab is not open in this window");
          return;
        }
        if (tab.kind !== "terminal") {
          dropRestart(tab.title, "that tab is not a terminal");
          return;
        }
        const spec = worktreesRef.current
          .find((w) => w.id === req.worktreeId)
          ?.ide.panes.find((p) => p.id === tab.spec);
        restartAgentPane({ ...req, label: spec?.label ?? tab.title });
      }),
    [],
  );

  // `veld ide open <url>` arrives on the IDE channel when no terminal of this page's
  // asked — so there is no session socket for the ordinary `open_url` frame to use.
  // Same placement rule as a file: beside the terminal it came from, else beside
  // whatever is focused, and never moving the keyboard.
  useEffect(
    () =>
      onOpenUrlRequest(({ worktreeId, sessionId, url, notify }) => {
        const current = layoutsRef.current[worktreeId];
        if (!current) return;
        if (!normalizeBrowserUrl(url)) {
          notifyRedirect(`Opened ${urlLabel(url)} outside Veld — it is not a page a pane can show`);
          openExternally(url);
          return;
        }
        const beside = besideDock(current, sessionId);
        // One tab per page, as for files: an agent re-opening the page it is
        // working on activates the tab already there. Minted and matched outside
        // the updater so the inbox event names the id the layout commits.
        const newTab = browserTab({ url });
        const tabId = findBrowserTab(current, url)?.id ?? newTab.id;
        setLayouts((prev) => {
          const l = prev[worktreeId];
          if (!l) return prev;
          const next = openBrowserTab(l, { url, beside, focus: false, newTab }).layout;
          return { ...prev, [worktreeId]: next };
        });
        if (notify) {
          inbox.report(tabId, worktreeId, {
            type: "opened",
            detail: `Agent opened ${urlLabel(url)}`,
          });
        }
      }),
    [],
  );

  /**
   * A file path clicked in a terminal: Veld's own file pane, or the project's
   * editor action.
   *
   * `allWorktreesRef`, not `worktreesRef`, for the reason that ref exists: a second
   * window can be showing another project's worktree, and resolving the click in
   * only the selected project's list is what makes it a silent no-op there.
   *
   * The daemon does the resolving and the containment check, so `path` is passed
   * along as printed and never joined to anything here.
   *
   * **View in Veld is the default, and the first choice.** A project that declares
   * no `accepts: "file"` action gets the file pane with no question. One that does
   * is asked *once* — View in Veld, then its actions — and the answer is remembered
   * in `terminal.fileAction` (`"veld"`, or the action's id).
   *
   * **The menu is a one-time question, not a toll.** A context menu puts a
   * full-screen dismiss overlay over the page, so while one is open the *next*
   * click anywhere is swallowed to close it — the terminal never sees it and no
   * link fires. Asking on every click therefore makes every second click dead,
   * which is the opposite of what a one-click feature promises. So the answer is
   * remembered and the question is not asked again.
   */
  useEffect(
    () =>
      onTerminalFilePath(({ worktreeId, sessionId, path, line, event }) => {
        const worktree = allWorktreesRef.current.find((w) => w.id === worktreeId);
        const declared = (worktree?.ide.extensions ?? []).filter(
          (e) => e.kind === "action" && e.accepts === "file",
        );
        // Only the runnable ones are offered: with the file pane always there, a
        // declared action whose `requires_bin` is missing is no longer the only way
        // to open the file, and offering it would be offering a 422.
        const actions = declared.filter((e) => e.available);
        const run = (chosen: { id: string; label: string }) => {
          void api
            .activateExtension(worktreeId, chosen.id, {
              file: path,
              ...(line ? { line } : {}),
            })
            .catch((e) => notifyError(`Could not open ${path} in ${chosen.label}`, e));
        };
        const view = () => {
          // Every click goes through the daemon first, relative or absolute. A
          // relative path is resolved the way the terminal printed it — against the
          // root, else a unique suffix among tracked files — so opening it as-is
          // would 404 on `src/main.rs` printed from a subdirectory. An absolute one
          // may be outside the worktree, where this worktree may only read a file
          // the user opened from it — and this click is that act, so it is granted
          // there. Either way the daemon answers with the path as it displays it,
          // which is what the tab is then matched by.
          void api.grantFile(worktreeId, path).then(
            (meta) =>
              openFileInWorktree({
                worktreeId,
                path: meta.path,
                line,
                sessionId,
                focus: true,
                notify: false,
              }),
            () =>
              notifyRedirect(
                `Veld can't find or show ${path} — it is missing, not a text file, or one Veld never shows`,
              ),
          );
        };
        const remembered = settingsRef.current?.["terminal.fileAction"];
        if (actions.length === 0 || remembered === "veld") {
          view();
          return;
        }
        // The remembered answer, when this project still offers it. One value
        // serves every project, so an id this one does not declare is an ordinary
        // outcome — ask again here — rather than something to repair.
        const already = actions.find((a) => a.id === remembered);
        if (already) {
          run(already);
          return;
        }
        const remember = (value: string) =>
          // Remembered before the open, and the failure is swallowed on purpose: the
          // click's job is to open the file, and a settings write that did not land
          // must not turn into an error about the file.
          void saveSettingsRef.current({ "terminal.fileAction": value }).catch(() => {});
        // The cast is nominal, not a shrug. `showContextMenu` returns a handler typed
        // for a React synthetic event, and xterm hands a native one; the handler reads
        // `clientX`/`clientY` and calls `preventDefault`/`stopPropagation`, all of
        // which a native MouseEvent has — checked against the installed build, not
        // assumed. What it does *not* have is `nativeEvent` and the `isDefaultPrevented`
        // family, which that code never touches.
        showContextMenu([
          // **The menu says what it is about to do, because it only appears once.**
          // A picker that quietly turns one click into a permanent preference is a
          // trap: the next click behaves differently and nothing ever explained
          // why, or where to undo it. An item with no `onClick` is not clickable,
          // and one with only a `key` is a divider.
          {
            key: "what",
            disabled: true,
            style: { cursor: "default" },
            // Required by the type on any titled entry; `disabled` is what stops it
            // firing, so this is never called.
            onClick: () => {},
            title: (
              <Text size="xs" c="dimmed">
                Open this file with
              </Text>
            ),
          },
          { key: "divider-top" },
          {
            key: "veld",
            title: "View in Veld",
            onClick: () => {
              remember("veld");
              view();
            },
          },
          { key: "divider-actions" },
          ...actions.map((a) => ({
            key: a.id,
            title: a.label,
            onClick: () => {
              remember(a.id);
              run(a);
            },
          })),
          { key: "divider-bottom" },
          {
            key: "remembered",
            disabled: true,
            style: { cursor: "default" },
            onClick: () => {},
            title: (
              <Text size="xs" c="dimmed">
                Remembered for next time.
                <br />
                Change it in Settings → Links.
              </Text>
            ),
          },
        ])(event as unknown as React.MouseEvent<Element, MouseEvent>);
      }),
    [showContextMenu, openFileInWorktree],
  );

  // A focused native view swallows every keystroke, so the shell forwards the
  // palette accelerator back to us (it also moves focus to the page, or the
  // palette would open with the keyboard still pointed at the view). The
  // per-pane "find" accelerator is not handled here — `BrowserPane` itself
  // subscribes and filters on its own `viewId`, since only one pane's find bar
  // should open.
  useEffect(
    () =>
      onBrowserAccelerator(({ accelerator }) => {
        if (accelerator === "palette") openPaletteRef.current();
        // A focused native browser pane swallows every keystroke, so these arrive
        // here instead of through the window's own key handler. Same chords,
        // same meaning — see `browserViews.js`.
        else if (accelerator === "project:toggle") goToPreviousProject();
        else if (accelerator === "tab:next") void stepTab(1);
        else if (accelerator === "tab:previous") void stepTab(-1);
        // Forwarded out of a focused pane, where nothing else reaches us — see
        // `browserViews.js`. Split carries no `chromeless` guard, matching its
        // keydown copy: a detached window is a dock and can split like any other.
        else if (accelerator === "split") paneHandleRef.current?.splitActiveTab();
        // Guarded like the worktree pair below and for the same reason, matching
        // this chord's own keydown copy: a detached window has no rail, no
        // selection and no Next button, so there is nothing here to move.
        else if (accelerator === "next-unread") {
          if (!chromeless) goNextRef.current();
        }
        // The worktree pair *is* guarded, also matching its keydown copy: a
        // detached window is a satellite of one worktree and must not move the
        // rail's selection.
        else if (accelerator === "worktree:next") {
          if (!chromeless) stepWorktree(1);
        } else if (accelerator === "worktree:previous") {
          if (!chromeless) stepWorktree(-1);
        }
        else if (accelerator.startsWith("project:")) {
          goToProject(Number(accelerator.slice("project:".length)));
        }
      }),
    [],
  );

  /**
   * A browser pane's page took the keyboard — move the focused dock to it.
   *
   * A native view is an OS widget outside this document, so clicking into it
   * fires no `focusin` and the dock `<section>`'s handler never runs. That was
   * survivable while `layout.focused` only decided where the *next* tab opens;
   * it stopped being survivable when ⌘W began closing the focused dock's active
   * tab, because clicking a pane in the right dock and pressing ⌘W then closed
   * a terminal in the left one — with no confirmation if that shell was idle.
   *
   * **Scoped to the worktree on screen**, not to whichever layout happens to
   * contain the view. Layouts for other worktrees are retained in state, and
   * their panes can still emit `focus` during a switch's visibility handoff —
   * writing those would persist a focused-dock change (through `saveLayouts` /
   * `syncLayouts`) for a worktree nobody is looking at.
   */
  useEffect(
    () =>
      onBrowserFocused(({ viewId }) => {
        const id = shownRef.current;
        if (id === null) return;
        setLayouts((prev) => {
          const current = prev[id];
          if (!current) return prev;
          const dock = dockOf(current, viewId);
          if (dock === null) return prev;
          const next = focusDock(current, dock);
          return next === current ? prev : { ...prev, [id]: next };
        });
      }),
    [],
  );

  // A shell's own tab title (OSC 0/2) is deliberately *not* handled here: it
  // goes from `terminalHost` straight into the per-session store in
  // `panes/termTitles.ts`, and only the tab strip (and a detached window's
  // title bar, below) subscribe to it. Routing it through `layouts` re-rendered
  // this whole component and re-ran every `[layouts]` effect on each frame of a
  // working agent's title animation.

  // A process asked to be noticed (OSC 9). This is the terminal ergonomics
  // surface, not a coding-agent dashboard: the notification names the worktree
  // and pane so it is navigable across several open worktrees, and clicking it
  // focuses the pane. Stateless by design — there is no inbox, nothing is
  // persisted, and the daemon never sees it.
  //
  // Two surfaces, for the two windows it has to reach:
  //  - an in-app toast with a visible "click to focus" hint, click → the pane
  //  - an OS banner — always, because OSC 9 is an explicit "notify me" and the
  //    banner is the half that reaches you across windows and tabs
  //
  // Focus a terminal pane: select its worktree (which raises the window in the
  // desktop app) and activate its tab. Shared by the toast, the browser banner,
  // and the native-notification click below.
  /**
   * Returns whether **this window won the worktree** — false only when the claim
   * was refused, which means another window was raised instead, or the socket is
   * down and nothing happened at all.
   *
   * Deliberately not "the pane is now on screen": the `setPendingFocusPane` arm
   * returns `true` before any layout has arrived, and the effect that drains it
   * drops the request if the *granted claim* (`shownId`) has moved on by then —
   * not the selection, which is a distinction that effect's own comment makes and
   * this one had better not blur. What the caller
   * actually needs to know is whether the navigation was *granted*, because that
   * is what makes switching view earned. `goNext` is that caller; the two
   * notification paths discard the answer, since a refusal has already raised the
   * window that does have the worktree and said so.
   */
  const focusPane = async (wtId: number, sessionId: string): Promise<boolean> => {
    // **Every project's worktrees, not the selected project's.** An agent hook is
    // relayed to every client whatever it is showing, so the pane a notification
    // names is routinely in a project this window does not have selected — and
    // `selectWorktree` already moves the selection to `w.repo_root`, so switching
    // project falls out of finding the row. Looking it up in the selected project's
    // list is what made a cross-project notification click do nothing.
    const worktree = allWorktreesRef.current.find((w) => w.id === wtId);
    // **Nothing to claim when this window already holds it.** `channel.claim`
    // answers `{ok: false, reason: "offline"}` while the socket is down — for *any*
    // worktree, including the one on screen — so routing an already-granted pane
    // through a claim turned a notification click into a "not connected" notice and
    // no tab change. The pane is local; focusing it needs no round trip.
    //
    // Otherwise: **awaited, and a refusal stops here.** A refused claim means the
    // holder's window has been raised and this one is not showing that worktree, so
    // arming the pane request below would queue it against a selection this client
    // never gets, to fire on some later visit.
    // **Granted AND selected**, not just granted. `shownId` is the daemon's answer
    // and the selection is this window's; they diverge for as long as an acquire is
    // in flight, and after a ⌘1…⌘9 switch (which moves the selection with no claim
    // of its own) `shownId` still names the *previous* project's worktree. Testing
    // only `shownRef` therefore skipped the claim for a worktree this window had
    // already moved away from, found its stale layout still in `layoutsRef`, and
    // activated a tab nobody could see — the very symptom the skip was added to
    // remove, arriving from the other direction.
    const alreadyHere = shownRef.current === wtId && worktreeRef.current?.id === wtId;
    if (worktree && !alreadyHere && !(await selectWorktree(worktree))) {
      return false;
    }
    // The layout is normally already here — the worktree was on screen, or its
    // panes were fetched on an earlier visit — and then this is the whole of it.
    if (layoutsRef.current[wtId]) {
      setLayouts((prev) => {
        const cur = prev[wtId];
        if (!cur) return prev;
        const next = activateTab(cur, sessionId);
        return next === cur ? prev : { ...prev, [wtId]: next };
      });
      return true;
    }
    // **It is not, whenever the worktree was not already being shown here**, which
    // is now the ordinary case rather than an edge: a worktree in another project
    // has never had its panes read by this window, and they are fetched from the
    // daemon only once the claim is granted (see the seeding effect keyed on
    // `shownId`). The `setLayouts` above ran against an absent layout and dropped
    // the tab activation on the floor, so a notification click landed on the
    // worktree and then on whichever pane happened to be active.
    //
    // Recorded as a *value* rather than fixed by ordering: nothing here can wait
    // for a fetch that has not been issued, and the request stays true until it is
    // either satisfied or provably unsatisfiable. Same shape as `diagnoseFor`.
    setPendingFocusPane({ worktreeId: wtId, sessionId });
    return true;
  };

  /**
   * Go to the one place that needs you — in any project.
   *
   * The whole control is this plus a selector, because `focusPane` already does
   * every hard part: it resolves the worktree in *any* project, claims it (which
   * switches the project selection as a side effect of finding the row), raises
   * the window that holds it when the claim is refused, and defers the tab
   * activation until that worktree's panes have actually been fetched.
   *
   * **The target is recomputed at press time, never read off the render.** The
   * button and ⌘⇧J share this one owner, and the keyboard path is registered once
   * at boot — but the real reason is that events land asynchronously: an agent can
   * block between the render that painted the button and the click that fires it,
   * and pressing it should take you to what needs you *now*, not to what needed
   * you when the bar last painted.
   *
   * The cost, stated because it is real: the tooltip names a destination, and an
   * event arriving in the gap between that paint and the click can send you
   * somewhere else. The gap is one render — `useInbox()` re-renders on every store
   * mutation — so it is far shorter than a human click, and the alternative is
   * worse in the case that actually recurs: a *waiting* agent landing while you
   * reach for the button, and the button knowingly walking you past it.
   *
   * **No cursor, and none is wanted.** Arriving at a pane reads its event
   * (`inbox.setWatching`, via the effect above), so pressing this repeatedly walks
   * the queue down by emptying it rather than by remembering a position — which is
   * also what makes it correct when the queue changes underneath you, when a pane
   * is closed, or when a second window reads something first. The one exception is
   * Next finished, once nothing is unread: a finished agent already seen has nothing
   * to read, so its position is the pane being watched (`inbox.nextFinished`).
   *
   * The one case it cannot empty is a worktree held by *another* window: the claim
   * is refused, that window is raised, and this window's store — the inbox is
   * per-window, since the OSC 133 parser is xterm — still holds the event unread.
   * Pressing again raises that window again, which is the honest answer (that *is*
   * where the thing is) rather than a bug; marking it read here would be this
   * window claiming somebody looked at something it cannot see.
   */
  const goNext = () => {
    const target = inbox.next(allProjectWorktreeIds(reposRef.current));
    if (!target) return;
    // **Switch to the IDE, because the destination is a pane and panes only exist
    // there.** Pressing this in Runs mode used to select the worktree, activate
    // its tab and show the user none of it, which reads as a dead button.
    //
    // **After the jump lands, not before** — which is where this parts company
    // with `openPalette`, whose own `setMode` cannot fail. This one can: a claim
    // is refused whenever another window holds that worktree (the common case
    // this feature exists for) or the socket is down, and `selectWorktree` then
    // navigates nowhere. Switching first therefore moved this window to the IDE,
    // showing an unrelated worktree, and rewrote the URL to `?view=ide` — for a
    // jump that did not happen. The cost of waiting is one round trip before the
    // view changes, which is the honest price of only changing it when there is
    // something to change it for.
    // The view this press started from. A claim can take a reconnect plus the
    // daemon's ack timeout, and reading the mode at *resolution* meant a user who
    // deliberately pressed ⌘⇧X to Runs while waiting got silently pulled back. So
    // switch only if they have not moved since — their later choice outranks this
    // one, and the old synchronous switch could not get this wrong because there
    // was no gap to be wrong in.
    const from = mode;
    void focusPane(target.worktreeId, target.sessionId).then((landed) => {
      if (landed && modeRef.current === from && from !== "ide") setModeRef.current("ide");
    });
  };
  goNextRef.current = goNext;

  /**
   * Go where a session link points (`reveal_pane`, sent after somebody opened
   * `/session/<id>`): the tab when it is still open, else the worktree — with a
   * new tab adopting the conversation when the link's page asked to resume it.
   *
   * The same claim path as a notification click, so a worktree another window
   * holds raises that window instead. The view switches to the IDE only once the
   * claim lands, for `goNext`'s reason.
   */
  const reveal = async (req: RevealPaneRequest) => {
    const from = mode;
    // A link's page can restore the worktree just before the jump, and until the
    // next poll this window still shows the row in the Trash. The refresh queues
    // the fresh list for the render that applies the selection below; the rows read
    // here stay the old objects, which is fine because both paths go by id.
    if (allWorktreesRef.current.find((w) => w.id === req.worktreeId)?.trashed_at) {
      await refresh();
    }
    let landed: boolean;
    if (req.sessionId !== undefined) {
      landed = await focusPane(req.worktreeId, req.sessionId);
    } else {
      const worktree = allWorktreesRef.current.find((w) => w.id === req.worktreeId);
      if (!worktree) return;
      const alreadyHere =
        shownRef.current === req.worktreeId && worktreeRef.current?.id === req.worktreeId;
      landed = alreadyHere || (await selectWorktree(worktree));
      const spec = req.resume
        ? worktree.ide.panes.find((p) => p.id === req.resume?.spec && p.available)
        : undefined;
      if (landed && spec && req.resume) {
        setPendingFocusPane({
          worktreeId: req.worktreeId,
          resume: { spec: { id: spec.id, label: spec.label }, session: req.resume.session },
        });
      }
    }
    if (landed && modeRef.current === from && from !== "ide") setModeRef.current("ide");
  };
  // **Held until the worktree list has loaded.** The control socket opens at
  // mount, independently of the repos fetch, so a Veld Desktop started by a
  // `veld://` link is told where to go before it knows any worktree — and the
  // daemon has already counted that as delivered, so nothing would ask again.
  const queuedRevealsRef = useRef<RevealPaneRequest[]>([]);
  const worktreesKnownRef = useRef(false);
  worktreesKnownRef.current = repoList !== null;
  revealRef.current = (req) => {
    if (worktreesKnownRef.current) void reveal(req);
    else queuedRevealsRef.current.push(req);
  };
  useEffect(() => {
    if (!repoList) return;
    for (const req of queuedRevealsRef.current.splice(0)) revealRef.current(req);
  }, [repoList]);

  // `/ide?repo=<root>&wt=<id>&pane=<session>` — where a session link's page sends
  // a browser when no Veld window is open to go there itself. Consumed once the
  // worktrees are known, then dropped from the URL: the self-heal keeps every
  // other parameter, and a `pane` left there would pull a reload back to that tab.
  // `wt` is read here, at mount, together with `pane`: the URL self-heal effect
  // rewrites `wt` to whatever the selection resolved to before this one runs.
  const bootPaneRef = useRef(
    (() => {
      const p = new URLSearchParams(window.location.search);
      const pane = p.get("pane");
      const wt = Number(p.get("wt"));
      return pane && Number.isInteger(wt) && wt > 0 ? { pane, wt } : null;
    })(),
  );
  useEffect(() => {
    const boot = bootPaneRef.current;
    if (!boot || !repoList) return;
    bootPaneRef.current = null;
    const p = new URLSearchParams(window.location.search);
    p.delete("pane");
    const query = p.toString();
    window.history.replaceState(null, "", query ? `?${query}` : window.location.pathname);
    void focusPane(boot.wt, boot.pane);
  }, [repoList]);

  /**
   * A pane to activate as soon as its worktree's panes arrive.
   *
   * Set by `focusPane` when the layout is not here yet; cleared by the effect below
   * on the first render that can act on it — or that can prove it never will.
   */
  const [pendingFocusPane, setPendingFocusPane] = useState<
    | { worktreeId: number; sessionId: string }
    /** A new tab of a project pane adopting an earlier conversation — a session
     *  link's resume. Opened here, once the panes are, like a focus. */
    | { worktreeId: number; resume: { spec: { id: string; label: string }; session: string } }
    | null
  >(null);
  useEffect(() => {
    const req = pendingFocusPane;
    if (!req) return;
    // **Keyed on the granted claim, not the selection** — the same distinction the
    // seeding effect makes, and for the same reason: the selection can point at a
    // worktree this client has been refused, and a layout would then never arrive.
    // A yield between the click and the fetch lands here too.
    if (shownId !== req.worktreeId) {
      setPendingFocusPane(null);
      return;
    }
    const l = layouts[req.worktreeId];
    // Still being fetched. Not cleared: this effect re-runs when it lands.
    if (!l) return;
    setPendingFocusPane(null);
    if ("resume" in req) {
      // Minted once, outside the updater: a React updater may run twice, and a
      // second `configPaneTab` would be a second tab adopting one conversation.
      const tab = configPaneTab(req.resume.spec, req.resume.session);
      setLayouts((prev) =>
        prev[req.worktreeId] === l
          ? { ...prev, [req.worktreeId]: addTabToFocused(l, tab) }
          : prev,
      );
      return;
    }
    const next = activateTab(l, req.sessionId);
    // The pane may have gone (closed in the window that had it) between the
    // notification and the layout arriving; `activateTab` then returns the layout
    // unchanged and there is nothing to focus.
    if (next === l) return;
    setLayouts((prev) =>
      prev[req.worktreeId] === l ? { ...prev, [req.worktreeId]: next } : prev,
    );
  }, [pendingFocusPane, shownId, layouts]);

  // ---------------------------------------------------------------------------
  // The worktree inbox: read-on-focus
  // ---------------------------------------------------------------------------

  // Re-render the rail when an unseen event lands or is read.
  useInbox();
  const activity = activityPrefs(settings ?? {});
  const focus = focusPrefs(settings ?? {});
  // The project column's visibility. Off by default — see the setting's docstring.
  const showProjectColumn = showProjectColumnPref(settings ?? {});

  /**
   * Turn an unseen event into a system notification.
   *
   * Three rules, and each of them is the difference between a useful banner and the
   * reason someone turns notifications off:
   *
   *  - **The event's own row must be ticked** (`activity.notify*`). Four rows rather
   *    than one switch, because "a command finished" and "an agent is waiting for you"
   *    are not the same event; `notifyKey` is the single place that maps one to the other.
   *  - **One channel, chosen by focus, never both.** A focused window gets the in-app
   *    toast; an unfocused one gets the OS banner, which is the only thing that reaches
   *    across windows and applications. An earlier version returned early when the window
   *    was focused, which left the toast branch below unreachable — so a focused window got
   *    nothing at all for an event in a pane it was not watching.
   *  - **The store fires once per event.** `onEvent`, not `subscribe`: a render may run
   *    any number of times for one event, and a banner may not. The store also never
   *    fires for the pane the user is watching, for a read, or for a retraction.
   *
   * Read through a ref so the effect does not re-subscribe on every settings change —
   * re-subscribing is harmless but it would drop and re-add a listener on each keystroke
   * elsewhere in the dialog.
   */
  const notifyPrefsRef = useRef(activity.notify);
  notifyPrefsRef.current = activity.notify;
  // Read through the same ref pattern as `notifyPrefsRef`, and for the same
  // reason. Focus mode only ever gates *this* channel — the toast/banner pair
  // below — never `notifyError`/`notifyDone`/`notifyRedirect`, which are
  // feedback for something the user just clicked themselves.
  const focusPrefsRef = useRef(focus);
  focusPrefsRef.current = focus;
  useEffect(
    () =>
      inbox.onEvent(({ sessionId, worktreeId, unseen }) => {
        if (!notifyPrefsRef.current[notifyKey(unseen)]) return;
        // Everything read through refs, so this subscriber can stay registered once
        // at boot rather than being keyed on the 5s poll. See `eventLocation` for
        // what the heading says and why — a notification is read out of the context
        // that would have explained it, so it names the place in full.
        const heading = eventLocation({
          worktreeId,
          sessionId,
          worktrees: allWorktreesRef.current,
          repos: reposRef.current,
          activeRepoRoot: activeRepoRootRef.current,
          layouts: layoutsRef.current,
        });
        // `void`: focusing a pane is awaited internally (the claim, then the panes
        // arriving) and nothing here has anything to do with the outcome — a
        // refusal has already raised the window that does have the worktree.
        const click = () => void focusPane(worktreeId, sessionId);
        // **One channel, chosen by where the user is.** A focused window gets the toast
        // — right weight for something you can already see — and an unfocused one gets
        // the OS banner, which is the only thing that reaches across windows and apps.
        // Never both: the OSC 9 path used to fire a toast unconditionally *and* a banner
        // when away, so being elsewhere meant two notifications for one event.
        const fp = focusPrefsRef.current;
        if (document.hasFocus()) {
          // Discarded, not queued: collecting these for a summary popup was
          // considered and dropped — the rail's own glyph is already the
          // record of "something happened here", and a second one on top is
          // more likely to be ignored than read.
          if (focusSuppresses(fp, FOCUS_SUPPRESS_TOASTS)) return;
          notifyTerminal({ title: heading, message: unseen.detail, onClick: click });
          return;
        }
        if (focusSuppresses(fp, FOCUS_SUPPRESS_OS_NOTIFICATIONS)) return;
        showSystemNotification({
          // The worktree first: with several open, "Command failed" alone does not say
          // where, and the banner is read out of the context that would have told you.
          title: heading,
          body: unseen.detail,
          // Echoed so Veld Desktop's main process can route the click back here — the
          // native banner is owned there precisely so a click can raise a backgrounded
          // window, which a page cannot do for itself.
          worktreeId,
          sessionId,
          onClick: click,
        });
      }),
    [],
  );

  /**
   * Which pane the user is actually looking at.
   *
   * "Looking at" is three conditions, and dropping any one of them makes the badge
   * wrong in a way that is hard to notice:
   *
   *  - **This window is focused.** A pane visible behind another app is not being
   *    watched, and an event there is exactly the news the inbox exists to keep.
   *  - **This window is the one showing that worktree** (`shownId`, the granted claim —
   *    not the selection, which a refused claim leaves pointing somewhere this window
   *    does not render).
   *  - **It is the active tab of the focused dock.** A split's other pane is on screen
   *    but not where the user is.
   *
   * `document.hasFocus()` is not reactive, so the window's focus/blur events are what
   * re-run this. Without them, blurring the window would leave the last watched pane
   * marked as watched and silently swallow every event in it.
   */
  const [windowFocused, setWindowFocused] = useState(() => document.hasFocus());
  useEffect(() => {
    const focus = () => setWindowFocused(true);
    const blur = () => setWindowFocused(false);
    window.addEventListener("focus", focus);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("focus", focus);
      window.removeEventListener("blur", blur);
    };
  }, []);
  useEffect(() => {
    const shownHere = worktree !== null && shownId === worktree.id;
    const active = shownHere && layout ? activeTab(layout, layout.focused) : null;
    // Any kind, not only a terminal: a file or page an agent opened `--notify` is
    // filed against its own pane, and looking at that pane is what reads it. A kind
    // nothing ever reports against simply has nothing to read.
    inbox.setWatching(windowFocused && active ? active.id : null);
  }, [windowFocused, worktree, shownId, layout]);

  /* The OSC 9 handler that used to live here is gone, and nothing replaced it.
     An OSC 9 already flows into the inbox (`panes/terminalHost.ts` reports it as a
     `notify` signal), which classifies it as `attention` from a `command` producer and
     sends it through the one path above — so it is now governed by the notification
     table (`activity.notifyNoticed`) like every other event, instead of being the one
     notification with no off switch. Keeping both would have double-notified for the
     same escape sequence. */

  // A native notification (Veld Desktop's main-process banner) was clicked. The
  // shell focused its window; focus the pane it names. Optional: an older shell
  // has no such channel.
  useEffect(
    () =>
      desktopApp?.onNotifyClick?.(({ worktreeId, sessionId }) => {
        // A notification that named no pane (veld's own database, say) echoes
        // back a zero id and an empty session. The window has already been
        // raised by the shell, which is the whole of the response — routing
        // that through `focusPane` would hunt for worktree 0 and fetch a layout
        // for it.
        if (!worktreeId || !sessionId) return;
        void focusPane(worktreeId, sessionId);
      }) ?? (() => {}),
    [],
  );

  /**
   * Forget worktrees that no longer exist — everywhere they are recorded.
   *
   * In memory, so their terminals get collected below; in the layout store,
   * because omission is deliberately *not* deletion there (a client that yields
   * a worktree drops it from `layouts` while its panes go on existing); and in
   * the daemon's claim registry, so no client goes on being recorded as showing
   * a worktree that is gone. The daemon's foreign key collects the layout *row*
   * with the worktree, so that half needs nothing from here; the shell's own
   * display map is cleared by `showsWorktree` when the selection moves off.
   *
   * They matter for the same reason: `worktrees.id` is a plain `INTEGER
   * PRIMARY KEY`, so SQLite reuses the highest free rowid and the *next* worktree
   * created can arrive wearing a deleted one's id — inheriting its panes, and
   * being greyed out in the rail as "open in another window".
   *
   * Derived from the poll rather than hooked to the delete dialogs, which also
   * covers a `git worktree remove` run in a terminal, and cannot race a claim: a
   * worktree only enters this window's `layouts` after this window selected it
   * from a list that had it. Skipped while the repo list is empty — a failed poll
   * must not read as "everything was deleted".
   */
  useEffect(() => {
    // Main windows only, like the other multi-window effects: a detached window
    // shows one dock of a worktree a main window owns, so global ownership and the
    // shared store are not its to edit. The shell refuses it either way.
    if (chromeless || repos.length === 0) return;
    const alive = new Set(repos.flatMap((r) => r.worktrees.map((w) => w.id)));
    const gone = Object.keys(layouts)
      .map(Number)
      .filter((id) => !alive.has(id));
    if (gone.length === 0) return;
    setLayouts((prev) =>
      Object.fromEntries(Object.entries(prev).filter(([id]) => alive.has(Number(id)))),
    );
    // The daemon's foreign key collects the layout row with the worktree, so
    // this is only about the claim registry and this client's cached versions.
    for (const id of gone) dropLayout(id);
    setShownId((cur) => (cur !== null && gone.includes(cur) ? null : cur));
    channel.forget(gone);
    // `layouts` is a dependency on purpose: the ids to forget come from it, and
    // reading them inside the updater would be too late — React runs that during
    // the next render, not here. Converges, because the run after this one finds
    // nothing left to forget.
  }, [chromeless, repos, layouts]);

  // ---- multi-window --------------------------------------------------------
  //
  // Two windows are two documents: separate module instances, separate
  // registries, separate layout slots. Nothing is shared between them except the
  // daemon, so a tab moving between windows is a *transfer* — see
  // `desktop/src/windows.js`. These three effects are this window's half of it.

  /**
   * Tabs handed back by a detached window that just closed.
   *
   * Parsed here rather than trusted: they have been out of the page, through the
   * main process and another renderer, so they go through the same gate a
   * restored layout does.
   */
  useEffect(() => {
    const shell = desktopWindow;
    if (!shell) return;
    const drain = async () => {
      const transfers = await shell.takeAdopted().catch(() => []);
      for (const { worktreeId, tabs } of transfers) {
        const parsed = parseTransferTabs(tabs);
        if (parsed.length === 0) continue;
        setLayouts((prev) => {
          const next = adoptTabs(prev[worktreeId], parsed);
          return next ? { ...prev, [worktreeId]: next } : prev;
        });
      }
    };
    // At mount **and** on the nudge. A detached window can close while this one
    // is still on the waiting page or mid-reload, in which case the nudge lands
    // before this listener exists — the queue in the main process is what makes
    // that survivable, and draining it here is the half that collects it.
    void drain();
    return shell.onAdopt(() => void drain());
  }, []);

  /**
   * Keep the shell's copy of what this window holds current.
   *
   * Only a detached window has anything to hand back, and only it can be closed
   * with tabs still in it that belong somewhere else. Pushed on every layout
   * change because `close` is not a moment a renderer can be asked anything —
   * the answer has to already be in the main process when it fires.
   */
  useEffect(() => {
    if (!chromeless || !desktopWindow || !worktree) return;
    // Only while the resolved worktree is still the one this window was opened
    // for. When it stops existing, `worktree` falls back to another one in the
    // same commit — and this effect is declared before the close effect below,
    // so it would run first and overwrite the last good snapshot with an empty
    // one for the *fallback* worktree. The window then closed having handed back
    // nothing, which is the one thing closing a detached window must never do.
    if (activeWtKey !== "" && String(worktree.id) !== activeWtKey) return;
    void desktopWindow
      .snapshot({
        worktreeId: worktree.id,
        tabs: layout ? allTabs(layout) : [],
      })
      .catch(() => {
        // The window can still be used; only the hand-back is lost, and the
        // shells it names outlive it either way under the detach grace.
      });
  }, [chromeless, worktree?.id, layout, activeWtKey]);

  /**
   * Keep the shell's copy of this window's **tab strip** current — the input to
   * the cross-window tab cycle order.
   *
   * Unlike the snapshot above, this is sent by a main window too: a main
   * window's tabs are most of the order, not a special case of it. And unlike
   * the snapshot, it is not gated on `activeWtKey` — the guard there exists to
   * protect a hand-back payload from being emptied by a fallback worktree, and
   * this is not a payload but a live description of what is on screen. A window
   * that has switched to another worktree genuinely should stop appearing in the
   * old one's cycle order, which is what reporting the new one achieves.
   *
   * Pushed rather than asked for at press time so that a chord answers from
   * retained state instead of a fan-out to every renderer, one of which may be
   * mid-reload.
   */
  const lastTabsPush = useRef("");
  useEffect(() => {
    if (!desktopWindow?.tabs) return;
    // **The *granted* worktree, not the selected one** — the same id
    // `showsWorktree` registers in the shell's display map a few effects up.
    // The shell now checks the two against each other (`ownsWorktree` in
    // `veld:window:cycle-tab`), so reporting a worktree this window has asked
    // for but not been given would make it refuse. A detached window never
    // claims and never reports there, and the shell reads its fixed
    // `record.worktreeId` for it instead, so it reports what it shows.
    const reportId = chromeless ? (worktree?.id ?? null) : shownId;
    const reportLayout = reportId === null ? undefined : layouts[reportId];
    // **Empty unless a pane area is actually drawing this strip.** `PaneArea`
    // sits behind the view switch, `claimBlocked`, and having both a worktree
    // and a layout; a window in Runs view still *has* `layouts[id]`, so without
    // this it went on advertising four tabs that another window could cycle
    // into — raising it and asking a handle that no longer exists to activate
    // one. Reported rather than re-derived here, because re-deriving those
    // conditions is the drift itself.
    const tabIds = paneMounted && reportLayout ? allTabs(reportLayout).map((t) => t.id) : [];
    // Only when the *ids* actually change. `layout` is a new object on every
    // navigation in a browser pane and every OSC 2 title a shell sets, none of
    // which move a tab — so keying the IPC on the layout would push an identical
    // list on every keystroke in a terminal. The shell reads nothing else from
    // this, so nothing is lost by staying quiet.
    const key = `${reportId ?? 0}:${tabIds.join(",")}`;
    if (key === lastTabsPush.current) return;
    lastTabsPush.current = key;
    void desktopWindow.tabs({ worktreeId: reportId, tabIds }).catch(() => {
      // Cycling degrades to this window's own tabs, which is what it does under
      // an older shell and in a browser tab. Nothing else reads this — but the
      // key is rolled back so the next change retries rather than being
      // suppressed as a duplicate of a push that never landed.
      lastTabsPush.current = "";
    });
  }, [chromeless, shownId, worktree?.id, layouts, paneMounted]);

  /**
   * Cycling landed on this window — activate the tab the shell named.
   *
   * The same `selectTab` a local step calls, deliberately: `veld:window:focus`'s
   * `show()`/`focus()` are OS-level operations that cannot reach into this
   * renderer's DOM, so the half of "focus a tab" that is DOM state has to happen
   * on this side, and it should be the *same* half — not a second re-derivation
   * of what a click does, which is where #315 spent three of its fix rounds.
   *
   * `reassertVisibility` alongside it because a window raised programmatically
   * never went through a click, a mount, or a shell state event: nothing else in
   * `browserHost` re-asserts anything for it, and a `setVisible` that was dropped
   * while it was off-screen has had the longest to go unnoticed. See that
   * function's own comment.
   */
  useEffect(
    () =>
      desktopWindow?.onActivateTab?.(({ tabId }) => {
        if (typeof tabId !== "string" || tabId === "") return;
        paneHandleRef.current?.selectTab(tabId);
        reassertVisibility();
      }),
    [],
  );

  /**
   * The File menu's ⌘T / ⌘W.
   *
   * Menu accelerators rather than chords in the keydown effect above, because a
   * focused browser pane swallows every keystroke — and those two are the chords
   * most likely to be pressed while sitting in one. The menu is handled before
   * web contents see the key, so this needs no per-pane forwarding at all (which
   * is exactly what ⌘⇧-arrow cycling *does* need — see `browserViews.js`).
   *
   * Both go through `PaneAreaHandle`, so ⌘W gets the busy-terminal confirmation
   * the × button gets rather than hanging up a running shell because a chord was
   * faster than a click.
   */
  useEffect(
    () =>
      desktopApp?.onTabCommand?.(({ command }) => {
        // **A menu accelerator cannot be made conditional, so the condition has
        // to live here.** Every other chord in this app is behind
        // `isEditableTarget` or a dialog check; these two are handled before the
        // page sees the key, so without this ⌘W dismisses nothing and closes a
        // tab *behind* the Settings modal — hanging up an idle terminal with no
        // confirmation, on the reflex Chrome parity has just trained.
        //
        // **What's New is a second modal with its own state**, not part of
        // `dialog` — and it is the one that matters most here, because the
        // release carrying these chords opens it automatically to announce
        // them. Guarding only `dialog` meant ⌘W closed a terminal behind the
        // very card telling the user what ⌘W now does.
        if (
          pageChordsBlocked({
            dialogKind: dialogRef.current.kind,
            promotionsOpen: promotionsOpenRef.current,
          })
        )
          return;
        if (command === "new") {
          paneHandleRef.current?.newTab();
          return;
        }
        if (command !== "close") return;
        if (paneHandleRef.current?.closeActiveTab()) return;
        // **The last tab is gone → the window goes**, which is what a browser
        // does and what a detached window already did on its own.
        //
        // Gated on a pane area actually being mounted, and that gate is the
        // whole care here: `paneHandleRef` is also null on the `claimBlocked`
        // screen, in the moment a rail click waits for `readLayout`, and in the
        // Runs view — states where the window is full of work and ⌘W closing
        // *the entire window, rail and all* would be the worst outcome in this
        // diff. There, the chord does nothing and ⌘⇧W is the way out, which is
        // the lesser of the two evils: a chord that no-ops is recoverable, a
        // window that vanished is not.
        if (paneMountedRef.current) void desktopWindow?.close?.().catch(() => {});
      }),
    [],
  );

  /**
   * A detached window's title bar and its lifetime.
   *
   * It has no top bar to say what it holds, so the OS title bar does — and it
   * has no rail, no `+` outside its docks and no empty state worth showing, so a
   * detached window whose last tab was closed closes itself. Guarded on having
   * held something first: the layout is empty for the render or two before the
   * repo list resolves, and closing there would make a detached window flash
   * open and vanish.
   */
  const heldTabs = useRef(false);
  useEffect(() => {
    if (!chromeless || !desktopWindow) return;
    // The worktree this window was opened for is gone (removed, or its repo
    // unregistered). `worktree` resolves by *falling back* — first main, then
    // the first of the first repo — which in a full window is right and here is
    // not: a bare dock has no rail and no top bar, so it would silently become a
    // dock on an unrelated worktree, still wearing the old title, with its own
    // tabs already pruned along with their layout. Close instead.
    if (repoList && activeWtKey !== "" && String(worktree?.id ?? "") !== activeWtKey) {
      // Hand back what this window actually holds *first*. `layout` above is
      // the fallback worktree's, not ours — a restored detached window's real
      // tabs are keyed under the worktree it was opened for, which is the one
      // that just stopped resolving. Without this the window closed having
      // reported nothing, and its shells were left to the detach grace instead
      // of being reaped with the worktree like every other window's are.
      const ownId = Number(activeWtKey);
      const own = Number.isSafeInteger(ownId) ? layouts[ownId] : undefined;
      const tabs = own ? allTabs(own) : [];
      if (tabs.length > 0) {
        void desktopWindow.snapshot({ worktreeId: ownId, tabs }).catch(() => {});
      }
      void desktopWindow.close().catch(() => {});
      return;
    }
    if (layout && allTabs(layout).length > 0) {
      heldTabs.current = true;
      const active = activeTab(layout, layout.focused);
      const win = desktopWindow;
      const apply = () => {
        // The terminal's own title is read from the store, not the layout, so a
        // title animating at 10 Hz retitles the window without re-rendering the
        // app (see `panes/termTitles.ts`).
        const label = active ? paneTabLabel(layout, active, getTermTitle(active.id)) : "Veld";
        const title = worktree ? `${label} — ${worktreeLabel(worktree)}` : label;
        void win.setTitle(title).catch(() => {});
      };
      apply();
      // Subscribe to just the focused session's title, directly rather than via
      // React state: a title frame calls `apply` and nothing else.
      return active?.kind === "terminal" ? subscribeTermTitle(active.id, apply) : undefined;
    }
    if (heldTabs.current) void desktopWindow.close().catch(() => {});
    // `display_name` alongside `alias`: the title renders `worktreeLabel`, so a
    // rename that only touches the label must still retitle the window.
  }, [
    chromeless,
    layout,
    layouts,
    worktree?.id,
    worktree?.alias,
    worktree?.display_name,
    repoList,
    activeWtKey,
  ]);

  // Terminals live outside React (see panes/terminalHost.ts), so nothing
  // unmounts them. The layouts are the whole record of which should exist;
  // anything else is a shell nobody can see, still holding one of the
  // daemon's session slots. Disposal also tells the daemon to hang the shell
  // up, which closing the socket deliberately does not.
  useEffect(() => {
    const terminals = Object.values(layouts).flatMap(terminalIds);
    pruneTerminals(terminals);
    // The other half of the same sentence, said to the daemon: these panes
    // exist, so their shells are not nobody's. Without it the detach grace runs
    // from the moment a *socket* drops — a slept laptop, a restarted daemon, a
    // spent reconnect budget — and hangs up a running build under a pane that is
    // still on screen. Same list as the prune above, deliberately: two answers to
    // "which sessions should exist" is one of them ending what the other keeps.
    channel.keep(terminals);
    // Same contract for browser panes: a `WebContentsView` left behind is a
    // renderer process with nothing to paint into.
    pruneBrowsers(Object.values(layouts).flatMap(browserIds));
    // And the same for the inbox, which `pruneTerminals` cannot reach: it only walks
    // *live sessions*, and after a reload the inbox is restored from storage and can name
    // panes that were closed while the page was away. A restored event for a pane that no
    // longer exists is one the user could never read by looking, which is the poisoned
    // badge the design set out to avoid.
    //
    // **Scoped to the worktrees this window actually has a layout for.** A main window
    // gets none from storage (`readLayouts` is explicit about it) and fetches them from
    // the daemon one worktree at a time, so this effect's first run after a reload sees
    // `layouts === {}`. Pruning against that emptied the whole restored inbox — the guard
    // deleting the thing it guards.
    //
    // File and browser panes count as well: an "opened for you" event is filed
    // against the pane that was opened, not a terminal.
    inbox.retain(
      [
        ...terminals,
        ...Object.values(layouts).flatMap(fileTabIds),
        ...Object.values(layouts).flatMap(browserIds),
      ],
      Object.keys(layouts).map(Number),
    );
  }, [layouts]);

  // ---- browser sessions ---------------------------------------------------
  //
  // One registry for the whole install: every session's name and colour, and the
  // explicit set each worktree has. See `SessionRegistry` in panes/model.ts for
  // why it is explicit and why localStorage is its home.
  const [sessionsRaw, setSessionsRaw, adoptSessionsRaw] = usePersisted(
    SESSIONS_STORAGE_KEY,
    "",
  );
  const readSessionRegistry = (raw: string | null) =>
    parseSessionRegistry(raw, window.localStorage.getItem(LEGACY_SESSIONS_STORAGE_KEY));
  const sessionRegistry = useMemo(
    () => readSessionRegistry(sessionsRaw),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the v1 key only matters until v2 exists, and nothing writes it any more
    [sessionsRaw],
  );
  const sessions = useMemo(
    () => (worktree ? sessionSetFor(sessionRegistry, worktree.id, layout) : []),
    [sessionRegistry, worktree?.id, layout],
  );
  // Another window's add or rename. `usePersisted` reads once, and a detached
  // window is where a session often gets made — without this the main window
  // showed the tab handed back to it as "Unnamed session" until its next reload.
  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key !== null && e.key !== SESSIONS_STORAGE_KEY) return;
      adoptSessionsRaw(window.localStorage.getItem(SESSIONS_STORAGE_KEY) ?? "");
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, [adoptSessionsRaw]);
  // A deleted worktree's sessions retire (see `pruneSessionSets` for why this is
  // not optional). Only once the daemon has answered: `repoList` is `null` until
  // then, and pruning against that would empty every worktree's set.
  useEffect(() => {
    if (!repoList) return;
    const onDisk = readSessionRegistry(window.localStorage.getItem(SESSIONS_STORAGE_KEY));
    const next = pruneSessionSets(onDisk, allWorktrees.map((w) => w.id));
    if (next !== onDisk) setSessionsRaw(serializeSessionRegistry(next));
    // eslint-disable-next-line react-hooks/exhaustive-deps -- runs when the repo list changes (a poll with the same answer keeps its identity)
  }, [repoList]);
  const inUseEverywhere = () => sessionsInUse(Object.values(layouts));
  const retired = useMemo(
    () => retiredSessions(sessionRegistry, sessionsInUse(Object.values(layouts))),
    [sessionRegistry, layouts],
  );
  /**
   * Change the registry against what is *currently* on disk.
   *
   * The whole operation reads through: `usePersisted` reads localStorage in a
   * `useState` initialiser and re-reads only when the key changes, and this key is
   * a constant — so a second `/ide` tab holds a snapshot from its own boot. Editing
   * that snapshot is how tab B's new session gets erased by stale tab A's rename.
   * Sharing across tabs is the reason localStorage was chosen, so every write has
   * to start from what the other tabs wrote.
   */
  const editSessions = (edit: (current: SessionRegistry) => SessionRegistry): void => {
    const onDisk = readSessionRegistry(window.localStorage.getItem(SESSIONS_STORAGE_KEY));
    setSessionsRaw(serializeSessionRegistry(edit(onDisk)));
  };

  // Whether *anything* can be added, for the menu's disabled state, and the name
  // its prompt starts with. The session itself is made inside `editSessions`, from
  // the on-disk registry, since another tab may have added one in the meantime.
  const canAdd = worktree ? canAddSession(sessionRegistry, worktree.id, layout) : false;
  const newSessionName = worktree ? suggestSessionName(sessionRegistry, worktree.id, layout) : "";
  // `false` when nothing was added — another window reached the cap since this
  // one rendered — so the prompt can stay up and say so instead of vanishing
  // with the typed name.
  const addSessionFor = (tabId: string, name: string): boolean => {
    if (!worktree || !layout) return false;
    let made: BrowserProfile | null = null;
    editSessions((current) => {
      const added = addSession(current, worktree.id, layout, name);
      made = added?.id ?? null;
      return added?.registry ?? current;
    });
    if (!made) return false;
    // Adding is only ever worth doing to put this pane on it.
    setLayout((prev) => updateTab(prev, tabId, { profile: made! }));
    return true;
  };
  const renameSessionTo = (profile: BrowserProfile, name: string) =>
    editSessions((current) => renameSession(current, profile, name));
  // Removing a session returns its panes to the default one rather than being
  // refused: the session you are looking at was otherwise the single one you
  // could never remove. Only this worktree's panes are touched, because the sets
  // are per worktree.
  const removeSessionFrom = (profile: BrowserProfile) => {
    if (!worktree || profile === "default") return;
    editSessions((current) => removeSession(current, worktree.id, layout, profile));
    setLayout((prev) =>
      allTabs(prev)
        .filter((t) => t.kind === "browser")
        .reduce((acc, t) => {
          // Its remembered URL goes with it: the id is random, so nothing will
          // ever be on it again, and `urls` is persisted with the layout.
          const patch: Partial<PaneTab> = {};
          if (t.urls && Object.hasOwn(t.urls, profile)) {
            const urls = { ...t.urls };
            delete urls[profile];
            patch.urls = urls;
          }
          if ((t.profile ?? "default") === profile) patch.profile = "default";
          return Object.keys(patch).length > 0 ? updateTab(acc, t.id, patch) : acc;
        }, prev),
    );
  };
  /**
   * Clear jars, then forget the retired ones among them that really were
   * emptied — a failed clear keeps its jar remembered, or its cookies would stay
   * on disk with nothing left that could reach them.
   */
  const clearSessions = async (ids: BrowserProfile[]) => {
    const results = await Promise.all(ids.map(clearBrowserSession));
    const cleared = ids.filter((_, i) => results[i]);
    if (cleared.length > 0) {
      editSessions((current) => forgetRetiredSessions(current, cleared, inUseEverywhere()));
    }
  };
  const clearOneSession = (id: BrowserProfile) => void clearSessions([id]);
  // Every jar that may hold data: retired and legacy ones, and any a pane is on
  // that this registry has lost.
  const clearAllSessions = () =>
    void clearSessions(
      allSessionJars(
        readSessionRegistry(window.localStorage.getItem(SESSIONS_STORAGE_KEY)),
        inUseEverywhere(),
      ),
    );

  // The top bar's globe: a browser pane with nothing in it, which is where the
  // run's URLs live now (`panes/PlaceList.tsx`). An existing blank pane is already
  // showing exactly that, so it gets focused instead of stacking up another one —
  // and the *last* of them, so asking twice lands in the same place rather than
  // cycling.
  const showBlankBrowser = () => {
    if (!layout) return;
    // Updater form, like every other layout mutation here: a browser pane writes
    // the layout on its own schedule (`did-navigate` → `updateTab`), and that URL
    // is what a reload restores — so a value computed from this render would drop
    // a navigation that landed in the same commit.
    setLayout((prev) => {
      const blank = lastBlankBrowserId(prev);
      return blank ? activateTab(prev, blank) : addTabToFocused(prev, browserTab({}));
    });
  };

  // Rail expanded by default; the choice sticks across reloads/windows.
  //
  // Per window, like the width and for the same reason #199 settled for layouts:
  // two windows on two monitors want different rails. `usePersistedPerWindow`
  // writes both the slot-scoped and the unscoped key and reads the unscoped one as
  // a fallback, so a window that has never been sized inherits whatever was last
  // chosen instead of snapping back to the default.
  const [railWideRaw, setRailWideRaw] = usePersistedPerWindow("veld.railWide");
  const railWide = railWideRaw !== "0";
  const setRailWide = (fn: (v: boolean) => boolean) =>
    setRailWideRaw(fn(railWide) ? "1" : "0");
  const [railWidthRaw, setRailWidthRaw] = usePersistedPerWindow("veld.railWidth");
  const railW = railWidth(railWidthRaw);
  // The rail's *other* collapse: which individual sections are folded shut. Per
  // project and shared by every window, unlike the width and the wide/narrow
  // toggle above — see `useFoldedSections`. Held here rather than inside `Rail`
  // because a lane rename or delete has to move the fold with it, and both of
  // those happen out here.
  const foldedSections = useFoldedSections(repo?.root ?? "", refresh);

  /**
   * Move a worktree in the rail: assign its lane, then rewrite the order.
   *
   * Two writes, in that sequence, because they live in different places — the lane
   * is a column on the worktree row and the order is a full-list rewrite. The lane
   * goes first so that if the second call fails the worktree is at least in the
   * group the user dropped it into; the reverse would leave it ordered inside a
   * group it does not belong to.
   */
  const moveWorktreeTo = async (
    path: string,
    toLane: string,
    toIndex: number,
  ) => {
    if (!repo) return;
    const root = repo.root;
    const moved = worktrees.find((w) => w.path === path);
    // Dragging a discovered worktree into a section adopts it, and dragging one
    // out of "Waiting for you" files it, so the move is computed over the rail as it
    // will be once that has happened — `moveWorktree` places only rows that are
    // already in an orderable section. The lane written is still compared with
    // the row as it is, so leaving "Waiting for you" for the ungrouped section is a
    // lane change and gets its PATCH.
    const adopting = moved !== undefined && isDiscovered(moved);
    const filing = moved !== undefined && isHandedOff(moved);
    const adopt = (list: Worktree[]) =>
      adopting || filing
        ? list.map((w) =>
            w.path !== path
              ? w
              : { ...w, ...(adopting ? { adopted: true } : {}), ...(filing ? { lane: "" } : {}) },
          )
        : list;
    const move = moveWorktree(
      railGroups(adopt(worktrees), laneRows),
      path,
      toLane,
      toIndex,
    );
    if (!move) return;
    await optimisticRepos(
      patchRepo(root, (r) => ({
        ...r,
        worktrees: withWorktreeMoved(adopt(r.worktrees), path, move.lane, move.order),
      })),
      async () => {
        try {
          if (moved && adopting) await api.adoptWorktree(moved.id);
          if (moved && moved.lane !== move.lane) {
            await api.patchWorktree(moved.id, { lane: move.lane });
          }
          await api.reorderWorktrees(root, move.order);
        } catch (e) {
          notifyError("Could not reorder the rail", e);
        }
      },
    );
  };

  /**
   * Announce a failed deletion exactly once, across every window.
   *
   * The daemon cannot push, so the failure arrives on the 5s poll and would
   * otherwise toast on every poll forever. Two halves do the work: the row keeps
   * the reason visibly (that is the durable surface), and this announces it once.
   *
   * Acked in `localStorage`, not in a ref: the reason is stored on the row until
   * dismissed, so a page reload would re-announce a failure the user already read —
   * and people reload often. Keyed on path *and* message so a second, different
   * failure on the same worktree is announced again.
   *
   * Deliberately **not** slot-scoped through `selectionKeys`, unlike every other
   * persisted value in this file. Those are preferences, which belong to a window; a
   * removal that failed is a fact about a worktree, and three windows announcing the
   * same failure three times is noise rather than thoroughness. The row keeps the
   * reason visible in all of them regardless, which is the durable surface.
   */
  useEffect(() => {
    const failed = worktrees.filter((w) => w.trash_error);
    if (failed.length === 0) return;
    let acked: string[] = [];
    try {
      acked = JSON.parse(window.localStorage.getItem(TRASH_ACK_KEY) ?? "[]");
    } catch {
      acked = [];
    }
    const keys = failed.map((w) => `${w.path}\u0000${w.trash_error}`);
    const fresh = failed.filter((_, i) => !acked.includes(keys[i]));
    for (const w of fresh) {
      notifyError(
        `Could not delete ${worktreeLabel(w)}`,
        new Error(`${w.trash_error} — it is still in the rail.`),
      );
    }
    if (fresh.length > 0) {
      try {
        // Pruned to the keys still present, so the list cannot grow without
        // bound as worktrees come and go.
        window.localStorage.setItem(TRASH_ACK_KEY, JSON.stringify(keys));
      } catch {
        // Storage unavailable: the cost is a repeated toast, not a lost failure —
        // the reason stays on the row either way.
      }
    }
  }, [worktrees]);

  /**
   * Say once what the trash cleanup removed from a worktree that is back in the
   * rail — whichever way it came back: this window's Restore, ⌘K, a session link
   * opened in the browser, another window. Its files went while it sat in the
   * trash, so its first run would otherwise fail on missing dependencies with no
   * hint why. Same once-per-machine bookkeeping as the deletion errors above.
   */
  const [restoresSettled, setRestoresSettled] = useState(0);
  useEffect(() => {
    // Not a row whose restore is still in flight — the daemon may yet refuse it —
    // and not an old cleanup a fresh storage context has never acknowledged.
    const recent = Date.now() - CLEANED_ANNOUNCE_WINDOW_MS;
    const cleaned = worktrees.filter(
      (w) =>
        !w.trashed_at &&
        w.trash_cleaned &&
        !restoringRef.current.has(w.id) &&
        Date.parse(w.trash_cleaned_at ?? "") > recent,
    );
    if (cleaned.length === 0) return;
    let acked: string[] = [];
    try {
      acked = JSON.parse(window.localStorage.getItem(CLEANED_ACK_KEY) ?? "[]");
    } catch {
      acked = [];
    }
    const keys = cleaned.map((w) => `${w.path}\u0000${w.trash_cleaned_at}`);
    const fresh = cleaned.filter((_, i) => !acked.includes(keys[i]));
    for (const w of fresh) {
      notifyDone(
        `${worktreeLabel(w)}: while it was in the trash, the cleanup ${w.trash_cleaned}`,
      );
    }
    if (fresh.length > 0) {
      try {
        // Merged, not replaced: `worktrees` is the selected project's only, and
        // replacing would forget every other project's and re-announce them on
        // the next switch. Capped, newest last, so it cannot grow without bound.
        const merged = [...acked.filter((k) => !keys.includes(k)), ...keys].slice(-500);
        window.localStorage.setItem(CLEANED_ACK_KEY, JSON.stringify(merged));
      } catch {
        // Storage unavailable: the cost is a repeated toast.
      }
    }
      // `restoresSettled` re-runs this once a restore has settled; see `restoreWorktree`.
  }, [worktrees, restoresSettled]);

  const dismissTrashError = async (w: Worktree) => {
    try {
      await api.dismissTrashError(w.id);
    } catch (e) {
      notifyError(`Could not dismiss the error on ${worktreeLabel(w)}`, e);
    }
    await refresh();
  };

  /** Enqueue the worker to delete a trashed worktree, optimistically moving it
   *  to the terminal "Deleting" lane (see the comment on the caller). */
  const enqueueDelete = async (w: Worktree) => {
    await api.deleteTrashedWorktree(w.id);
    // Move it to the terminal "Deleting" lane immediately: the daemon only
    // reports `deleting` once the removal is actually running, and the run
    // teardown in between can take a while. From the confirm, the row is
    // committed and must not read as recoverable trash.
    setDeletingIds((cur) => {
      const next = new Set(cur);
      next.add(w.id);
      return next;
    });
    notifyDone(`Deleting ${worktreeLabel(w)}`);
    await refresh();
  };

  const deleteTrashedWorktree = async (w: Worktree) => {
    // Proactively check for a dirty state before enqueueing. `git worktree
    // remove` refuses on uncommitted files, so enqueueing a dirty worktree
    // fails a moment later and the row comes back with a `trash_error` the user
    // has to chase down. If it is dirty, surface the files and ask how to
    // proceed instead — discard, or revert first.
    try {
      const status = await api.worktreeGitStatus(w.id);
      if (status.dirty) {
        setDialog({ kind: "confirm-delete", worktree: w, status });
        return;
      }
    } catch {
      // Status unavailable (git error, checkout gone): fall through to the
      // enqueue and let the worker surface any refusal on the row, as before.
    }
    try {
      await enqueueDelete(w);
    } catch (e) {
      notifyError(`Could not delete ${worktreeLabel(w)}`, e);
      await refresh();
    }
  };

  const emptyTrash = async () => {
    if (!repo) return;
    try {
      const { queued } = await api.emptyTrash(repo.root);
      // Same as a single confirm: every trashed row enters the Deleting lane now.
      setDeletingIds((cur) => {
        const next = new Set(cur);
        for (const w of worktrees) {
          if (w.trashed_at) next.add(w.id);
        }
        return next;
      });
      notifyDone(
        queued === 1 ? "Deleting 1 worktree" : `Deleting ${queued} worktrees`,
      );
    } catch (e) {
      notifyError("Could not empty the trash", e);
    }
    await refresh();
  };

  /** Move a discovered worktree out of its section and into the rail proper. */
  const adoptWorktree = async (w: Worktree) => {
    await optimisticRepos(
      patchRepo(w.repo_root, (r) => ({
        ...r,
        worktrees: r.worktrees.map((x) =>
          x.id === w.id ? { ...x, adopted: true } : x,
        ),
      })),
      async () => {
        try {
          await api.adoptWorktree(w.id);
        } catch (e) {
          notifyError(`Could not adopt ${worktreeLabel(w)}`, e);
        }
      },
    );
  };

  /** Resolves to whether the worktree came back, after the list has refreshed. */
  /** Worktrees whose restore is on its way, so a second click is not a second request. */
  const restoringRef = useRef(new Set<number>());
  const restoreWorktree = async (w: Worktree): Promise<boolean> => {
    if (restoringRef.current.has(w.id)) return false;
    restoringRef.current.add(w.id);
    let restored = false;
    // Out of the trash on screen at once, as binning is: the restore itself is a
    // few milliseconds, but the listing that confirms it can take a second on a
    // big rail, and a row that sits in the trash that long reads as a click that
    // did nothing — and invites the next one.
    const write = async () => {
      try {
        // What the trash cleanup removed is announced by the effect that watches
        // the list, which covers every way back out of the trash, not just this.
        await api.restoreWorktree(w.id);
        notifyDone(`Restored ${worktreeLabel(w)}`);
        restored = true;
      } catch (e) {
        // 404 is the expected failure — the worker got there first — and saying so
        // is better than a generic error for a race the design admits to. Anything
        // else (a 500, a dead daemon) must NOT claim the worktree was removed,
        // because it is still there and the user would stop looking for it.
        const gone = e instanceof Error && /not found|already removed/i.test(e.message);
        notifyError(
          gone
            ? `${worktreeLabel(w)} has already been deleted`
            : `Could not restore ${worktreeLabel(w)}`,
          e,
        );
      }
    };
    try {
      // The refresh `optimisticRepos` ends with is the daemon's word, so a refused
      // restore puts the row back in the trash by itself.
      await optimisticRepos(
        patchRepo(w.repo_root, (r) => ({
          ...r,
          worktrees: withWorktreeRestored(r.worktrees, w.path),
        })),
        write,
      );
    } finally {
      restoringRef.current.delete(w.id);
      // A ref changing renders nothing, and the refreshed list may equal the
      // optimistic one, so tell the announcer the restore has settled. Only a
      // restore that happened: a failed one leaves nothing to announce.
      if (restored) setRestoresSettled((n) => n + 1);
    }
    return restored;
  };

  /** Drop a rail row onto the trash: bin it (revertible), which is what dragging
   *  a worktree onto the trash intuitively means. Not a lane move — the trash is
   *  a state, not a destination that orders anything — so it goes straight to
   *  the bin endpoint rather than `onMove`. */
  const trashWorktree = async (path: string) => {
    const w = worktrees.find((x) => x.path === path);
    if (!w) return;
    // The main checkout is the repository itself and is never draggable in the
    // first place (the row gates on `!w.is_main`), so a drop can't reach here;
    // this is defence in depth so binning main can never be invoked silently.
    if (w.is_main || !repo) return;
    // A dirty worktree can't be deleted later without either discarding or
    // reverting its changes, so a drag-to-trash must not bin it silently —
    // surface the files and let the user choose, the same as the context-menu
    // "Remove worktree…". A clean worktree still bins immediately, as before.
    //
    // The poll's `git.dirty` answers first, so a row already known to be dirty
    // goes straight to the dialog instead of into the trash and back out. It is
    // up to a sweep old, and `null` until the first sweep reaches the row, so a
    // row it calls clean *or has no answer for* is binned on screen at once and
    // the live check still runs before anything is written; if that finds
    // changes, the refresh puts the row back as the dialog opens.
    if (w.git?.dirty) {
      setDialog({ kind: "trash", worktree: w });
      return;
    }
    // Padded to the daemon's fixed-width microseconds (`db::ts_to_str`): the
    // trash sorts by string compare, and `…500Z` outsorts `…500000Z`.
    const trashedAt = new Date().toISOString().replace("Z", "000Z");
    await optimisticRepos(
      patchRepo(repo.root, (r) => ({
        ...r,
        worktrees: withWorktreeTrashed(r.worktrees, path, trashedAt),
      })),
      async () => {
        try {
          const status = await api.worktreeGitStatus(w.id);
          if (status.dirty) {
            setDialog({ kind: "trash", worktree: w });
            return;
          }
        } catch {
          // Status unavailable (git error, checkout gone): bin directly; any
          // refusal surfaces later on the row.
        }
        try {
          await api.deleteWorktree(w.id, false);
        } catch (e) {
          notifyError(`Could not move ${worktreeLabel(w)} to the trash`, e);
        }
      },
    );
  };


  // Above both bars so the crossfade survives ModeSwitch remounting as it moves
  // between them — see the component's own note. Focus does *not* survive that
  // remount either, which is a real gap the `:focus-visible` rules make more
  // visible; it predates this change and is tracked as a follow-up rather than
  // fixed here, because restoring it means new state on the app's busiest render
  // path and this diff's review budget is spent.
  const modeSwitch = (
    <ModeSwitch mode={mode} onMode={setMode} />
  );

  /**
   * Everything ⌘K can reach. Built on demand (only while the palette is open)
   * rather than memoised: it closes over most of this component's state, and
   * a correct dependency list would be longer than the function.
   */
  const buildPaletteItems = (): PaletteItem[] => {
    const items: PaletteItem[] = [];

    /**
     * A trashed worktree as a ⌘K row: choosing it restores the worktree, then
     * selects it. `null` once its removal has passed the point of no return —
     * there is nothing left to restore, the same reason the rail's menu offers
     * nothing for it.
     */
    const trashItem = (w: Worktree, label: string, alt: string[]): PaletteItem | null => {
      if (isDeleting(w)) return null;
      return {
        id: `trash:${w.id}`,
        group: TRASH_GROUP,
        label,
        hint: `${w.branch} · in trash — restore`,
        alt,
        mark: { emoji: w.emoji, marker_color: w.marker_color },
        run: () =>
          void restoreWorktree(w).then((ok) => {
            if (ok) void selectWorktree(w);
          }),
      };
    };

    for (const w of worktrees) {
      // Trashed worktrees go in the "Trash" group instead — see `trashItem`.
      if (w.trashed_at) {
        const t = trashItem(w, worktreeLabel(w), [w.branch, w.alias]);
        if (t) items.push(t);
        continue;
      }
      // Not somewhere to go until it is adopted, which the rail is for.
      if (isDiscovered(w)) continue;
      const wtStatus = worktreeStatus(runsForWorktree(envs, w));
      items.push({
        id: `wt:${w.id}`,
        group: "Worktrees",
        label: worktreeLabel(w),
        // The status rides the hint as *text* rather than as a dot beside the
        // marker — the palette has no run control to move the state onto, and the
        // dot was the same two-circles-read-as-one collision the rail had.
        //
        // Only `failed` and `recovering` are carried. That drops two states this
        // surface used to render — `running` (a pulsing green dot) and `partial`
        // (amber) — and both deletions are deliberate: ⌘K is how you *go*
        // somewhere, the rail is on screen while it is open, and a badge on every
        // started or transitioning worktree is noise around the two states worth
        // interrupting a search for. Naming `partial` explicitly because the same
        // argument is weaker for it: a transition is short-lived, so an omission
        // there costs a reader nothing they will not see resolve anyway.
        hint: PALETTE_STATUS[wtStatus]
          ? `${w.branch} · ${PALETTE_STATUS[wtStatus]}`
          : w.branch,
        // The alias joins the branch as an alternate haystack: the label is the
        // display name now, so a worktree named "Hello test" would otherwise be
        // unreachable by typing the `hello-test` its run and hostname use.
        alt: [w.branch, w.alias],
        mark: { emoji: w.emoji, marker_color: w.marker_color },
        run: () => void selectWorktree(w),
      });
    }

    if (worktree && canRunWorktreeNow(worktree)) {
      const w = worktree;
      const running = status !== "stopped";
      // Same guard as the rail and the context menu: an action already in
      // flight must not be offered again a second time.
      const busy = pendingFor(w) !== null;
      if (running && !busy) {
        items.push({
          id: "run:stop",
          group: "Run",
          label: `Stop ${worktreeLabel(w)}`,
          run: () => stopWorktree(w),
        });
        items.push({
          id: "run:restart",
          group: "Run",
          label: `Restart ${worktreeLabel(w)}`,
          run: () => restartWorktree(w),
        });
      } else if (!running && canStartWorktree(w)) {
        items.push({
          id: "run:start",
          group: "Run",
          label: `Start ${worktreeLabel(w)}`,
          run: () => startWorktree(w),
        });
      }
      // Offered whether or not anything is running, and not gated on `busy`:
      // reading or changing a machine value is not a run action and does not
      // conflict with one in flight. The right-click menu was the only way in,
      // which is not enough for something that can *block* a start.
      //
      // Omitted rather than disabled when the project asks for nothing — ⌘K is a
      // search, and a result that cannot be run is a worse answer than no result.
      // That differs from the top bar deliberately: a button in a fixed position
      // teaches that the feature exists, a search hit does not.
      if (w.machine_vars !== 0) {
        items.push({
          id: "run:config-vars",
          group: "Run",
          label: `Values for this machine (${worktreeLabel(w)})`,
          alt: ["vars", "machine", "override", "config set", "configurable"],
          run: () => setDialog({ kind: "config-vars", project: w.path }),
        });
      }
      // Reachable while a run is live, which "Start" is not — ▶ is a toggle. The
      // name is in the label because that is what the command will create.
      if (running && canStartAnother(w)) {
        items.push({
          id: "run:start-another",
          group: "Run",
          label: `Start another run in ${worktreeLabel(w)} (${anotherNameFor(w)})`,
          alt: ["second", "parallel", "new environment"],
          run: () => startWorktree(w, anotherNameFor(w)),
        });
      }
      for (const [name, url] of urls) {
        items.push({
          id: `url:${name}`,
          group: "Run",
          label: `Open ${name}`,
          hint: url,
          alt: [url],
          run: () => window.open(url, "_blank"),
        });
        if (layout) {
          items.push({
            id: `url:pane:${name}`,
            group: "Run",
            label: `Open ${name} in a pane`,
            hint: url,
            alt: [url, "browser", "preview"],
            run: () => setLayout(addTabToFocused(layout, browserTab({ url, title: name }))),
          });
        }
      }
      if (urls.length > 0) {
        items.push({
          id: "url:copy-all",
          group: "Run",
          label: "Copy all run URLs",
          run: () =>
            void navigator.clipboard.writeText(
              urls.map(([, u]) => u).join("\n"),
            ),
        });
      }
      // Sharing, from the keyboard. The same three actions the top bar's Sharing
      // surface offers, gated the same way — sharing needs a live *running* run,
      // which the daemon enforces anyway.
      if (diagRef && diagRun) {
        const ref = diagRef;
        const live = diagRun.status === "running";
        if (live && !runShares.peer) {
          items.push({
            id: "share:start",
            group: "Run",
            label: `Share ${worktreeLabel(w)} privately`,
            hint: "peer to peer — copies the join link",
            alt: ["share", "invite", "join", "peer", "private"],
            run: () =>
              shareAction("share", async () => {
                const r = await api.startShare(ref);
                // Not awaited into the share's own error path — see ShareControls:
                // the share is already live, so a refused clipboard write must not
                // report that sharing failed.
                // Not an error when it is refused: WebKit only allows a write in
                // the same task as the gesture, and this follows a round-trip. The
                // Sharing surface's Copy link button is the fallback.
                if (r?.join_url) void navigator.clipboard.writeText(r.join_url).catch(() => {});
              }),
          });
        }
        if (runShares.peer) {
          const share = runShares.peer;
          items.push({
            id: "share:stop",
            group: "Run",
            label: `Stop the private share of ${worktreeLabel(w)}`,
            run: () => shareAction("stop sharing", () => api.stopShare(share.id)),
          });
        }
        if (live && runShares.web.length === 0) {
          items.push({
            id: "share:web",
            group: "Run",
            label: `Share ${worktreeLabel(w)} to the web`,
            alt: ["public", "gateway", "tunnel"],
            run: () => shareAction("web share", () => api.startShare(ref, { web: true })),
          });
        }
        for (const web of runShares.web) {
          items.push({
            id: `share:web-stop:${web.id}`,
            group: "Run",
            label: `Stop the public web share of ${worktreeLabel(w)}`,
            hint: web.public_urls[0]?.public_url,
            run: () => shareAction("stop web share", () => api.stopShare(web.id)),
          });
        }
      }
    }

    if (repo) {
      items.push({
        id: "wt:new",
        group: "Worktree",
        label: "New worktree…",
        // Ungrouped: the palette has no lane in hand, and inventing one would
        // file a checkout somewhere the user never pointed at.
        run: () => setDialog({ kind: "new-worktree", lane: "" }),
      });
    }
    if (worktree) {
      const w = worktree;
      items.push({
        id: "wt:rename",
        group: "Worktree",
        label: `Rename ${worktreeLabel(w)}…`,
        run: () => setDialog({ kind: "rename", worktree: w }),
      });
      items.push({
        id: "wt:marker",
        group: "Worktree",
        label: `Change marker for ${worktreeLabel(w)}…`,
        hint: w.emoji,
        run: () => setDialog({ kind: "marker", worktree: w }),
      });
      items.push({
        id: "wt:copy-path",
        group: "Worktree",
        label: `Copy path of ${worktreeLabel(w)}`,
        hint: w.path,
        alt: [w.path],
        run: () => void navigator.clipboard.writeText(w.path),
      });
      if (!w.is_main) {
        items.push({
          id: "wt:remove",
          group: "Worktree",
          label: `Remove worktree ${worktreeLabel(w)}…`,
          run: () => setDialog({ kind: "trash", worktree: w }),
        });
      }
    }

    // **Every other project's worktrees are reachable from here.** The "Worktrees"
    // group above is the selected project's, which is the whole of what ⌘K could
    // reach before — so the one surface built for "go somewhere" could not go to the
    // other half of a two-project day, and the only route was switching project
    // first and searching again. They sit in "Projects" rather than in "Worktrees"
    // because `PaletteGroup` is a closed set whose order sorts the idle list: a group
    // per project would have to open that set, and the sorted idle list is what makes
    // an unfiltered ⌘K predictable.
    //
    // Each project's own "Switch to" entry leads its worktrees, so the idle list
    // reads as one block per project rather than as two interleaved lists.
    for (const r of repos) {
      if (r.root === repo?.root) continue;
      items.push({
        id: `repo:${r.root}`,
        group: "Projects",
        label: `Switch to ${r.name}`,
        hint: r.available ? r.root : "unavailable",
        alt: [r.root],
        run: () => switchToProject(r.root),
      });
      // Less its checkouts still being made, as `worktrees` is for this one.
      for (const w of hideCreating(r.worktrees, creating)) {
        if (w.trashed_at) {
          const t = trashItem(w, `${r.name} · ${worktreeLabel(w)}`, [w.branch, w.alias, r.name]);
          if (t) items.push(t);
          continue;
        }
        if (isDiscovered(w)) continue;
        items.push({
          id: `wt:${w.id}`,
          group: "Projects",
          // Project-qualified, because that is the whole difference from the group
          // above: markers and branch names repeat across repos by design, so
          // "main" on its own names two rows in the same list.
          label: `${r.name} · ${worktreeLabel(w)}`,
          hint: w.branch,
          // The project name is already in the label; the branch and alias join it
          // as haystacks for the same reason they do above.
          alt: [w.branch, w.alias, r.name],
          mark: { emoji: w.emoji, marker_color: w.marker_color },
          // Cross-project selection needs nothing special: `selectWorktree` claims
          // the row and then moves the selection to `w.repo_root`.
          run: () => void selectWorktree(w),
        });
      }
    }
    // One entry per project, the selected one included: opening a second window is
    // how two projects are worked at once, and it is the action with no keyboard
    // route otherwise (the menu is the only other way in). Desktop only — a browser
    // tab has no shell to open a window with.
    if (desktopWindow) {
      for (const r of repos) {
        items.push({
          id: `repo:window:${r.root}`,
          group: "Projects",
          label: `Open ${r.name} in a new window`,
          alt: [r.root],
          run: () => void openProjectWindow(r.root),
        });
      }
    }
    items.push({
      id: "repo:import",
      group: "Projects",
      label: "Import repository…",
      run: () => setDialog({ kind: "import" }),
    });
    if (repo) {
      const r = repo;
      items.push({
        id: "repo:remove",
        group: "Projects",
        label: `Remove project ${r.name}…`,
        run: () => setDialog({ kind: "remove-repo", repo: r }),
      });
    }

    // ---- Panes -----------------------------------------------------------
    if (layout) {
      items.push({
        id: "pane:new-terminal",
        group: "Panes",
        label: "New terminal",
        alt: ["shell", "pty"],
        hint: worktree ? worktreeLabel(worktree) : undefined,
        run: () =>
          setLayout(
            addTabToFocused(layout, {
              id: newTabId(),
              kind: "terminal",
              title: "terminal",
            }),
          ),
      });
      for (const spec of worktree?.ide.panes ?? []) {
        if (!spec.available) continue;
        items.push({
          id: `pane:new-${spec.id}`,
          group: "Panes",
          label: `New ${spec.label} pane`,
          alt: [spec.id],
          hint:
            spec.description ??
            (worktree ? worktreeLabel(worktree) : undefined),
          // Fresh, never the earlier-sessions picker, matching the `+` menu and
          // for the same reason: finding out whether there is anything to pick
          // costs a child process per declaring pane, and the palette is a
          // keystroke away at all times. The pane chooser is where that choice
          // lives — the palette's own entry says "New … pane".
          run: () => setLayout(addTabToFocused(layout, configPaneTab(spec))),
        });
      }
      items.push({
        id: "pane:new-browser",
        group: "Panes",
        label: "New browser pane",
        alt: ["preview", "webview", "url"],
        run: () => setLayout(addTabToFocused(layout, browserTab({}))),
      });
      items.push({
        id: "pane:logs",
        group: "Panes",
        label: "Run logs in a pane",
        alt: ["logs", "output", "stderr", "diagnostics"],
        hint: diagRun?.name,
        run: () => setLayout(addTabToFocused(layout, diagTab("logs"))),
      });
      items.push({
        id: "pane:nodes",
        group: "Panes",
        label: "Node health in a pane",
        alt: ["nodes", "services", "health", "cpu", "memory", "diagnostics"],
        hint: diagRun?.name,
        run: () => setLayout(addTabToFocused(layout, diagTab("nodes"))),
      });
      const focused = activeTab(layout, layout.focused);
      if (focused) {
        items.push({
          id: "pane:close",
          group: "Panes",
          label: `Close the ${focused.title} pane`,
          // Through the handle for the same reason the restart below is: this
          // called `closeTab` directly and so was the one close path that hung
          // up a busy terminal — an agent mid-turn, a running build — with no
          // confirmation, while the × button, the tab menu and ⌘W all asked.
          // `requestCloseTab`, not `closeActiveTab`: this entry is *labelled*
          // with a tab's title, and "active" is re-read when the entry runs — a
          // pane finishing under `close_on_exit`, or a tab push from another
          // window, would move it between the palette opening and Enter, and
          // close the neighbour under a label naming this one.
          run: () => {
            paneHandleRef.current?.requestCloseTab(focused.id);
          },
        });
      }
      if (focused?.kind === "terminal") {
        items.push({
          id: "pane:restart-terminal",
          group: "Panes",
          label: "Restart this terminal",
          hint: "keeps the scrollback; asks before ending a running process",
          // Through the handle, not `restartTerminal` directly: that is what
          // gives the palette the same confirmation the tab menu has, and — for
          // a config pane that can — makes this resume rather than start a new
          // conversation. Calling the host function here was how the palette
          // ended up being the one restart path that destroyed a session with
          // no warning.
          run: () => {
            paneHandleRef.current?.requestRestartTab(focused.id);
          },
        });
      }
      if (focused?.kind === "browser") {
        items.push({
          id: "pane:reload-browser",
          group: "Panes",
          label: "Reload this page",
          hint: focused.url,
          run: () => reloadBrowser(focused.id),
        });
      }
      items.push({
        id: "pane:veld-links",
        group: "Panes",
        label: "Open the run's URLs in a pane",
        alt: ["urls", "services", "links"],
        run: showBlankBrowser,
      });
    }

    items.push({
      id: "view:mode",
      group: "View",
      label: "Switch to Runs",
      run: () => setMode("runs"),
    });
    items.push({
      id: "view:rail",
      group: "View",
      label: railWide ? "Collapse the worktree rail" : "Expand the worktree rail",
      run: () => setRailWide((v) => !v),
    });
    items.push({
      id: "view:theme",
      group: "View",
      label: "Cycle theme",
      hint: themePref,
      run: onCycleTheme,
    });
    return items;
  };

  // ---- render -------------------------------------------------------------

  /**
   * The end of the top bar — search, keep-awake, focus mode — built once and
   * threaded into **both** modes, the way `overflowMenu` already is.
   *
   * All three used to be IDE-only, on the reasoning that Runs mode's bar had no
   * search icon for them to sit beside. Keep-awake is what made that wrong
   * rather than merely inconsistent: a live share now arms it by itself, and
   * Runs mode is a screen on which sharing is started — so the one mode with no
   * keep-awake control was also a mode where the machine could be held awake
   * with nothing on screen saying so, and nothing to switch it off with. Sharing
   * that cluster is the fix; see `TopBarControls`.
   *
   * Search is handed a mode-aware opener because what the palette finds —
   * worktrees, panes, run actions — only exists in the IDE. Switching first
   * means every palette item behaves exactly as it always has.
   */
  /**
   * One owner for "open the command palette", shared by the top-bar button, ⌘K
   * and Veld Desktop's accelerator.
   *
   * The mode switch is the reason it has to be one: what the palette finds —
   * worktrees, panes, run actions — only exists in the IDE, so opening it over
   * Runs mode lists things whose selection changes nothing visible. Switching
   * first means every palette item behaves exactly as it always has, with no
   * per-item special case. Three call sites applying that rule independently is
   * how two of them end up not applying it.
   */
  const openPalette = () => {
    if (mode !== "ide") setMode("ide");
    setDialog({ kind: "search" });
  };
  openPaletteRef.current = openPalette;

  /**
   * Where the Next button would take you — the one unread event anywhere, or once there is none, the next finished agent already seen.
   *
   * **Across every project, which is the whole point of the control.** Until now a
   * worktree's state was only legible from the worktree itself: the rail glyph
   * needs that project selected, and the project selector's dot says "something
   * elsewhere" without saying what or where. An agent hook is relayed to *every*
   * client whatever it is showing (`ide/channel.ts`), so this window already holds
   * the events — nothing new is fetched here, it was only unreachable.
   *
   * Recomputed on every render rather than memoised: `useInbox()` above already
   * re-renders this component whenever the store changes, which is exactly when
   * this answer can change, and `inbox.next` is two passes over the sessions of the
   * panes this window knows about. A `useMemo` would need the store's mutation as
   * a dependency and it has no version to give one.
   */
  const unreadScope = allProjectWorktreeIds(repos);
  const nextTarget = inbox.next(unreadScope);

  // The Dock icon's badge: the unread events Next walks first, reported to
  // Veld Desktop with the worktrees this window holds, so the shell can combine
  // every window's answer (see `setBadge` in `shell.ts`). Only the worktree inbox
  // is counted — Veld's own news has its own dot on the ⋯ menu, and a badge that
  // lit up for a release note would stop meaning "something of yours needs you".
  // The style is not sent: the shell reads `desktop.dockBadge` itself.
  //
  // Keyed on a JSON string for the reason `desktopShellPrefs` is: this body
  // re-renders on every inbox change and every settings re-read, and only a change
  // in the answer is worth an IPC round trip.
  //
  // `held` is empty from a detached window, matching `channel.holds`: it keeps
  // tabs its origin window still holds the worktree for, and files no relayed
  // agent hooks (`relayInboxEvents`), so letting it claim the worktree would hide
  // every hook-sourced event there. It says `own` instead: what its inbox does
  // hold — its panes' own terminal events — only it can see, so they always count.
  //
  // Not sent until this window's layouts have arrived, or three seconds have
  // passed — whichever is first, so a window with nothing to fetch still reports,
  // and so does one whose fetch is slow (briefly holding nothing, the cost of not
  // waiting forever). After a reload `layouts` starts empty, and a first report
  // saying "I hold nothing" would count other windows' stale copies of what was
  // read here. The shell keeps the previous page's report until then.
  const badgeKey = JSON.stringify({
    unread: inbox.unreadSessions(unreadScope),
    held: chromeless ? [] : Object.keys(layouts).map(Number).sort((a, b) => a - b),
    own: chromeless,
  });
  const [badgeGraceOver, setBadgeGraceOver] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setBadgeGraceOver(true), 3000);
    return () => clearTimeout(timer);
  }, []);
  const badgeReady = badgeGraceOver || Object.keys(layouts).length > 0;
  useEffect(() => {
    if (!badgeReady) return;
    void desktopApp?.setBadge?.(JSON.parse(badgeKey));
  }, [badgeKey, badgeReady]);
  // **Only in the desktop app**, where the chord is unambiguously ours.
  //
  // `isElectron`, not `clientKind()`. The latter is documented a screen up as "a
  // capability, not a platform" — it reports `"browser"` for any shell whose
  // preload predates `focusSelf`, which is the right answer for *can this window
  // be raised* and the wrong one for *is this the desktop app*. Using it here
  // would drop the hint on a shell where the chord works perfectly.
  //
  // Deliberately conservative rather than precise, and the imprecision is worth
  // naming: on macOS only Firefox takes ⌘⇧J (its Browser Console) — Chrome and
  // Edge put the console on ⌘⌥J, so the chord does reach the page there. Off
  // macOS `Ctrl+Shift+J` is the console in Chrome, Edge and Firefox alike. So
  // this suppresses a hint that would in fact work for a mac Chrome user, which
  // is the cheaper mistake: naming a key that opens a devtools panel instead is
  // the expensive one, and per-browser sniffing to recover one hint is not worth
  // a user-agent test. The Shortcuts overview still lists the row, with the
  // "Desktop app" badge saying why — the same under-promise `navigate-worktrees`
  // makes, and `registry.ts`'s own note is the accurate wording.
  const nextHint = isElectron ? shortcutHint("next-attention") : "";
  const topBarControls = (
    <TopBarControls
      settings={settings ?? {}}
      onSetting={(patch) => void saveSettings(patch)}
      onSearch={() => openPalette()}
      next={
        nextTarget && {
          kind: nextTarget.unseen.kind,
          seen: nextTarget.seen === true,
          // The event's own `detail` rather than the row vocabulary's `HEADLINE`:
          // both say what happened, and only `detail` distinguishes an agent that
          // finished from a command that did — which is the difference between
          // "go and answer it" and "go and read it".
          tooltip: `${eventLocation({
            worktreeId: nextTarget.worktreeId,
            sessionId: nextTarget.sessionId,
            worktrees: allWorktrees,
            repos,
            activeRepoRoot: repo?.root ?? activeRepoRoot,
            layouts,
          })} — ${nextTarget.unseen.detail}${nextHint ? ` (${nextHint})` : ""}`,
        }
      }
      onNext={() => goNext()}
    />
  );

  /** One owner for "flip the project column", shared by the top-bar button and
   *  ⌘B — two call sites writing the same setting is how they end up disagreeing
   *  about which way is on. Read through a ref by the key handler, which is
   *  registered once at boot. */
  const toggleProjectColumn = () => {
    void saveSettings({ "ui.showProjectColumn": !showProjectColumnRef.current });
  };
  const showProjectColumnRef = useRef(showProjectColumn);
  showProjectColumnRef.current = showProjectColumn;
  toggleProjectColumnRef.current = toggleProjectColumn;

  /**
   * Show or hide the project column.
   *
   * **In the bar, not only in Settings**, and that placement is the whole reason
   * the column can ship off by default: a surface nobody can find is the same
   * thing as a surface that does not exist. It sits between the mode switch and
   * the project selector because that is where the column it governs is — left
   * of everything, next to the thing it appears beside.
   *
   * `IconStack2`/`IconStack` rather than one glyph in two colours: a single icon
   * reused for both states of a toggle is indistinguishable at 14px, which is the
   * mistake `focus.enabled` shipped once and now avoids with its own pair.
   */
  const projectColumnButton = (
    <Tooltip
      label={
        showProjectColumn ? "Hide the project column (⌘B)" : "Show the project column (⌘B)"
      }
    >
      <ActionIcon
        size="md"
        // **Flat in both states, deliberately.** A filled/green "on" would be the
        // bar's loudest control reporting something the user can see for
        // themselves — the column is either beside them or it is not. `aria-pressed`
        // still carries the state, because a screen reader cannot look.
        variant="default"
        aria-label="Project column"
        aria-pressed={showProjectColumn}
        onClick={toggleProjectColumn}
      >
        {/* `IconStack2` in both states, at the maintainer's pick. The pair-of-glyphs
            rule this repo learned from `IconFocus2` is about a toggle whose two
            states are otherwise *indistinguishable*; here the filled/outline
            variant and `aria-pressed` carry the state, and swapping the glyph as
            well made the button look like two different controls. */}
        <IconStack2 size={14} />
      </ActionIcon>
    </Tooltip>
  );

  /**
   * The project's machine-overridable vars.
   *
   * Deliberately **not** folded into the ⋯ menu beside it. That dialog is
   * veld's own preferences — global, yours, the same whatever you have open.
   * These are values *this project declared* and this machine answers, so they
   * change with the selected worktree and are meaningless without one. The
   * sliders icon rather than a second settings glyph for the same reason: two would
   * read as two ways into one thing.
   *
   * **Disabled, not hidden, when the project asks for nothing.** A control that
   * vanishes teaches nobody it exists; one that is greyed out with a reason does.
   * `machine_vars === 0` is that case — and `null` (an unreadable config) is
   * deliberately *not*, because opening the dialog is how the reader finds out
   * why it cannot be read.
   *
   * The `<span>` is load-bearing: a disabled Mantine control has
   * `pointer-events: none`, so the tooltip explaining *why* it is disabled would
   * never open — the #205 trap, where a disabled button's tooltip is exactly the
   * thing the user needs and exactly the thing they cannot get. The wrapper
   * still receives the hover.
   */
  const configVarsNone = worktree?.machine_vars === 0;
  // Hidden when the project asks for nothing and `ui.hideDisabledActions` is on;
  // otherwise shown, greyed, with the tooltip explaining why. A small badge
  // appears when this machine has answered at least one of the vars.
  const configVarsButton =
    worktree &&
    canRunWorktreeNow(worktree) &&
    !(configVarsNone && hideDisabled) && (
      <Tooltip
        label={
          configVarsNone
            ? `Worktree “${worktreeLabel(worktree)}” doesn’t ask you for any values`
            : `Values for this machine — worktree “${worktreeLabel(worktree)}”`
        }
      >
        {/* The `<span>` is load-bearing even now the button can be hidden: when
            hide-disabled is off and the project asks for nothing, the disabled
            control must still show its *why* — a disabled Mantine control has
            `pointer-events: none`, so the wrapper is what lets the tooltip open
            (the #205 trap). `overridden` classes the badge below. */}
        <span className={`vars-btn${configVarsOverridden ? " overridden" : ""}`}>
          <ActionIcon
            size="md"
            variant="default"
            aria-label="Values for this machine"
            disabled={configVarsNone}
            onClick={() =>
              setDialog({ kind: "config-vars", project: worktree.path })
            }
          >
            <IconAdjustments size={14} />
          </ActionIcon>
          {configVarsOverridden && (
            <span className="vars-badge" aria-hidden="true" />
          )}
        </span>
      </Tooltip>
    );

  /**
   * The bar's overflow menu — the last control in both top bars.
   *
   * Everything here belongs to **Veld** rather than to a project or a run: the
   * theme, what's new, and settings. That split is the point of the restructure —
   * project actions moved into the project menu at the start of the bar, and these
   * three stopped being three separate icons competing with them for the same row.
   *
   * The unread-news dot moved here with the entry it belongs to. It is the only
   * reason this button ever asks for attention, and a menu nobody opens is a
   * channel nobody reads — which is why the dot is on the button and not only on
   * the item inside.
   *
   * Theme is a **submenu with the three states named**, replacing a one-button
   * cycle. A cycle makes you press a control up to three times to reach a value it
   * never showed you, and "system" in particular is impossible to *ask* for — you
   * arrive at it. This dropdown has no `max-height`, which is what lets that
   * submenu position itself; see `ProjectMenu` for the failure that rule comes from.
   */
  // No unread dot while the start screen is up. Zero projects means the whole window
  // is one instruction — "import something" — and a second thing on the bar asking to
  // be clicked is the only competition it has. The news keeps; the menu still carries
  // it the moment there is a project. (This gate lived on `TopBar`'s own `unreadNews`
  // before the bar was restructured, and moved here with the dot.)
  const unreadNews = repos.length === 0 ? 0 : promotions.unread;

  /** What, if anything, to say about veld's own database. See `dbhealth/model`. */
  const dbNotice = useMemo(() => noticeFor(dbHealth), [dbHealth]);

  // The OS-level half of the banner, so a fault that starts while the window is
  // in the background is not discovered tomorrow.
  //
  // **Claimed daemon-side before it is shown**, which is what keeps several open
  // windows to one banner between them: the daemon stops offering `notify` once
  // any client has claimed that id, and re-offers it only after its own cooldown.
  // The claim is deliberately made *before* `showSystemNotification` — a
  // notification the OS silently refuses (Do Not Disturb, no permission) must not
  // leave the id unclaimed for the next poll to try again five seconds later.
  const notifyId = dbNotice.notify?.id ?? null;
  useEffect(() => {
    const pending = dbNotice.notify;
    if (!pending) return;
    let cancelled = false;
    void (async () => {
      let claimed = true;
      try {
        // The daemon settles the race between windows under a lock and answers
        // whether *this* one won. Honour it: showing the banner regardless is
        // what made "one notification between all your windows" a claim the
        // code did not keep.
        claimed = (await api.markDbHealthNotified(pending.id)).claimed;
      } catch {
        // Failing to reach the daemon is not a reason to stay quiet — the daemon
        // fails open here too, for the same reason: the conditions that produce
        // these faults are the conditions that stop writes landing.
      }
      if (cancelled || !claimed) return;
      showSystemNotification({ title: pending.title, body: pending.body });
    })();
    return () => {
      cancelled = true;
    };
    // Keyed on the id, not the object: the payload is rebuilt every poll and
    // depending on it would re-fire this every five seconds.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [notifyId]);
  const overflowMenu = (
    <Menu position="bottom-end" width={220}>
      <Menu.Target>
        <ActionIcon
          size="md"
          variant="default"
          className="project-actions"
          aria-label={unreadNews > 0 ? `More – ${unreadNews} unread` : "More"}
          title={unreadNews > 0 ? `More – ${unreadNews} unread` : "More"}
        >
          <IconDots size={14} />
          {unreadNews > 0 && <span className="project-actions-dot" aria-hidden="true" />}
        </ActionIcon>
      </Menu.Target>
      <Menu.Dropdown>
        <Menu.Sub>
          <Menu.Sub.Target>
            <Menu.Sub.Item
              leftSection={
                themePref === "auto" ? (
                  <IconDeviceDesktop size={14} />
                ) : themePref === "light" ? (
                  <IconSun size={14} />
                ) : (
                  <IconMoon size={14} />
                )
              }
            >
              <span className="project-menu-row">
                <span className="project-menu-name">Theme</span>
                <span className="project-menu-away">
                  {themePref === "auto" ? `system (${theme})` : themePref}
                </span>
              </span>
            </Menu.Sub.Item>
          </Menu.Sub.Target>
          <Menu.Sub.Dropdown>
            {THEME_CHOICES.map((choice) => (
              <Menu.Item
                key={choice.value}
                leftSection={<choice.icon size={14} />}
                // The chosen one is marked rather than disabled: a disabled row in a
                // list of three reads as unavailable, not as current.
                rightSection={themePref === choice.value ? <IconCheck size={13} /> : undefined}
                onClick={() => onSetTheme(choice.value)}
              >
                {choice.label}
              </Menu.Item>
            ))}
          </Menu.Sub.Dropdown>
        </Menu.Sub>
        {promotions.any && (
          <Menu.Item
            leftSection={<IconSparkles size={14} />}
            rightSection={
              unreadNews > 0 ? (
                <Badge size="xs" circle variant="filled">
                  {unreadNews}
                </Badge>
              ) : undefined
            }
            onClick={promotions.browse}
          >
            What's new…
          </Menu.Item>
        )}
        <Menu.Item
          leftSection={<IconKeyboard size={14} />}
          onClick={() => setDialog({ kind: "shortcuts" })}
        >
          Shortcuts…
        </Menu.Item>
        <Menu.Divider />
        <Menu.Item
          leftSection={<IconSettings size={14} />}
          onClick={() => setDialog({ kind: "settings" })}
        >
          Settings
        </Menu.Item>
      </Menu.Dropdown>
    </Menu>
  );

  /**
   * Settings, as an element rather than inline in the dialog list.
   *
   * Both modes render it. Runs mode returns early below — before the dialog list —
   * so an inline `dialog.kind === "settings"` there was unreachable: the ⋯ menu and
   * ⌘, both set the state and nothing appeared. Every other dialog in the list
   * belongs to worktree mode's own surfaces; this is the one that is reachable from
   * both, so this is the one that has to be hoisted.
   */
  /** Hoisted like `settingsDialog`: a Claude session can start in either mode. */
  const claudeModOfferDialog = dialog.kind === "claude-mod-offer" && (
    <ClaudeModOfferDialog
      onClose={() => {
        void api.markPromotions([CLAUDE_MOD_OFFER_ID], "dismissed").catch(() => {});
        closeDialog();
      }}
      onKeep={() => {
        void api.markPromotions([CLAUDE_MOD_OFFER_ID], "read").catch(() => {});
        closeDialog();
      }}
      onSwitch={async () => {
        await saveSettings({ "terminal.claudeIntegration": "mod" });
        void api.markPromotions([CLAUDE_MOD_OFFER_ID], "read").catch(() => {});
        closeDialog();
      }}
    />
  );

  const settingsDialog = dialog.kind === "settings" && (
    <SettingsDialog
      settings={settings}
      saving={savingSettings}
      error={settingsError}
      onSave={saveSettings}
      onClose={closeDialog}
    />
  );

  /**
   * The two batch dialogs on a rail section.
   *
   * Their contents are read from live state here, not captured when the menu
   * opened — see `sectionMembers`. Rendered from a `const` for readability
   * rather than for hoisting: both are reachable only from the rail, which runs
   * mode does not show.
   */
  const moveLaneWorktreesDialog = dialog.kind === "move-lane-worktrees" && (
    <MoveLaneWorktreesDialog
      from={sectionLabel(dialog.lane)}
      worktrees={sectionMembers(dialog.lane).map((w) => ({
        id: w.id,
        label: worktreeLabel(w),
      }))}
      targets={bulkMoveTargets(lanes, dialog.lane)}
      taken={lanes.map((l) => l.name)}
      onClose={closeDialog}
      onMove={async (target: BatchMoveTarget) => {
        await runBatch(async () => {
          // Create-then-move is one gesture, the same way `new-lane` finishes the
          // move it was opened from. The create is NOT caught here: a name the
          // daemon refuses (a collision another window just made) has to keep the
          // dialog open with the reason on the field, and `useSubmit` is what does
          // that — swallowing it would move nothing and close as if it had worked.
          if ("newLane" in target) {
            // Throws rather than returns: `useSubmit` only clears `busy` on a
            // throw, so a silent return here left the dialog spinning with its
            // own close guard holding the scrim and ✕ shut. Reachable — another
            // window removing the project, or this window being handed a
            // different one while the dialog is open.
            if (!repo) throw new Error("no project is selected any more");
            await api.createLane(repo.root, target.newLane);
            const { moved, failed } = await moveAllInSection(
              dialog.lane,
              target.newLane,
            );
            // The group exists either way, so say so when nothing followed it in
            // — the section can empty between the click and the loop, and a
            // silent close would leave an unexplained empty group in the rail.
            //
            // Not when the moves *failed*, though: `moveAllInSection` swallows
            // per-row errors, so `moved === 0` covers both "there was nothing
            // left" and "every single one was refused" — and reporting a success
            // straight after its own `Could not move N worktrees` toast is worse
            // than saying nothing.
            if (moved === 0 && failed === 0) {
              notifyDone(`Created the group "${target.newLane}"`);
            }
          } else {
            await moveAllInSection(dialog.lane, target.lane);
          }
        });
        closeDialog();
      }}
    />
  );
  const trashLaneWorktreesDialog = dialog.kind === "trash-lane-worktrees" && (
    <TrashLaneWorktreesDialog
      from={sectionLabel(dialog.lane)}
      worktrees={bulkTrashable(sectionMembers(dialog.lane)).map((w) => ({
        id: w.id,
        label: worktreeLabel(w),
      }))}
      /* Only ever true for a lane the main checkout was filed into — the
         ungrouped section never holds it (it has a pinned section of its own). */
      mainExcluded={sectionMembers(dialog.lane).some((w) => w.is_main)}
      onStatus={(id) => api.worktreeGitStatus(id)}
      onClose={closeDialog}
      onTrash={async () => {
        await runBatch(() => trashAllInSection(dialog.lane));
        closeDialog();
      }}
    />
  );

  /** Hoisted for the same reason as `settingsDialog` — reachable from the ⋯
   *  menu in both view modes, so it has to render before runs mode's early
   *  return. */
  const shortcutsDialog = dialog.kind === "shortcuts" && (
    <ShortcutsDialog onClose={closeDialog} />
  );

  /**
   * Hoisted for the same reason as `settingsDialog`, with a sharper version of
   * it: this one can open *itself*. Runs mode returns early before the dialog
   * list, so a promotion that came up while the user was over there would set
   * the state, render nothing, and never be marked — leaving a panel
   * permanently "open" that they can neither see nor dismiss.
   */
  const whatsNewDialog = promotions.open && (
    <WhatsNewDialog
      cards={promotions.open.cards}
      automatic={promotions.open.automatic}
      projectName={promotions.projectName}
      onRead={promotions.markRead}
      onDismiss={promotions.dismiss}
    />
  );

  /**
   * Hoisted for the same reason as `settingsDialog`: a start can be held back
   * from either mode, so the dialog that unblocks it has to render in both.
   */
  const configVarsDialog = dialog.kind === "config-vars" && (
    <ConfigVarsDialog
      opened
      project={dialog.project}
      onRetry={dialog.retry}
      // Closing re-reads whether any var is now overridden — the dialog is the
      // only surface that changes that, so it is the only moment worth the read.
      onClose={() => {
        closeDialog();
        setVarsTick((n) => n + 1);
      }}
    />
  );

  /** Fetch + fast-forward the main checkout, then re-read the repo so the
   *  staleness badge clears in the same breath. Shared by the direct click
   *  and the dirty-confirm dialog's "revert, then update" button. */
  const doUpdateMain = async () => {
    if (!repo) return;
    setUpdatingMain(true);
    try {
      await api.updateMain(repo.root);
      await refresh();
    } catch (e) {
      notifyError("Could not update main", e);
      await refresh();
    } finally {
      setUpdatingMain(false);
    }
  };

  /**
   * The one-click "update main". Mirrors the trash flow: check the repo
   * root's dirty state up front (same `git status` the daemon's own refusal
   * would otherwise surface a moment later as a bare toast) and, if dirty,
   * turn it into a choice — revert first, or cancel — instead of failing
   * blind. A clean tree skips straight to the fast-forward as before.
   */
  const updateMain = async () => {
    if (!repo || updatingMain) return;
    const main = worktrees.find((w) => w.is_main);
    if (main) {
      try {
        const status = await api.worktreeGitStatus(main.id);
        if (status.dirty) {
          setDialog({ kind: "update-main-dirty", root: repo.root, status });
          return;
        }
      } catch {
        // Status unavailable (git error, checkout gone): fall through and let
        // the daemon's own dirty check surface the refusal, as before.
      }
    }
    await doUpdateMain();
  };

  // ---- keyboard shortcuts: refs for the [] keydown effect above -----------
  //
  // Everything the effect declares near the top of this component and calls
  // through by name is mirrored into a ref here, the same idiom `layoutsRef`
  // and `worktreeRef` use. **Declared above both of this component's early
  // returns (`mode === "runs"`, `chromeless`) on purpose** — a hook has to run
  // on every render regardless of which branch that render takes, and a
  // `useRef` reached only on the "ide, not chromeless" path is exactly the
  // conditional-hook shape that corrupts every hook after it. The assignments
  // right below each one are plain statements, not hooks, and running only on
  // that one path would just mean these shortcuts see a stale value while the
  // window is chromeless or in Runs view — which does not happen today because
  // this sits before both branches, but would be the failure mode of moving it
  // back down without moving the branches too.
  // **The raw rows, not `lanes`.** `railGroups` needs the bucket's stored
  // position, and `realLanes` is exactly the list that has had it removed — so a
  // ref holding the filtered list makes `railOrder` re-synthesise the bucket at
  // the front and `stepWorktree` walk an order the rail is not drawing. That is
  // the contract `stepWorktree`'s own doc claims to keep, and it broke the moment
  // the bucket was dragged anywhere.
  const laneRowsRef = useRef(laneRows);
  laneRowsRef.current = laneRows;
  const selectWorktreeRef = useRef(selectWorktree);
  selectWorktreeRef.current = selectWorktree;
  const runsRef = useRef(runs);
  runsRef.current = runs;
  const setSelectedRunNameRef = useRef(setSelectedRunName);
  setSelectedRunNameRef.current = setSelectedRunName;
  const boundRunRef = useRef(run);
  boundRunRef.current = run;
  const runningRef = useRef(false);
  runningRef.current = !!run?.live && status !== "stopped";
  // Mirrors `TopBar`'s own `starting`/`pending`/`canStart` exactly (App.tsx's
  // `TopBar` component, the ▶/■/⟳ buttons) so the keyboard equivalents below
  // are gated on the same conditions those buttons disable on — a keyboard
  // start/stop/restart must not fire where the click it stands in for
  // wouldn't have.
  const pendingActionRef = useRef(pendingForRun(worktree, run?.name));
  pendingActionRef.current = pendingForRun(worktree, run?.name);
  const startingRef = useRef(false);
  startingRef.current = spinnerAction(pendingActionRef.current, run) === "start";
  const canStartRef = useRef(false);
  canStartRef.current = worktree ? canStartWorktree(worktree) : false;
  const canRunWorktreeNowRef = useRef(canRunWorktreeNow);
  canRunWorktreeNowRef.current = canRunWorktreeNow;
  const startOrOpenPickerRef = useRef(startOrOpenPicker);
  startOrOpenPickerRef.current = startOrOpenPicker;
  const stopWorktreeRef = useRef(stopWorktree);
  stopWorktreeRef.current = stopWorktree;
  const restartWorktreeRef = useRef(restartWorktree);
  restartWorktreeRef.current = restartWorktree;
  const modeRef = useRef(mode);
  modeRef.current = mode;
  const setModeRef = useRef(setMode);
  setModeRef.current = setMode;
  const saveSettingsRef = useRef(saveSettings);
  saveSettingsRef.current = saveSettings;
  const updateMainRef = useRef(updateMain);
  updateMainRef.current = updateMain;

  /** Move the rail's selection up or down, in the order it renders — the
   *  flattened `railGroups`, not raw `worktrees` — wrapping at both ends:
   *  past the last worktree goes to the first and vice versa, rather than
   *  stopping dead at either end of the rail.
   *
   *  Every section's order is the daemon's `WT_ORDER` except the trash, which
   *  `railGroups` sorts newest-binned first; stepping matches what the rail
   *  draws, which is the contract this reads by. It steps onto rows the rail is
   *  not currently drawing — a folded section's, and a trashed one behind the
   *  `+N` — which is long-standing and unchanged here. */
  function stepWorktree(delta: number) {
    const wt = worktreeRef.current;
    if (!wt) return;
    // Discovered rows are skipped: selecting one is what adopting it unlocks.
    const order = railGroups(worktreesRef.current, laneRowsRef.current)
      .filter((g) => g.key !== DISCOVERED_LANE)
      .flatMap((g) => g.worktrees);
    const idx = order.findIndex((w) => w.id === wt.id);
    const next = order[nextIndex(idx, delta, order.length)];
    if (next) void selectWorktreeRef.current(next);
  }

  /**
   * Focus the next (`delta: 1`) or previous (`delta: -1`) tab of the selected
   * worktree, across every window showing it, wrapping at both ends.
   *
   * **The shell owns the order, this side owns the activation.** The Electron
   * main process is the only place that can see every window, so it assembles
   * the list (`veld:window:cycle-tab`) and, when the answer is in a *different*
   * window, raises that window and tells its renderer to activate its own tab.
   * All this function ever does is `selectTab` in the pane area it has — the
   * same call a click makes — whether that was asked for locally or pushed from
   * the shell (see `onActivateTab` below, which lands in the same place).
   *
   * #315 put the ordering here instead, in a renderer-side registry of the
   * detached windows this one happened to open. That registry could not learn a
   * window had closed (so it pruned on a failed `focus`), could not see a window
   * it had not opened, and had nowhere to record "the cycle is parked on a
   * window whose tabs I cannot read" — which needed an anchor ref that went
   * stale and ping-ponged. None of those questions exist for the process that
   * owns the windows.
   *
   * **No shell, a shell too old to have the channel, or a shell with no answer:**
   * fall back to this window's own tabs. That is also exactly right in a plain
   * browser tab, where there is one window by definition. The one answer never
   * second-guessed is `focused` — the shell has already raised another window,
   * and stepping locally on top of that would fight it.
   */
  const cyclingRef = useRef(false);
  async function stepTab(delta: 1 | -1) {
    // **The granted claim, not the selection** — the same id the tab-strip push
    // reports and `showsWorktree` registers, because the shell now checks a
    // cycle request against that map. They are equal in the steady state, but
    // the selection is restored from `?wt=`/storage while the claim is still
    // waiting out other clients' yields (see the layout-fetch effect's own
    // comment, which states the rule), so keying this on the selection made the
    // chord refuse its own window's request for the length of that wait. A
    // detached window never claims and the shell reads its fixed
    // `record.worktreeId` instead, so there the selection is the answer.
    const wtId = chromeless ? (worktreeRef.current?.id ?? null) : shownRef.current;
    if (wtId === null || wtId === undefined) return;
    const layout = layoutsRef.current[wtId];
    if (!layout) return;
    // **One press at a time.** `layoutsRef` is assigned during render, so it
    // does not reflect a `selectTab` until React has committed it — and this
    // function awaits an IPC in between. A second press landing inside that
    // window would read the *pre-press* active tab and compute the same
    // destination again, so a held key would stall on one pair of tabs instead
    // of advancing. Ordinary key repeat (~33 ms) is far slower than the round
    // trip, so this only bites when the main process is busy; dropping a step
    // there is much better than appearing not to move, which is precisely the
    // "learn to distrust it" failure this feature was pulled for once.
    if (cyclingRef.current) return;
    const activeId = layout.docks[layout.focused].activeId;
    const local = () => {
      const order = allTabs(layout).map((t) => t.id);
      if (order.length === 0) return;
      const at = activeId ? order.indexOf(activeId) : -1;
      paneHandleRef.current?.selectTab(order[nextIndex(at, delta, order.length)]);
    };
    if (!desktopWindow?.cycleTab) {
      local();
      return;
    }
    cyclingRef.current = true;
    try {
      // `activeId` travels with the call rather than being read from the last
      // `veld:window:tabs` push: those are separate IPCs, so a chord pressed in
      // the same frame as a tab change would be answered from the old position.
      const result = await desktopWindow
        .cycleTab({ worktreeId: wtId, delta, activeId })
        .catch(() => null);
      if (result?.focused) return;
      if (result?.tabId) paneHandleRef.current?.selectTab(result.tabId);
      // `null` — the shell had nothing to step to, which means no window has
      // reported tabs for this worktree yet (a push that failed, or a chord
      // pressed in the frame before the first one landed). This window's own
      // tabs are a strictly better answer than doing nothing, and cannot fight
      // the shell: nothing was raised.
      else local();
    } finally {
      cyclingRef.current = false;
    }
  }

  /** Step the run selector to the next entry — "select preset" from the
   *  keyboard. Live runs only, the same default the selector itself opens
   *  with before "show ended" is clicked. Forward only: the one caller
   *  (⌘⇧O) has no reverse chord, so a `delta` parameter would be dead. */
  function stepPreset() {
    const list = sortRunsForDisplay(
      selectorRuns(runsRef.current, selectedRunRef.current || undefined, false).runs,
    );
    if (list.length === 0) return;
    const idx = list.findIndex((r) => r.name === selectedRunRef.current);
    setSelectedRunNameRef.current(list[nextIndex(idx, 1, list.length)].name);
  }

  if (mode === "runs") {
    return (
      <div className="frame">
        <RunsMode
          modeSwitch={modeSwitch}
          controls={topBarControls}
          overflowMenu={overflowMenu}
          historyDays={historyDays}
          logsTz={logsTz}
        />
        {settingsDialog}
        {claudeModOfferDialog}
        {configVarsDialog}
        {whatsNewDialog}
        {shortcutsDialog}
      </div>
    );
  }

  /**
   * The top-level Sharing surface (#152: one surface, not a relay-details dump).
   *
   * A **modal**, not the popover this started as. The popover was 430px of wrapping
   * buttons: a share of three services put six identically-shaped controls in a bag
   * and the QR had nowhere to go but underneath everything. The panel's content is a
   * table — controls, then a row per service — and a table needs width. Being a
   * modal also means `overlayGuard` hides the embedded browser panes while it is
   * open, which the popover only got by being portalled.
   */
  const shareEmptyHint = !worktree
    ? "Select a worktree."
    : !worktree.has_veld_config
      ? "This worktree has no veld.json, so it has no run to share."
      : !diagRun
        ? "Start the run to share it."
        : "This run has nothing shared yet.";
  // Shown while the worktree *could* run something, and also whenever a share is
  // live: a repo whose directory has gone missing still has a share to stop, and
  // gating on startability was the one path that hid the only control that ends it.
  // Disabled when there is nothing to share (no live run to share, and no share
  // to stop) — the panel would otherwise offer to share a run that is not running.
  const shareDisabled = !sharingActive && diagRun?.status !== "running";
  const sharingSurface =
    worktree &&
    (canRunWorktreeNow(worktree) || sharingActive) &&
    // Same hide-vs-disable rule as the other inapplicable actions: hidden when
    // `ui.hideDisabledActions` is on, shown greyed (with the reason in its
    // tooltip) when off.
    !(shareDisabled && hideDisabled) ? (
      <Tooltip
        label={
          sharingActive
            ? "This run is shared right now — open for links, QR codes and connections"
            : shareDisabled
              ? "Start the run to share it"
              : "Share this run privately with a peer, or publish it to the web"
        }
      >
        {/* The wrapper lets the tooltip open while the button is disabled — the
            #205 trap: a disabled ActionIcon has `pointer-events: none`, and the
            *why* is exactly what a greyed share button needs. */}
        <span className="bar-hover-slot">
          <ActionIcon
            size="md"
            /* One action, two readings: outline `IconShare` when nothing is
               shared, filled green `IconBuildingBroadcastTower` when it is —
               "on air" is what the icon says, and colour plus fill carry it
               without a word widening the bar. */
            variant={sharingActive ? "filled" : "default"}
            color={sharingActive ? "green" : undefined}
            disabled={shareDisabled}
            aria-label={
              sharingActive
                ? "Sharing live — open the sharing panel"
                : "Share this run"
            }
            onClick={() => setDialog({ kind: "sharing" })}
          >
            {sharingActive ? <IconBuildingBroadcastTower size={14} /> : <IconShare size={14} />}
          </ActionIcon>
        </span>
      </Tooltip>
    ) : null;

  const sharingDialog = dialog.kind === "sharing" && (
    <Modal title="Sharing" onClose={closeDialog}>
      <RunSharePanel
        run={diagRef}
        runId={diagRun?.run_id ?? null}
        running={diagRun?.status === "running"}
        shares={shares?.shares ?? []}
        unknown={shares === null || sharesStale}
        otherRuns={otherRunShares}
        emptyHint={shareEmptyHint}
        onChanged={() => void refresh()}
      />
    </Modal>
  );

  /**
   * A detached window: the dock and nothing else.
   *
   * Same component, same data, no chrome — a rail and a worktree switcher in a
   * window holding one terminal would be the app's furniture around a single
   * pane. The selection still comes from `?repo=&wt=` (the shell puts the origin
   * window's there when it opens this one), so everything below the top bar
   * resolves exactly as it does in a full window.
   */
  if (chromeless) {
    return (
      <div className="frame chromeless">
        {worktree && layout && (
          <PaneArea
            handleRef={paneHandleRef}
            onMounted={setPaneMounted}
            layout={layout}
            onLayout={setLayout}
            worktreeId={worktree.id}
            repoRoot={worktree.repo_root}
            serviceUrls={urls}
            quicklinks={worktree.ide.quicklinks}
            files={viewableFiles}
            filesLoading={viewableFilesLoading}
            filesServing={viewableFilesServing}
            filesRoot={viewableFilesRoot}
            watchFilesByDefault={watchFilesByDefault}
            wrapLines={wrapFileLines}
            onWrapLines={(wrap) =>
              void saveSettingsRef.current({ "files.wrapLines": wrap }).catch((e) =>
                notifyError("Save the line-wrap setting", e),
              )
            }
            showDeletions={showFileDeletions}
            onShowDeletions={(show) =>
              void saveSettingsRef.current({ "files.showDeletions": show }).catch((e) =>
                notifyError("Save the show-deletions setting", e),
              )
            }
            splitDiff={splitFileDiff}
            onSplitDiff={(split) =>
              void saveSettingsRef.current({ "files.splitDiff": split }).catch((e) =>
                notifyError("Save the side-by-side setting", e),
              )
            }
            panes={worktree.ide.panes}
            paneSessions={paneSessions}
            urlsEmptyHint={
              worktree.has_veld_config
                ? "Start the run and its services appear here."
                : "This worktree has no veld.json, so there is nothing to run."
            }
            sessions={sessions}
            sessionRegistry={sessionRegistry}
            newSessionName={newSessionName}
            onAddSession={canAdd ? addSessionFor : undefined}
            onRenameSession={renameSessionTo}
            onRemoveSession={removeSessionFrom}
            retiredSessions={retired}
            onClearSession={clearOneSession}
            onClearAllSessions={clearAllSessions}
            quickSwitches={quickSwitches}
            showWorking={activity.showWorking}
            runCtx={runCtx}
            searchUrl={searchTemplate}
          />
        )}
      </div>
    );
  }

  return (
    <div className="frame">
      <TopBar
        modeSwitch={modeSwitch}
        repos={repos}
        repo={repo}
        worktree={barWorktree}
        gitStatus={repo?.git ?? null}
        updateMain={updateMain}
        updatingMain={updatingMain}
        startConfig={
          barWorktree && canRunWorktreeNow(barWorktree) ? (
            <StartConfig
              worktree={barWorktree}
              value={storedStart}
              opened={startConfigOpen}
              onOpen={() => setStartConfigOpen(true)}
              onClose={() => {
                setStartConfigOpen(false);
                startAfterDone.current = false;
              }}
              onChange={(sel) => setStartRaw(JSON.stringify(sel))}
              onDone={() => {
                setStartConfigOpen(false);
                const shouldStart = startAfterDone.current;
                startAfterDone.current = false;
                if (shouldStart && barWorktree) startWorktree(barWorktree);
              }}
            />
          ) : null
        }
        canStart={barWorktree ? canStartWorktree(barWorktree) : false}
        // A bound run that has ended is not "running": ■ would have nothing to
        // stop, and ▶ starts that same environment again (`startRunName`).
        running={!!run?.live && status !== "stopped"}
        pending={pendingForRun(barWorktree, run?.name)}
        spinner={spinnerAction(pendingForRun(barWorktree, run?.name), run)}
        run={run}
        runSelect={
          barWorktree && canRunWorktreeNow(barWorktree) ? (
            <RunSelect
              // Remounts per barWorktree, which is what actually enforces the
              // "reveal ended runs for this opening only" rule: React reconciles
              // this element by position, so without a key the component keeps its
              // `showEnded` state across menu closes *and* barWorktree switches, and
              // one click leaked the reveal to every later barWorktree in the window.
              key={barWorktree.path}
              runs={runs}
              selected={run}
              missing={pick.missing}
              // Keyed on the *chosen* name, which is the one that may not exist
              // yet — `run` is the fallback, and its marker says nothing about the
              // start this window just fired.
              pending={pendingForRun(barWorktree, selectedRunName || run?.name)}
              siblingStatus={siblingStatus}
              // Straight through, `null` included: `null` means the config could
              // not be read, which `startOriginLabel` renders as "cannot compare"
              // rather than as "the preset was deleted".
              presets={barWorktree.presets}
              startName={anotherNameFor(barWorktree)}
              startLabel={startSelectionLabel(effectiveStart, barWorktree)}
              canStartAnother={canStartAnother(barWorktree)}
              onStartAnother={() =>
                startWorktree(barWorktree, anotherNameFor(barWorktree))
              }
              onSelect={setSelectedRunName}
              // Disabled when the selector has nothing to offer: fewer than two
              // runs *and* no other run to start. A single **running** run still
              // stays enabled when `canStartAnother` — a coding agent's run under
              // a non-auto name is exactly that case — so "start another run"
              // (the auto/alias name) stays reachable from the menu.
              disabled={runs.length < 2 && !canStartAnother(barWorktree)}
            />
          ) : null
        }
        runSelectDisabled={
          !barWorktree ||
          !canRunWorktreeNow(barWorktree) ||
          (runs.length < 2 && !canStartAnother(barWorktree))
        }
        urls={urls}
        sharing={sharingSurface}
        onShowBlankBrowser={layout && showBlankBrowser}
        extensions={barWorktree?.ide.extensions ?? []}
        onOpenInPane={layout ? openUrlInPane : undefined}
        showWorking={activity.showWorking}
        elsewhere={elsewhere}
        canOpenWindow={canOpenSecondView}
        secondViewLabel={secondViewLabel}
        projectColumnButton={projectColumnButton}
        onSelectRepo={switchToProject}
        onOpenProjectWindow={(root) => void openProjectWindow(root)}
        onImport={() => setDialog({ kind: "import" })}
        onRemoveRepo={(r) => setDialog({ kind: "remove-repo", repo: r })}
        onMoveProject={reorderProjectsTo}
        // The bound run, named explicitly: the top bar is the run-level surface,
        // and ■ here must end the run whose name the selector is showing — never
        // whichever one `activeRun` would have picked.
        onStart={() => barWorktree && startOrOpenPicker(barWorktree)}
        onStop={() => barWorktree && stopWorktree(barWorktree, run)}
        onRestart={() => barWorktree && restartWorktree(barWorktree, run)}
        controls={topBarControls}
        overflowMenu={overflowMenu}
        configVarsButton={configVarsButton}
        nodeActions={nodeActionsButton}
        hideDisabled={hideDisabled}
        dbMarker={dbNotice.marker}
        onOpenDbHealth={() => setDialog({ kind: "db-health" })}
      />

      {/* Veld's own state, above the repo-level notices: if the database is
          damaged, everything below it is reporting from a file that cannot be
          trusted. Not dismissible — the condition is continuous, and a warning
          that can be waved away is how this went unnoticed for 17 hours the
          first time. */}
      <DbHealthBanner
        notice={dbNotice}
        onDetails={() => setDialog({ kind: "db-health" })}
        onRestore={
          dbNotice.canRestore ? () => setDialog({ kind: "db-health" }) : undefined
        }
      />
      {offline && (
        <div
          style={{
            padding: "6px 14px",
            background: "var(--warn-bg)",
            color: "var(--warn)",
            fontSize: 12,
            flex: "none",
          }}
        >
          Can&apos;t reach the veld daemon — is it running? Retrying…
        </div>
      )}
      {/* The daemon is reachable over HTTP but its control socket is not, which
          is a state the page can otherwise only report to the devtools console.
          Suppressed while `offline` is up: a daemon that is not there explains
          both, and two banners about one outage is worse than either. */}
      {channelDown && !offline && (
        <div
          style={{
            padding: "6px 14px",
            background: "var(--warn-bg)",
            color: "var(--warn)",
            fontSize: 12,
            flex: "none",
          }}
        >
          Not connected to Veld&apos;s worktree channel — opening a worktree and
          attaching a terminal will not work until it is back. Retrying…
        </div>
      )}
      {/* Join requests are a prompt, so they go where they are visible without
          opening anything — someone is sitting on the other end waiting for an
          answer, and a badge on a popover is not that. Every share's requests,
          not the selected worktree's, each naming the run it is for. */}
      {pendingJoins.length > 0 && (
        <div className="join-banner">
          {pendingJoins.map((p) => (
            <JoinRequestRow
              key={p.id}
              pending={p}
              runLabel={runOfShare(shares?.shares ?? [], p.share_id)}
              onChanged={() => void refresh()}
            />
          ))}
        </div>
      )}

      {repoList === null ? (
        // First load: don't flash the empty-state CTA before data arrives.
        <div className="center-page">
          <Loader size="sm" aria-label="Loading" />
        </div>
      ) : repos.length === 0 ? (
        <StartScreen onImport={() => setDialog({ kind: "import" })} />
      ) : (
        <div className="workspace">
          {showProjectColumn && (
            <ProjectColumn
              repos={repos}
              activeRoot={repo?.root ?? null}
              showWorking={activity.showWorking}
              elsewhere={elsewhere}
              onSelect={switchToProject}
              onReorder={reorderProjectsTo}
              onMenu={(e, r) => projectMenu(r)(e)}
              onImport={() => setDialog({ kind: "import" })}
            />
          )}
          <Rail
            worktrees={worktrees}
            creating={repo ? creating.filter((c) => c.repoRoot === repo.root) : []}
            openCreate={openCreating?.key ?? null}
            onOpenCreate={setOpenCreate}
            lanes={laneRows}
            // While a create's row is open, it is the selected one, not the
            // worktree behind it.
            active={openCreating ? null : worktree}
            envs={envs}
            settings={settings}
            wide={railWide}
            width={railW}
            canRun={canRunWorktreeNow}
            pendingFor={pendingFor}
            elsewhere={elsewhere}
            onToggle={() => setRailWide((v) => !v)}
            onWidth={(w) => setRailWidthRaw(String(w))}
            onSelect={(w) => void selectWorktree(w)}
            onAdd={(lane) => setDialog({ kind: "new-worktree", lane })}
            onMenu={(e, w) => worktreeMenu(w)(e)}
            onStop={stopWorktree}
            onDiagnose={diagnoseWorktree}
            onOpenInPane={layout ? openUrlInPane : undefined}
            showWorking={activity.showWorking}
            onAddLane={() => setDialog({ kind: "new-lane" })}
            onLaneMenu={(e, lane) => laneMenu(lane)(e)}
            onMove={moveWorktreeTo}
            onMoveLane={(lane, onto) => void moveLaneTo(lane, onto)}
            onRestore={restoreWorktree}
            onAdopt={(w) => void adoptWorktree(w)}
            onEmptyTrash={emptyTrash}
            onTrashDrop={trashWorktree}
            deleting={deletingIds}
            folded={foldedSections.folded}
            onFold={foldedSections.toggle}
          />
          {/* **Beside the rail, never instead of it.** This used to replace the
              whole workspace, which took away the one control that resolves the
              state it is reporting: the rail is where another worktree is
              picked, where a "＋" per lane creates one, and where the rows this
              window cannot have are visibly marked as belonging to somebody. A
              window with one worktree in the repo therefore lost its rail on
              open and got it back only by ⌘K.

              **`claimBlocked` still outranks the panes**, which is the ordering
              the old branch had by construction and this one has to keep on
              purpose. `layout` is `layouts[worktree.id]`, and a worktree this
              window was refused can still have an entry there — it held that
              worktree until a moment ago. Rendering the panes then attaches to
              PTY sessions another client is driving, and an attach *takes a
              session over*: the exact failure the arbitration exists to
              prevent. */}
          {openCreating ? (
            // A row being created, opened: what it is doing, until it is the
            // worktree. Ahead of `claimBlocked` — it holds no claim and
            // attaches to nothing, so there is nothing for that to guard.
            <CreatingView
              key={openCreating.key}
              entry={openCreating}
              mark={
                <WorktreeMark
                  settings={settings}
                  worktree={{ emoji: openCreating.emoji, marker_color: openCreating.markerColor }}
                />
              }
            />
          ) : claimBlocked ? (
            // Every worktree is on screen in another client. Saying so beats the
            // alternative above — rendering a set of panes that belongs to
            // another window, and taking its shells on the way.
            <div className="center-page">
              <p>Every worktree is already open somewhere else.</p>
              <Button
                size="md"
                variant="default"
                onClick={() => setDialog({ kind: "new-worktree", lane: "" })}
              >
                Create a worktree
              </Button>
            </div>
          ) : worktree && layout ? (
            <PaneArea
              handleRef={paneHandleRef}
              onMounted={setPaneMounted}
              layout={layout}
              onLayout={setLayout}
              worktreeId={worktree.id}
              repoRoot={worktree.repo_root}
              serviceUrls={urls}
              quicklinks={worktree.ide.quicklinks}
              files={viewableFiles}
              filesLoading={viewableFilesLoading}
              filesServing={viewableFilesServing}
              filesRoot={viewableFilesRoot}
              watchFilesByDefault={watchFilesByDefault}
              wrapLines={wrapFileLines}
              onWrapLines={(wrap) =>
                void saveSettingsRef.current({ "files.wrapLines": wrap }).catch((e) =>
                  notifyError("Save the line-wrap setting", e),
                )
              }
              showDeletions={showFileDeletions}
              onShowDeletions={(show) =>
                void saveSettingsRef.current({ "files.showDeletions": show }).catch((e) =>
                  notifyError("Save the show-deletions setting", e),
                )
              }
              splitDiff={splitFileDiff}
              onSplitDiff={(split) =>
                void saveSettingsRef.current({ "files.splitDiff": split }).catch((e) =>
                  notifyError("Save the side-by-side setting", e),
                )
              }
              panes={worktree.ide.panes}
              paneSessions={paneSessions}
              urlsEmptyHint={
                worktree.has_veld_config
                  ? "Start the run and its services appear here."
                  : "This worktree has no veld.json, so there is nothing to run."
              }
              sessions={sessions}
              sessionRegistry={sessionRegistry}
              newSessionName={newSessionName}
              onAddSession={canAdd ? addSessionFor : undefined}
              onRenameSession={renameSessionTo}
              onRemoveSession={removeSessionFrom}
              retiredSessions={retired}
              onClearSession={clearOneSession}
              onClearAllSessions={clearAllSessions}
              quickSwitches={quickSwitches}
              showWorking={activity.showWorking}
              runCtx={runCtx}
              searchUrl={searchTemplate}
            />
          ) : null}
        </div>
      )}

      {dialog.kind === "import" && (
        <ImportRepoDialog
          onClose={closeDialog}
          onImport={async (path) => {
            const imported = await api.importRepo(path);
            await refresh();
            // Deliberately not `switchToProject`: a project being imported has no
            // remembered worktree worth restoring, and `reposRef` does not contain
            // it yet anyway — it is assigned during render, and this runs inside
            // the dialog's handler. `""` lets the fallback take the main checkout,
            // which is where an import should land.
            setActiveRepoRoot(imported.root);
            setActiveWtKey("");
            closeDialog();
          }}
        />
      )}
      {dialog.kind === "new-worktree" && repo && (
        <NewWorktreeDialog
          // **Remounted per project, and this is load-bearing.** `switchToProject`
          // does not close this dialog and the ⌘1…⌘9 / ⌘` chords have no dialog
          // guard, so the project can change under an open create — and every
          // field in here is seeded once at mount while the props feeding it are
          // rebound live. Without the key, the prompt draft written on the next
          // keystroke went to the *new* project's storage carrying the old
          // project's text, destroying a draft that was never opened; the name,
          // the source picker and the branch were left describing a repo that is
          // no longer selected. Remounting reseeds all of it from the project now
          // shown, and the old project's draft is already safe in its own row.
          key={repo.root}
          onClose={closeDialog}
          repoRoot={repo.root}
          // Live checkouts only. A trashed row is on its way off the disk, so
          // reading its index would race `git worktree remove` — the daemon
          // refuses it too, and offering it here would only make that refusal
          // arrive after the click.
          // Nor an unadopted discovery: spinning one off acts on it, which waits
          // until it is adopted like everything else.
          sources={worktrees.filter(
            (w) => !w.trashed_at && !isDeleting(w) && !isDiscovered(w),
          )}
          spinOffFrom={dialog.spinOffFrom}
          // Plus every alias a create still in flight is about to make: the
          // checkout is not listed yet, and a generated name must not clash
          // with it.
          takenAliases={takenWhileCreating(
            worktrees.map((w) => w.alias),
            creating,
            repo.root,
          )}
          restore={dialog.restore}
          lane={dialog.lane}
          usedBy={markerUsedBy.emoji}
          colorUsedBy={markerUsedBy.color}
          markerStyle={markerStyle(settings ?? {})}
          onStyleChange={(style) => void saveSettings({ "worktree.markerStyle": style })}
          createFrom={gitCreateFrom(settings ?? {})}
          // The panes of the checkout being looked at, which is the best answer
          // available: the new one does not exist yet, and `ide.panes` comes
          // from the repo's own `veld.json` — so unless the new branch changes
          // that file, these are the panes it will have. The one that is picked
          // is re-resolved against the created checkout below, because "unless"
          // is not "never".
          agents={(worktree?.ide.panes ?? []).filter(paneTakesPrompt)}
          newMode={worktreeNewMode(settings ?? {})}
          onNewModeChange={(mode) => void saveSettings({ "worktree.newMode": mode })}
          // Per project, from this client's own storage — see `ide/lastAgent.ts`
          // for why there is no server-side home for it.
          rememberedAgent={recallLastAgent(window.localStorage, repo.root)}
          onAgentPicked={(agentId) =>
            rememberLastAgent(window.localStorage, repo.root, agentId)
          }
          pathOf={pathForFile}
          // Also per project and also this client's own storage — see
          // `ide/promptDraft.ts`. Read here rather than in an effect because the
          // dialog seeds its field from it once, at mount.
          // The draft outlives the click until its agent is handed it, so it
          // is offered again only if it is not a prompt already on its way:
          // still being created, or made and its agent waiting to be opened.
          promptDraft={draftForNewDialog(
            recallPromptDraft(window.localStorage, repo.root),
            [...creating, ...pendingAgentRef.current.values()],
            repo.root,
          )}
          onPromptDraft={(text) =>
            rememberPromptDraft(window.localStorage, repo.root, text)
          }
          // Returns at once: the dialog closes on the click and the create
          // finishes behind it — see `startCreate`.
          onCreate={(body, fields) =>
            startCreate(repo.root, dialog.lane, dialog.spinOffFrom, body, fields)
          }
        />
      )}
      {dialog.kind === "remove-repo" && (
        <RemoveRepoDialog
          repo={dialog.repo}
          onClose={closeDialog}
          onRemove={async () => {
            const removed = dialog.repo.root;
            await api.removeRepo(removed);
            // **Only when the removed project is the one on screen.** This used to
            // be unconditional and correct, because the sole entry point was a menu
            // bound to the *selected* repo. Removal is now reachable for any project
            // (the column's context menu, ⌘K, the project submenu), and clearing
            // regardless threw the window off a project the user was working in —
            // dropping the worktree key and starting a fresh acquire hunt — because
            // they removed some other one.
            // **Land on the survivor properly, rather than clearing the
            // selection and letting the fallback find it.** Both end on the first
            // remaining project, but only this one lands on the worktree that
            // project was last on — and the difference is not cosmetic: the
            // fallback lands on its *main* checkout, that landing is then granted,
            // and the recorder writes it, so removing one project would quietly
            // overwrite another project's remembered place. `reposRef` is the
            // pre-removal list, which in the daemon's order minus the removed root
            // is exactly what `repos[0]` resolves to after the refresh.
            if (removed === activeRepoRootRef.current) {
              const survivor = reposRef.current.find((r) => r.root !== removed);
              if (survivor) switchToProject(survivor.root);
              else {
                setActiveRepoRoot("");
                setActiveWtKey("");
              }
            }
            await refresh();
            closeDialog();
          }}
        />
      )}
      {dialog.kind === "db-health" && dbHealth && (
        <DatabaseHealthDialog
          health={dbHealth}
          restartHint={dbHealth.restore?.restartHint ?? undefined}
          onClose={closeDialog}
          // **`dbNotice.canRestore`, not just "is there a candidate".** The
          // model deliberately withholds the action in the backups-failing state
          // (`model.ts`: the live database is fine there, and putting an old copy
          // over it would *lose* state) — keying on the candidate alone put a red
          // "Restore the backup from …" button in a dialog reached from that
          // state's own marker, where the daemon now refuses it with a 409.
          onRestore={
            dbNotice.canRestore && dbHealth.restore?.candidate
              ? async () => {
                  const result = await api.restoreDb();
                  closeDialog();
                  // The daemon is about to stop answering. Say so where the
                  // user is already looking, and let the offline notice cover
                  // the gap — its "Retrying…" is exactly right here, and the
                  // first poll that lands after the restart carries the
                  // restored state.
                  notifyDone(
                    result.restartsAutomatically
                      ? "Database restored — Veld is restarting"
                      : // Name the command when there is a safe one to name; on a
                        // dev instance there is not (see `dbhealth::restart_hint`
                        // — the obvious `veld orchestrator start` can recreate the database and
                        // undo the restore), so point at the dialog instead of
                        // inventing an instruction.
                        result.restartHint
                        ? `Database restored — start the daemon again: ${result.restartHint}`
                        : "Database restored — this daemon was part of a veld run, so start that run again to come back on the restored database",
                  );
                  setOffline(true);
                  setDbHealth(null);
                }
              : undefined
          }
        />
      )}
      {dialog.kind === "rename" && (
        <RenameWorktreeDialog
          currentAlias={dialog.worktree.alias}
          /* `?? ""` because the field can genuinely be absent: `api.ts` types it
             as the current daemon's contract, but `just dev-ui` proxies /api to
             a locally *installed* daemon, which may predate v13 and send no such
             key. Without this the dialog crashed on `undefined.trim()` at save
             time — `worktreeLabel` already tolerates the same skew. */
          currentName={dialog.worktree.display_name ?? ""}
          onClose={closeDialog}
          onRename={async (patch) => {
            await api.patchWorktree(dialog.worktree.id, patch);
            await refresh();
            closeDialog();
          }}
        />
      )}
      {dialog.kind === "trash" && (
        <TrashWorktreeDialog
          /* Read off the LIVE row, not the one captured when the dialog opened: a
             background removal can fail while it is open, and the force affordance
             has to appear when the refusal arrives. */
          trashError={
            worktrees.find((w) => w.id === dialog.worktree.id)?.trash_error ?? ""
          }
          worktreeId={dialog.worktree.id}
          onStatus={(id) => api.worktreeGitStatus(id)}
          onRevert={(id) => api.revertWorktree(id)}
          onClose={closeDialog}
          onTrash={async (force) => {
            await api.deleteWorktree(dialog.worktree.id, force);
            await refresh();
            closeDialog();
          }}
        />
      )}
      {dialog.kind === "confirm-delete" && (
        <ConfirmDeleteWorktreeDialog
          label={worktreeLabel(dialog.worktree)}
          status={dialog.status}
          onClose={closeDialog}
          onDeleteDiscard={async () => {
            await api.deleteWorktree(dialog.worktree.id, true);
            await refresh();
            closeDialog();
          }}
          onRevertThenDelete={async () => {
            await api.revertWorktree(dialog.worktree.id);
            await enqueueDelete(dialog.worktree);
            closeDialog();
          }}
        />
      )}
      {dialog.kind === "handoff-review" && (
        <HandoffReviewDialog
          key={dialog.sessionId}
          worktree={dialog.worktree}
          agent={dialog.spec.label}
          others={dialog.others}
          substitutedFor={dialog.substitutedFor}
          fromDialog={dialog.fromDialog}
          prompt={dialog.prompt}
          onClose={closeDialog}
          onStart={(prompt, always, other) => {
            if (always) {
              saveSettingsRef
                .current({ "worktree.reviewHandoffs": false })
                .catch((e) => notifyError("Could not save the setting", e));
            }
            const { worktreeId, sessionId } = dialog;
            const { spec, remember } = handoffReviewStart(dialog.spec, dialog.others, other);
            if (remember) rememberLastAgent(window.localStorage, dialog.repoRoot, spec.id);
            const start = () => startHandoffRef.current(worktreeId, spec, sessionId, prompt);
            closeDialog();
            // An edit is stored first, so a window that reloads before the agent
            // spawns sends it rather than the agent's original. If storing it
            // fails the agent still starts with the edit; only that reload case
            // would fall back to the original.
            if (prompt.trim() === dialog.prompt.trim()) {
              start();
            } else {
              void api
                .updateWorktreeHandoff(worktreeId, sessionId, prompt)
                .catch((e) => notifyError("Could not save the edited prompt", e))
                .finally(start);
            }
          }}
          onDiscard={async () => {
            // To the trash, with the hand-off still attached: restoring the
            // worktree brings back its prompt and its review. Deleting it from
            // the trash is what drops the hand-off (the row cascades).
            const w = allWorktreesRef.current.find((x) => x.id === dialog.worktreeId);
            closeDialog();
            if (w) await trashWorktree(w.path);
          }}
        />
      )}
      {dialog.kind === "update-main-dirty" && (
        <UpdateMainDirtyDialog
          status={dialog.status}
          onClose={closeDialog}
          onRevertThenUpdate={async () => {
            await api.revertRepoRoot(dialog.root);
            await doUpdateMain();
            closeDialog();
          }}
        />
      )}
      {dialog.kind === "marker" && (
        <ChangeMarkerDialog
          current={dialog.worktree.emoji}
          currentColor={dialog.worktree.marker_color}
          label={worktreeLabel(dialog.worktree)}
          worktreeId={dialog.worktree.id}
          usedBy={markerUsedBy.emoji}
          colorUsedBy={markerUsedBy.color}
          style={markerStyle(settings ?? {})}
          onStyleChange={(style) => void saveSettings({ "worktree.markerStyle": style })}
          onClose={closeDialog}
          // Closing is the dialog's call: it stays open in the Pixels face, whose
          // marker takes two picks.
          onPick={async (patch) => {
            await api.patchWorktree(dialog.worktree.id, patch);
            await refresh();
          }}
        />
      )}
      {dialog.kind === "new-lane" && (
        <LaneNameDialog
          title="New group"
          confirmLabel="Create group"
          initial=""
          taken={lanes.map((l) => l.name)}
          onClose={closeDialog}
          onSubmit={async (name) => {
            if (!repo) return;
            await api.createLane(repo.root, name);
            // Creating a lane from a worktree's own menu is one gesture, so it
            // finishes the gesture: an empty lane the user then has to drag into
            // is not what they asked for.
            const target = dialog.kind === "new-lane" ? dialog.worktree : undefined;
            if (target) await api.patchWorktree(target.id, { lane: name });
            await refresh();
            closeDialog();
          }}
        />
      )}
      {dialog.kind === "rename-lane" && (
        <LaneNameDialog
          title="Rename group"
          confirmLabel="Rename"
          initial={dialog.lane}
          taken={lanes
            .map((l) => l.name)
            .filter((n) => n !== (dialog.kind === "rename-lane" ? dialog.lane : ""))}
          onClose={closeDialog}
          onSubmit={async (name) => {
            if (!repo || dialog.kind !== "rename-lane") return;
            await api.renameLane(repo.root, dialog.lane, name);
            // Same reason as the delete above, from the other side: the fold is
            // keyed by the lane's name, so without this a folded group springs
            // open the moment it is renamed.
            foldedSections.renameSection(dialog.lane, name);
            await refresh();
            closeDialog();
          }}
        />
      )}
      {moveLaneWorktreesDialog}
      {trashLaneWorktreesDialog}
      {settingsDialog}
      {claudeModOfferDialog}
      {configVarsDialog}
      {whatsNewDialog}
      {shortcutsDialog}
      {sharingDialog}
      {dialog.kind === "search" && (
        <CommandPalette
          project={repo?.name ?? ""}
          items={buildPaletteItems()}
          settings={settings}
          onClose={closeDialog}
        />
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Top bar
// ---------------------------------------------------------------------------

/**
 * Which run the top bar — and every surface bound to it — is showing.
 *
 * This replaces the bare status dot rather than sitting next to it, because the
 * two answer one question: *which* run, and how is it. The dot alone was the
 * defect's other half — it reported a run the app had picked by sort order while
 * the start control beside it named a preset from local storage, and the pair read
 * as "preset X is running".
 *
 * Three properties are deliberate, not decoration:
 *
 * - **The closed control shows that siblings exist and whether one is sick.** A
 *   dropdown is a mode, and a mode is invisible while you are not looking at it;
 *   a selector that hid the second run behind a click would be a tidier version
 *   of the bug it fixes. So the counter is always rendered when there is more than
 *   one run, and it takes the worst sibling's colour.
 * - **A vanished choice is stated, never silently replaced.** `missing` means the
 *   stored name has no environment any more; the control says so instead of
 *   presenting a fallback under the name the user last chose.
 * - **The name ▶ will create is shown before it is pressed.** A run appearing
 *   under a name nobody typed is what made two runs in one directory confusing in
 *   the first place.
 */
function RunSelect(props: {
  runs: RunInfo[];
  selected: RunInfo | null;
  missing: string | null;
  /**
   * The action this window has in flight against the *bound name*.
   *
   * Only `"start"` changes what is rendered, and only together with `missing`: it
   * separates "the environment you chose is gone" from "the environment you just
   * asked for has not been listed yet".
   */
  pending: PendingAction | null;
  siblingStatus: WorktreeStatus;
  /** `null` when this worktree's config could not be parsed — see `startOriginLabel`. */
  presets: Preset[] | null;
  /** The environment name a fresh start would create — shown before it happens. */
  startName: string;
  /** What that start would run (the stored preset/selection label). */
  startLabel: string;
  canStartAnother: boolean;
  onStartAnother: () => void;
  onSelect: (name: string) => void;
  /** No runs to choose from — the button is shown greyed (or hidden, see
   *  `ui.hideDisabledActions`) and the menu cannot open. */
  disabled: boolean;
}) {
  const { selected, missing } = props;
  /**
   * A chosen name with no environment *yet*, because this window just started it.
   *
   * Without this the honest-but-wrong reading wins for a poll or two: the click
   * binds the window to `dev-2`, the daemon has not listed it, and the control
   * announces "no environment named dev-2 here" about a run it is in the middle of
   * creating. A pending **start** against that exact name is the difference between
   * "gone" and "not there yet".
   */
  const awaiting = missing !== null && props.pending === "start" ? missing : null;
  // Ended environments are hidden behind a disclosure rather than listed: the
  // control answers "which of the things happening here", and history is Runs
  // mode's job. `showEnded` is local and per-opening — a preference for this
  // would be a persisted answer to a question that has a right one.
  const [showEnded, setShowEnded] = useState(false);
  const { runs, hidden } = selectorRuns(props.runs, selected?.name, showEnded);
  // Listed newest-first within each group (live by start, ended by stop) so
  // "the run I last touched" leads the picker instead of sitting by name.
  const orderedRuns = sortRunsForDisplay(runs);
  // Position counted over the *sorted* list so the counter matches the order
  // the menu actually shows (an unordered findIndex would label "1/3" a run
  // rendered third).
  const position = selected
    ? orderedRuns.findIndex((r) => r.name === selected.name) + 1
    : 0;
  // Counted over what is *listed*, so the counter and the dropdown cannot
  // disagree — "1/4" above a two-row list is worse than no counter.
  const siblingAlert = runs.length > 1 && needsAttention(props.siblingStatus);
  const origin = startOriginLabel(selected?.started_from, props.presets);
  const tooltip = [
    awaiting
      ? `Run ${awaiting}: starting…`
      : selected
        ? // The pending action, not just the observed status. The status dot this
          // control replaced announced `Run dev: stop…` while an action was in
          // flight, and dropping that left a screen reader with nothing but a
          // spinner on a neighbouring icon button.
          `Run ${selected.name}: ${props.pending ? `${props.pending}…` : runStatusLabel(selected)}`
        : "No run selected",
    origin && !awaiting ? `Started from ${origin}` : null,
    // Neutral about *why* there is no such environment: it may have been removed,
    // or a start fired against that name may never have produced one (the CLI died
    // on startup). Both are "there is nothing here called that".
    missing && !awaiting ? `No environment named ${missing} here` : null,
    runs.length > 1
      ? `${runs.length} runs in this worktree${siblingAlert ? " — another needs attention" : ""}`
      : null,
    hidden > 0 ? `${hidden} ended, hidden` : null,
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <Menu position="bottom-start" width={300}>
      <Menu.Target>
        {/* The run's name is deliberately **not** the visible label. The dot
            answers "is something running, and how", and the `x/x` counter
            answers "which of several" — both without the name, which is one
            hover (the `title` above) away. A name here made the control as
            wide as the longest environment in the worktree and read as if the
            bar were about that run rather than about the actions on it. The
            dot is the button's only content, so it centres in a square cell;
            the counter rides beside it when there is more than one run. */}
        <Button
          size="compact-sm"
          variant="default"
          className="run-select"
          title={tooltip}
          disabled={props.disabled}
        >
          <span
            // `partial` while awaiting: the same amber a `starting` run gets,
            // because that is exactly what this is — the daemon simply has not
            // listed it yet.
            className={`dot ${awaiting ? "partial" : runStatus(selected)}`}
            role="img"
            aria-label={
              awaiting
                ? `Run ${awaiting}: starting`
                : selected
                  ? `Run ${selected.name}: ${props.pending ?? runStatusLabel(selected)}`
                  : "No run selected"
            }
          />
          {/* Hidden while awaiting: `position` indexes the listed runs, and the
              environment being started is not among them yet, so the counter would
              read `dev-2  1/2` with the `1` pointing at a different run. */}
          {runs.length > 1 && !awaiting && (
            <span className={`run-count${siblingAlert ? " alert" : ""}`}>
              {position}/{runs.length}
            </span>
          )}
        </Button>
      </Menu.Target>
      {/* `closeOnItemClick={false}` would swallow a selection; the disclosure
          instead stops propagation itself, so revealing the ended entries does
          not close the menu you wanted to read. */}
      <Menu.Dropdown>
        {/* "Live" only when something is actually being held back. A header
            reading "Live runs" above three stopped ones — the state when the whole
            directory is down and the filter has nothing to do — describes the rule
            rather than the list. */}
        <Menu.Label>
          {hidden > 0 ? "Live runs in this worktree" : "Runs in this worktree"}
        </Menu.Label>
        {awaiting && <Menu.Label>{awaiting} · starting…</Menu.Label>}
        {missing && !awaiting && (
          <Menu.Label c="var(--warn)">
            no environment named {missing} here — showing {selected?.name ?? "nothing"}
          </Menu.Label>
        )}
        {orderedRuns.map((r) => {
          const from = startOriginLabel(r.started_from, props.presets);
          return (
            <Menu.Item
              key={r.name}
              onClick={() => props.onSelect(r.name)}
              leftSection={<span className={`dot ${runStatus(r)}`} />}
            >
              <div className="run-item-name">
                {r.name}
                {r.name === selected?.name ? " ·" : ""}
              </div>
              <div className="run-item-meta">
                {runStatusLabel(r)}
                {from ? ` · from ${from}` : ""}
              </div>
            </Menu.Item>
          );
        })}
        {hidden > 0 && (
          <Menu.Item
            leftSection={<IconHistory size={13} />}
            closeMenuOnClick={false}
            onClick={(e) => {
              e.stopPropagation();
              setShowEnded(true);
            }}
          >
            <div className="run-item-meta">
              Show {hidden} ended environment{hidden === 1 ? "" : "s"}
            </div>
          </Menu.Item>
        )}
        {/* The only surface that can start a SECOND environment: ▶ is a toggle, so
            it shows ■ whenever the bound run is live. It names the environment it
            will create before creating it — a run appearing under a name nobody
            typed is the confusion this whole control exists to remove.

            Absent rather than disabled when it does not apply (nothing live, or
            nothing startable): with the directory stopped, ▶ *is* the start
            affordance, and a greyed second one only invites the question of how it
            differs. */}
        {props.canStartAnother && (
          <>
            <Menu.Divider />
            <Menu.Item
              leftSection={<IconPlayerPlayFilled size={12} />}
              onClick={props.onStartAnother}
            >
              <div className="run-item-name">Start another run</div>
              <div className="run-item-meta">
                named {props.startName} · {props.startLabel}
              </div>
            </Menu.Item>
          </>
        )}
      </Menu.Dropdown>
    </Menu>
  );
}

/**
 * The top-bar door to the running run's node actions.
 *
 * A menu (the bar's one compact icon) rather than inline buttons: the bar is
 * the densest row in the app, and node actions belong to the run's nodes, which
 * may be several. The menu's content is `NodeActions`, and since the new-pane
 * chooser stopped embedding those buttons this is the only place they live.
 */
function NodeActionsButton(props: {
  run: RunRef | null;
  nodes: NodeRow[];
  onChanged: () => void;
  /** No run to act on — shown greyed (or hidden, see `ui.hideDisabledActions`). */
  disabled: boolean;
}) {
  if (props.disabled) {
    // The `<span>` is load-bearing: a disabled ActionIcon has `pointer-events:
    // none`, so the tooltip that explains *why* it is disabled would never open
    // (the #205 trap). The wrapper still receives the hover.
    return (
      <Tooltip label="Start the run to act on its nodes">
        <span style={{ display: "inline-flex" }}>
          <ActionIcon size="md" variant="default" aria-label="Node actions" disabled>
            <IconTools size={14} />
          </ActionIcon>
        </span>
      </Tooltip>
    );
  }
  // Enabled implies a run is set (`disabled === !nodeActionProps`), so the guard
  // below is defensive rather than reachable — it exists to keep the cast-free
  // path through `NodeActions` rather than a `run as RunRef` that a future
  // caller could trip.
  if (!props.run) return null;
  return (
    <Menu position="bottom-start" width={280} withinPortal>
      <Menu.Target>
        <Tooltip label="Node actions">
          <ActionIcon size="md" variant="default" aria-label="Node actions">
            <IconTools size={14} />
          </ActionIcon>
        </Tooltip>
      </Menu.Target>
      <Menu.Dropdown>
        <Menu.Label>Actions on the running run</Menu.Label>
        <div className="node-actions-menu">
          <NodeActions run={props.run} nodes={props.nodes} onChanged={props.onChanged} />
        </div>
      </Menu.Dropdown>
    </Menu>
  );
}

/**
 * The project menu: which project this window is in, what the others have to say,
 * and every action that belongs to a project.
 *
 * # Shape
 *
 * *Import* on top, then one row per project. A project row is a `Menu.Sub` whose
 * submenu holds that project's actions — open, open in a second view, move up,
 * move down, remove. That is the whole project surface in one control; the old
 * separate `⋯` menu beside it is gone, its *Import* moved here, its *Remove* moved
 * into the per-project submenu, and its *What's new* moved to the bar's own
 * overflow menu, which is where things that belong to Veld rather than to a
 * project now live.
 *
 * **Move up / move down are the keyboard's reorder**, and the column's drag is the
 * mouse's. Both write the same daemon-held order (`repos.sort_position`), which is
 * what ⌘1…⌘9 address — so a reorder from either one moves the shortcuts too, in
 * every window. The rail's lane menu carries the identical pair for the identical
 * reason.
 *
 * # `Menu.Sub` and the scroll cap cannot coexist here
 *
 * This dropdown deliberately has **no** `max-height`/`overflow`. A submenu is
 * positioned and clipped by its scrolling ancestor, so an earlier version of this
 * menu rendered every submenu on top of its own parent with a scrollbar on each.
 * The cost is that a machine with a great many projects gets a tall menu; the
 * column, ⌘1…⌘9 and ⌘K all scale past that, and a broken submenu does not.
 *
 * A project row does not itself switch projects, because `Menu.Sub.Item` has no
 * `onClick` — Mantine's, clicking it opens the submenu. *Open* is the first entry
 * inside, where it reads as one action among the project's others.
 */
function ProjectMenu(props: {
  repos: Repo[];
  repo: Repo | null;
  /** `activity.showWorking` — the rail's setting, honoured here so one glyph
   *  vocabulary means one thing in both places. */
  showWorking: boolean;
  /** The daemon's claims table, minus this client's own rows. */
  elsewhere: ReadonlyMap<number, ClientInfo>;
  /** Whether a second view can be opened at all. */
  canOpenWindow: boolean;
  /** "Open in a new window" (Veld Desktop) or "Open in a new tab" (a browser). */
  secondViewLabel: string;
  onSelectRepo: (root: string) => void;
  onOpenProjectWindow: (root: string) => void;
  onMoveProject: (from: number, to: number) => void;
  onRemoveRepo: (repo: Repo) => void;
  onImport: () => void;
}) {
  const { repo } = props;
  const label = repo
    ? repo.available
      ? repo.name
      : `${repo.name} (unavailable)`
    : "Switch project";
  /**
   * News in a project that is not the one on screen.
   *
   * The bar's answer to "how would I know my other project needs me" when the
   * column is off — which is the default. `isProjectNews` is what keeps it from
   * being lit permanently; see its docstring for why `working` does not count here
   * while it does on the rows inside.
   */
  const elsewhereNews = isProjectNews(
    inbox.groupState(
      otherProjectWorktreeIds(props.repos, repo?.root ?? null),
      props.showWorking,
    ).state,
  );
  return (
    <Menu position="bottom-start" width={250} trigger="click">
      <Menu.Target>
        <Button
          size="xs"
          variant="default"
          className="project-select-btn"
          rightSection={<IconChevronDown size={13} />}
          title={
            elsewhereNews ? `${label} – another project has news` : label || "Switch project"
          }
        >
          <span className="project-select-name">{label}</span>
          {elsewhereNews && <span className="project-actions-dot" aria-hidden="true" />}
        </Button>
      </Menu.Target>
      <Menu.Dropdown>
        <Menu.Item leftSection={<IconFolderPlus size={14} />} onClick={props.onImport}>
          Import repository…
        </Menu.Item>
        <Menu.Divider />
        {props.repos.map((r, index) => {
          const summary = inbox.groupState(projectWorktreeIds(r), props.showWorking);
          const holder = projectHolder(r, props.elsewhere);
          const digit = index < MAX_PROJECT_SHORTCUTS ? index + 1 : null;
          return (
            <Menu.Sub key={r.root}>
              <Menu.Sub.Target>
                <Menu.Sub.Item
                  className={r.root === repo?.root ? "project-menu-current" : undefined}
                  // Which project this window is in, for a screen reader. Font weight
                  // is the visual signal and carries nothing to assistive tech; the
                  // `Select` this replaced got `aria-selected` from its options for
                  // free. `aria-current`, not `aria-selected`: the row is not part of
                  // a selection widget, and this is "the one you are on".
                  aria-current={r.root === repo?.root ? true : undefined}
                  // **`undefined`, not an element that renders null.** Mantine
                  // gates the section on `leftSection &&` (MenuItem.mjs:93), and a
                  // React element is truthy even when the component returns null —
                  // so passing `<InboxIcon/>` unconditionally rendered an empty
                  // gutter div with its own margin on every quiet row.
                  leftSection={
                    summary.state ? <InboxIcon summary={summary} label={r.name} /> : undefined
                  }
                >
                  <span className="project-menu-row">
                    <span className="project-menu-name">
                      {r.available ? r.name : `${r.name} (unavailable)`}
                    </span>
                    {/* Where the project already is, or which key goes there. The
                        away note wins: it changes what the click will do, where the
                        digit only says there is a faster way to do it. */}
                    {holder ? (
                      <span className="project-menu-away">{awayNote(holder)}</span>
                    ) : (
                      digit && <span className="project-menu-key">⌘{digit}</span>
                    )}
                  </span>
                </Menu.Sub.Item>
              </Menu.Sub.Target>
              <Menu.Sub.Dropdown>
                <Menu.Item
                  leftSection={<IconArrowsExchange size={14} />}
                  onClick={() => props.onSelectRepo(r.root)}
                >
                  Open
                </Menu.Item>
                {props.canOpenWindow && (
                  <Menu.Item
                    // The same glyph the rail's own "Open in a new window" uses —
                    // one action, one icon, wherever it is offered from.
                    leftSection={<IconExternalLink size={14} />}
                    onClick={() => props.onOpenProjectWindow(r.root)}
                  >
                    {props.secondViewLabel}
                  </Menu.Item>
                )}
                <Menu.Divider />
                {/* Disabled at the ends rather than hidden, so the pair keeps the
                    same two positions in every project's submenu — a menu whose
                    items move depending on which row you opened is one you have to
                    read every time. */}
                <Menu.Item
                  leftSection={<IconChevronUp size={14} />}
                  disabled={index === 0}
                  onClick={() => props.onMoveProject(index, index - 1)}
                >
                  Move up
                </Menu.Item>
                <Menu.Item
                  leftSection={<IconChevronDown size={14} />}
                  disabled={index === props.repos.length - 1}
                  onClick={() => props.onMoveProject(index, index + 1)}
                >
                  Move down
                </Menu.Item>
                <Menu.Divider />
                <Menu.Item
                  color="red"
                  leftSection={<IconTrash size={14} />}
                  onClick={() => props.onRemoveRepo(r)}
                >
                  Remove project…
                </Menu.Item>
              </Menu.Sub.Dropdown>
            </Menu.Sub>
          );
        })}
      </Menu.Dropdown>
    </Menu>
  );
}

function TopBar(props: {
  modeSwitch: React.ReactNode;
  repos: Repo[];
  repo: Repo | null;
  worktree: Worktree | null;
  /** The repo's main-checkout staleness, or `null` before the first CSRF-gated
   *  refresh computed it. */
  gitStatus: RepoGitStatus | null;
  /** One-click "update main": fetch + fast-forward (human-initiated only). */
  updateMain: () => void;
  updatingMain: boolean;
  startConfig: React.ReactNode;
  canStart: boolean;
  running: boolean;
  pending: PendingAction | null;
  /** What the play/stop control spins for — `pending` widened by the observed
   *  transition, so this button and the rail's row control cannot disagree.
   *  `pending` stays separate because `disabled` and the restart button key on it:
   *  only an action *this* window fired may lock the controls. */
  spinner: PendingAction | null;
  run: { name: string; status: string } | null;
  /**
   * The run selector, or `null` when this worktree has no run controls at all.
   *
   * Built by the app because it needs the worktree's presets and the whole run
   * list. It *replaces* the old status dot — it carries one — so exactly one
   * control in the bar answers "which run, and how is it".
   */
  runSelect: React.ReactNode;
  /** Whether the run selector has no runs to offer — hidden (or greyed per
   *  `ui.hideDisabledActions`). */
  runSelectDisabled: boolean;
  urls: Array<[string, string]>;
  /** The Sharing surface, built by the app (it owns the shares poll). */
  sharing: React.ReactNode;
  /** Open a pane on the run's URLs. Absent when there is no layout to open into. */
  onShowBlankBrowser: (() => void) | undefined;
  /** `activity.showWorking`, passed through to the selector's activity glyphs. */
  showWorking: boolean;
  /** The daemon's claims table minus this client's rows — what the selector says
   *  about a project some other window already has a checkout of. */
  elsewhere: ReadonlyMap<number, ClientInfo>;
  /** Whether a second view of a project can be opened — a window in Veld Desktop,
   *  a tab in a browser. */
  canOpenWindow: boolean;
  /** What to call that second view, since the two environments differ. */
  secondViewLabel: string;
  /** The show/hide toggle for the project column, built by the app (it owns the
   *  settings write). Rendered between the mode switch and the selector. */
  projectColumnButton: React.ReactNode;
  onSelectRepo: (root: string) => void;
  onOpenProjectWindow: (root: string) => void;
  /** Move a project one place in the daemon-held order — the keyboard's half of
   *  the column's drag. */
  onMoveProject: (from: number, to: number) => void;
  onRemoveRepo: (repo: Repo) => void;
  onImport: () => void;
  onStart: () => void;
  onStop: () => void;
  onRestart: () => void;
  /** Next, search, keep-awake and focus mode — see `TopBarControls`,
   *  mounted by both modes so the two bars cannot drift in what they offer. */
  controls: React.ReactNode;
  /** Theme, what's new and settings, as one menu at the end of the bar. */
  overflowMenu: React.ReactNode;
  configVarsButton: React.ReactNode;
  /** Node actions for the currently-running run, or `null` when none can fire. */
  nodeActions: React.ReactNode;
  /** `ui.hideDisabledActions` — hide an inapplicable action, or show it greyed. */
  hideDisabled: boolean;
  /** The project's `ide.extensions` declarations for this worktree, commands
   *  already stripped by the daemon. */
  extensions: ExtensionSpec[];
  /** Open a URL in a browser pane — for a status badge whose link asks for
   *  `open_in: "pane"`. Absent when there is no layout to open into. */
  onOpenInPane: ((url: string) => void) | undefined;
  /** Short label for a fault in veld's own database, or `null` for none. */
  dbMarker: string | null;
  onOpenDbHealth: () => void;
}) {
  const { worktree, run } = props;
  // One poll for the whole slot, not one per cluster: this component renders
  // `TopBarExtensions` twice (start and end) and the response covers every badge
  // in the worktree either way. See `useExtensionStatus`.
  const extensionStatus = useExtensionStatus(worktree?.id ?? null, props.extensions);
  const repoAvailable = props.repo?.available ?? false;
  // Whether the play/stop control can *abort* a start it is in the middle of —
  // see the button below. Hover-owned so a fresh mount does not replay the
  // transition, the same reason the mode switch owns its own hover state.
  const [startHover, setStartHover] = useState(false);
  // A start in flight: the play/stop button spins red and offers a stop on hover.
  const starting = props.spinner === "start";
  // The project selector shrinks to its current name rather than occupying a fixed
  // cap. It is a `Button` now (see `ProjectMenu`), so that is the intrinsic width
  // with a `max-width` backstop in CSS — the hidden mirror span this used to
  // measure went with the `Select` it was sizing.
  // No run controls for a repo we can't see on disk — git/veld actions would
  // only fail later with a worse error.
  const canRun = !!worktree?.has_veld_config && repoAvailable;
  return (
    <div className={topbarClass}>
      {props.modeSwitch}
      {/* Only with something to show. At zero projects the bar is one instruction
          ("import something") and a toggle for an empty column is a second thing
          asking to be understood. */}
      {props.repos.length > 0 && props.projectColumnButton}
      {props.repos.length === 0 ? (
        // Nothing to select between, so the bar offers the only move there is.
        // The selector is *absent* at zero projects rather than empty, which left
        // the import affordance buried in the neighbouring "…" menu — the one
        // control a first-time user has no reason to open.
        //
        // Neutral, not the primary green: the start screen below carries the real
        // call to action, and two green buttons on one screen make the wrong one
        // look like the point.
        <Button
          size="xs"
          variant="default"
          leftSection={<IconFolderPlus size={14} />}
          onClick={props.onImport}
        >
          Import first project
        </Button>
      ) : (
        <ProjectMenu
          repos={props.repos}
          repo={props.repo}
          showWorking={props.showWorking}
          elsewhere={props.elsewhere}
          canOpenWindow={props.canOpenWindow}
          secondViewLabel={props.secondViewLabel}
          onSelectRepo={props.onSelectRepo}
          onOpenProjectWindow={props.onOpenProjectWindow}
          onMoveProject={props.onMoveProject}
          onRemoveRepo={props.onRemoveRepo}
          onImport={props.onImport}
        />
      )}
      {/* The shown checkout's outfit profile, right of the project selector;
          renders nothing unless outfit is ready for it. Keyed on the path so the
          state follows the worktree — see `OutfitMenu`. */}
      {worktree && <OutfitMenu key={worktree.path} path={worktree.path} />}
      {worktree && (
        <>
          <div className="sep" />
          {/* The repo's staleness + one-click update. Beside the run controls,
              not over with search/settings: it is a *project* action, and the
              bar reads "what this project needs, what I'll run, run it".

              Shown only when the daemon could compute a count — a repo with no
              remote has no origin refs, and a permanently-greyed "update" is
              noise. Behind: enabled with the count visible. Up to date: an
              inapplicable action, hidden per `ui.hideDisabledActions` or shown
              greyed with a reason when that is off — exactly like restart.

              The `<span>` wrapper is load-bearing: a disabled Mantine control
              has `pointer-events: none`, so the tooltip explaining *why* it is
              disabled would never open — the #205 trap. */}
          {props.gitStatus &&
            props.gitStatus.behind !== null &&
            (props.gitStatus.behind > 0 || !props.hideDisabled) && (
              <span className="git-sync-btn">
                <Tooltip
                  label={
                    props.updatingMain
                      ? "Updating…"
                      : props.gitStatus.behind > 0
                        ? `${props.gitStatus.default_branch ?? "main"} is ${
                            props.gitStatus.behind
                          } ${
                            props.gitStatus.behind === 1 ? "commit" : "commits"
                          } behind origin — click to fast-forward`
                        : "Up to date"
                  }
                >
                  <ActionIcon
                    size="md"
                    variant="default"
                    loading={props.updatingMain}
                    disabled={props.gitStatus.behind === 0 || props.updatingMain}
                    onClick={props.updateMain}
                    aria-label="Update main"
                  >
                    <IconRefreshDot size={14} />
                  </ActionIcon>
                </Tooltip>
                {/* A sibling of the button, not a child: the ActionIcon clips its
                    own overflow, and a pill that straddles the button's corner was
                    cut off by its border. Positioned against the `.git-sync-btn`
                    wrapper instead, so it is fully visible. Colour is the severity
                    curve (green→orange→red) from how far and how long the main
                    checkout has drifted. */}
                {props.gitStatus.behind > 0 && (
                  <span
                    className="git-sync-badge"
                    aria-hidden="true"
                    style={{
                      background: `hsl(${stalenessHue(
                        props.gitStatus.behind,
                        props.gitStatus.latest_commit != null
                          ? Math.max(0, Date.now() / 1000 - props.gitStatus.latest_commit)
                          : 0,
                        // The selected worktree's project config tunes how
                        // sensitive the colouring is (`ide.git.stalenessSensitivity`).
                        props.worktree?.ide.staleness_sensitivity ?? 1,
                      )} 70% 45%)`,
                    }}
                  >
                    {props.gitStatus.behind > 99 ? "99+" : props.gitStatus.behind}
                  </span>
                )}
              </span>
            )}
          {canRun && props.startConfig}
          {/* The runs button sits between the preset picker and the start control
              — the bar reads "what I'll run, which run, run it". Disabled (or
              hidden, per `ui.hideDisabledActions`) when the worktree has no runs
              to choose from. */}
          {(!props.hideDisabled || !props.runSelectDisabled) && props.runSelect}
          {canRun && (
            <>
              {/* The spinner belongs on the button that was pressed. Putting
                  it on play/stop for every action made a restart look like a
                  stop in progress. */}
              {/* The run's name is in the label, not only in a tooltip on the
                  selector: ■ ends processes, and which run it ends has to be
                  unmistakable at the instant it is clicked, not one hover away. */}
              <Tooltip
                label={
                  starting
                    ? "Starting… click to abort"
                    : props.running
                      ? `Stop ${props.run?.name ?? "run"}`
                      : "Start run"
                }
              >
                {/* The pointer listeners sit on a wrapper, not the ActionIcon:
                    Mantine's Tooltip merges child handlers through floating-ui,
                    and the `starting` swap needs them even while the loader shows.
                    The wrapper is what makes a *starting* run's stop-on-hover
                    reachable without the button being enabled at rest. */}
                <span
                  className="bar-hover-slot"
                  onMouseEnter={() => setStartHover(true)}
                  onMouseLeave={() => setStartHover(false)}
                >
                  <ActionIcon
                    size="md"
                    variant="light"
                    color={starting ? "red" : props.running ? "red" : "green"}
                    // `spinner`, not `pending`: the rail's row control spins for a
                    // transition it merely *observed* (one started from the CLI or
                    // another window), and this button showing a static glyph for
                    // the same worktree at the same moment is two surfaces
                    // disagreeing about whether anything is happening.
                    //
                    // Still filtered to start/stop rather than truthiness, which is
                    // what keeps the comment above true: a locally-fired restart
                    // spins the restart button alone. An externally-fired one is
                    // indistinguishable from a stop-then-start on the wire, so it
                    // legitimately lands here instead.
                    //
                    // A *starting* run spins red and, on hover, offers a stop — so
                    // while a start is in flight this control is deliberately NOT
                    // disabled: the hover swap replaces the loader with a stop
                    // glyph, and clicking it aborts the start.
                    loading={
                      (props.spinner === "start" || props.spinner === "stop") &&
                      !(starting && startHover)
                    }
                    disabled={
                      (props.pending !== null && !starting) ||
                      (!props.running && !props.canStart && !starting)
                    }
                    onClick={props.running || starting ? props.onStop : props.onStart}
                  >
                    {starting && startHover ? (
                      <IconX size={14} />
                    ) : props.running ? (
                      <IconPlayerStopFilled size={13} />
                    ) : (
                      <IconPlayerPlayFilled size={13} />
                    )}
                  </ActionIcon>
                </span>
              </Tooltip>
              {/* A restart only makes sense while something is live. Hidden (or,
                  with `ui.hideDisabledActions` off, shown greyed) when nothing
                  is — a refresh glyph beside a stopped ▶ reads as a second start. */}
              {(!props.hideDisabled || props.running) && (
                <Tooltip label={`Restart ${props.run?.name ?? "run"}`}>
                  <ActionIcon
                    size="md"
                    variant="default"
                    loading={props.pending === "restart"}
                    disabled={!props.running || props.pending !== null}
                    onClick={props.onRestart}
                  >
                    <IconReload size={13} />
                  </ActionIcon>
                </Tooltip>
              )}
              {/* Beside the start controls, not over with search/settings/theme.
                  The bar has two clusters — what this *project* does on the left,
                  what the *app* does on the right — and a machine var is squarely
                  the first: it belongs to the selected worktree and changes what
                  ▶ will actually run. Parked on the right it read as a second
                  settings entry, which is the exact confusion the `{}` glyph was
                  chosen to avoid. */}
              {props.configVarsButton}
              {/* The running run's node actions, one click from the surface that
                  is always up — see shared/NodeActions.tsx. Hidden when nothing
                  can fire and `ui.hideDisabledActions` is on; shown greyed with a
                  reason when off. */}
              {props.nodeActions}
              {run && (props.hideDisabled ? props.urls.length > 0 : true) && (
                // Opens a browser pane on the run's URLs, not an overlay of its
                // own: the URLs live in whichever pane is about to need them, and
                // a modal listing them was a second, inconsistent surface that
                // also covered the panes it was talking about.
                //
                // Icon-only: the count used to sit in the button, but it changed
                // the bar's width every time the run gained a URL, and the bar is
                // the densest row in the app. The URLs themselves are one click
                // away, and the tooltip names what they open.
                <Tooltip label="Open the run's URLs in a pane">
                  <ActionIcon
                    size="md"
                    variant="default"
                    aria-label="Open the run's URLs in a pane"
                    disabled={!props.onShowBlankBrowser || props.urls.length === 0}
                    onClick={props.onShowBlankBrowser}
                  >
                    <IconWorld size={14} />
                  </ActionIcon>
                </Tooltip>
              )}
              {props.sharing}
              {/* The project's own badges and buttons, last in the left cluster —
                  after every veld-owned control, sharing included, so a project
                  cannot push veld's own tools out of their fixed order as more
                  extensions are declared. `align: "end"` moves an entry over to
                  the app cluster instead — see the second instance at the end of
                  the bar. */}
              <TopBarExtensions
                extensions={props.extensions}
                align="start"
                worktreeId={worktree?.id ?? null}
                status={extensionStatus}
                onOpenInPane={props.onOpenInPane}
              />
            </>
          )}
          {/* **The database marker sits where the wrong label used to.** During
              the incident this chip read `repository unavailable` over a repo in
              perfect health, because a failed database write was folded into
              `available`. It no longer is — so a database fault now says what it
              actually is, in the same place somebody would look after seeing the
              old wrong answer. Clickable, because unlike the other two states
              there is something to do about it. */}
          {props.dbMarker && (
            <button
              type="button"
              className="chip"
              style={{ color: "var(--warn)", cursor: "pointer" }}
              title="Veld's own database is in trouble — open the details"
              onClick={props.onOpenDbHealth}
            >
              {props.dbMarker}
            </button>
          )}
          {!canRun && (
            <span
              className="chip"
              style={!repoAvailable ? { color: "var(--warn)" } : undefined}
              title={
                repoAvailable
                  ? "No veld.json in this worktree"
                  : "Repository directory not found on disk — showing last known state. Veld's own database is reported separately."
              }
            >
              {repoAvailable ? "no veld.json" : "repository unavailable"}
            </span>
          )}
        </>
      )}
      {/* Links agents pinned to this worktree. Outside the `canRun` block above —
          a worktree with no veld.json can still have a pull request — and last in
          the left cluster, after veld's own controls and the project's badges. */}
      {worktree && (
        <WorktreeLinks
          links={worktree.links ?? []}
          branch={worktree.branch}
          worktreeId={worktree.id}
          badgeHrefs={props.extensions
            .filter((e) => e.kind === "status" && e.slot === "topBar")
            .map((e) => extensionStatus.value(e.id)?.href)
            .filter((h): h is string => Boolean(h))}
          onOpenInPane={props.onOpenInPane}
        />
      )}
      <div style={{ flex: 1 }} />
      {worktree && (
        <TopBarExtensions
          extensions={props.extensions}
          align="end"
          worktreeId={worktree.id}
          status={extensionStatus}
          onOpenInPane={props.onOpenInPane}
        />
      )}
      {/* Search, keep-awake and focus mode, as one component both modes mount —
          see `TopBarControls`. They used to be three IDE-only controls here;
          keep-awake being armable by a live share is what forced the change,
          since Runs mode is a screen where sharing happens and would otherwise
          hold the machine awake with nothing on it saying so. */}
      {props.controls}
      {/* Last, and the only thing after focus mode: everything Veld-level (theme,
          what's new, settings) is inside it. Project actions live in the project
          menu at the *start* of the bar, which is what this split bought. */}
      {props.overflowMenu}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Worktree rail
// ---------------------------------------------------------------------------

/**
 * Mantine colour for an in-flight action: what it is doing, not where it ends
 * up — "stop" is red while it runs, restart reads as a (re)start.
 *
 * Exhaustive on purpose. Widening [`PendingAction`] (to cover share actions,
 * say) must fail the build here rather than silently fall through to green —
 * the same class of bug as the literal comparisons in `TopBar`.
 */
function actionColor(label: PendingAction): string {
  switch (label) {
    case "stop":
      return "red";
    case "start":
    case "restart":
      return "green";
    default: {
      const exhaustive: never = label;
      return exhaustive;
    }
  }
}

/**
 * Rail width bounds, in px.
 *
 * The minimum is well clear of the collapsed rail's ~54px on purpose: the
 * collapsed rail is a **mode** (it hides the alias, the branch and the inline run
 * control), not a narrow width, so dragging must never slide into it. Crossing
 * that line by drag would silently drop three columns without saying so, and the
 * user would have no way back except finding the chevron.
 */
const RAIL_MIN_WIDTH = 180;
const RAIL_MAX_WIDTH = 480;
const RAIL_DEFAULT_WIDTH = 236;

/** Parse a stored rail width, clamped; the default for anything unusable. */
function railWidth(raw: string): number {
  const n = Number.parseInt(raw, 10);
  if (!Number.isFinite(n)) return RAIL_DEFAULT_WIDTH;
  return Math.max(RAIL_MIN_WIDTH, Math.min(RAIL_MAX_WIDTH, n));
}

/**
 * The rail's drag-to-resize edge.
 *
 * Pointer events with capture rather than mouse events: capture keeps the drag
 * alive when the pointer crosses a pane's native `WebContentsView`, which does
 * not forward mouse events to the page above it (#188). Without it a drag that
 * strayed right froze at the pane boundary.
 */
function RailResizer(props: {
  width: number;
  onWidth: (w: number) => void;
  /** Told when a drag starts and ends, so the rail can suspend its width
   *  transition — see `.rail.resizing`. */
  onDragging: (active: boolean) => void;
}) {
  const drag = useRef<{ startX: number; startWidth: number } | null>(null);
  return (
    <div
      className="rail-resizer"
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize the worktree rail"
      aria-valuenow={props.width}
      aria-valuemin={RAIL_MIN_WIDTH}
      aria-valuemax={RAIL_MAX_WIDTH}
      tabIndex={0}
      onPointerDown={(e) => {
        drag.current = { startX: e.clientX, startWidth: props.width };
        props.onDragging(true);
        e.currentTarget.setPointerCapture(e.pointerId);
      }}
      onPointerMove={(e) => {
        const d = drag.current;
        if (!d) return;
        props.onWidth(
          Math.max(
            RAIL_MIN_WIDTH,
            Math.min(RAIL_MAX_WIDTH, d.startWidth + (e.clientX - d.startX)),
          ),
        );
      }}
      onPointerUp={(e) => {
        drag.current = null;
        props.onDragging(false);
        e.currentTarget.releasePointerCapture(e.pointerId);
      }}
      // A capture that ends without a pointerup (the pointer is cancelled by the
      // OS, another element steals capture) must still clear the flag, or the rail
      // keeps its transition suppressed until the next drag.
      onPointerCancel={() => {
        drag.current = null;
        props.onDragging(false);
      }}
      onLostPointerCapture={() => {
        drag.current = null;
        props.onDragging(false);
      }}
      // Keyboard resize, because a separator that only responds to a pointer is
      // unreachable for anyone who cannot make a 200px drag.
      onKeyDown={(e) => {
        const step = e.shiftKey ? 32 : 8;
        if (e.key === "ArrowLeft") {
          e.preventDefault();
          props.onWidth(Math.max(RAIL_MIN_WIDTH, props.width - step));
        } else if (e.key === "ArrowRight") {
          e.preventDefault();
          props.onWidth(Math.min(RAIL_MAX_WIDTH, props.width + step));
        }
      }}
    />
  );
}

/**
 * The rail's insertion caret — the same 3px glowing bar the pane tab strip uses,
 * turned horizontal.
 *
 * **A sibling element, not a pseudo-element on the row.** `.wt-row` carries
 * `overflow: hidden` with an 8px `border-radius`, and overflow clips pseudo-elements
 * too — so a caret drawn on the row was clipped to the row's rounded rect, which is
 * exactly what it looked like: a highlighted row border rather than a gap opening
 * between two rows. Rendering it as its own element puts it outside every row's
 * clipping context, and makes "after the last row" the same code path as any other
 * position instead of a second special case.
 *
 * Contributes no height: `height: 0` plus an absolutely positioned bar. The
 * negative margin cancels the one extra flex `gap` that inserting an element into
 * the column would otherwise add — the list must not shift under the pointer
 * mid-drag.
 */
function RailCaret() {
  return <div className="rail-caret" aria-hidden />;
}

/** The rail's drop indicator, sized for the project column's squares. Same
 *  accent bar and same glow — one drag vocabulary for both columns. */
function ProjectCaret() {
  return <div className="project-caret" aria-hidden />;
}

/**
 * The project column: every project as one square, beside the worktree rail.
 *
 * # Why a column and not more menu
 *
 * A menu answers a question you already knew to ask. The thing this feature exists
 * for is the question you *didn't* — an agent waiting in the project you are not
 * looking at — and that only works if the answer is on screen without a click. So
 * the activity glyph the rail puts on a worktree is aggregated here per project and
 * rendered permanently, and switching costs one click instead of two.
 *
 * **Off by default** (`ui.showProjectColumn`), because most installs have one
 * project and a column of one square answers nothing. The top-bar toggle is the
 * discovery path that costs us; see the setting's own docstring.
 *
 * # Identity without a migration
 *
 * Projects have no marker of their own and are not getting one: the square is
 * `projectLabels` over every project's name and nothing else, so an import needs no
 * picker and there is no per-project marker column to add, migrate, or keep in step
 * with a rename. Labels are decided across the column because a shared prefix
 * (`SE-azure-cdn`, `SE-azure-identity`) would otherwise give every square in the
 * family the same two letters.
 *
 * **Greyscale, deliberately.** An earlier version filled each square with a hue
 * derived from the repo root. It was louder than anything else on screen and it
 * competed with the worktree markers two pixels to its right — the one place in this
 * UI where colour already carries a specific meaning. Selection is fill-vs-outline,
 * the same signal a rail row uses, and the only colour left in the column is the
 * activity badge. See the matching note in `styles.css`.
 *
 * # Order
 *
 * Dragging a square rewrites the order for **every** window, because it is the
 * daemon's (`repos.sort_position`, schema v16) rather than this page's. That is not
 * incidental: ⌘1…⌘9 address a *position*, so a per-window order would make one chord
 * mean two projects. The drag mirrors the rail's own — same press-move-release
 * substrate ([`usePointerDrag`]), same caret, same "the release point is the
 * answer" resolution.
 */
function ProjectColumn(props: {
  repos: Repo[];
  activeRoot: string | null;
  showWorking: boolean;
  elsewhere: ReadonlyMap<number, ClientInfo>;
  onSelect: (root: string) => void;
  onReorder: (from: number, to: number) => void;
  onMenu: (e: React.MouseEvent, repo: Repo) => void;
  onImport: () => void;
}) {
  // Which square is being dragged, and where the caret is. Both are this
  // component's alone — the rail keeps its two drags on their own state for the
  // reason recorded there, and a third one must not join that arrangement by
  // sharing any of it.
  //
  // `dropAt` is a caret position (`0…length`, "insert before this index"), not the
  // index of a square — see `dropTargetIndex` for why the two are not the same
  // number.
  const [dragRoot, setDragRoot] = useState<string | null>(null);
  const [dropAt, setDropAt] = useState<number | null>(null);
  const roots = props.repos.map((r) => r.root);
  const labels = projectLabels(props.repos);
  const colRef = useRef<HTMLDivElement>(null);
  const endDrag = () => {
    setDragRoot(null);
    setDropAt(null);
  };
  /**
   * Where the caret goes for a pointer at (`x`, `y`), or `null` for a pointer
   * that has left the column.
   *
   * Measured off the squares' own boxes rather than resolved from the element
   * under the pointer, which is what makes the padding below the last square a
   * target instead of a gap the drag falls through — the column used to need a
   * drop zone of its own to cover exactly that, because the only other way to
   * reach the last position was the bottom half of the final square. `null`
   * outside the column is the other half of the same idea: a square carried off
   * to the panes and released has nowhere to land, and says so by showing no
   * caret before it is let go.
   *
   * `data-project-index` rather than the class, because the column's last child
   * is a `.project-sq` too — the ＋ — and it is not a position.
   */
  const targetAt = (x: number, y: number): number | null => {
    const col = colRef.current;
    if (!col) return null;
    const box = col.getBoundingClientRect();
    if (x < box.left || x > box.right || y < box.top || y > box.bottom) {
      return null;
    }
    const squares = [
      ...col.querySelectorAll<HTMLElement>("[data-project-index]"),
    ].map((el) => el.getBoundingClientRect());
    return insertionTarget(squares, y);
  };
  const drag = usePointerDrag<string>({
    onBegin: setDragRoot,
    onMove: (_root, x, y) => setDropAt(targetAt(x, y)),
    onDrop: (root, x, y) => {
      // Resolved again from the release point rather than read back out of
      // `dropAt`: the caret and the commit then answer one question with one
      // piece of code, so what lands is what was on screen.
      const at = targetAt(x, y);
      endDrag();
      const from = roots.indexOf(root);
      if (from === -1 || at === null) return;
      const to = dropTargetIndex(from, at);
      if (to === null) return;
      props.onReorder(from, to);
    },
    onCancel: endDrag,
    scroller: () => colRef.current,
  });
  return (
    <div
      className="project-col"
      role="tablist"
      aria-label="Projects"
      aria-orientation="vertical"
      ref={colRef}
    >
      {props.repos.map((r, index) => {
        const summary = inbox.groupState(projectWorktreeIds(r), props.showWorking);
        const holder = projectHolder(r, props.elsewhere);
        const active = r.root === props.activeRoot;
        // Only the first nine are addressable; the tooltip must not promise a chord
        // that does nothing. See `MAX_PROJECT_SHORTCUTS`.
        const digit = index < MAX_PROJECT_SHORTCUTS ? index + 1 : null;
        const note = [
          r.available ? null : "unavailable",
          holder ? awayNote(holder) : null,
          digit ? `⌘${digit}` : null,
        ]
          .filter(Boolean)
          .join(" · ");
        return (
          <Fragment key={r.root}>
            {dropAt === index && <ProjectCaret />}
            <Tooltip
              label={note ? `${r.name} – ${note}` : r.name}
              position="right"
              withArrow
            >
            {/* A div with role=tab, not a <button>. The original reason was the
                drag — a native button consumes the mousedown for its own
                activation behaviour, so `draggable` on one never started a drag
                in Chromium — and that constraint is gone: a pointer drag needs
                nothing from the mousedown a button eats. What is left is a free
                choice this change deliberately does not spend, since converting
                it back means re-deciding the button's default styling, its focus
                ring and the `onKeyDown` below in one go. The rail's own rows are
                divs for a reason that still stands on its own (nested controls) —
                see the note there. `onKeyDown` restores the Enter/Space a real
                button would have had. */}
            <div
              role="tab"
              tabIndex={0}
              data-project-index={index}
              aria-selected={active}
              className={`project-sq${active ? " active" : ""}${
                r.available ? "" : " unavailable"
              }${dragRoot === r.root ? " dragging" : ""}`}
              onKeyDown={(e) => {
                if (e.key !== "Enter" && e.key !== " ") return;
                e.preventDefault();
                props.onSelect(r.root);
              }}
              // The press that moves a square is the press that selects it; which
              // one it turns out to be is decided by how far it travels. The
              // click is swallowed for a real drag, so this and `onClick` below
              // cannot both fire.
              onPointerDown={(e) => drag.start(e, r.root)}
              onClick={() => props.onSelect(r.root)}
              onContextMenu={(e) => props.onMenu(e, r)}
            >
              <span className="project-sq-initials" aria-hidden="true">
                {labels[index]}
              </span>
              {/* The accessible name, since the initials are decorative and the
                  tooltip is not read out. */}
              <span className="visually-hidden">{r.name}</span>
              {summary.state && (
                <span className={`project-sq-badge ${summary.state}`} aria-hidden="true" />
              )}
              {holder && <span className="project-sq-away" aria-hidden="true" />}
            </div>
            </Tooltip>
          </Fragment>
        );
      })}
      {/* The caret past the last square — "drop at the end". */}
      {dropAt === props.repos.length && <ProjectCaret />}
      <Tooltip label="Import repository…" position="right" withArrow>
        <button
          type="button"
          className="project-sq project-sq-add"
          onClick={props.onImport}
          aria-label="Import repository"
        >
          <IconPlus size={14} />
        </button>
      </Tooltip>
    </div>
  );
}

/**
 * What opening a row with a waiting hand-off does, for its hover text: the agent
 * that will start, named by its label when the hand-off named one this checkout
 * declares, else "your usual agent" (`handoffAgent` resolves it the same way).
 */
function handoffNote(w: Worktree, review: boolean): string {
  const named = w.handoff?.pane
    ? w.ide.panes.find((p) => p.id === w.handoff?.pane && paneTakesPrompt(p))?.label
    : undefined;
  const agent = named ?? "your usual agent";
  // The dialog's own prompt, whose daemon start did not take: opened, it just
  // starts (the review is for agents' tasks).
  if (w.handoff?.from_dialog) return `waiting for you: opening it starts ${agent} on your prompt`;
  return review
    ? `waiting for you: opening it shows the task an agent handed off, to start ${agent} on`
    : `waiting for you: opening it starts ${agent} on the task an agent handed off`;
}

function Rail(props: {
  /** Already without the checkouts still being made (`App`'s `worktrees`). */
  worktrees: Worktree[];
  /** This project's creates still in flight: a placeholder row each — see
   *  `ide/creatingWorktrees.ts`. */
  creating: CreatingWorktree[];
  /** The create whose row is open, by its key — see `openCreate` in `App`. */
  openCreate: string | null;
  /** Open a create's row: show what it is doing. */
  onOpenCreate: (key: string) => void;
  /** The daemon's lane rows **as sent** — the repo's groups plus the reserved
   *  row holding the ungrouped section's place in the order. The rail is the one
   *  consumer that needs the latter, which is why this is not `realLanes`. */
  lanes: LaneRows;
  active: Worktree | null;
  envs: EnvironmentList | null;
  /** Drives which marker face the rows render; `null` before the first read. */
  settings: SettingsDoc | null;
  wide: boolean;
  width: number;
  canRun: (w: Worktree) => boolean;
  pendingFor: (w: Worktree) => PendingAction | null;
  /** Worktrees another client is showing, and which one has each. Clicking one
   *  goes there instead of opening it here, so it is marked — and named, because
   *  a desktop window is somewhere the click can take you and a browser tab is
   *  not. */
  elsewhere: Map<number, ClientInfo>;
  onToggle: () => void;
  onWidth: (w: number) => void;
  onSelect: (w: Worktree) => void;
  /** Open a URL in a browser pane of the worktree on screen, when it has a layout. */
  onOpenInPane?: (url: string) => void;
  /** Open the create dialog, filing the result into `lane` (`""` = ungrouped). */
  onAdd: (lane: string) => void;
  onMenu: (e: React.MouseEvent, w: Worktree) => void;
  onStop: (w: Worktree) => void;
  /** Go to this worktree and show its node health — the attention affordance on a
   *  failed or recovering row. Selects first, so it can be refused like any other
   *  switch when another window holds the worktree. */
  onDiagnose: (w: Worktree) => Promise<void>;
  /** `activity.showWorking` — whether a worktree with something merely *running* in
   *  it gets a glyph, as opposed to only one with unseen news. */
  showWorking: boolean;
  onAddLane: () => void;
  onLaneMenu: (e: React.MouseEvent, lane: string) => void;
  onMove: (path: string, toLane: string, toIndex: number) => void;
  /** Reorder whole lanes by dragging their headers: `lane` takes the place
   *  `onto` holds. Two names, never an index — see `moveLane`. */
  onMoveLane: (lane: string, onto: string) => void;
  onRestore: (w: Worktree) => void;
  /** Move a worktree out of the Discovered section and into the rail proper. */
  onAdopt: (w: Worktree) => void;
  onEmptyTrash: () => void;
  /** Dropping a dragged worktree onto the trash — bins it (revertible), which is
   *  not a lane move. Receives the dragged worktree's path. */
  onTrashDrop: (path: string) => void;
  /** Worktrees this window has optimistically confirmed for permanent deletion
   *  (see `deletingIds`). Folds into the rendering exactly like the daemon's own
   *  `worktree.deleting` flag, so the two sources can't disagree visually. */
  deleting: ReadonlySet<number>;
  /** Section keys ([`RailGroup.key`]) whose rows are folded away behind their
   *  header. Owned by `useFoldedSections` up in `App`, because a lane rename or
   *  delete has to move the fold with it. */
  folded: ReadonlySet<string>;
  /** Fold this section shut, or open it again. */
  onFold: (sectionKey: string) => void;
}) {
  // The daemon's `deleting` flag starts only once `git worktree remove` is
  // running; a row this window confirmed moments ago is folded in here so it
  // enters the terminal lane on the click. Kept separate from `props.worktrees`
  // (which other consumers read) by decorating a copy, not mutating.
  const worktrees = props.worktrees.map((w) =>
    props.deleting.has(w.id) ? { ...w, deleting: true } : w,
  );
  const groups = railGroups(worktrees, props.lanes);
  // The trash, the terminal deleting lane and the worktrees discovered outside
  // Veld are pinned to the bottom of the rail and never scroll with the rows;
  // everything above them does. Splitting
  // here keeps one render for both halves — `renderGroup` below.
  const dockedKeys = new Set([DISCOVERED_LANE, DELETING_LANE, TRASH_LANE]);
  const scroll = groups.filter((g) => !dockedKeys.has(g.key));
  const docked = groups.filter((g) => dockedKeys.has(g.key));
  // The dock always renders, collapsed or not — the trash header is the point of
  // an always-visible trash, and the collapsed rail draws it too.
  // Drag state is local: it is transient pointer feedback, and lifting it would
  // re-render the pane area on every dragover.
  const [dragPath, setDragPath] = useState<string | null>(null);
  const [dropAt, setDropAt] = useState<{ key: string; index: number } | null>(
    null,
  );
  // The second drag kind: a whole lane by its header. Kept in its own pair of
  // states rather than folded into `dragPath`/`dropAt` with a discriminant,
  // because the two drags have different drop targets and different feedback —
  // and a single "what is being dragged" value made every handler on both sides
  // ask what kind it was before doing anything.
  //
  // Exclusive with the row drag, and structurally so: one `pointerdown` reaches
  // exactly one of the two `start` calls, since a row is not inside a header.
  // Under native drag-and-drop this was a convention instead — each drag's start
  // handler cleared the other's state by hand, because a `dragend` that never
  // arrived could otherwise leave both live and both sets of zones armed.
  const [dragLane, setDragLane] = useState<string | null>(null);
  const [laneDropAt, setLaneDropAt] = useState<number | null>(null);
  // Whether the dock, rather than a section in the list, is the thing under the
  // pointer. It resolves to the same last lane either way; what differs is where
  // the bar can be seen, since the last lane's own bar is inside the scroller and
  // the dock is used precisely when that lane is scrolled out of view.
  const [onDock, setOnDock] = useState(false);
  // Whether the trash is showing everything it holds rather than the newest
  // `TRASH_PREVIEW` and a count for the rest. Local and transient on purpose:
  // this is "let me look for a second", not a preference, and the trash is folded
  // shut by default (`defaultFoldedSections`) — an expansion that outlived the
  // window would quietly restore the unbounded section the cap exists to stop.
  // Which repo's trash the reader has opened, or `null` for "everyone sees the
  // preview". Keyed by repo root rather than a bare boolean because `Rail` is not
  // remounted on a project switch: a flag set on one project's pile carried
  // straight into the next project's trash and drew it fully expanded, which
  // nobody asked for.
  //
  // Local and transient on purpose: this is "let me look for a second", not a
  // preference. The trash is folded shut by default (`defaultFoldedSections`), so
  // an expansion that outlived the window would quietly restore the unbounded
  // section the cap exists to stop. Folding does NOT clear it — the fold is "put
  // it away", and finding a section the way you left it is what every other
  // section in this rail does.
  const [trashOpenFor, setTrashOpenFor] = useState<string | null>(null);
  // Every worktree here belongs to the selected repo (`repo?.worktrees`), so the
  // first row names the project the rail is drawing.
  const railRepo = props.worktrees[0]?.repo_root ?? "";
  const trashCount =
    groups.find((g) => g.key === TRASH_LANE)?.worktrees.length ?? 0;
  const trashExpanded = trashOpenFor === railRepo;
  // The pile the reader opened can go away under them — a restore, or a delete
  // that finished — and a flag left set behind it is not inert: it re-opens the
  // section silently the moment the trash grows past the preview again. Cleared
  // here rather than at each of those call sites, because the count is the thing
  // that actually decides.
  //
  // `trashOpenFor === railRepo` is what makes that count the *right* one.
  // `trashCount` describes the project the rail is drawing, which is not
  // necessarily the project whose trash is open: without the guard, opening
  // project A's trash and then merely looking at project B — whose trash almost
  // always holds nothing — cleared A's flag, so coming back collapsed a pile
  // nothing had happened to.
  //
  // The cost of that guard, stated rather than fixed: a flag is only reclaimable
  // while its own repo is on screen. The rail can see one project's worktrees
  // (`repo?.worktrees`), so if A's trash drains below the preview and refills
  // past it while B is selected — retention expiry, or a bin from another window
  // — coming back to A draws a pile the reader did not open. Clearing on the
  // switch instead would trade a rare wrong-open for a common wrong-close, which
  // is the trade this guard was added to stop making.
  useEffect(() => {
    if (trashOpenFor === railRepo && trashCount <= TRASH_PREVIEW) {
      setTrashOpenFor(null);
    }
  }, [trashCount, trashOpenFor, railRepo]);
  // The rail's orderable sections, in order — the lanes plus the ungrouped
  // bucket, which holds a place among them. The one coordinate space every
  // ordering question below is asked in; see `railOrder`.
  const order = railOrder(props.lanes);
  // Positions of the orderable sections, by the name the daemon stores.
  const laneIndex = new Map(order.map((name, i) => [name, i]));
  /**
   * This section's place in the rail order, or `undefined` for a section that
   * holds none — the main checkout and the three virtual lanes (Detached,
   * Deleting, Trash) are neither draggable nor lane drop targets.
   *
   * **The ungrouped section is not among them.** It has no lane to rename and so
   * is not `editable`, but it does hold a place in the order, and gating this on
   * `editable` was exactly what stopped a group being dragged above it: a
   * section with no index is a section the drop resolver cannot name. `pinned`
   * is the flag that actually asks this question — its own doc says a pinned
   * section "takes no part in ordering" — and `orderKeyOf` is what applies it.
   *
   * Keyed on `key` rather than `lane`, which is safe in a way it was not before
   * [`MAIN_LANE`]. The main checkout's section used to carry the literal key
   * `"main"`, and `main` is a legal lane name, so keying on it gave that pinned
   * section the position of the lane — every drop over the top of the rail
   * resolved there instead of to the first lane. Every virtual section now
   * carries a NUL-prefixed key that no lane name can alias, and `pinned` excludes
   * them before the lookup regardless. The related trap the header's `aria-label`
   * documents for `UNGROUPED_LABEL` is still live, because a label is not a key
   * space.
   */
  const laneAtOf = (g: RailGroup) => {
    const key = orderKeyOf(g);
    return key === null ? undefined : laneIndex.get(key);
  };
  const listRef = useRef<HTMLDivElement>(null);
  const dockRef = useRef<HTMLDivElement>(null);
  /**
   * The dock's inner scroller — the box that actually clips its sections.
   *
   * Separate from [`dockRef`] because the two questions differ once the dock can
   * scroll. "Is the pointer over the dock" is asked of the whole strip, padding
   * included, and is answered by the outer element; "which part of a section is
   * on screen" is a clipping question, and only the scrollport can answer it.
   * Handing `rowTargetAt` the outer box would let it accept a drop against a
   * section scrolled out of view.
   */
  const dockScrollRef = useRef<HTMLDivElement>(null);

  /**
   * The trash reaching for a carried worktree — see `ide/trashReach.ts` for the
   * shape and how it holds on to a pointer it has reached.
   *
   * The shape is the trash's drop target, not only its picture: `aimTrash`
   * measures it, `rowDrag` lets it win over `rowTargetAt`'s answer, and the
   * same numbers paint it, so a release anywhere on the red lands in the trash
   * — including the bump, which rises over rows of the list that are otherwise
   * their own section's targets. The one exception is the zone's arrival and going: those
   * scale and fade the picture only, so for the half-second after pickup the
   * target is the zone at full size while the drawing swells into it.
   *
   * Painted imperatively, straight to the path's `d`, for the reason the rest
   * of the drag feedback compares before it sets state: the pointer moves far
   * more often than the rail is worth re-rendering, and the reach, unlike the
   * caret, changes on every one of those moves — and between them, because it
   * moves on springs (`ide/reachMotion.ts`), stepped by a frame loop that runs
   * only while the zone is still getting somewhere.
   *
   * The shape is an SVG on `.rail-dock` rather than a restyled `.trash-drop`
   * because it has to rise out of the dock: the overlay lives inside
   * `.rail-dock-scroll`, which is a scrollport and clips everything outside it.
   * `.trash-drop` stays as the label and the measure — its box is the zone's
   * body, so the `top: 9px` it takes when Deleting sits above it is honoured here
   * without being restated.
   */
  const trashDropRef = useRef<HTMLDivElement>(null);
  const reachPathRef = useRef<SVGPathElement>(null);
  const dragPointRef = useRef<{ x: number; y: number } | null>(null);
  // Read once per drag, at pickup: the preference does not change mid-gesture,
  // and `onMove` is the hottest path in the rail.
  const reduceMotionRef = useRef(false);
  // Where the zone is and where it is heading, carried across moves and
  // frames: the reach grows from what it had, and lets go of a pointer it had.
  const reachMotionRef = useRef<ReachMotion>(restingMotion());
  // The zone arriving with a drag and going after it. The overlay outlives its
  // drag for as long as the going takes — `trashLeaving` keeps it mounted.
  const presenceRef = useRef<Presence>(goneZone());
  const [trashLeaving, setTrashLeaving] = useState(false);
  const reachFrameRef = useRef<number | null>(null);
  const reachClockRef = useRef<number | null>(null);
  /** The zone's box in the svg's coordinates, and the svg's client offset to
   *  bring a pointer into them — or `null` while the overlay is not mounted. */
  const measureTrash = () => {
    const svg = reachPathRef.current?.ownerSVGElement;
    const drop = trashDropRef.current;
    const scroller = dockScrollRef.current;
    if (!svg || !drop || !scroller) return null;
    const origin = svg.getBoundingClientRect();
    const zone = drop.getBoundingClientRect();
    const clip = scroller.getBoundingClientRect();
    // Clipped to the scrollport the way the overlay itself is, and inset by half
    // the stroke so the 1px outline lands on whole pixels.
    const box = {
      left: zone.left - origin.left + 0.5,
      right: zone.right - origin.left - 0.5,
      top: Math.max(zone.top, clip.top) - origin.top + 0.5,
      bottom: Math.min(zone.bottom, clip.bottom) - origin.top - 0.5,
    };
    return { box, left: origin.left, top: origin.top };
  };
  /** Draws the zone: its shape, scaled about the box's centre and faded by
   *  how far it has arrived. The label fades with it. */
  const paintTrash = (box: ReachBox, shape: Reach) => {
    const path = reachPathRef.current;
    if (!path) return;
    const look = reduceMotionRef.current
      ? { sx: 1, sy: 1, opacity: 1 }
      : presenceLook(presenceRef.current);
    const cx = (box.left + box.right) / 2;
    const cy = (box.top + box.bottom) / 2;
    path.setAttribute("d", reachPath(box, shape));
    path.setAttribute(
      "transform",
      `translate(${cx} ${cy}) scale(${look.sx.toFixed(4)} ${look.sy.toFixed(4)}) translate(${-cx} ${-cy})`,
    );
    path.style.opacity = look.opacity.toFixed(3);
    if (trashDropRef.current) trashDropRef.current.style.opacity = look.opacity.toFixed(3);
  };
  const runTrash = () => {
    if (reachFrameRef.current === null) {
      reachFrameRef.current = requestAnimationFrame(stepTrash);
    }
  };
  /** Whether a dragged row may be dropped on the trash. Not a discovered one:
   *  until it is adopted, adopting is the only thing it offers — and dragging it
   *  into a section is that. */
  const binnable = (path: string) =>
    !worktrees.some((w) => w.path === path && isDiscovered(w));
  /** Where a row released at (`x`, `y`) lands: the trash for anywhere on its
   *  zone, otherwise whatever `rowTargetAt` measures. */
  const rowDropAt = (overTrash: boolean, x: number, y: number) =>
    overTrash ? { key: TRASH_LANE, index: 0 } : rowTargetAt(x, y);
  /** The same, for a pointer that moved there: aims the zone at it first. The
   *  rows are measured before the zone is, and both before it is painted, so a
   *  move reads layout once instead of forcing it again after the paint. */
  const aimDropAt = (x: number, y: number, path: string) => {
    const row = rowTargetAt(x, y);
    return binnable(path) && aimTrash(x, y) ? { key: TRASH_LANE, index: 0 } : row;
  };
  const showDropAt = (at: ReturnType<typeof rowDropAt>) =>
    setDropAt((prev) =>
      prev?.key === at?.key && prev?.index === at?.index ? prev : at,
    );
  /** Moves the zone's aim to a pointer at client (`x`, `y`), repaints it, and
   *  says whether the pointer is on it. Measuring the same point again changes
   *  nothing. Reduced motion keeps the zone the box it always was — as a target
   *  too — and never starts the frame loop. */
  const aimTrash = (x: number, y: number) => {
    const at = measureTrash();
    if (!at) return false;
    const { box } = at;
    const px = x - at.left;
    const py = y - at.top;
    if (reduceMotionRef.current) {
      const flat = { lift: 0, cx: 0, tx: 0, h: 0 };
      paintTrash(box, flat);
      return reachContains(box, flat, px, py);
    }
    const motion = aimReach(reachMotionRef.current, box, px, py);
    reachMotionRef.current = motion;
    paintTrash(box, shownReach(motion, box));
    if (!reachSettled(motion) || presenceMoving(presenceRef.current)) runTrash();
    return motion.over;
  };
  /** One frame of the zone's springs. Mid-drag, for the pointer where it last
   *  was: the zone can reach a pointer that has stopped, and let go of one, so
   *  the drop target is re-resolved whenever the frame changes which side it is
   *  on. After the drag, only the going — the shape it had stays put. */
  const stepTrash = (now: number) => {
    reachFrameRef.current = null;
    const at = measureTrash();
    if (!at) {
      reachClockRef.current = null;
      // Nothing left to draw it on — the dock went with a collapsing rail — and
      // no drag to come back for: the going is over.
      if (dragPointRef.current === null) {
        stopTrash();
        setTrashLeaving(false);
      }
      return;
    }
    const last = reachClockRef.current;
    reachClockRef.current = now;
    const dt = last === null ? 1 / 60 : (now - last) / 1000;
    const point = dragPointRef.current;
    let motion = reachMotionRef.current;
    if (point) {
      const before = motion;
      motion = stepReach(before, at.box, point.x - at.left, point.y - at.top, dt);
      reachMotionRef.current = motion;
      if (motion.over !== before.over) showDropAt(rowDropAt(motion.over, point.x, point.y));
    }
    const presence = stepPresence(presenceRef.current, dt);
    presenceRef.current = presence;
    paintTrash(at.box, shownReach(motion, at.box));
    if (presenceGone(presence)) {
      stopTrash();
      setTrashLeaving(false);
    } else if ((point && !reachSettled(motion)) || presenceMoving(presence)) {
      runTrash();
    } else {
      reachClockRef.current = null;
    }
  };
  /** Stops the frame loop and puts the zone back at rest, gone. */
  const stopTrash = () => {
    if (reachFrameRef.current !== null) cancelAnimationFrame(reachFrameRef.current);
    reachFrameRef.current = null;
    reachClockRef.current = null;
    reachMotionRef.current = restingMotion();
    presenceRef.current = goneZone();
  };
  /** The drag is over, however it ended: the zone goes — unless reduced motion
   *  asked for it simply to be gone, or it was never drawn. */
  const leaveTrash = () => {
    if (reduceMotionRef.current || !reachPathRef.current) {
      stopTrash();
      return;
    }
    presenceRef.current = leave(presenceRef.current);
    setTrashLeaving(true);
    runTrash();
  };
  useEffect(() => stopTrash, []);
  // A render mid-drag is the first moment the overlay and the path exist (pickup
  // sets `dragPath`, and the move that crossed the threshold ran before the
  // commit), and any later render may have moved the trash — rows arriving,
  // Deleting appearing above it. Re-aiming after each is a handful of rects.
  useLayoutEffect(() => {
    const at = dragPointRef.current;
    if (dragPath !== null && at) showDropAt(aimDropAt(at.x, at.y, dragPath));
  });

  /**
   * The section a pointer at `clientY` is aiming at, or `null` when the pointer is
   * outside both the list and the dock.
   *
   * Never `null` for want of somewhere to land: [`railOrder`] always names the
   * ungrouped section, so even a repo that has defined no groups has exactly one
   * orderable section and the rail is never a column with no targets in it.
   *
   * Measured against the sections' geometry rather than resolved from the
   * element under the pointer, and that is the whole point. Per-element hit
   * testing made the gesture directional: the 9px gutters, the list's padding
   * and everything below the last lane belonged to no section at all, so "pull
   * it to the bottom and let go" landed on nothing, and a downward drag
   * registered only where a section happened to be under the pointer.
   *
   * What this does **not** remove is the travel a downward move costs. The
   * dragged lane keeps its place and its height while it is carried, so the
   * pointer has to clear its own section's bottom before the lane below is the
   * answer, while the lane above is one pixel past the header it was grabbed by.
   * That is the price of not reflowing the rail under a pointer that is aiming
   * at it; the bar tracks the whole way, so it is visible rather than silent.
   *
   * The DOM read lives here and the choice lives in `laneDropTarget`, which has
   * the tests: this mapping is the part that was wrong in every attempt at the
   * feature, and it is the part a rendered component cannot pin.
   *
   * `data-lane-index` rather than refs because the sections are rendered by a
   * plain map and the count changes as lanes come and go; the query runs on
   * dragover, over a handful of elements.
   */
  const laneTargetAt = (clientY: number): number | null => {
    const list = listRef.current;
    if (!list) return null;
    const sections = [
      ...list.querySelectorAll<HTMLElement>("[data-lane-index]"),
    ].map((el) => ({
      index: Number(el.dataset.laneIndex),
      bottom: el.getBoundingClientRect().bottom,
    }));
    return laneDropTarget(sections, clientY);
  };
  // Suppresses the rail's width transition for the duration of a resize drag. The
  // transition exists for the collapse/expand toggle, where 236px→54px should
  // animate; during a drag it re-animates on every pointer move, so the edge
  // visibly lags behind the cursor instead of tracking it.
  const [resizing, setResizing] = useState(false);
  const endDrag = () => {
    dragPointRef.current = null;
    leaveTrash();
    setDragPath(null);
    setDropAt(null);
    setDragLane(null);
    setLaneDropAt(null);
    setOnDock(false);
  };
  // Dropping is disabled while the rail is collapsed. A collapsed row shows only a
  // marker, so there is no way to see *where* a drop would land — and a reorder
  // whose result you cannot see is a reorder you did not mean.
  const canDrag = props.wide;

  /** Whether this section accepts a dropped worktree. Pinned sections are
   *  normally not drop targets (they take no part in ordering) — the **trash is
   *  the exception**: it is a destination in its own right, where a drop bins the
   *  dragged worktree rather than positioning it. */
  const canDropOn = (group: RailGroup) => !group.pinned || group.key === TRASH_LANE;

  /**
   * Which section a pointer at (`x`, `y`) is over and which slot in it, or
   * `null` for a pointer that is over no section at all.
   *
   * Two DOM reads and one pure choice, the same shape as [`laneTargetAt`]: the
   * section is the one whose box contains the point, the slot is
   * [`insertionTarget`] over that section's rows. What replacing per-element
   * drop zones with this buys is the append. A row's zone had to stop
   * propagation — otherwise the section's own zone fired too and the caret
   * flickered between the two — so the section never saw a pointer that was over
   * a row, and a flex column has no blank space under its last child to aim at;
   * between them, the only way to append to a lane was the lower half of its
   * final row, exactly. Resolved geometrically, the section's padding and
   * everything below its last row mean "at the end", which is what they look
   * like they mean.
   *
   * `null` is an ordinary answer rather than something inferred. Native
   * drag-and-drop had no way to ask *would anything take this*, so the rail read
   * `defaultPrevented` as a claim between its own handlers and mounted a window
   * listener to retract a caret the pointer had left behind; here, "over
   * nothing" is what the function returns.
   *
   * The trash resolves like any other section and then ignores the index:
   * dropping there is a bin, not a position.
   */
  const rowTargetAt = (
    x: number,
    y: number,
  ): { key: string; index: number } | null => {
    // The two containers are tested separately, and only while the point is
    // inside one of them. `getBoundingClientRect` is layout, not clipping: a
    // section scrolled out of the list still reports a box, and without this a
    // pointer over the dock could be answered by whichever section happens to
    // overhang it. Clipping each section to its container is the same guard one
    // level down, for a section that is only half in view.
    for (const container of [listRef.current, dockScrollRef.current]) {
      if (!container) continue;
      const outer = container.getBoundingClientRect();
      if (x < outer.left || x > outer.right) continue;
      if (y < outer.top || y > outer.bottom) continue;
      for (const el of container.querySelectorAll<HTMLElement>("[data-group-key]")) {
        const box = el.getBoundingClientRect();
        if (y < Math.max(box.top, outer.top)) continue;
        if (y > Math.min(box.bottom, outer.bottom)) continue;
        const group = groups.find((g) => g.key === el.dataset.groupKey);
        // A section that takes no drop is not a miss to look past — it is the
        // answer, and the answer is "nowhere".
        if (!group || !canDropOn(group)) return null;
        const rows = [...el.querySelectorAll<HTMLElement>("[data-row]")].map(
          (row) => row.getBoundingClientRect(),
        );
        return { key: group.key, index: insertionTarget(rows, y) };
      }
    }
    return null;
  };

  /**
   * Where a carried lane would land for a pointer at (`x`, `y`): a lane index,
   * plus whether the **dock** is the thing under the pointer.
   *
   * Inside the scroller the answer is the list's geometry, resolved once for the
   * whole column rather than per section — a dragged lane always has somewhere
   * to land, which per-section targets could not promise. Dropping a lane means
   * displacement, it takes the target lane's place, so there is no midpoint to
   * consult: a lane is a block, and unlike a row it has no "above me" and "below
   * me" halves. Which side the bar is drawn on is a rendering question, answered
   * from the travel direction in `renderGroup`.
   *
   * The dock is answered first and answered flatly: **always the last lane,
   * never the geometry**. It sits *outside* the scroller, and
   * `getBoundingClientRect` is layout rather than clipping — a section below the
   * fold has a bottom below the dock's own Y, so running the dock's pointer
   * through `laneTargetAt` picks whichever section happens to overhang instead
   * of the last lane. That is wrong exactly when the dock target is useful: a
   * rail long enough to scroll, scrolled up, with the last lane off-screen. The
   * dock means "the bottom", so it says so directly — its whole area, the Trash
   * header included, because a dock that answered differently depending on which
   * of its two sections you were over would be a distinction nothing on screen
   * makes. `dock` is also what makes it draw its own bar, since the last lane's
   * own bar lives inside the scroller and is out of sight in that very case.
   *
   * `null` only for a pointer outside both. There is no "rail with nothing to aim
   * at" case: [`railOrder`] always names the ungrouped section, so even a repo
   * that has defined no groups has one orderable section.
   */
  const laneTargetAtPoint = (
    x: number,
    y: number,
  ): { index: number; dock: boolean } | null => {
    const inside = (el: HTMLElement | null) => {
      if (!el) return false;
      const box = el.getBoundingClientRect();
      return x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
    };
    if (inside(dockRef.current)) {
      return { index: order.length - 1, dock: true };
    }
    if (!inside(listRef.current)) return null;
    const to = laneTargetAt(y);
    return to === null ? null : { index: to, dock: false };
  };

  /**
   * The two rail drags, on the shared press-move-release substrate.
   *
   * Each is a resolver and four callbacks, and the resolver runs twice: once per
   * move to draw the target, once more on release to commit it. That repetition
   * is the point — the caret and the write answer the same question with the
   * same code, so the rail cannot commit a drop it was not showing.
   *
   * `endDrag` before the write in both, because both writes re-render the rail
   * and the feedback for a gesture that is over should not survive into it.
   */
  const rowDrag = usePointerDrag<string>({
    onBegin: (path) => {
      reduceMotionRef.current =
        window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;
      // From wherever the last drag's zone had got to in going, if it is still
      // on screen: a quick second pickup picks the same zone back up.
      const presence = presenceRef.current;
      stopTrash();
      presenceRef.current = arrive(presence);
      setTrashLeaving(false);
      setDragPath(path);
    },
    // Only when the answer changed. `pointermove` fires far more often than the
    // caret can move, and the rail is a big subtree to re-render for a target
    // that is still the same row's top half; returning the previous object makes
    // React bail out of the render entirely.
    onMove: (path, x, y) => {
      dragPointRef.current = { x, y };
      showDropAt(aimDropAt(x, y, path));
    },
    onDrop: (path, x, y) => {
      const at = aimDropAt(x, y, path);
      endDrag();
      if (at === null) return;
      // The trash is a destination, not a position — the index is thrown away.
      if (at.key === TRASH_LANE) props.onTrashDrop(path);
      else props.onMove(path, at.key, at.index);
    },
    onCancel: endDrag,
    scroller: () => listRef.current,
  });

  const laneDrag = usePointerDrag<string>({
    onBegin: setDragLane,
    onMove: (_lane, x, y) => {
      const at = laneTargetAtPoint(x, y);
      setLaneDropAt(at?.index ?? null);
      setOnDock(at?.dock ?? false);
    },
    onDrop: (lane, x, y) => {
      const at = laneTargetAtPoint(x, y);
      endDrag();
      const onto = at === null ? undefined : order[at.index];
      if (onto === undefined) return;
      // `moveLane` returns null for a lane dropped on itself, so a no-op drop
      // costs nothing here and needs no guard of its own.
      props.onMoveLane(lane, onto);
    },
    onCancel: endDrag,
    scroller: () => listRef.current,
  });

  /**
   * Render one rail section — a lane, a user lane, or one of the two
   * pinned bottom lanes (trash / deleting). Shared by the scrollable list
   * and the bottom dock, so a lane and the trash render identically; they
   * differ only in where they live, not in how a row looks.
   */
  const renderGroup = (group: RailGroup) => {
    const laneAt = laneAtOf(group);
    // What this section is called in the rail order, or `null` if it holds no
    // place in it. Also the drag's payload: the ungrouped bucket travels under
    // its stored name, not under its (empty) group key.
    const orderKey = orderKeyOf(group);
    // Two different sections carry a ⋮, and for two different reasons: a real
    // lane has an identity to rename and delete, and any section with worktrees
    // in it has a set to move or bin. `editable || bulk` is the union rather
    // than either flag, because the ungrouped section has only the second — see
    // `RailGroup.bulk`.
    const hasMenu = group.editable || group.bulk;
    // "Menu for group X" is wrong on the ungrouped section: it is not a group,
    // and calling it one in the accessible name contradicts the ＋ beside it,
    // which says "not in a group".
    const menuLabel = group.editable
      ? `Menu for group ${group.label}`
      : `Menu for ${group.label}`;
    // The rail's *other* collapse. Folding is a header gesture, so it exists only
    // where a header does: never on the main checkout's headerless section. The
    // collapsed rail draws the same headers in miniature — disclosure and count —
    // so a section is folded in both modes, by the one stored fold.
    const hasHeader = group.label !== null;
    const folded = hasHeader && props.folded.has(group.key);
    // What the section draws, which is everything it holds except in an
    // unexpanded trash. `hidden` is 0 for every other section — it is what the
    // control prints, not what decides whether to draw one, which is why the
    // control below tests the key and the count instead (see `trashPreview`).
    // The header's own count, the empty-lane placeholder and the reductions
    // below still read `group.worktrees`, because those speak for the section,
    // not for what is on screen. Computed here, ahead of them, because
    // `holdsActive` asks whether the selected row was actually drawn.
    const { rows, hidden } =
      group.key === TRASH_LANE
        ? trashPreview(group.worktrees, trashExpanded)
        : { rows: group.worktrees, hidden: 0 };
    // The control's one sentence, said the same way in the tooltip and in the
    // accessible name — which starts with the visible text, so a voice-control
    // user can activate it by reading it out (WCAG 2.5.3).
    const trashMoreLabel = trashExpanded
      ? `Fewer — show only the ${TRASH_PREVIEW} most recently trashed`
      : `+${hidden} — show ${hidden} more trashed worktree${hidden === 1 ? "" : "s"}`;
    // Everything below is computed only for a section that is actually hiding
    // rows. Each walks every worktree in the section — its runs, then its
    // sessions — and an open section already says all of it on the rows.
    //
    // The same reductions the rows use, not parallel ones: `sectionAttention`
    // shares `attentionStatus` with the row's own alert, and `groupState` is what
    // the project squares already aggregate with. A header that stands in for
    // rows must not be able to disagree with them.
    // Rows another window holds show no state (see `showsState` on the row), so
    // they are left out of both reductions below — or a folded header would
    // report an alert that no row carries once it is unfolded.
    const ownRows = group.worktrees.filter((w) => !props.elsewhere.has(w.id));
    const hiddenAlert = folded
      ? sectionAttention(props.envs, ownRows)
      : null;
    // The one thing a row says in red, and the only one it says with no glyph of
    // its own: a permanent delete that failed leaves the row behind with git's
    // reason printed across it. `sectionAttention` cannot see it — that reduction
    // is about runs, and it skips trashed rows on purpose — so folded, the row
    // that most needs answering would have been the one thing a fold silenced
    // completely. The trash now starts folded, which is exactly where those rows
    // pile up. Not only the trash, either: a failed delete *untrashes* the
    // worktree so it rejoins its own lane, so any folded section can hold one.
    //
    // It borrows the header's triangle, which already means "something in here is
    // wrong", because a header has no red row to turn. One triangle, never two —
    // when a run has failed in here as well, the single tooltip names both.
    const hiddenRemoveError =
      folded && group.worktrees.some((w) => w.trash_error !== "");
    // Where you are, when the fold has hidden it. The rail answers two questions —
    // where am I, and where else could I be — and a section folded over the
    // selected worktree answered neither: no row carried `.active`, so the rail
    // showed nothing selected at all. It is not an exotic state. Folding the
    // section you are working in reaches it, and so does landing in an
    // already-folded one from ⌘K, a notification, or the worktree the URL
    // restores on load — and, since the trash draws only its newest
    // [`TRASH_PREVIEW`], a selected worktree binned three bins ago, which is why
    // this asks whether the row was *drawn* rather than only whether the section
    // is folded. Same rule as the alert and the activity glyph — the
    // header carries what the hidden row would have said, in that row's own
    // language — which is why it is the row's accent rather than a fourth glyph:
    // "you are here" is not news to be listed beside the others.
    const holdsActive =
      group.worktrees.some((w) => w.id === props.active?.id) &&
      (folded || !rows.some((w) => w.id === props.active?.id));
    const hiddenInbox = folded
      ? inbox.groupState(
          // Trashed rows are silent here for the reason they are silent on a row
          // and on a project square: those directories are on their way off the
          // disk, so news about one offers nothing to do. In the trash section
          // that is every row, which is the intent — a folded trash reports a
          // count and nothing else.
          new Set(ownRows.filter((w) => !w.trashed_at).map((w) => w.id)),
          props.showWorking,
        )
      : null;
    // Same collision rule the ⋮ and the ＋ follow: `UNGROUPED_LABEL` is itself a
    // legal lane name, so only a real lane may be called a "group" in an
    // accessible name.
    const foldTarget = group.editable ? `group ${group.label}` : group.label;
    const foldLabel = folded ? `Unfold ${foldTarget}` : `Fold ${foldTarget}`;
    // Both header glyphs are decorative — `aria-hidden`, like the row's — so the
    // header's one focusable control carries what they mean. Without it, folding a
    // section would make its news inaudible rather than merely smaller.
    const hiddenNotes: string[] = [];
    // Worded for whichever thing is hiding the row, because the note is attached
    // to the fold button and the fold is not always the answer: past
    // `TRASH_PREVIEW` the section is open and the "+N" is what reveals it, so
    // "in here" on a control already announcing itself expanded would point at
    // the wrong gesture.
    if (holdsActive) {
      hiddenNotes.push(
        folded
          ? "the selected worktree is in here"
          : "the selected worktree is behind the +N",
      );
    }
    if (hiddenAlert !== null) {
      hiddenNotes.push(
        hiddenAlert === "recovering" ? "a node is being restarted" : "a run failed",
      );
    }
    if (hiddenRemoveError) hiddenNotes.push("a worktree could not be deleted");
    const inboxNote = hiddenInbox === null ? undefined : inboxDescription(hiddenInbox);
    if (inboxNote !== undefined) hiddenNotes.push(inboxNote);
    // What the one triangle is for, spelled out in the tooltip rather than left
    // to the colour. Two reasons can hold at once and both are actionable, so
    // both are said.
    const alertReasons: string[] = [];
    if (hiddenAlert === "recovering") {
      alertReasons.push(
        "veld is restarting a node in a hidden worktree that keeps failing its liveness probe",
      );
    } else if (hiddenAlert !== null) {
      alertReasons.push("a run in a hidden worktree failed");
    }
    if (hiddenRemoveError) {
      alertReasons.push("a hidden worktree could not be deleted");
    }
    // Whether a dragged worktree would land in this section right now. Named
    // because two things are drawn from it and they must agree: the section's
    // own wash, and — in the trash — whether its drop overlay is an offer or a
    // confirmation.
    const dropInto =
      dragPath !== null && canDropOn(group) && dropAt?.key === group.key;
    // Where the dragged lane would land, drawn in the gutter beside the hovered
    // section. Which side is the travel direction: carrying a lane *up* onto this
    // one puts it above, carrying it *down* puts it below. Exactly one section
    // ever draws a bar, so two of them cannot render the same gutter twice — and
    // hovering the dragged lane itself draws none, which is honest, because
    // dropping there is the one move that does nothing.
    const from = dragLane === null ? undefined : laneIndex.get(dragLane);
    let laneDropSide: "before" | "after" | null = null;
    // While the dock owns the hover it draws the bar itself, so the last lane
    // must not draw a second one for the same target.
    if (!onDock && laneAt !== undefined && from !== undefined && laneDropAt === laneAt) {
      if (from > laneAt) laneDropSide = "before";
      else if (from < laneAt) laneDropSide = "after";
    }
    return (
          <div
            key={group.key}
            className={`rail-group${group.key === TRASH_LANE ? " trash" : ""}${group.key === DELETING_LANE ? " deleting" : ""}${group.key === DISCOVERED_LANE ? " discovered" : ""}${folded ? " folded" : ""}${
              // Lit while a drag is over this section, so the target reads as a
              // whole area and not only as a caret between two rows. This is the
              // only feedback an EMPTY lane can give.
              //
              // Never the trash: it draws its own target over the whole section
              // (`.trash-drop` below), and a wash underneath would be a second
              // outline saying the same thing in the same colour.
              dropInto && group.key !== TRASH_LANE ? " drop-in" : ""
            }${orderKey !== null && dragLane === orderKey ? " lane-dragging" : ""}${laneDropSide === "before" ? " lane-drop-before" : ""}${laneDropSide === "after" ? " lane-drop-after" : ""}`}
            /* What `rowTargetAt` measures a row drop against: the box is the
               section, and the rows inside it are the slots. Every section
               carries one, droppable or not — a pinned lane the drag cannot
               enter has to be able to say so, and a section that carried no key
               would instead be looked straight through. */
            data-group-key={group.key}
            /* What `laneTargetAt` measures. Every section that holds a place in
               the rail order carries one — which now includes the ungrouped
               section, and is the whole of letting a group be dropped above it.
               The pinned sections carry none, so a pointer over the trash or a
               pending removal resolves to the nearest orderable section instead. */
            data-lane-index={laneAt}
          >
            {hasHeader && (
              <div
                title={props.wide ? undefined : (group.label ?? undefined)}
                className={`lane-head${orderKey !== null && canDrag ? " draggable" : ""}${folded ? " folded" : ""}${holdsActive ? " holds-active" : ""}`}
                /* The header IS the handle — the whole bar, not a grip icon
                   beside the name. A lane's header is already the thing that
                   stands for the lane (it is where the menu and the ＋ live), and
                   a rail this narrow cannot spare a third control per section.
                   The nested buttons drag it too, which is harmless: they act on
                   click, and a drag that starts on one is still a drag of the
                   lane it belongs to.

                   Any section that holds a place in the rail order, and only
                   expanded: that includes the ungrouped section, which is not a
                   lane but does have a position, and excludes the pinned ones,
                   which do not. The collapsed rail's
                   miniature header has no handler — so a header with none is how
                   "this one does not move" is said. */
                onPointerDown={
                  orderKey !== null && canDrag
                    ? (e) => laneDrag.start(e, orderKey)
                    : undefined
                }
                onContextMenu={
                  hasMenu && props.wide ? (e) => props.onLaneMenu(e, group.lane) : undefined
                }
                /* The whole bar folds, not only the chevron on it. A section
                   header is the biggest thing in the rail and the disclosure
                   beside it is 12px, so aiming at the triangle was work the bar
                   could absorb — and the bar is already the section's stand-in
                   everywhere else (it carries the menu, the ＋, and the drag).

                   Anything that is its own control keeps its own meaning.
                   `.lane-fold` stops propagation and never arrives here; the ＋
                   and the ⋮ do not, and this guard is what keeps creating a
                   worktree or opening the lane menu from also folding the
                   section out from under the click. Matched on `closest` rather
                   than on `e.target` itself, because the click usually lands on
                   the SVG *inside* the button.

                   **This selector is the contract for anything added to this
                   header.** It is an allowlist, not a behavioural test: a new
                   control that is none of these fires its own handler *and*
                   folds the section, and nothing catches that — there is no
                   component test in this package and it type-checks fine. The
                   form elements are listed although the header has none today
                   precisely because they are what gets reached for next (a
                   Mantine `Checkbox` is an `<input>`); a control that is a
                   styled `<div>` has to be added here by hand.

                   Deliberately NOT `role="button"` + `tabIndex` on this div.
                   The header already contains the real control — a focusable
                   button carrying `aria-expanded` and the fold's accessible
                   name — and wrapping it in a second one would put the same
                   action in the tab order twice and announce a button inside a
                   button. This is a mouse convenience laid over a control that
                   already exists, which is the one shape where a click target
                   that cannot be focused is honest rather than a hole.

                   A drag of this same bar does not also fold it — and that is
                   now something the drag arranges rather than something the
                   browser does. A native drag ended without a `click`; a pointer
                   drag ends in an ordinary `pointerup` and would produce one, so
                   `usePointerDrag` swallows exactly one click in the capture
                   phase at the end of every drag. Without it, every lane reorder
                   would also fold the lane it had just moved. */
                onClick={(e) => {
                  if (
                    (e.target as Element).closest(
                      'button, a, input, select, textarea, [role="button"], [role="menuitem"]',
                    ) === null
                  ) {
                    props.onFold(group.key);
                  }
                }}
              >
                {/* The disclosure, leading the header and always drawn — open or
                    shut, never revealed on hover. It is the one control here that
                    changes what the section *shows* rather than what it contains,
                    which is why it sits ahead of the ＋ and the ⋮ rather than
                    among them. */}
                <Tooltip label={foldLabel}>
                  <button
                    type="button"
                    className="lane-fold"
                    aria-label={foldLabel}
                    aria-expanded={!folded}
                    aria-description={
                      hiddenNotes.length > 0 ? hiddenNotes.join(", ") : undefined
                    }
                    /* The header is also the lane's drag handle and its
                       right-click target, so a click here has to be only this. */
                    onClick={(e) => {
                      e.stopPropagation();
                      props.onFold(group.key);
                    }}
                  >
                    {folded ? (
                      <IconChevronRight size={12} />
                    ) : (
                      <IconChevronDown size={12} />
                    )}
                  </button>
                </Tooltip>
                {props.wide && (
                <span
                  className="lane-name"
                  title={
                    group.key === HANDOFF_LANE
                      ? "Worktrees an agent or a script made for you with `veld ide worktree new`. One marked with an hourglass is waiting for you — opening it shows the task it was handed (or, with the review turned off in Settings › Git, starts its agent on it); the rest have started already. Drag a row into a group to file it."
                      : undefined
                  }
                >
                  {group.label}
                </span>
                )}
                {/* How many rows are behind the header, and only while there are
                    rows behind it. A count on an open section restated what the
                    rows immediately below it already say — which is why the header
                    carried none before this, and why `.lane-name` had the auto
                    margin the count used to hold. Zero is rendered too: an empty
                    folded section still has to say that it is empty. */}
                {folded && (
                  <span className="lane-count">
                    {/* Bare in the collapsed rail, where the parentheses cost the
                        width the header's glyphs need. */}
                    {props.wide ? `(${group.worktrees.length})` : group.worktrees.length}
                  </span>
                )}
                {/* What the hidden rows would have said, in the vocabulary they
                    would have said it in — the same filled triangle and the same
                    activity glyph, so a folded section is read with the language
                    already learned from the rows.

                    Indicators, never buttons. A section stands for several
                    worktrees, so a click here would have to pick one of them
                    silently; the row's own alert can be clicked precisely because
                    it speaks for exactly one. The disclosure is the action. */}
                {alertReasons.length > 0 && (
                  <Tooltip
                    label={`${group.label} — ${alertReasons.join("; ")}. Unfold to see which.`}
                    multiline
                    w={260}
                  >
                    <span
                      className={`lane-alert ${hiddenAlert ?? "failed"}`}
                      aria-hidden="true"
                    >
                      <IconAlertTriangleFilled size={11} />
                    </span>
                  </Tooltip>
                )}
                {hiddenInbox !== null && (
                  <InboxIcon summary={hiddenInbox} label={group.label ?? ""} />
                )}
                {/* Creating happens *into a lane*, and this is the whole of the
                    rail's create affordance: the single "+" that used to sit in
                    the toolbar could only ever mean "ungrouped", so filing a new
                    checkout was always create-then-drag. One button per section
                    that can hold a worktree removes the second step and makes the
                    destination the thing you clicked.

                    Always visible for the same two reasons `.lane-edit` is (see
                    its note): a hover-revealed control discovers nothing, and it
                    cannot be reached by keyboard. */}
                {props.wide && group.addable && (
                  <Tooltip
                    label={
                      group.lane === ""
                        ? "New worktree, not in a group"
                        : `New worktree in ${group.lane}`
                    }
                  >
                    <button
                      type="button"
                      className="lane-edit"
                      /* Described by the *lane*, not by the header text, because
                         `UNGROUPED_LABEL` is itself a legal lane name — a repo with
                         a lane called "Worktrees" would otherwise give two sections
                         byte-identical accessible names, which a screen reader
                         cannot tell apart at all. */
                      aria-label={
                        group.lane === ""
                          ? "New worktree, not in a group"
                          : `New worktree in group ${group.lane}`
                      }
                      onClick={(e) => {
                        e.stopPropagation();
                        props.onAdd(group.lane);
                      }}
                    >
                      <IconPlus size={12} />
                    </button>
                  </Tooltip>
                )}
                {/* The trash's own action, in the place a lane keeps its menu:
                    emptying it is the only thing the section as a whole can do. */}
                {props.wide && group.key === TRASH_LANE && (
                  <Tooltip label="Delete everything in the trash">
                    <button
                      type="button"
                      className="lane-edit"
                      aria-label="Empty the trash"
                      onClick={(e) => {
                        e.stopPropagation();
                        props.onEmptyTrash();
                      }}
                    >
                      <IconTrash size={12} />
                    </button>
                  </Tooltip>
                )}
                {/* Right-click alone is not an affordance — nothing on screen says
                    the header has a menu. The same ⋮ the rows carry, so the two read
                    as the same gesture. Not on the pinned sections: the trash
                    lane carries its own batch button instead, and a removal in
                    flight has no menu at all. */}
                {props.wide && hasMenu && (
                  <Tooltip label={menuLabel}>
                    <button
                      type="button"
                      className="lane-edit"
                      aria-label={menuLabel}
                      onClick={(e) => {
                        e.stopPropagation();
                        props.onLaneMenu(e, group.lane);
                      }}
                    >
                      <IconDotsVertical size={12} />
                    </button>
                  </Tooltip>
                )}
              </div>
            )}
            {/* An empty lane needs a target you can see and hit. Without this the
                only droppable area was the header's few pixels of margin, so a lane
                you had just made looked like it refused worktrees. The trash is a
                drop target too — dropping a worktree on it bins it — so an empty
                trash needs the same affordance, saying plainly that worktrees can
                be dropped here. */}
            {/* Not while folded: a folded section is a header and nothing else,
                and a "drop here" placeholder under one would be a second, taller
                thing on screen than the section it belongs to. The drop still
                lands — the section itself is the target. */}
            {/* A create in flight, where its row is going to land: the top of
                the section whose "＋" was clicked, wearing the marker the dialog
                showed. **It opens like any row** — onto what the create is
                doing (`CreatingView`) — and the dialog lands on it (`land`). */}
            {!folded &&
              group.addable &&
              creatingIn(props.creating, group.lane).map((c) => (
                <div
                  key={c.key}
                  ref={(el) => {
                    if (el) land(c.key, el);
                  }}
                  role="button"
                  tabIndex={0}
                  aria-current={props.openCreate === c.key ? true : undefined}
                  className={`wt-row creating${props.openCreate === c.key ? " active" : ""}${props.wide ? "" : " slim"}`}
                  title={`${c.label} — being created`}
                  aria-busy="true"
                  onClick={() => props.onOpenCreate(c.key)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      props.onOpenCreate(c.key);
                    }
                  }}
                >
                  {props.wide ? (
                    <>
                      <span className="wt-mark">
                        <WorktreeMark
                          settings={props.settings}
                          worktree={{ emoji: c.emoji, marker_color: c.markerColor }}
                        />
                      </span>
                      <span className="wt-alias">{c.label}</span>
                      <Loader size={12} className="wt-creating-spinner" />
                    </>
                  ) : (
                    <Loader size={12} className="wt-creating-spinner" />
                  )}
                </div>
              ))}
            {!folded &&
              canDropOn(group) &&
              group.worktrees.length === 0 &&
              !(group.addable && creatingIn(props.creating, group.lane).length > 0) && (
              group.addable ? (
                /* The addable empty lane is the lane's own "＋": clicking the
                   whole placeholder files into the same lane a header "＋" would,
                   so the two ways in are one target. The trash's empty state
                   (below) is a drop target only — there is no "＋" in the trash. */
                <button
                  type="button"
                  className="lane-empty"
                  onClick={(e) => {
                    e.stopPropagation();
                    props.onAdd(group.lane);
                  }}
                  aria-label={
                    group.lane === ""
                      ? "New worktree, not in a group"
                      : `New worktree in group ${group.lane}`
                  }
                >
                  {!props.wide
                    ? <IconPlus size={12} />
                    : dragPath
                    ? "Drop here"
                    : // Both ways in, named. An empty lane is exactly where
                      // someone reaches for "＋", and the placeholder used to
                      // offer only the drag — now the whole thing is the button.
                      "Empty — drag one in or click to add one"}
                </button>
              ) : (
                <div
                  className="lane-empty"
                  title={props.wide ? undefined : "Empty — drag a worktree in"}
                >
                  {!props.wide ? "–" : dragPath ? "Drop here" : "Empty — drag a worktree in"}
                </div>
              )
            )}
            {!folded && rows.map((w, index) => {
              // The trash draws no insertion caret. Everywhere else a drop is a
              // *position* and the caret says which one; a drop on the trash is a
              // destination — `dropZone` hands it to `onTrashDrop` and throws the
              // index away — so a bar promising a slot between two rows would be
              // offering an order the drop does not keep. Nothing in the trash is
              // sorted, and the section's own wash already says the drop lands.
              const ordered = group.key !== TRASH_LANE;
              const caretHere =
                ordered &&
                dropAt !== null &&
                dropAt.key === group.key &&
                dropAt.index === index;
              // The append caret rides on the last row, because a caret after the
              // final element has no following sibling to attach to.
              const caretAfter =
                ordered &&
                dropAt !== null &&
                dropAt.key === group.key &&
                index === rows.length - 1 &&
                dropAt.index >= rows.length;
              const runs = runsForWorktree(props.envs, w);
              const status = worktreeStatus(runs);
              const running = status !== "stopped";
              const pending = props.pendingFor(w);
              const live = activeRun(runs);
              // The whole reason the run status dot could be deleted: `pending` is
              // only set by a click in THIS window, so a run coming up from the
              // CLI, from another window, or already starting when the window
              // opened had no transition signal on the *control* at all. Shared
              // with the top bar, which had the same gap.
              const spinner = spinnerAction(pending, live);
              // Every live run of the worktree, not only the one `activeRun`
              // picks. A directory can hold several environments at once — an
              // agent's alongside a human's — and `status` reports the healthiest
              // of them, so a sibling that failed or is stuck recovering had no
              // affordance here at all while the picked run stayed green.
              const liveAll = liveRuns(runs);
              const worst = worstStatus(liveAll);
              // Which status the alert affordance describes — the thing that
              // actually needs looking at, which may not be the picked run — or
              // `null` for a row with nothing to flag. Shared with the folded
              // section header, which stands in for rows like this one and must
              // reduce the same two questions the same way.
              const alertStatus = attentionStatus(runs);
              // The run's own status, verbatim rather than through a table, so
              // this cannot drift from what the daemon reports. `activeRun` never
              // returns a stopped run, so a worktree with nothing up says nothing
              // — which is the state the deleted dot spent a grey circle on.
              //
              // This is where run state lives for the **collapsed** rail, whose
              // rows have no run control to carry it — except on a row another
              // window holds, whose title leaves it out. In wide mode it is redundant
              // with the control, deliberately: a tooltip that says something
              // different depending on the rail's width is the worse surprise.
              //
              // With more than one live run it names them all, because "which of
              // the two is that dot about" is the question this row could not
              // answer before — and a single status here would have to pick one
              // silently, which is the defect, not the layout.
              const stateNote = pending
                ? ` · ${pending}…`
                : liveAll.length > 1
                  ? ` · ${liveAll.map((r) => `${r.name}: ${runStatusLabel(r)}`).join(", ")}`
                  : live
                    ? ` · ${runStatusLabel(live)}`
                    : "";
              const trashed = w.trashed_at !== "";
              const liveTerminals = trashed ? 0 : (w.live_terminals ?? 0);
              const terminalsNote =
                liveTerminals === 0
                  ? undefined
                  : `${liveTerminals} terminal${liveTerminals === 1 ? "" : "s"} running`;
              // Terminal removal — distinct from recoverable trash: rendered in the
              // Deleting lane, not revertible, actively coming off the disk.
              const deletingRow = group.key === DELETING_LANE;
              // Not the user's yet, so it offers one thing — adopting it — and
              // nothing that acts on it as if it were: no run control, no menu
              // of edits, and no selecting it into the workspace.
              const discoveredRow = group.key === DISCOVERED_LANE;
              // Inline controls are wide-only — a ~54px collapsed row has no space
              // for them. Right-click reaches the same actions in either mode.
              // A worktree on its way out gets none: it cannot be started, and a
              // run control on it would be a button that only ever fails.
              //
              // Stop-only: the control appears while a run is live (or this
              // window's action on it is in flight) and is gone otherwise. A ▶ on
              // every idle row was a column of green nobody clicked — starting
              // stays on the top bar, the context menu and the palette — while
              // the ■ doubles as the at-a-glance "this one is running" marker.
              const showRunControl =
                props.wide &&
                !trashed &&
                !discoveredRow &&
                props.canRun(w) &&
                (running || spinner !== null);
              const holder = props.elsewhere.get(w.id);
              const away = holder !== undefined;
              // One pass over this worktree's sessions, here rather than inside the
              // icon: the summary is needed twice (the glyph and the row's
              // `aria-description`), and a rail holds every worktree of a monorepo.
              const inboxSummary = inbox.rowState(w.id, props.showWorking);
              // A row another window holds shows no state at all — only the away
              // icon — so it is unmistakably not this window's to read. The other
              // window's rail shows its state. A trashed row has none to show.
              // **Every row-state element is gated on this** — the hover text and the
              // hand-off hourglass included — and is wide-only unless it rides the
              // marker (the badge) or joins the collapsed row's single right-hand slot
              // (the `:is()` list under `.wt-row.slim` in styles.css, and the choice
              // below). The folded header's `ownRows` applies the same rule to what
              // it summarises.
              const showsState = !trashed && !away;
              // Which face the run control shows. A loader for an action this
              // window fired outranks the alert, so a click is acknowledged
              // where it was made.
              const runSlot: "busy" | "alert" | "stop" | null = !showsState
                ? null
                : showRunControl && spinner !== null
                  ? "busy"
                  : alertStatus !== null && !discoveredRow
                    ? "alert"
                    : showRunControl
                      ? "stop"
                      : null;
              const runCount =
                props.wide && liveAll.length > 1 ? (
                  <span className={`wt-run-n${needsAttention(worst) ? " alert" : ""}`} aria-hidden>
                    {liveAll.length}
                  </span>
                ) : null;
              const runCountNote =
                liveAll.length > 1
                  ? ` — ${liveAll.length} runs live here: ${liveAll
                      .map((r) => `${r.name} (${runStatusLabel(r)})`)
                      .join(", ")}`
                  : "";
              // Built only by a glyph that is actually shown, not for every row on
              // every render.
              const stateTooltip = () =>
                rowTooltip(
                  worktreeLabel(w),
                  [
                    ...activityLines(inboxSummary),
                    ...[seenNote(inboxSummary.seen), terminalsNote].filter(
                      (line): line is string => line !== undefined,
                    ),
                  ],
                  w.git,
                  isDetached(w),
                );
              /* Whether this row can be picked up. Named rather than written
                 inline on `draggable`, because the grabbing cursor is drawn
                 from the same answer and the two must not disagree: a row that
                 says it can be moved and then refuses is worse than one that
                 never offered.

                 Pending removals are not draggable: they are leaving, so a
                 position for them means nothing. The main checkout is never
                 dragged either, even when the user has put it in a lane (which
                 un-pins its section) — `WT_ORDER` sorts `is_main DESC` ahead of
                 `sort_position`, so a position given to main is ignored and the
                 row visibly snaps back to the top of its group, a drag that
                 appears to do nothing. It leads its lane instead, which is the
                 same rule it follows ungrouped. */
              // The Discovered and Waiting for you sections are pinned but their rows
              // are not stuck: dragging one into a section is how it is adopted,
              // or filed, there.
              const rowDraggable =
                canDrag &&
                !trashed &&
                (!group.pinned || discoveredRow || group.key === HANDOFF_LANE) &&
                !w.is_main;
              return (
                /* A Fragment so the carets are the row's SIBLINGS. Drawn on the row
                   they were clipped by its `overflow: hidden` and rounded by its
                   `border-radius`, which is why an insertion point looked like a
                   selected row rather than a gap opening between two rows. */
                <Fragment key={w.id}>
                  {caretHere && <RailCaret />}
                  {/* A div with role=button, not a <button>: the row carries nested
                      controls of its own, and a <button> inside a <button> violates
                      the content model (the HTML parser closes the OUTER button when
                      it meets the inner start tag; React's createElement path builds
                      the invalid tree instead). Cost of the workaround: role=button
                      takes presentational children, so the nested ▶ and ⋮ are not
                      exposed to assistive tech. The honest fix is role=listbox on
                      .rail-list with role=option rows — deferred, see issue #167. */}
                  <div
                  role="button"
                  tabIndex={0}
                  /* Selection is "which one am I looking at", not a toggle that
                     can be un-pressed — aria-current, not aria-pressed. */
                  aria-current={props.active?.id === w.id ? true : undefined}
                  /* Both status vocabularies, for a screen reader. `aria-description` and
                     not the glyph's own label: the row is a `role=button` whose
                     accessible NAME is built from its content, so a status sentence
                     inside it would be announced ahead of the alias it describes —
                     the same reason the away icon is `aria-hidden`. */
                  aria-description={rowDescription(
                    // Gated on `showsState`, as the badge is: a row another window
                    // holds shows no state, so it announces none either.
                    showsState ? inboxDescription(inboxSummary) : undefined,
                    // **Gated exactly as the glyph is.** The daemon
                    // sends `git` for a trashed row too — `refresh_upstreams` walks
                    // every row — so passing it here announced "3 commits not
                    // pushed" to a screen reader about a checkout whose glyph is
                    // deliberately hidden, i.e. a state no sighted reader could see
                    // and nobody can act on from a trash row.
                    showsState ? w.git : undefined,
                    // Same gate, same reason: a hidden glyph is not announced.
                    showsState && isDetached(w),
                    showsState
                      ? [seenNote(inboxSummary.seen), terminalsNote]
                          .filter((line) => line !== undefined)
                          .join(". ") || undefined
                      : undefined,
                  )}
                  className={`wt-row${props.active?.id === w.id ? " active" : ""}${props.wide ? "" : " slim"}${away ? " away" : ""}${trashed ? " trashed" : ""}${deletingRow ? " deleting" : ""}${w.trash_error ? " failed-remove" : ""}${dragPath === w.path ? " dragging" : ""}${rowDraggable ? " draggable" : ""}`}
                  title={
                    deletingRow
                      ? `${worktreeLabel(w)} — being deleted, cannot be restored`
                      : trashed
                        ? `${worktreeLabel(w)} — in the trash, still on disk${w.trash_cleaned ? ` (cleaned: ${w.trash_cleaned})` : ""}`
                        : discoveredRow
                          ? `${worktreeLabel(w)} — ${w.branch} · made outside Veld; adopt it to use it`
                          : w.handoff && !w.handoff.started
                          ? `${worktreeLabel(w)} — ${w.branch} · ${handoffNote(w, worktreeReviewHandoffs(props.settings ?? {}))}`
                          : w.trash_error
                          ? `${worktreeLabel(w)} — could not be deleted: ${w.trash_error}`
                          : away
                            ? `${worktreeLabel(w)} — ${w.branch} (${awayNote(holder)})`
                            : `${worktreeLabel(w)} — ${w.branch}${stateNote}${terminalsNote ? ` · ${terminalsNote}` : ""}`
                  }
                  /* What `rowTargetAt` counts as a slot. Valueless: the index is
                     the element's position among its section's rows, which the
                     query already gives, and duplicating it here would be a
                     second copy of the order to keep in step. */
                  data-row=""
                  /* The press that moves a row is the press that selects it;
                     which one it turns out to be is decided by how far it
                     travels, and the click is swallowed for a real drag so this
                     and `onClick` below cannot both fire. A row that cannot be
                     dragged simply has no handler. */
                  onPointerDown={
                    rowDraggable ? (e) => rowDrag.start(e, w.path) : undefined
                  }
                  /* A pending removal is not selectable: selecting it would open
                     panes, terminals and a browser rooted at a directory that is
                     about to stop existing. The restore control and the context
                     menu are still live. */
                  onClick={() => {
                    if (!trashed && !discoveredRow) props.onSelect(w);
                  }}
                  onKeyDown={(e) => {
                    // Only the row's OWN key events. Keydown bubbles from the
                    // nested buttons, and preventDefault() here would cancel
                    // their native activation — Enter on ▶ would silently select
                    // the row instead of starting the run.
                    if (e.target !== e.currentTarget) return;
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      if (!trashed && !discoveredRow) props.onSelect(w);
                    }
                  }}
                  onContextMenu={(e) => props.onMenu(e, w)}
                >
                  {/* Leads the wide row, and takes the collapsed row's one right-hand
                      slot — where a greyed row alone would be too subtle to read.
                      A row another window holds shows nothing else: no badge, run or
                      git state (see `showsState`). */}
                  {away && (
                    <IconExternalLink
                      size={11}
                      className="wt-away"
                      /* Decorative, and it has to be. The row is a `role=button`
                         whose accessible name comes from its content, so a label
                         here would be folded into that name *before* the alias —
                         "open in another window Sonnet feat/x" — and the `title`
                         that already says it would be demoted to the description,
                         announcing it a second time. The title carries it. */
                      aria-hidden
                    />
                  )}
                  {/* The wrapper carries the terminal badge: it has to overhang the
                      marker's corner, and the pixel face clips its own overflow.
                      The tooltip only when there is a badge to explain — on a bare
                      marker it would repeat the row's own title. */}
                  {(() => {
                    const badge = showsState ? rowBadge(inboxSummary, liveTerminals) : null;
                    const mark = (
                      <span className="wt-mark">
                        <WorktreeMark settings={props.settings} worktree={w} />
                        <TerminalBadge badge={badge} />
                      </span>
                    );
                    return badge === null ? (
                      mark
                    ) : (
                      <RailGlyphTooltip label={stateTooltip()}>{mark}</RailGlyphTooltip>
                    );
                  })()}
                  {/* The name the user typed, verbatim — spaces, capitals and all.
                      The slug they never chose is still one line down, because the
                      branch is derived from the same input and usually *is* it. */}
                  {props.wide && (
                    <span className="wt-alias">{worktreeLabel(w)}</span>
                  )}
                  {/* Pull requests an agent pinned here. After the alias for the
                      same accessible-name reason as the controls below, and muted
                      by default: the marker is the row's identity. */}
                  {props.wide && !trashed && !discoveredRow && w.links && (
                    <RailPrLinks
                      links={w.links}
                      branch={w.branch}
                      name={worktreeLabel(w)}
                      worktreeId={w.id}
                      onOpenInPane={w.id === props.active?.id ? props.onOpenInPane : undefined}
                    />
                  )}
                  {/* The branch column carries the removal failure — the one thing
                      about a row that is not the branch any more. Branch names and
                      the trash/deleting states are deliberately not shown: the rail
                      is narrow, the alias the user typed is the row's name, and a
                      row in the Trash (or Deleting) lane is already visibly there,
                      so restating it per row is noise. Only a *failure* gets a
                      column, because that is the one thing the lane does not say. */}
                  {props.wide && w.trash_error && (
                    <span className="wt-branch">{w.trash_error}</span>
                  )}
                  {/* An agent waiting to be started here — `veld ide worktree new`
                      left it, and opening the row is what starts it. On the row
                      rather than the section, because a hand-off filed straight
                      into one of the user's groups (`--group`) is waiting too.
                      Gone once the agent has started — including when the daemon
                      started it with no window open (`handoff.started`), where
                      the row stays only until a window attaches. Wide-only: the
                      collapsed row's grid has no slot for it, and its hover text
                      carries the same note there. */}
                  {props.wide && showsState && w.handoff && !w.handoff.started && (
                    <span className="wt-handoff" aria-hidden title={handoffNote(w, worktreeReviewHandoffs(props.settings ?? {}))}>
                      <IconHourglassEmpty size={12} />
                    </span>
                  )}
                  {/* The checkout's own state. Collapsed, the row has one slot on
                      the right and a run needing attention takes it — the git
                      state is still in this glyph's tooltip and the row's. */}
                  {showsState && (props.wide || runSlot !== "alert") && (
                    <GitStateIcon git={w.git} detached={isDetached(w)} tooltip={stateTooltip} />
                  )}
                  {/* **One control for the run**, carrying its health: the stop
                      square while it is healthy, the filled triangle when a run
                      failed or a node is being restarted (opening node health, as
                      the separate alert used to), the loader while an action this
                      window fired is landing. Stop stays in the row's menu and in
                      node health, so a failing run is never unstoppable. With more
                      than one live run the count sits on the control's corner, amber
                      when one of them needs attention.

                      Collapsed, only the triangle renders — the rail has no room for
                      a stop button there, as before. */}
                  {runSlot === "alert" && alertStatus !== null && (
                    <button
                      type="button"
                      className={`wt-alert ${alertStatus}`}
                      title={`${
                        alertStatus === "recovering"
                          ? `${worktreeLabel(w)} — a node is failing its liveness probe; veld restarts it once the failures reach its threshold. Open node health.`
                          : `${worktreeLabel(w)} — the run failed. Open node health.`
                      }${runCountNote}`}
                      aria-label={`Node health for ${worktreeLabel(w)}`}
                      onClick={(e) => {
                        // The row selects on click; without this the affordance
                        // would fire the row's plain selection as well.
                        e.stopPropagation();
                        void props.onDiagnose(w);
                      }}
                    >
                      <IconAlertTriangleFilled size={11} />
                      {props.wide && runCount}
                    </button>
                  )}
                  {(runSlot === "stop" || runSlot === "busy") && (
                    <Tooltip
                      label={pending ? `${pending}…${runCountNote}` : `Stop ${worktreeLabel(w)}${runCountNote}`}
                    >
                      <button
                        type="button"
                        className="wt-run"
                        aria-label={`Stop ${worktreeLabel(w)}`}
                        // Deliberately keyed on `pending`, not on `spinner`: a
                        // spinner is a state *display*, and a run that some other
                        // surface started is still legitimately stoppable while it
                        // comes up. Only an action this window fired and has not
                        // seen land disables the control, which is what stops a
                        // double fire.
                        disabled={pending !== null}
                        onClick={(e) => {
                          // The row is clickable too; without this, stopping a run
                          // would also switch the selection out from under the user.
                          e.stopPropagation();
                          props.onStop(w);
                        }}
                      >
                        {spinner ? (
                          // The spinner carries the action's colour, so a row that
                          // is stopping reads as stopping and not as starting.
                          <Loader size={10} color={actionColor(spinner)} />
                        ) : (
                          <IconPlayerStopFilled size={10} />
                        )}
                        {runCount}
                      </button>
                    </Tooltip>
                  )}
                  {props.wide && discoveredRow && (
                    <Tooltip label={`Adopt ${worktreeLabel(w)} into the rail`}>
                      <button
                        type="button"
                        className="wt-edit"
                        aria-label={`Adopt ${worktreeLabel(w)}`}
                        onClick={(e) => {
                          e.stopPropagation();
                          props.onAdopt(w);
                        }}
                      >
                        <IconCirclePlus size={12} />
                      </button>
                    </Tooltip>
                  )}
                  {props.wide && !trashed && !discoveredRow && (
                    <button
                      type="button"
                      className="wt-edit"
                      title="Worktree menu"
                      aria-label={`Menu for ${worktreeLabel(w)}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        props.onMenu(e, w);
                      }}
                    >
                      <IconDotsVertical size={12} />
                    </button>
                  )}
                  {props.wide && trashed && !deletingRow && (
                    <Tooltip label={`Restore ${worktreeLabel(w)}`}>
                      <button
                        type="button"
                        className="wt-edit"
                        aria-label={`Restore ${worktreeLabel(w)}`}
                        onClick={(e) => {
                          e.stopPropagation();
                          props.onRestore(w);
                        }}
                      >
                        <IconArrowBackUp size={12} />
                      </button>
                    </Tooltip>
                  )}
                  {/* A terminal removal has no restore — it is committed — so the
                      trailing slot that would hold Restore carries a spinner
                      instead, making the in-progress state audible as motion. */}
                  {props.wide && deletingRow && (
                    <Loader
                      size={12}
                      className="wt-deleting-spinner"
                      color="var(--danger)"
                    />
                  )}
                  </div>
                  {caretAfter && <RailCaret />}
                </Fragment>
              );
            })}
            {/* The rest of the trash, one click away.

                The trash is the only section with no upper bound — rows stay in
                it until the retention clock runs out or somebody empties it — so
                unfolded it grew until it owned the rail and pushed the lanes
                being worked in off the top of the scroller. It shows the newest
                [`TRASH_PREVIEW`] instead, and this is the way back to the others.

                A control, never a label. Restore and Delete live on each trashed
                row, so a count that could not be opened would leave every
                worktree past the second with no action but "Empty the trash",
                which deletes all of them — the cap has to hide rows, not what you
                can do to them.

                Rendered in the collapsed rail too, where the section can least
                afford the height, which is why the visible text is the bare
                "+23" and the sentence lives in the tooltip and the accessible
                name. Not while folded: a folded section is a header and nothing
                else, and its own count already reports the total. */}
            {group.key === TRASH_LANE &&
              !folded &&
              group.worktrees.length > TRASH_PREVIEW && (
                <Tooltip label={trashMoreLabel}>
                  <button
                    type="button"
                    className="trash-more"
                    aria-label={trashMoreLabel}
                    /* No `aria-expanded`: a disclosure's controlled region has to
                       follow its trigger, and the rows this reveals are rendered
                       above it. The state is in the name instead — "+7 …" against
                       "Fewer …" — which is what a reader hears either way. */
                    onClick={() =>
                      setTrashOpenFor((open) => (open === railRepo ? null : railRepo))
                    }
                  >
                    {trashExpanded ? "Fewer" : `+${hidden}`}
                  </button>
                </Tooltip>
              )}
            {/* The trash's drop target, drawn OVER whatever the section is
                showing rather than in place of it.

                The trash is the one section where a drop is a destination and
                not a position, so it gets a destination's affordance instead of
                a caret and a tint: the empty-lane placeholder's shape and words,
                addressed to the whole section. It appears the moment a worktree
                is picked up — the same point at which an empty lane starts
                saying "Drop here" — because binning by drag is the one rail
                gesture nothing else on screen advertises. It firms up (`over`)
                once the pointer is actually inside, which is the same
                dashed-to-solid move `.lane-empty` makes under `.rail-group
                .drop-in`.

                **An overlay, not a replacement.** Swapping the rows out for a
                placeholder would resize the dock mid-drag and move the target
                out from under the pointer aiming at it — and the dock is pinned
                to the bottom, so the list above would jump as well. Positioned
                absolutely, it also covers the case that has nothing to replace:
                a FOLDED trash, which is now the default (see
                `defaultFoldedSections`) and is a header and nothing else. There
                the overlay is a header-height bar, which is the right size for
                what the section is.

                Says "trash", not "delete": the drop is revertible — it moves the
                worktree to the trash, where Restore sits on the row and deleting
                it for real is a separate, explicit step. A label promising
                deletion would make people avoid a gesture that is safe.

                `aria-hidden`, and `pointer-events: none` in the CSS: it is a
                picture of a drop, and the section underneath is the real target.
                Nothing now depends on events passing *through* it — the drop is
                resolved from the pointer's position against the section's box —
                but an overlay that is only a picture should not be hit-testable
                either — and it outlives its drag while it fades out. */}
            {group.key === TRASH_LANE &&
              ((dragPath !== null && binnable(dragPath)) || trashLeaving) && (
              <div className="trash-drop" ref={trashDropRef} aria-hidden="true">
                Drop here to trash
              </div>
            )}
          </div>
    );
  };
  return (
    <div
      className={`rail${props.wide ? " wide" : ""}${resizing ? " resizing" : ""}`}
      style={props.wide ? { width: props.width } : undefined}
    >
      <div className="rail-head">
        <Tooltip label={props.wide ? "Collapse the worktree rail" : "Expand the worktree rail"}>
          <ActionIcon
            size="sm"
            variant="subtle"
            color="gray"
            aria-label={props.wide ? "Collapse the worktree rail" : "Expand the worktree rail"}
            onClick={props.onToggle}
          >
            {props.wide ? <IconChevronLeft size={13} /> : <IconChevronRight size={13} />}
          </ActionIcon>
        </Tooltip>
        {/* Push the create actions to the right edge of the head — collapse stays
            put on the left, and the two creates sit together at the far end. */}
        <div style={{ flex: 1 }} />
        {props.wide && (
          <>
            <Tooltip label="New group">
              <ActionIcon
                size="sm"
                variant="subtle"
                color="gray"
                aria-label="New group"
                onClick={props.onAddLane}
              >
                <IconFolderPlus size={14} />
              </ActionIcon>
            </Tooltip>
            <Tooltip label="New worktree">
              <ActionIcon
                size="sm"
                variant="subtle"
                color="gray"
                aria-label="New worktree"
                onClick={() => props.onAdd("")}
              >
                <IconPlus size={14} />
              </ActionIcon>
            </Tooltip>
          </>
        )}
        {/* Collapsed only, mirroring "New lane" above it — and for the same
            reason, inverted. Expanded, every section that can hold a worktree
            carries its own "＋" and a toolbar button would be a second way to do
            the same thing whose destination is not visible. Collapsed, the
            headers are a disclosure only, so this is the only place a create can live; it
            files into the ungrouped section, which is where the old toolbar
            button always put things anyway. */}
        {!props.wide && (
          <Tooltip label="New worktree">
            <ActionIcon
              size="sm"
              variant="subtle"
              color="gray"
              aria-label="New worktree"
              onClick={() => props.onAdd("")}
            >
              <IconPlus size={14} />
            </ActionIcon>
          </Tooltip>
        )}
      </div>
      <div className="rail-list" ref={listRef}>
        {scroll.map((group) => renderGroup(group))}
      </div>
      {/* The dock takes a lane drop too, though it holds no lane. It is the
          natural overshoot for "pull this lane to the bottom", and it is the
          strip immediately under the edge you have to reach to get there —
          refusing there made the last position the one place the gesture could
          miss. It resolves differently from the list, too — see
          `laneTargetAtPoint`. */}
        <div
          className={`rail-dock${
            // Not while the carried lane is already the last one: that drop is a
            // no-op, and a bar promising a move that will not happen is worse
            // than none.
            onDock && dragLane !== null && order.at(-1) !== dragLane
              ? " lane-drop-into"
              : ""
          }`}
          ref={dockRef}
        >
          {/* The scroller is inside the dock, not the dock itself. The lane-drop
              bar is a pseudo-element on `.rail-dock` and is positioned against
              its content box, so making that box the scrolling one put the bar
              wherever the reader had scrolled to — absent from the dock's own
              edge, which is the one place the bar means anything. */}
          <div className="rail-dock-scroll" ref={dockScrollRef}>
            {docked.map((group) => renderGroup(group))}
          </div>
          {/* The trash's drop zone, reaching for the carried row. A sibling of
              the scroller so it can rise past the dock's edge; `d` is written
              by `aimTrash` and `stepTrash`, never by React. `.over` is the confirmation
              once the pointer is inside — the job `.trash-drop.over` did when
              the overlay painted its own box. */}
          {((dragPath !== null && binnable(dragPath)) || trashLeaving) && (
            <svg
              className={`trash-reach${dropAt?.key === TRASH_LANE ? " over" : ""}`}
              aria-hidden="true"
            >
              <path ref={reachPathRef} />
            </svg>
          )}
        </div>
      {/* Only when expanded: collapsed is a mode with a fixed width, so there is
          nothing to drag. */}
      {props.wide && (
        <RailResizer
          width={props.width}
          onWidth={props.onWidth}
          onDragging={setResizing}
        />
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Command palette
// ---------------------------------------------------------------------------

/**
 * The worktree statuses ⌘K spells out beside a branch, and the wording.
 *
 * A total map rather than a conditional so adding a [`WorktreeStatus`] member
 * fails the build here instead of silently rendering nothing — the empty string
 * is how a state opts out, which is a decision someone has to write down.
 */
const PALETTE_STATUS: Record<WorktreeStatus, string> = {
  running: "",
  partial: "",
  recovering: "recovering",
  failed: "failed",
  stopped: "",
};

/**
 * Header order for the idle (no-query) list. Also the grouping key.
 *
 * "Trash" is never part of the idle list: trashed worktrees appear only for a
 * query, and then below every other match regardless of score.
 */
const PALETTE_GROUPS = [
  "Worktrees",
  "Run",
  "Panes",
  "Worktree",
  "Projects",
  "View",
  TRASH_GROUP,
] as const;
type PaletteGroup = (typeof PALETTE_GROUPS)[number];

/** One ⌘K entry: a worktree to jump to, or an action to run. */
interface PaletteItem {
  id: string;
  /** Must be one of PALETTE_GROUPS — the idle list is sorted by that order,
   *  so items need not be declared contiguously by group. `TRASH_GROUP`
   *  items never appear in the idle list, only for a query. */
  group: PaletteGroup;
  label: string;
  /** Dim right-hand detail (branch, URL, path). */
  hint?: string;
  /** Extra haystacks the query may match, beyond the label. */
  alt?: string[];
  /** The worktree this row stands for, when it stands for one — so the row can
   *  render the same marker face the rail does rather than hardcoding a glyph. */
  mark?: { emoji: string; marker_color: string };
  run: () => void;
}

/** The label with the fuzzy-matched characters marked. */
function Highlighted(props: { text: string; positions: number[] }) {
  if (props.positions.length === 0) return <>{props.text}</>;
  const hit = new Set(props.positions);
  const parts: React.ReactNode[] = [];
  let run = "";
  let runIsHit = hit.has(0);
  const flush = (key: number) => {
    if (!run) return;
    parts.push(runIsHit ? <mark key={key}>{run}</mark> : run);
    run = "";
  };
  for (let i = 0; i < props.text.length; i++) {
    const isHit = hit.has(i);
    if (isHit !== runIsHit) {
      flush(i);
      runIsHit = isHit;
    }
    run += props.text[i];
  }
  flush(props.text.length);
  return <>{parts}</>;
}

/**
 * ⌘K palette: fuzzy search over worktrees *and* commands.
 *
 * With no query the items stay in their declared order under group headers —
 * that reads as a menu of what's available. Once the user types, grouping is
 * dropped for a single score-ordered list (the group becomes the right-hand
 * hint), because a global ranking is what "I know what I want" wants.
 */
function CommandPalette(props: {
  project: string;
  items: PaletteItem[];
  settings: SettingsDoc | null;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  // Tracked by item id, not index: `items` is rebuilt on every 5s poll, and a
  // run transition inserts or removes the Stop/Restart entries — an index
  // would silently slide onto a different command between the user reading
  // the row and pressing Enter. `null` = "first match".
  const [cursorId, setCursorId] = useState<string | null>(null);
  // Only arrow keys should scroll the list. Following the pointer as well
  // would yank the view out from under a user who is merely moving the mouse
  // across it.
  const scrollToCursor = useRef(false);

  const searching = query.trim().length > 0;
  const matches = rankPaletteMatches(props.items, query, PALETTE_GROUPS);

  // Resolve the id back to a position; an id that filtered out falls back to
  // the top match, which is what a user who just typed expects.
  const found = matches.findIndex((m) => m.item.id === cursorId);
  const active = found === -1 ? 0 : found;

  const choose = (item: PaletteItem) => {
    props.onClose();
    item.run();
  };

  const move = (delta: number) => {
    if (matches.length === 0) return;
    scrollToCursor.current = true;
    const next = (active + delta + matches.length) % matches.length;
    setCursorId(matches[next].item.id);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (matches.length === 0) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      move(1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      move(-1);
    } else if (e.key === "Enter") {
      e.preventDefault();
      choose(matches[active].item);
    }
  };

  let lastGroup = "";
  return (
    <Modal
      title={props.project ? `Search ${props.project}` : "Search"}
      onClose={props.onClose}
    >
      <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
        <TextInput
          placeholder="Jump to a worktree, or run a command…"
          value={query}
          onChange={(e) => {
            setQuery(e.currentTarget.value);
            setCursorId(null);
          }}
          onKeyDown={onKeyDown}
          styles={{
            input: { fontFamily: "var(--mantine-font-family-monospace)" },
          }}
          data-autofocus
        />
        <div className="palette-list">
          {matches.map(({ item, label }, i) => {
            // While searching the list is one ranking with no headers, except
            // the one that sets the trailing trashed rows apart.
            const header =
              (!searching || item.group === TRASH_GROUP) && item.group !== lastGroup;
            if (header) lastGroup = item.group;
            return (
              <div key={item.id}>
                {header && <div className="section-label">{item.group}</div>}
                <button
                  type="button"
                  className={`wt-row${i === active ? " sel" : ""}`}
                  style={{ width: "100%" }}
                  ref={
                    i === active
                      ? (el) => {
                          if (!el || !scrollToCursor.current) return;
                          scrollToCursor.current = false;
                          el.scrollIntoView({ block: "nearest" });
                        }
                      : undefined
                  }
                  /* No onMouseEnter cursor sync: scrollIntoView slides rows
                     under a stationary pointer, whose mouseenter would drag
                     the cursor back and stall arrow-key navigation. Enter and
                     click can't disagree anyway — onClick uses this row's own
                     item, not matches[active]. Hover is :hover in CSS. */
                  onClick={() => choose(item)}
                >
                  {item.mark && (
                    <WorktreeMark settings={props.settings} worktree={item.mark} />
                  )}
                  <span className="pal-label">
                    <Highlighted
                      text={item.label}
                      positions={label?.positions ?? []}
                    />
                  </span>
                  <span className="pal-hint">
                    {item.hint ?? (searching ? item.group : "")}
                  </span>
                </button>
              </div>
            );
          })}
        </div>
        {matches.length === 0 && (
          <div className="note-card">Nothing matches “{query.trim()}”.</div>
        )}
      </div>
    </Modal>
  );
}

