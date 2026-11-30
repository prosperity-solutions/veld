# Veld Desktop — Architecture

Veld Desktop is a desktop shell around veld's management UI. It lets a developer
import git repositories ("repos"), manage git worktrees per repo, and drive veld
runs per worktree, with terminal, embedded-browser and run-diagnostics panes in a
dock, and sharing from the top bar.

This document covers the foundation increment plus the increments that have
landed on top of it: what exists, why it's shaped this way, and how to run it
locally. The visual design source of truth is the Claude Design handoff (kept
outside the repo under `tmp/`, gitignored); of the stripped add-ons listed there,
PR badges, the extension system, the pinned agent session and the overview board
are deliberately **not** part of this foundation. (The command palette, terminal
panes and isolated browser sessions were also stripped from the foundation, and
have since shipped — see below.)

A second implementation of the shell, GPUI + Chromium Embedded Framework, is
built beside the Electron app and not yet released; it has its own section,
[Native shell (GPUI + CEF)](#native-shell-gpui--cef). Everything outside that
section describes the Electron app, which is still the one users install.

## Decision log

| Decision | Choice | Why |
|---|---|---|
| Repo placement | Veld monorepo | Every feature crosses the daemon API boundary; separate repo means version skew and dual PRs. Release/CI/review machinery already exists here. |
| Name | **Veld Desktop** | The value prop *is* the veld integration (runs, URLs, share, SQLite state). A generic "agentic worktree manager" name promises veld-independence we chose not to build. Extraction later is cheap (see below). |
| UI delivery | Served by `veld-daemon` at `/ide` | The daemon already owns the management HTTP server (`127.0.0.1:19899`) and the SQLite state. The desktop app is a thin wrapper, and the same UI works in a plain browser. |
| Electron's role | Supplementary shell | Frameless window, tray icon, later: embedded webviews with isolated sessions, CLI install. The web UI must stay fully usable without it. |
| Run orchestration | Daemon shells out to the `veld` CLI | The daemon never runs the orchestrator in-process — stop/restart already work by spawning `cd <root> && veld …` in a login shell. Start follows the same pattern. |
| Theme | Handoff palette (Inter + JetBrains Mono, oklch greens) | Deviates from the classic product tokens in `docs/branding.md`; sanctioned there as the **desktop theme**. Structural branding rules (an embedded mark — wordmark or icon mark, self-contained assets, noindex) still apply. |
| Terminal transport | **PTY spawned daemon-side (`portable-pty`) over a WebSocket** | Not `node-pty` in the Electron main process: the browser build needs a daemon route regardless, so Electron would mean two implementations of one feature and would break the "usable without Electron" invariant above. Also avoids node-pty's native-rebuild churn across Electron versions. |
| Terminal auth | Single-use ticket from a CSRF-gated `POST`, plus an `Origin` allowlist | The daemon's CSRF gate is custom-header-only, and a WebSocket handshake can carry neither a custom header nor a CORS preflight — so the usual gate is structurally unreachable on an endpoint that hands out a shell. Loopback is not the mitigation either: the helper publishes the daemon at `veld.localhost`. Both gates are kept deliberately; see the module docs in `crates/veld-daemon/src/pty.rs`. |
| Terminal session lifetime | Sessions outlive their socket; explicit `DELETE` ends one | A terminal is not re-creatable state — dropping it kills the shell and everything in it — and a reload drops the socket. So a socket closing means "come back later" (scrollback is buffered and replayed on reattach) while closing a *pane* means "done". The session budget is defended at the *creation* end rather than by disconnecting hidden panes: a worktree's default layout seeds a `new` pane instead of a terminal, so browsing the rail starts no shells at all (cap of 48, readable error on hitting it). Disconnecting a hidden pane's socket was the other candidate and is **rejected**, though the reason has moved: it used to be that a detached session is reapable, so a build in a worktree you switched away from would be hung up after the detach grace. It no longer is — a client declares every session its layouts name (`keep`, `crates/veld-daemon/src/ide.rs`) and the reaper skips those, so the grace measures the last *window* letting go rather than the socket. What still argues against disconnecting is what a reattach costs: a scrollback replay and a repaint of whatever foreground program is running, on every switch back. |
| Terminal PTY ownership | **One holder process per session** (`veld-daemon --pty-holder`) — not the daemon, and not one shared supervisor | A PTY's master descriptor dies with the process holding it, and the kernel then hangs up the shell's foreground process group. So while the daemon held it, `veld self update` ended every terminal and no care on the shutdown path could change that: `shutdown_sessions` hung the shells up *deliberately*, because the alternative was the same death half a second later with orphaned grandchildren. Moving the master out is the only fix, and an `exec`-handoff is not available — `install.sh` restarts the daemon with `launchctl bootout` + `bootstrap`, so the daemon never controls its own restart. **Per session** rather than one supervisor: nothing global is handed over, so there is no "the supervisor is itself being updated" problem (a new daemon spawns new holders from the new binary while old holders keep serving old sessions), and one holder lost is one terminal lost. It is the daemon's own binary in a different argv mode, so there is no new artifact, no `electron-builder` entry and no `release.yml` change; the daemon proxies its WebSocket to a `0600` unix socket under `<daemon socket dir>/pty-<port>/` and rebuilds its registry at boot by scanning that directory, which `veld self doctor` also reports (holders are invisible to every other check, so a terminal that did not come back had nowhere to look). **The client-visible protocol does not change**: the ticket, the `Origin` gate, the takeover epoch, the one-writer rule, the replay bracket and the detach grace all stay where they were, and the daemon's scrollback is now a *mirror* fed by the holder — which is what keeps `serve_socket`'s subscribe-and-snapshot-under-one-lock argument intact. Two things had to be designed rather than discovered: after an update the holders run the *old* inode while the daemon is the new one, so the handshake carries a protocol version, and an unrecognised one reports the session as gone **and** tells the holder to hang up (`HANGUP` is pinned to one byte and stable across every version — otherwise a refused session leaks a shell that no future daemon could reach either, since every daemon would refuse it identically); and the holder must leave the daemon's process group (`process_group(0)`, plus `KillMode=process` on the daemon's systemd unit) or launchd's `bootout` and systemd's default control-group kill take it down with the daemon — the very failure it exists to prevent. |
| Terminal renderer | **xterm.js**, with `ghostty-web` a fast-follow candidate | `ghostty-web` is the better emulator but pre-1.0, with an unverified addon story (fit-addon is required for resize) and a ~400 KB WASM blob that `vite-plugin-singlefile` would base64-inline into the daemon binary. It is API-compatible with xterm.js, so swapping stays cheap and this does not gate the terminal work. |
| Pane layout | Two docks of tabs with a draggable split | The terminal, the embedded browser and run diagnostics all want the same region; each one added as another fixed column makes the window unusable. A tab kind per content type means the next increment is a renderer, not a layout rewrite. Layouts persist **in the daemon's database**, one row per worktree (`pane_layouts`, migration v15, read and written through `ui/src/ide/layoutStore.ts`). They were browser storage, and that was the wrong place for a reason no amount of key-juggling fixed: the same `/ide` also runs in the user's own browser, which had no access to the app's `localStorage` at all — so a tab opened on a worktree the app was running rendered a *different*, empty set of panes and, not knowing the app's terminal session ids, spawned a second set of shells beside the live ones. A row a worktree owns is the same answer in every client. Writes carry the version they read and are refused rather than merged on a mismatch; contention is prevented upstream (one client shows a worktree at a time), so the version is a hand-off guard — the client that yielded a worktree can still have a debounced save in flight when the one that took it starts editing. A **detached** window is the exception and keeps browser storage keyed by a window **slot** the shell assigns and hands to the preload script (`webPreferences.additionalArguments`, read back as `window.veldDesktop.layoutSlot`), because its tabs were transferred *out of* a worktree and belong to the window rather than to the checkout: an app update replaces the window, and a new window is a new `sessionStorage`, so the shells survived while the ids naming them did not. **Not a query parameter**, which is where it started: anything a link can forge is not a safe key for state that names live PTY sessions — a browser tab opening `/ide?slot=main` would have restored the desktop app's terminals and then fought it for them, since an attach *takes over*. A packaged app owns `main`; a dev instance owns `dev`, with a pid lockfile (`claimSlot`) so a second concurrent one takes a slot of its own; and a browser tab has no slot at all, and is never a detached window, so it never reaches the slot store. Deriving the slot from `requestSingleInstanceLock` was tried and is wrong: the lock is per appId and first-caller-wins, so a dev instance holding it made the packaged app quit on launch. A slot now has **two parts**, because two independent things can collide: `claimSlot` separates *processes* (the base) and a suffix separates *windows* within one (`slotFor`/`nextSuffix` in `windowState.js`) — see the Windows row below. |
| Windows | **One window type with two chromes** — `main` (a full `/ide`) and `detached` (a bare dock), both owning a layout slot and a place in a persisted window set (`desktop/src/windows.js`) | Two things were wanted and they are not two features: a second full window for a second repository on a second monitor (`⌘N`), and a single pane pulled out to sit beside the editor. Everything hard is common to both — a slot of their own, a row in the window set, the ownership rules below — so the difference is reduced to a query parameter (`chrome=none`) and what the window is seeded with. A window that renders one pane and cannot be split was the alternative and is a dead end: "logs on the side" becomes "logs *and* a terminal on the side" almost immediately, and a browser pane needs its device toolbar out there anyway, so the pane chrome ships regardless. **A detach transfers, it never copies.** A layout names live PTY session ids and a second attach *takes a session over* rather than mirroring it, so a copied tab id is two windows trading one shell forever; the tab therefore leaves the origin layout in the same step the new window is seeded. The seed is read **synchronously, in the preload** (`ipcRenderer.sendSync` on `veld:window:seed`) because it has to be available in the first render — `pruneTerminals` ends every session the layouts do not name, so a layout arriving one tick late reads as "these are orphans" and hangs up the shells that were just moved. It rode `additionalArguments` first, and that was wrong twice over: a process's argv is world-readable on Linux while a seed carries browser panes' URLs (fragments included), and the size ceiling counted JavaScript string length when what had to fit was the base64 of the UTF-8 bytes — up to 4× larger, so a long page title produced a window whose renderer never launched, after the origin had already let its tabs go. `releaseTerminal` exists beside `disposeTerminal` for the related reason: removing a tab from a layout is what kills a shell, intent has nothing to do with it.
| Tab cycling across windows | **The main process owns the order** — every window pushes its strip (`veld:window:tabs`), `veld:window:cycle-tab` answers from all of them, and the window a tab lives in activates it itself (`veld:window:activate-tab`) | This was attempted once and pulled ([#315](https://github.com/prosperity-solutions/veld/pull/315), traced in [#316](https://github.com/prosperity-solutions/veld/issues/316)), with the ordering kept in the renderer: a per-window registry of the detached windows *that window had opened*. Every one of its four failure rounds traces to that choice. Such a registry cannot learn a window closed (so it pruned on a failed `focus` and retried), cannot see a window it did not open, and — the one that broke it — has nowhere to record "the cycle is parked on a window whose tabs I cannot read", which needed an anchor ref that went stale and ping-ponged between one tab and one detached window. Moving the order to the only process that can see every window deletes all three questions rather than answering them. **Position is derived, never stored**: it is `(the window the keystroke arrived in, the active tab it sent with the request)`, so after a press lands elsewhere that window has OS focus and the next press arrives from *it*, carrying its own truth. **And the activation happens in the target renderer**, through the same call a click makes (`PaneAreaHandle.selectTab`) — `show()`/`focus()` are OS-level and cannot reach into another renderer's DOM, which is what left #315 with a window that looked focused showing a tab that had not really reopened. The ordering arithmetic is pure and tested in `windowState.js` (`cycleOrder`, `nextInCycle`) rather than living inside an IPC handler, because it is precisely the region that kept breaking. |

**Traffic lights follow the page zoom.** The lights are OS-drawn at a fixed size while the top bar is CSS and scales with the page's zoom factor, so at any zoom but 100% the lights drift off the bar's own controls — the misalignment this feature exists to undo, in the manner Slack's does. The bar's centre is read at the current factor (`topbarHeight × zoom`) and the light is re-centred on it via `setWindowButtonPosition` (the runtime half of the `trafficLightPosition` set at creation). Detection is a **100ms poll of `getZoomFactor()`** that runs only while the window has focus (blur stops it; focus restarts it and syncs at once, so a zoom changed in the background is caught on return — `focusGatedInterval` in `focusPoll.js`), not an event, because Electron has no event covering every zoom source: `zoom-changed` fires only for the mouse wheel, while the View menu's `zoomIn`/`zoomOut`/`resetZoom` roles and their `⌘+`/`⌘−`/`⌘0` accelerators change the factor silently, and a window restored on a per-origin remembered zoom fires nothing at all. A poll that repositions only when the factor *moved* catches all of them for the cost of a cached read; a `did-finish-load` sync covers the restore-at-a-remembered-zoom case without waiting for a tick. Detached windows are exempt — they keep a normal frame, so there is nothing to reposition. The centring math is pure and lives in `windowState.js` (`trafficLightY`) where it has tests.

**The same zoom also keeps the *horizontal* gap fixed.** The lights are OS-drawn at a fixed size, so the top bar's traffic-light inset — the gap before the view switcher — must not scale with the page: a `100px` inset grows the gap on zoom-in and collapses it into the lights on zoom-out. The main process pushes the factor it already polls to the page (`veld:window:zoom`, the sync-read + subscription twin of the full-screen channel), `watchZoom` in `shell.ts` sets `--topbar-zoom` on the root, and the inset is `calc(100px / var(--topbar-zoom, 1))` — a fixed DIP width whatever the zoom.

**The seed is retired when the renderer first reports a snapshot** — not when it is read, and not when the page loads. Both of those were tried and both dropped it before anything else held the tabs: a preload runs on *every* load including the `data:` waiting page, and a page that has finished loading still does not know its layout until `/api/repos` resolves (a failed first request retries five seconds later). A snapshot arriving is the only event that proves something else holds these tabs, and until one does, closing the window hands the *seed* back.

**Only a window the shell *reopened* reads the durable **slot** store** (`restored` on the bridge, checked in `readLayouts`). Slots are recycled lowest-first and a slot's key is never cleared, so to a `⌘N` window the layout sitting there is a dead one that happens to share a number — restoring it meant attaching to terminal ids another window was using, and an attach takes a shell over. This governs *detached* windows, which are the only ones still keyed by slot; a main window reads its worktree's row from the daemon instead, where picking a worktree up is the point rather than a collision (see the Worktree ownership row).

The seed also **beats the durable slot store**, which is the opposite of the obvious ordering. A seed exists only for a window created this instant, and slots are *reused* — so detach, close, detach again lands on the same slot, where the first window's dead layout was still sitting; reading it discarded the seed, killed the shell being moved (it was in no layout at all by then) and re-attached to ids another window had just adopted.

Closing a detached window **hands its tabs back** to the window they came from — matched on a per-process record id, falling back to the persisted suffix only for a window restored from disk (where every id is new but no suffix has been recycled yet), because a freed suffix is otherwise a plausible-looking wrong answer. The hand-back is **queued in the main process rather than pushed**, because `webContents.send` is fire-and-forget and the receiving listener does not exist until the `/ide` bundle has mounted: a hand-back to a window still on the waiting page (the daemon is restarting — exactly the case terminals are built to survive) would otherwise be dropped on the floor. A detached window also persists **which worktree it is a dock for**, since it has no rail to re-resolve one and would otherwise reopen against whatever the main window last selected. The renderer drains the queue at mount as well as on the nudge. Closing a *pane* still ends a shell, and those two have to keep meaning different things. Ceiling of eight windows, which also bounds the durable layout keys: suffixes are reused lowest-first, so a closed window's abandoned layout is overwritten rather than accumulating, and nothing prunes those keys because a pruner in one window would be deleting another's live layout. |
| Worktree ownership | **One set of panes per worktree, one client showing it — arbitrated by the daemon** (`crates/veld-daemon/src/ide.rs`), over a control WebSocket every `/ide` opens (`ui/src/ide/channel.ts`) | It lived in this process, in a `claims` map, and the flaw was structural rather than a bug: Electron main can see its own `BrowserWindow`s and nothing else, while the same page also runs in the user's browser. A tab was therefore invisible to the entire arrangement — it opened a worktree the app already had, rendered its own separate panes for it, and fought the app for every shell, since a second PTY attach *takes a session over* rather than mirroring it. Moving the registry to the daemon is what makes a browser tab a client like any other, and it is the only process both kinds of client share. **The lease is the socket.** A claim lives exactly as long as the connection that made it — no heartbeat, no TTL, no reaper — because every way a client can stop existing closes the socket, and a close releases what it held. The one exception is a page *reload*, which the old design could not tell from a close at all: the daemon holds a disconnected client's claims for a short grace, and the same `client_id` (per tab, in `sessionStorage`) reconnecting takes them back, while anyone else claiming one gets it immediately — nothing is attached behind a closed socket, so an orphan must never make a worktree unopenable. The rest of the protocol is carried over intact and for its original reasons: the claim is recorded synchronously, so a third client asking during the wait is refused rather than granted alongside; the *answer* is held until every other holder has acknowledged the yield, because the claimer attaches to the worktree's terminals on the strength of it; a holder that cannot answer is proceeded past after a timeout with a warning, since a claim blocked forever is worse than the race; the acknowledgement is sent from a passive effect rather than the message handler, because the release runs inside a `setLayouts` updater and acknowledging on receipt would promise a release React had not performed yet; and `releaseTerminal`, never `disposeTerminal` — the shells keep running and the layout stays in the database, which is what makes "close that window and it comes back over here" need no hand-off protocol. **Focus is where the two client kinds genuinely differ, and the difference is stated rather than papered over.** The daemon pushes `focus` to the holder; an Electron window raises itself (`veld:window:focus-self`, the one thing only the shell can do), and a browser tab **cannot** — `window.focus()` outside a user gesture is ignored by every browser. So the refusal carries the holder's *kind*, and the client that asked says "open in Safari — switch to that tab" instead of claiming a raise that visibly did not happen, while the holding tab marks its own title. Faking it was the alternative and is worse than the gap: a promise the user watches fail. Detached windows are exempt from all of it — their tabs were transferred out of a worktree a main window owns, so they keep the per-slot store and never claim. **Ownership is visible before it is enforced**: the daemon pushes the whole claims table to every client on connect and after every change, and the rail marks the rows another client has. Dimmed with an icon rather than disabled, because the row still does something (it takes you there). What this process kept is one much smaller thing: `showing`, a `worktreeId → window id` map the renderer reports into (`veld:window:shows`), used only to route a cross-window tab drop at a window those tabs belong in — a question about its own windows, which is the one class of question it can still answer best. A stale entry there costs a drop that opens a new window instead of moving tabs; a stale *claim* used to grey out a rail row with no window behind it. **The registry is readable while it is running**: `GET /api/ide/state` (via `veld.localhost`, or `curl -s localhost:19899/api/ide/state | jq`) reports the epoch, every connected client with its claims, its declared `holds`, how many PTY sessions it is keeping off the reaper (`keeps` — the count, never the ids) and its unacknowledged yields, the orphans with their age, and — for every worktree either side has an opinion about — the database row and stored layout version beside it. It exists because the answer is *not* in the database and cannot be (the lease is the socket), so a greyed row with nothing behind it, or a claim on a worktree that has been deleted, was previously diagnosable only by adding a `tracing` line and restarting the daemon. It carries no `client_id`, for the same reason the claims broadcast does not: that id is the credential a reconnect resumes with. |
| Cross-window drags | **The shell carries the pointer**: it broadcasts the drag to every window and forwards the cursor to whichever one it is over, in that window's own coordinates | A drag never leaves the document it started in, so the window being dropped *onto* is not told one exists. Three symptoms, one cause: its native views kept painting over any drop overlay (a `WebContentsView` is above all DOM), it showed no insertion indicator, and a dropped tab could only be appended at the end — appending was not a policy, it was the only thing a window that cannot see the pointer can do. So every window freezes its views for the duration, and the target resolves the forwarded position with `elementFromPoint` and renders its *ordinary* drop UI: same edge zones, same caret, same code. A drop from another window is therefore not a second behaviour to learn. Polling the cursor rather than forwarding events, because the source stops receiving them the moment the pointer leaves it — which is the whole problem; `browserViews.js` forwards pointers window-wide during a pane resize for the same reason. **The release commits what the drag resolved and recomputes nothing.** Four attempts failed the other way: reading `dragend`'s coordinates (which hold the drag's *start*, or `0,0`), testing window bounds (blind to two windows overlapping), and twice clearing the remembered answer before reading it. Both halves — which window, and where inside it — outlive the drag that computed them and are invalidated only by the next one. **And the source never lets go until the destination acknowledges**: it releases terminals and closes tabs on the shell's answer, so answering on *send* meant any failure on the far side destroyed the pane. A tab that stays put is a visible non-event; a vanished one with a live shell behind it is not recoverable. **A claim outlives the `PaneArea` that can answer for it**, though, so acknowledging is not the same as being able to: a window holds its claim from the moment it *asks* for a worktree, while the listener exists only once `/ide` has mounted — and again not at all through a reload, while the first `/api/repos` is in flight (a failed one retries five seconds later), or on the waiting page during a daemon restart. Pushed there, the send went nowhere and the drop reported `refused` two seconds later, which the source turns into "The desktop shell refused the request" for a gesture that looked like it worked. So a drop is routed only at a window that can answer, which is two questions with two owners: the shell asks itself whether the app is even on screen and still loading (`getURL()` plus `isLoading()` — `isLoading()` alone is false both before the first `loadURL` and while the `data:` waiting page sits there, which is the longest gap of the lot), and the renderer reports whether its listener is registered. A drop at a window failing either is **queued** — the hand-back queue, appended rather than placed, since a window that previewed nothing has no caret to honour. A window that has *never* reported is sent to rather than queued for, which is deliberate: that is what an older `/ide` bundle against a newer shell leaves behind, and there send-and-time-out is the behaviour that build already had. The ack timing out on a window that *does* claim a listener falls into the same queue, and only a handler that explicitly places nothing is still a refusal — re-delivering that would insert tabs its own validation had just rejected. The queue is therefore the one place the main process is custodian of tabs the source has let go of, which is why closing *any* window carries an un-drained queue on to another rather than dropping it: `handBack` was detached-only, and a main window closing before it drained already lost them. Two exceptions, both stated rather than implied — a **quit** hands nothing on (every window is closing, and the persisted window set must be left exactly as it stood), and a window with no other window to hand to keeps nothing alive either; in both the shells outlive the app under the detach grace, which is the same fallback a detached window's tabs have always had. The gap the queue does *not* close is the one it inherits: a target that never drains and is then closed hands on again, and the chain ends at the last window. |
| Detached browser panes | **Destroy and recreate**, with the reload named in the menu | A `WebContentsView` belongs to a `BrowserWindow`, and re-parenting one is not an operation Electron offers. The tab record already carries everything needed to rebuild — URL, session, emulation, zoom — because a *session switch* recreates a view for its own reasons, so this path existed already. What is lost is scroll position and anything typed into the page, which is why the context menu says "(reloads the page)" rather than letting it be discovered. |
| Drop model | **One model for both gestures**: edge zones on the pane *area*, and out-of-window to detach | The tab strips accepted drops and the pane body did not, so dropping a tab where its content will be — the thing people try first — silently did nothing (`dragover` without `preventDefault` is a refusal). Zones are read off the whole dock area rather than per dock, which is what makes edge-split and plain-move one rule: with one pane the outer edges are its own, with two they are the pair's, and the gesture means the same thing in both. Detach is the same drag with a third destination, and "did the pointer leave this window" is answered by **`dragleave` with a null `relatedTarget`** — the OS routes drag events by stacking order, so that is the one signal here that knows two Veld windows overlap. `dropEffect === "none"` plus a screen-coordinate test was the first attempt and is *gone*: the effect also describes a fumbled drop inside the window, and `dragend`'s coordinates hold the drag's start (or `0,0`) rather than the release point, so it detached on drags that had not left and ignored ones that had. The whole gesture holds a `pushBrowserSuspend`, for the reason the splitter does: a native view owns every event in its own rect, so the new edge zones are exactly the region a browser pane would have swallowed. The suspend is module state, not component state, because a drop *moves* tabs between docks and can unmount the element the drag started on before its `dragend` arrives — every path that ends a drag releases it, idempotently. |
| Embedded browser | **Electron `WebContentsView`**, with an `<iframe>` fallback in a plain browser | The pane has to render the user's own dev server, which frequently sends `X-Frame-Options`/`frame-ancestors` — an iframe shows those as a blank rectangle with nothing observable to report. A native view also has real back/forward, a readable URL and title, and per-pane cookie jars. The iframe stays because "usable without Electron" is the invariant above; it is honest about what it cannot do (no history, no separate sessions, no way to detect a refused frame) rather than pretending. |
| Browser sessions | Global `persist:` partitions with **random ids** (`s-` + ten base-36 characters), each named by the user and given a colour, recorded with the set that *exists* per worktree in one `localStorage` registry (`veld.browserSessions.v2`) | The point of the feature is being two logged-in users of your own app at once, which is a cookie jar per pane. The id is the partition, so it is an **identifier and nothing else**: it never changes once a jar has cookies, and it is never shown. What the user reads is the name they gave it — people who keep several sessions open name every one after what it is logged in as ("Admin", "Customer B") — and its colour; both are stored on the jar, because a random id carries neither. Adding a session asks for the name straight away, prefilled with the lowest "Session N" the worktree does not already use, so Enter is enough. Ids are random rather than handed out from a fixed list because slot reuse had two costs: two worktrees that each added "a session" silently shared one jar, and re-adding a removed session brought its old cookies back. The main process checks only the id's shape (`PROFILE_RE`), so this needed no shell change. **Migration adopts the old animal ids (otter, wombat…) as ids** rather than renaming them — moving a partition means moving Chromium's directory or losing its cookies, and the id is invisible anyway — with the colour and the name ("Otter") each was always shown under, so an upgrade does not relabel anybody's sessions; the v1 key is left in place for a downgrade. Which sessions **exist** is an explicit per-worktree set, not derived from which ones panes occupy: deriving it was the first attempt and it inverted the feature, since moving a pane onto a new session vacated its old one and adding appeared to delete the previous. `localStorage` rather than the daemon because a session only means anything under Electron (the browser build's iframe backend has no cookie jars of its own), so there is no second client for the list to disagree with — this is one client's record of its own capability, not the shared settings store batch 5 needs. Eight above the default is the colour ceiling: more dots stop being tellable apart, and a worktree's sessions always get distinct colours (lowest free first). A removed session's jar is **retired, not forgotten**: its cookies are still on disk, so the Clear menu lists it under "Removed sessions" and "clear every session" reaches it — along with every legacy animal jar and any jar a pane is on that the registry has lost — and a retired jar is forgotten only once its clear has succeeded. Windows agree by re-reading the registry on `storage` events. A deleted worktree's set is dropped on the next repo poll, so its sessions retire — worktree ids are SQLite rowids without AUTOINCREMENT, and the next worktree would otherwise inherit its logged-in jars. The one limit, stated: layouts are the daemon's but the registry is per client, so a client whose localStorage never saw it (a plain-browser `/ide` tab, a reset Desktop profile) shows restored sessions as "Unnamed session" in a colour derived from the id — cookies are unaffected, only the label; moving the registry to the daemon is the fix if that matters. A pane's *position* is remembered per session too (`PaneTab.urls`): a session switch recreates the view with the target session's last URL, falling back to the pane's current `url` for a session never visited in that tab — so a session that got bounced to a login route does not drag that URL onto every other session the pane is switched to. |
| Native-view z-order | The renderer hides views while a DOM overlay is open | A `WebContentsView` is a native sibling of the page: it paints over every menu, dialog and dropdown regardless of z-index, and there is no CSS answer. `panes/overlayGuard.ts` suspends the views while one is open. It watches the subtree of Mantine's *shared* portal node — `Portal` reuses one container that is appended to `body` once and never removed, so watching `body`'s children sees a single mutation and then goes deaf — and it requires a match to be actually painted, because `Combobox` keeps its dropdown mounted at `display: none` and `mantine-Modal-root` stays in the DOM when the modal is closed. Both of those shipped as bugs first: the deaf observer, then a permanent false positive that hid every pane. Hidden is not blank, though: each visible view is **captured first, decoded, and painted onto the container before the view goes**, so a pane freezes rather than disappearing every time a menu opens — hiding first and painting when the capture landed was itself a visible flicker — and so was routing the still through React state, which costs a render plus an async image decode. Bounded by a timeout, so a slow capture cannot leave the overlay stuck behind a view. App-owned surfaces that aren't portalled call `pushBrowserSuspend` from their own state. It is a heuristic, and deliberately the kind that fails *visibly* (a dropdown behind a pane) rather than the kind that blanks a pane at random. |
| Browser pane right-click menu | **A native `Menu.popup()` raised from the view's own `context-menu` event**, with the item set built in a pure, tested `desktop/src/browserMenu.js` | Electron gives an embedded view no context menu at all, so the gesture did nothing — and *copy this link* / *copy that address* is most of what a browser's menu is for. Native rather than drawn in `/ide` because a DOM menu over a `WebContentsView` has to go through the freeze-and-hide dance in the *Native-view z-order* row: capture the page to a still, hide the live view, draw over the freeze, put the view back on dismiss. That is the right price for an address-bar dropdown you type into and the wrong one for a click-read-click gesture, where the page visibly freezing and thawing around the menu *is* the experience — and an OS menu also lands at the pointer with none of the CSS-pixel → DIP conversion every other geometry in `browserViews.js` needs. **The target wins and navigation is the fallback**, as in Chrome: a menu raised on a link carries no Back/Forward/Reload, because four items you did not aim at push the one you did further from the pointer. Two details are load-bearing. **No menu `role`s** — a role acts on whatever holds the keyboard and a right-click does not reliably move it, so clicking into a terminal and then right-clicking a link in the pane beside it would have copied the terminal's selection; every command is addressed to that pane's `webContents` by name. And **`wc.copy()` rather than `clipboard.writeText(params.selectionText)`**: Chromium truncates `selectionText`, so writing it copies a prefix of a long selection, and the editing command carries the HTML flavour a rich paste needs. Chromium raises the event only where it would have shown its own menu, so a page that `preventDefault()`s `contextmenu` keeps its own. Two things a review round added and both are load-bearing. **`mailtoAddress` rejects rather than repairs** — following `safeUserAgent`'s rule in `validate.js` — because `u.pathname` hands a `mailto:` over still percent-encoded and `decodeURIComponent` is what unwraps a pre-encoded `%0A` into a real newline, or `%E2%80%AE` into an address that renders backwards, on its way to the clipboard; rejecting is the *clean* answer and not merely the safe one, since `null` falls the menu back to *Copy Link Address*, where the smuggled codepoint stays visibly escaped and inert. Not printable-ASCII, though: an SMTPUTF8 address is legal, so what is refused is invisibility, not non-ASCII. And **`inspectElement` is preceded by an explicit `openDevTools({ mode: "detach" })`** — it does open DevTools on its own, but takes no mode, so it would use whatever dock state Chromium last saved and could dock an inspector inside the very view's box that the pane's ⟨⟩ button passes `detach` to avoid. `MENU_IDS` is exported from the pure module and `browserMenu.test.js` asserts both directions against `dispatchContextMenuAction`'s `switch` as text — sliced to that function first, because the unrelated `veld:browser:command` switch carries identical `case "back"/"forward"/"reload"` labels and a whole-file search false-*passed* for all three; a meta-test asserts the gate fails when a case is removed, since a gate nobody has seen fail is a gate nobody should believe. **The one piece of module state is the open menu itself** (`openMenus`, keyed per `(window, view)`): a menu outlives the click that opened it by however long the user reads it, so it is dismissed on re-popup and from `disposeEntry` — which makes it the third thing a closing pane can leave on screen, beside a detached inspector and an attached debugger, and it is closed in the same place for the same reason. `disposeWindow` runs from `win.on("close")` rather than `closed`, so the window is still alive when `closePopup` needs it. |
| Run diagnostics | Two pane kinds (`logs`, `nodes`) rendering **the same views runs mode renders** (`ui/src/shared/RunViews.tsx`) | Every endpoint already existed (`/api/logs/{run}`, `/api/stats`, per-node health on `/api/environments`), so this is a UI question only, and the UI question is where they live. Panes rather than a third fixed column, for the reason the dock exists at all. Extraction rather than a second implementation, because the pair would have drifted on the first change to what a node row says — the health sub-line (failures / recoveries / last liveness error) is exactly what a fork forgets. The panes hold **no run identity**: they read the run the *window* is bound to — the top bar's run selector, resolved once in `App` by `pickRun` — so a worktree switch or a run switch re-points every open one at the same time, and a pane can never show a run whose worktree is off screen. The binding is deliberately *wider* than "something to stop": an ended run stays selectable, because after a crash there is nothing to restart but the logs and the last node states are the whole reason you opened the pane. One selector moving every pane together is the accepted limit — watching two runs of one directory side by side needs a per-tab run pin, which belongs in the tab (a value the layout carries), not in a second selector. |
| Sharing in IDE mode | One top-level surface in the top bar (a popover), with join requests as a **banner above the panes** | Follows #152's rule — a Sharing surface, not a relay-details dump — and a popover rather than a `Menu` because the content is interactive (the auto-accept checkbox and the copy buttons must not close it). Sharing is *refused* far more often than it fails — a service has to opt in (`share.expose`) and a relay has to be configured (`sharing.relays`) — so the daemon's refusal text is the feature, and it reaches the user as a toast. The join requests are deliberately *not* in it: someone is sitting on the other end waiting for an answer, so the prompt has to be visible without opening anything, and it lists **every** share's requests rather than the selected worktree's — a request against a worktree you are not looking at must not be invisible. It names the run each one is for, since a request carries only its `share_id`. |
| The run's URLs are not a pane kind | A launcher component (`panes/VeldLinks.tsx`) shown inside whatever pane is about to need it | They are how you *get* a page, not a peer of a terminal and a page. A kind for them meant a singleton tab id, a "does one already exist" check at every call site that could open one, and a second implementation of the same rows. Now a `new` pane and a browser pane **with no URL** both show them — the second being the useful one, since the list sits in the thing that is one click from becoming the page. The top bar's globe just opens an empty browser pane, and a worktree's default layout is a single undecided pane, which shows the same list. Links that are *not* veld's belong in the project's config, not hardcoded: `ide.quicklinks`, the *Per-project quicklinks* item in issue #167 (referenced by name, not by its number, which moves as the roadmap is reordered). |
| Pane creation | `+` opens an undecided `new` pane; the choice happens inside it | A menu off a `+` button is the size of a cursor and vanishes when you look away, while the thing being chosen is a whole pane. So `+` opens the pane and the pane asks what it should be, at content size — and picking a kind *replaces* the tab (`replaceTab`) rather than adding one, so the flow costs a single tab. The same screen serves an empty dock and a closed-everything region, which is why they now look identical. Hovering `+` still offers the one-click shortcuts for people who know what they want. |
| Pane screens | Loading, error and chooser are DOM screens *and* they hide the view | A native view paints over DOM, so "the pane has something to say" and "the view is off screen" are one decision, not two — `covered()` in `browserHost.ts` owns it and the pane's render mirrors it. Error copy is keyed off Chromium's net error, not its message: "nothing is listening" (start the run) and "that hostname doesn't resolve" (`veld self doctor`) are different problems, and the codes are stable where the prose is not. A *re*-load keeps the old page up rather than covering it with a spinner, which is what `loaded` is for. |
| Orphan views are dropped by the *page*, not by a navigation event | `reset()` at module load, before any `create` | A reload replaces the page's registry of views, so the old ones are orphans painting over the new document. Disposing them from the shell's own `did-navigate` is a race against the renderer's first `create` — and losing it destroyed the view the new page had just asked for, which is why the first browser pane after a hard reload came up blank with reload as the only escape. Driving it from the renderer makes the ordering a queue. |
| Views start visible | `create` no longer hides the view and then shows it | Chromium background-throttles a hidden `WebContents`, and a view created hidden and loaded in the same tick sometimes never rendered its first page — blank until you pressed Reload. The renderer sends its own visibility immediately, so starting visible costs nothing and removes the race. The spinner's 8-second "taking a while" reload is the backstop, since a genuinely slow dev server must not be called an error. |
| Device emulation | **Native Electron `enableDeviceEmulation` for the metrics and the UA, CDP only for touch**, per pane, with detached DevTools beside it — presets as **size classes**, plus a draggable screen | The case that justifies doing this inside the dock rather than saying "use Chrome" is not the phone — it is the *desktop*: emulating a 1440-wide viewport **scaled down to fit a 600px pane** is what no real browser window can give you without a second monitor, and it is one API call. The metrics and `setUserAgent` are native, so the useful 90% costs no CDP plumbing. Touch is the exception and it is a deliberate one: `Emulation.setEmitTouchEventsForMouse` needs `webContents.debugger.attach()`, which Electron's docs say the built-in DevTools takes over — measured on Electron 43, it does not, and the two sessions coexist. Both outcomes are handled rather than either being trusted, and the pane reports what it *achieved* (`touchActive`, separate from the `touch` it asked for) instead of asserting a mode it may not have. Touch is worth the state machine because metrics alone test the layout and never the interaction: a swipe carousel, a `@media (hover: none)` rule and any library that branches on `ontouchstart` are all invisible to a narrow viewport that still receives mouse events. Emulation is **per pane**, not per window — a phone beside a desktop is the comparison people actually want — which follows from it being per-`WebContents` anyway. Page zoom rides along in the same control and the same layout field, because it has the same shape of problem (per-`WebContents`, lost when the view is recreated) and is useful well before any preset is: a 1440-wide layout is readable in a 600px pane at 60%. Zoom carries one honest caveat — Chromium's zoom policy is per *origin*, so two panes on one session and origin cannot hold different zooms across a navigation; the alternative is a partition per pane, which is a heavier feature than the problem. |
| Browser pane permissions | **A policy with three sources — the user's stored answer, the project's `ide.permissions`, then veld's defaults — and a prompt rendered *in the pane*** | Panes used to refuse every permission outright, and the reason was sound: a prompt raised by an embedded pane has no chrome to attribute it to, and "example.com wants your camera" is a lie when the window says Veld. Blanket denial had a cost that had become a functional break, though — a page that screenshots itself through `getDisplayMedia({ preferCurrentTab: true })` could not do so inside a browser pane. The prompt is therefore a strip in the pane's own chrome rather than a native dialog: there it can name the origin, the pane and its session colour, which is exactly the attribution a dialog cannot give. It sits *above* the slot, never over it, because a native view paints over DOM whatever the z-index says; shrinking the slot is free since its `ResizeObserver` republishes the view's box. **Handlers are registered per session, not per view** — panes sharing a profile share one `Session`, and the handler is asked about any `WebContents` on it including a pane's *detached DevTools frontend*, so dispatch starts by resolving the `WebContents` back to a pane and denies anything unresolvable. Two constraints are Electron's, not choices: the *check* handler is synchronous so it cannot prompt, which means `navigator.permissions.query()` reports `denied` until a real request has been answered (and is the strongest argument for the config layer, whose answer *is* available synchronously); and `getDisplayMedia` is rejected outright without a `setDisplayMediaRequestHandler`, since there is no built-in picker to fall back on. A prompt's answer is **sticky** per (session, origin, permission) — as Chrome's camera and microphone answers are — which is also what lets the display-media handler re-resolve the verdict for the same `getDisplayMedia` call instead of raising a second prompt. Screen capture is granted **only at an origin veld serves**, and hands over only the requesting frame. One Electron mapping detail is load-bearing and cost three test rounds to find: `getDisplayMedia` arrives as a **`media` request with an empty `mediaTypes`**, not under the `display-capture` name that also exists in the request union — Electron fills that array only for *device* capture. Reading the empty case as a device enumeration (which is what it means on the *check* handler, where `enumerateDevices` asks whether labels may be shown) refused every in-pane screenshot before the display-media handler was consulted, and resolved to no permission id at all, so it could not even raise a prompt — a permission the user could have granted, denied with no recourse in the UI. The two handlers now say which they are. |
| Project-declared permissions | **`ide.permissions` in `veld.json`, with the user's own answer outranking it** | Giving the key reserved in schemaVersion 3 its first real meaning rather than adding a config surface (`ide.quicklinks` lands with it). It was spelled `ui` while it was wholly reserved and was **renamed to `ide`** in the same release that interprets it — a top-level key rename is breaking, so there was no later chance at it, and `/ide` is the route while "UI" could equally have meant the dashboard or the CLI's own output. A config still using `ui` gets an unknown-top-level-key error naming the rename. A repo that can already run arbitrary commands through `veld orchestrator start` is not meaningfully constrained by withholding a camera from its own dev server, so a *loopback* grant costs nothing that was not already spent; a **remote-origin** grant is a genuine step further — a standing capability for third-party JavaScript — and the mitigation chosen is visibility rather than a blocking prompt: every config grant appears in the pane's per-site panel labelled *set by veld.json*, and a user's answer wins in both directions. Origins carry no `${...}` interpolation — the panel and the permission check both run with no live run to resolve against — but they **do** take a leading `*.` on the host, and that is not a convenience: veld's own URLs are `{service}.{run}.{project}.localhost`, so the run name is *in the hostname* and a pinned host is a rule that survives exactly one run. The wildcard is confined rather than trusted: leading label only, matched label-wise (so `evilveld.localhost` misses `*.veld.localhost`), not matching the apex itself, and refused over a single label — `*.com` is the accident worth blocking outright, with `*.localhost` allowed because RFC 6761 pins it to loopback. Malformed entries are dropped and reported by `veld orchestrator lint` as warnings, never load errors — F0.1 says a config that will not load takes `veld orchestrator stop` with it, and a typo in a desktop-only convenience field has no business doing that. Ids are veld's own rather than Electron's in one place on purpose: Electron reports camera and microphone as a single `media` permission, and a per-site panel has to show the two switches every browser shows. |
| Emulated media features | **`Emulation.setEmulatedMedia` over the same CDP session touch uses**, and *both* now driven by one applier | `prefers-color-scheme`, `prefers-reduced-motion` and `forced-colors` are the same question a device width asks, put to a media feature — and the one part of emulation Electron exposes no API for. Doing all three together costs the same call. The load-bearing part is not the CDP command but the ownership: touch previously *detached* the debugger when it was turned off, which would have silently dropped a media override that was still meant to be in force. So the attach is driven by whether anything wants the session and the detach only happens when nothing does, and the pane reports `mediaActive` beside `touchActive` — the same honesty about a session something else can take. No reload, unlike the user agent: a media feature is a live media query and Chromium re-evaluates it, which is why this reads as the page's theme flipping rather than the page being reloaded into another one. The control is worded as being about *the page*, since the app themes itself light/dark too. |
| Browser pane lifetime | Re-created on reload, unlike a terminal | A page is re-creatable state: the URL is persisted in the layout and re-navigated to, so a reload is allowed to drop the views and rebuild them. The page asks for that itself (`reset()`, see the row above) rather than the shell inferring it from a navigation event. A shell is the opposite — see the terminal row above. |
| Icons | One mark, two assets, drawn by a stdlib-only rasteriser (`desktop/scripts/make-icons.py`) | The app icon is the *favicon's* shape (rounded dark tile, white `V`, accent dot) because that is already what veld shows in a browser tab, and the menu-bar icon is `logo.svg`'s mark. The tray asset is a macOS **template** image (`*Template.png`, black + alpha): the OS tints it per menu bar, which is the only way one file stays legible in light *and* dark mode. Shipping the coloured mark instead is a white glyph on a light menu bar. Cost: the accent dot is a shape there, not a colour; the app icon carries the colour. The generator draws the mark analytically — it is a polygon and a circle, since every segment of `logo.svg`'s V is a straight line — so there is nothing to install and the bytes are identical on every machine. Both tools tried first were wrong in the same direction: `qlmanage` (QuickLook) composites thumbnails on an **opaque white background** and pads below its minimum size, which shipped a menu-bar icon that was a white tile with a dark V (a template image is alpha, so an opaque render is a solid blob — and invisible as a bug in any light-background preview), and ImageMagick's SVG renderer is blobby at icon sizes *and* its resize dropped the alpha channel to grayscale. The app icon is inset in a transparent margin, because macOS draws its own shadow into one and a full-bleed tile reads as a bigger, blockier icon than everything beside it in the dock. |
| Packaging | **electron-builder**, macOS + Linux, riding the CLI's release pipeline | The app is packaged in the same workflow run that builds the CLI binaries, before the tag is created, and its artifacts are attached to the same GitHub release. A parallel pipeline would have been less plumbing exactly once and a version-skew source forever. No Windows target: the UI is served by the daemon, so a plain browser already covers that platform and a Windows build would be an installer around a page you can already open. |
| Versioning | **One version, one tag** — the app's `package.json` version is the CLI's version, both stamped from the release plan | The shell renders the daemon's UI, so the two halves are one product with one compatibility surface (the preload IPC a newer UI expects from an older shell). Release CI stamps the planned version into `package.json` before packaging, as it does for the CLI binaries; nothing is committed back to `main`. The app reports skew (`updatePolicy.js` → `versionSkew`) rather than blocking on it: the fix is `veld self update` in one direction and an app update in the other, and neither is something to refuse to start over. |
| Auto-update | electron-updater against the same GitHub releases, **install-in-place only where it can actually work** | The check is uniform; applying it is not. macOS is download-only because Squirrel.Mac verifies that the replacement carries the running app's code signature — and although releases are now Developer ID signed (see the row below), every install out there is still running an ad-hoc build, whose signature no update can match. `MACOS_SIGNED` flips once a signed release has been out long enough to be what people run; until then a downloaded-then-rejected update is worse than no button. A Linux `.deb` is download-only because its files belong to dpkg. The AppImage self-installs, being a single file the running process may swap; `APPIMAGE` in the environment is how it knows it is one. `updateMode()` is one pure function, and the macOS half flips with the `MACOS_SIGNED` constant beside it — a constant rather than a branch to delete, because deleting the darwin case would fall through to a catch-all that returns `"download"` anyway, i.e. a no-op the existing test still passes. Both sides of the constant are tested. **A fourth mode, `"cli"`, outranks all of it on macOS when the veld CLI is present**: the app spawns `veld desktop update --wait-pid <pid> --relaunch` detached and quits, and the CLI — which outlives it — waits for the process to be gone, swaps the bundle and reopens it. That inversion (something outside the app replacing it) is what makes an *unsigned* build updatable at all, since Squirrel.Mac only accepts a replacement carrying the running app's signature; it also delivers the app through curl, which never sets `com.apple.quarantine`, so the install is not subject to Gatekeeper's first-launch check either. It stays the preferred route after signing lands, because it is the one that keeps the app and the CLI on a single version — which is what "one tag, one version" already promises. Three things make that handoff survivable rather than merely clever, and each exists because its absence is silent: the app passes **`--app-path process.execPath`**, so the bundle replaced is the one the user launched rather than whatever is in `/Applications`; the CLI runs the installer with **`VELD_DESKTOP_ONLY=1`**, so an app update cannot reach the code that swaps binaries, restarts the daemon or asks for sudo; and because the app is *gone* while this happens, the installer **relaunches it on every exit path, not only success**, restores the bundle it moved aside if it is interrupted mid-swap, and writes its output to `~/.veld/desktop-update.log` with the outcome in `~/.veld/desktop-update.json` — which the app reads on the way back up (`reportPreviousCliUpdate`). Without that last part every failure mode of the script, from a 404 to a checksum mismatch, arrived as an app that vanished and came back older with nothing said. Every download is offered in a dialog first, including where it could be silent: applying an update restarts the app, and a dock full of terminal panes is not something to interrupt unannounced. **The `"cli"` route now spawns `veld update`, not `veld desktop update`, and the `VELD_DESKTOP_ONLY=1` sentence above is what it deliberately gives up**: an app that quits to be replaced is already paying the restart, so paying it for the app alone and then having the skew notice send the user to a terminal for the other half was two interruptions where one would do. `veld self update` orchestrates the wait and the relaunch itself in Rust — `install.sh` needed no change for this — and the app's stdio is redirected into `~/.veld/desktop-update.log` at spawn, so the CLI's own progress and both installer runs land in one file in order. Which of the two commands is spawned is decided by **capability, not version**: `veld desktop status --json` (the app keeps the spelling every CLI answers) carries a `capabilities` array, `full-update-handoff` selects the new route, and anything unparseable, absent or malformed selects the old one — the failure being avoided is spawning a flag at a CLI that exits 2 with the app already gone. `handoffCommand()` is that decision as one pure function, and the fallback's `--version` is load-bearing where the new route must *not* have it (an older CLI told to install "its own" version relaunches into being offered the newer one forever; `veld self update` resolves the release itself). **The capability is also withheld by a new CLI living under `/usr/local`**, which is what makes it a capability rather than a version floor: install.sh refuses to relocate a system install, so it needs `sudo -n`, and a detached child has no terminal to prompt on — so that machine keeps the app-only route it already had instead of quitting into an update that cannot finish. Two things this route had to be taught that the app-only one never faced: `run_install_script` **appends the running binary's own directory to PATH**, because install.sh picks its install directory with `command -v veld` and the app's deliberate `SAFE_PATH` cannot find one — under which a `/opt/homebrew/bin` machine silently grew a second CLI in `~/.local/bin`; and the app hands its log descriptors to the child **only on the full route**, since `veld desktop update` opens the same file itself and two open descriptions on one path interleave into nonsense. **The app half of a release is now an opt-in the user can withdraw** (`veld_core::desktop_pref`, `~/.veld/desktop.json`), and this route is the one place that is worth stating: clicking *Update* inside the app **is** an answer, so the app-only command records "wanted" on the way past, while `veld self update` obeys a recorded "no" by leaving the bundle alone and reporting the skip through `desktop-update.json` — which is the channel that already exists for exactly this, and the reason an opted-out app reopens with an explanation rather than in silence. Neither route asks: a detached child has nobody to ask, and the question belongs to a terminal or to the installer. |
| Linux artifact naming | `executableName: veld-desktop`, set explicitly | electron-builder derives the Linux executable name from the npm package name, and `@veld/desktop` becomes `@velddesktop`, which its own path validation then rejects — *every* Linux build fails, which (because `release` needs the desktop job) takes the CLI's release with it. The scoped name stays: it is what keeps this npm project unpublishable by accident. Caught by CI's Linux packaging job, not by a local macOS build — which is the argument for that job existing. |
| macOS signing | **Developer ID + notarized in release CI; ad-hoc everywhere else** (`scripts/adhoc-sign.js`) | The point of the Developer ID is not the Gatekeeper prompt but a **stable code identity**: macOS matches TCC grants, Keychain ACLs and Login Items against the designated requirement — `identifier "dev.veld.desktop"` plus the team — and an ad-hoc signature has no identity to match, so every update was a stranger. `identity: null` stays in `electron-builder.yml` so local and PR builds never depend on what is in the building machine's keychain; release CI alone overrides it (`-c.mac.identity=<team id>`) with a throwaway keychain holding only the team's certificate, and the ad-hoc hook stands aside when it sees an identity (`packagerWillSign`). The hardened runtime is on (notarization requires it) with the three V8/native-module entitlements in `build/entitlements.mac*.plist`. Release CI fails closed: no secrets, no macOS release — one ad-hoc release in between would flip every install's identity twice. Ad-hoc still beats unsigned for local builds: on Apple Silicon every executable needs *some* valid signature, and repacking Electron invalidates the one the prebuilt binaries shipped with ("Veld is damaged and can't be opened"). Maintainer runbook: `docs/macos-signing.md`. |
| UI library | **Mantine** (v9), theme mapped to the handoff tokens | Maintainer call, reversing an earlier hand-roll decision: a desktop-scale app accumulates overlay/chrome density (menus, dialogs, palette, notifications, settings) where hand-rolling re-derives focus traps, aria, and keyboard nav forever. Mantine v7+ is CSS-variable-themable, so the handoff palette maps onto it (`src/theme.ts`); custom layout surfaces (rail, panes, top bar) stay hand-built on the token CSS. Specialized libs still win for their niches (xterm.js, resizable panes). |

### Extraction escape hatch

If the extension story matures into a standalone product: `desktop/` and
`crates/veld-daemon/ui/` are self-contained npm projects with no Rust code and
no reverse dependencies — extraction is `git filter-repo` plus a new API
client, not surgery.

## Components

```
┌─────────────────────────────────────────────────┐
│ desktop/            Electron wrapper            │
│  - frameless window (hiddenInset on macOS)      │
│  - macOS tray icon (run status)                 │
│  - loads http://127.0.0.1:19899/ide              │
└──────────────────────┬──────────────────────────┘
                       │ plain HTTP, same as a browser
┌──────────────────────▼──────────────────────────┐
│ veld-daemon         127.0.0.1:19899             │
│  GET  /ide                → embedded UI bundle   │
│  GET  /api/environments  → projects/runs/URLs   │
│  GET  /api/repos         → repos + worktrees    │
│  POST /api/repos/import  → register a git repo  │
│  POST /api/worktrees     → git worktree add     │
│  PATCH/DELETE /api/worktrees/{id}               │
│  POST /api/worktrees/{id}/start → `veld orchestrator start`  │
│  POST /api/environments/{run}/stop|restart      │
│       ?project_root=… (run names repeat!)       │
│  POST /api/environments/{run}/action → node act │
│  GET  /api/logs/{run}    → run + node logs      │
│  GET  /api/stats         → per-node cpu/memory  │
│  GET  /api/shares        → shares/joins/pending │
│  POST /api/shares…       → share, mode, approve │
│  POST /api/pty/tickets   → attach ticket        │
│  GET  /api/pty/attach    → terminal WebSocket   │
│  DEL  /api/pty/sessions/{id} → end a shell      │
└──────────────────────┬──────────────────────────┘
                       │ rusqlite (WAL)
┌──────────────────────▼──────────────────────────┐
│ veld.db   repos · worktrees · projects · runs…  │
└─────────────────────────────────────────────────┘
```

### `crates/veld-daemon/ui/` — the /ide management UI

React + TypeScript + Vite. Built as a **single self-contained HTML file**
(`vite-plugin-singlefile`): JS, CSS, and fonts (Inter + JetBrains Mono
variable woff2, base64) are inlined so the daemon can embed it with
`include_str!`. No external
requests at runtime — branding rule.

- Served at `GET /ide` (one route; the app is a SPA with client-side state, no
  router needed yet).
- Talks to the same-origin `/api/*`. All mutating calls send the
  `X-Veld-Request: 1` CSRF header the daemon requires.
- Polls `/api/environments` + `/api/repos` (5s) — same model as the v1
  dashboard — plus `/api/shares` and `/api/stats` on the same tick while IDE mode
  is on screen (runs mode does its own). Push/SSE is a later increment.
- Detects the Electron shell via a `?shell=electron` query param to render the
  native-title-bar layout (drag region, traffic-light inset padding) instead of
  the browser-build header row. In native full screen macOS moves the traffic
  lights out of the content area, so the shell mirrors that state onto
  `<body data-fullscreen>` (preload `window.fullScreen` + `onFullScreen`,
  applied by `watchFullScreen` in `shell.ts`) and the bar drops the inset. No
  CSS can detect it: `:fullscreen` is the element API and
  `display-mode: fullscreen` never matches an Electron window.
- The v1 dashboard at `/` is untouched until the runs-mode rebuild reaches
  parity and takes it over.

#### Worktree rail and command palette

- **Rail rows** carry inline start/stop controls, but only while the rail is
  expanded — a 64px collapsed row has no space, so right-click is its
  affordance in both states. Rows are `div[role=button]`, not `<button>`,
  because they contain real nested buttons and a button inside a button is
  invalid HTML that browsers resolve by dropping the inner one. The row's
  `onKeyDown` must therefore ignore events bubbling from those children, or it
  cancels their activation. Known cost: `role="button"` takes presentational
  children, so the nested controls aren't exposed to assistive tech — the
  honest shape is `role="listbox"` on the rail with `role="option"` rows,
  deferred to a later increment.
- **A hand-off is a lane value, and its agent is the daemon's until it spawns.**
  `veld ide worktree new` (`POST /api/handoffs`) files the checkout under
  `worktrees.lane = "\0handoff"` — the pinned *Waiting for you* section under main —
  rather than behind a flag, because every way of moving a row writes `lane` and
  every lane a user can write differs from that one, `""` included: dragging out,
  *Move to lane* and batch moves all leave the section with no code that knows it
  exists, where a flag would need clearing on each path and a drop into the
  ungrouped section (`""` → `""`) is a no-op that sends no PATCH at all. The
  pending agent pane is a `worktree_handoffs` row (v18) naming a session id the
  daemon chose. **By default the daemon starts it itself** (`worktree.autostartHandoffs`,
  `pty/autostart.rs`) — never for `--from-here`, and only when the pane is declared
  identically in the project's main checkout and the new one, so an agent cannot
  commit a command and have it run unwatched. The row's `started` column (v22) is
  `HandoffLaunch`: `Launching` — written with the hand-off itself, after
  `autostart::begin` claims a slot — while it spawns the session through the same `prepare_ticket` a window's ticket goes
  through and hands the agent the prompt (at launch where it takes one, else typed
  behind the bracketed-paste gate `promptDelivery.ts` uses, with the `\r` sent
  only once the paste visibly echoed), then `Running`. While
  `Launching`, `GET …/handoff` answers `409 starting` (the window asks again in 2s)
  and an attach does not retire the row; a daemon that stops mid-start leaves it
  `Launching`, and the next boot hangs the agent up and gives it back. No window is
  involved, so the session is a detached one nobody has kept; the reaper skips
  both states' sessions, and a start leaves the last few session slots free. Once
  `Running`, the first window that shows the worktree seeds an attach-only tab
  under that id (`startedHandoffTab` — no `markPaneCreated`, no prompt, no review),
  and its attach retires the row (`HandoffStep::RetireNow`). A start that cannot
  deliver the prompt hangs up and goes back to `Waiting`; a `Running` row whose
  session has died goes back too, with `relaunch` so the window reviews rather
  than counting the dead tab as approved. Both fall through to the window path below.
  With the setting off — and for those fall-throughs — the first window that shows
  the worktree seeds a tab under that id (`handoffPaneTab`) and queues the prompt, and the row is deleted when *that*
  session spawns (`pty::finish_agent_handoff`), not when a window reads it — so a
  reload or crash between the two leaves it for the next window, and the tab
  already in the layout is the same tab, not a second one. With
  `worktree.reviewHandoffs` on (the default) the seed effect opens a
  `handoff-review` dialog instead of seeding, and **Start** (or another agent
  pane from its split-button menu, remembered through `rememberLastAgent` as
  the project's usual agent) seeds through the same `startHandoff`, after storing an edited prompt (`PUT …/handoff`) so a
  reload before the spawn sends the edit; a tab already in the layout under that
  session id means it was approved before a reload, so it is not asked again.
  The review never opens over another dialog — reopening the worktree asks, and
  so does a click on the row already shown (`handoffAsk`, since the seed effect
  only runs when the shown worktree changes). **Move to trash** bins the
  worktree and leaves the hand-off row on it: trashing keeps the lane, so a
  restore puts it back in the section, ⌛ and prompt intact, and only a
  permanent delete drops the hand-off (the row cascades). The hourglass on a
  row reads `worktree.handoff`, not the lane, because `--group` files a
  hand-off straight into a user group where it is just as much waiting.
- **Creating a worktree happens in a lane, not beside the rail.** There is one
  "＋" per rail section that can hold a checkout (the ungrouped section and each
  user lane), and the toolbar's global "+" is gone in the expanded rail. The old
  single button could only ever mean *ungrouped*, so filing a new checkout was
  always create-then-drag; a per-section button makes the destination the thing
  you clicked, and the lane rides on the create request rather than a follow-up
  PATCH so the row cannot appear in the wrong section first.
  - The ungrouped section therefore **gained a header** ("Worktrees"), since a
    headerless section has nowhere to put a button and the default destination
    would otherwise have been the only unreachable one. "Worktrees" and not
    "Ungrouped" because most repos define no lane at all and that header would
    name a state they never left.
  - The **collapsed** rail keeps the toolbar "+", mirroring how "New lane" is
    expanded-only: collapsed there are no headers, so it is the only place a
    create can live. It files into the ungrouped section.
  - `RailGroup` carries `addable` and `editable` as explicit flags rather than
    the view deriving them from `pinned`. They are three different claims: the
    trash takes drops but cannot be created into, and the ungrouped section is
    unpinned and creatable but has no lane record to rename or delete.
  - The per-lane **row count was removed** from the header. It restated what the
    rows immediately below it already show, in a surface whose entire job is
    showing those rows, and its slot is where the "＋" now sits.
  - A checkout created from a header lands at the **top** of that section, not
    the end. Unplaced rows sort last (`WT_ORDER`), so the new one appeared
    furthest from both the button that made it and the work about to happen in
    it. The client writes the order after the create with `POST
    /api/worktree-order`, filtered to the rows that were **already hand-placed**
    plus the new one. Sending the full order — what a drag sends — would give a
    `sort_position` to every unplaced row in the repo, so one click of any "＋"
    would silently freeze the label sort everywhere and break the promise that
    what you have not placed stays alphabetical. The daemon clears the positions
    it is not given, so the omitted rows keep exactly the state they had. A
    create that succeeds and a placement that fails is reported, never thrown:
    the checkout exists and only its position is wrong.
- **A whole lane is dragged by its header, and the drop is resolved from the
  pointer.** The header is the handle (its ＋ and ⋮ drag it too, harmlessly —
  they act on click), and the lane's ⋮ menu keeps *Move lane up* / *Move lane
  down* as the keyboard path. Dropping is **displacement**: anywhere on a lane
  means "take that lane's place", and `moveLane` says that with two lane
  **names** — never an index. Which coordinate system an index was in (a final
  position or an insertion point) is the thing that took three attempts to get
  right, with the row drag next door handing out the other kind as the obvious
  template; naming the target deletes the category, and both gestures share the
  one write.
  - **The scrollable list is the drop zone, not the sections.** Per-element
    hit testing made the gesture one-directional and shipped broken twice: the
    9px gutters, the list's padding and everything below the last lane belonged
    to no section at all, so "pull it to the bottom and let go" landed on
    nothing. `laneDropTarget` (model.ts, tested) maps the pointer's Y onto the
    sections' bottom edges instead: above the first lane is the first, below the
    last is the last, a gutter belongs to the lane under it. The DOM read stays
    in the component; the choice is a pure function because it is the part that
    kept being wrong. What this does *not* remove is the travel a downward move
    costs — the dragged lane keeps its place and height while carried, so the
    pointer must clear its own section before the lane below is the answer. That
    is the price of not reflowing the rail under a pointer aiming at it.
  - **The bottom dock is a second drop zone, and it hard-codes the last lane.**
    It is the natural overshoot for "pull this lane to the bottom", so refusing
    there made the last position the one place the gesture could miss — but it
    must not reuse the list's geometry: `getBoundingClientRect` is layout and is
    not clipped by the scroller, so with the rail scrolled up a section below the
    fold has a bottom below the dock's own Y and the drop would land mid-rail.
    The dock means "the bottom" and says so directly. Its whole area answers
    that way, the Trash header included.
  - Lane positions are keyed on `RailGroup.lane` behind `editable`, **never on
    `key`**: the main checkout's key is the literal `"main"` and `"main"` is a
    legal lane name, so keying on it handed that pinned section a real lane's
    position. Same collision the ungrouped header's `aria-label` already guards
    against for `"Worktrees"`.
  - The lane drag and the worktree row drag are separate states with mutually
    exclusive handlers — each drop zone answers only to its own drag — rather than
    one drag model with a discriminant, because they resolve differently: a row
    has meaningful halves, a lane is a block.
- **One start predicate.** `canStartWorktree` gates all four surfaces that can
  fire a run action — top bar, rail row, context menu and palette. They
  disagreed before: some checked "is anything already in flight", others "is
  there anything to start", so one surface offered an enabled control whose
  click was a silent no-op while another allowed a double-spawned
  `veld orchestrator start`.
  - **Starting a *second* environment is a different question, with its own
    predicate.** ▶/■ is a toggle, so `canStartWorktree` can only ever answer for
    an idle worktree — which left "two runs in one directory", a state the daemon
    has always supported and a coding agent produces routinely, reachable from the
    CLI alone. `canStartAnother` gates the explicit *Start another run* entries
    (run selector, palette, rail context menu). It differs in two ways that are
    the whole point: it requires something to be **live** (idle, ▶ *is* the start
    affordance and re-runs the environment on screen), and it gates on
    `pendingForRun` rather than `pendingFor`, because starting one environment
    while another is mid-transition is exactly the case it exists for. The two
    also compute **different names** — `startRunName` re-runs a bound ended
    environment under its own name; `freshRunName` avoids every name the worktree
    has ever used, since "another run named `dev`" is false while a stopped `dev`
    is in the list.
- **One state channel per row, and the run control is it.** A rail row carries
  two dots' worth of meaning — *which worktree is this* and *what is its run
  doing* — and it used to draw them as two adjacent circles. Colour markers
  (#204) made that unreadable rather than causing it: with an emoji the two were
  distinguishable by shape, and with a colour swatch they were not. So run state
  lives on the **run control** (▶ / ■ / spinner) and the row has no status dot.
  The rule this follows is worth keeping: **an identity channel never carries
  state.** Tinting the marker on failure was the obvious alternative and is
  rejected for that reason — the marker's colour *is* the identifier.
  - Failure gets an affordance rather than a colour: `.wt-alert`, an icon whose
    click selects the worktree and reveals its Nodes pane (`revealDiagPane`).
    It renders in the **collapsed** rail too, where the run control cannot go, so
    it is sized to its glyph rather than to a 17px control box.
  - `recovering` routes there as well, and is the reason `worktreeStatus` no
    longer folds it into `partial`: the health monitor restarting a node that
    keeps failing its probe has no expected end, so a spinner read as
    "perpetually starting". Note that issue #214 is **wrong** about the prior
    behaviour, and so was the first draft of this section — folded into `partial`
    it rendered `.dot.partial`, a static amber dot *identical to an ordinary
    starting/stopping row*. The defect was therefore not an absent signal but an
    unbounded restart loop that was indistinguishable from progress, which is the
    worse of the two: a wrong signal gets acted on.
  - **Known and deliberate:** the collapsed rail therefore has no *running*
    signal, only an attention one. It carries the run's status in the row's
    `title` instead. The collapsed mode already drops the alias and the branch;
    what it must not drop is anything asking to be acted on.
  - The ⌘K worktree rows had the identical two-dot collision and have no run
    control to move state onto, so they spell the state out in the hint
    (`PALETTE_STATUS`) — and only for `failed`/`recovering`, since ⌘K is how you
    *go* somewhere and the rail is on screen while it is open.
- **Pending markers** (`prunePending`, `crates/veld-daemon/ui/src/model.ts`)
  are optimistic flags keyed by **worktree *and* environment name**
  (`pendingKey`), cleared when *that environment's* run signature
  (`status:run_id`, via `runSignatureFor`) moves — status alone is not enough,
  because `veld orchestrator restart` returns to `running` and would never register, and one
  slot per worktree was not enough either: a directory can hold two live runs, so
  stopping one while the other started overwrote a marker and stranded its
  spinner. A 60s TTL bounds an action
  that 202s and then never lands. They are a **latency optimisation, not the
  source of truth**: every run control spins on `spinnerAction(pending, run)` =
  `pending ?? transitionAction(run)`, so a run started from the CLI, from another
  window, or already coming up when the window opened spins too. It did not
  before, and that was survivable only while the dot covered those cases —
  deleting the dot without this would have shown ▶ on a run that was starting.
  - **One function, because two surfaces derived it separately and disagreed.**
    The rail row got the observed-transition fallback first and the top bar's
    play/stop did not, so the same worktree spun in the rail and showed a static
    glyph in the bar for the whole of an externally-started transition. Any new
    run control uses `spinnerAction`.
  - `pending` stays a *separate* prop from `spinner`, and only it may disable:
    a spinner is a state display, and a run some other surface started is still
    legitimately stoppable while it comes up. Only an action this window fired
    and has not seen land locks the control. It also keys the restart button,
    since `transitionAction` cannot know a stop-then-start was one action.
  - The two halves must keep agreeing about which statuses are in transition,
    which `model.test.ts` pins as `partial` ⇔ `transitionAction() !== null`.
- **⌘K** fuzzy-searches worktrees *and* commands. With no query the items are
  grouped in `PALETTE_GROUPS` order; once the user types, grouping gives way to
  a single score-ordered list. The matcher runs two scans — plain leftmost and
  one anchoring the query's first character to a word start — and keeps the
  better: plain greedy alone ranks "Switch to Runs" above "New worktree…" for
  `wt`, while anchoring alone can strand the rest of the query and drop the
  item from the list entirely.

#### Panes and terminals (`ui/src/panes/`)

- **Layout is a pure module** (`panes/model.ts`): two docks, each a tab list
  with an active tab, plus a split ratio. Every mutation is a function on that
  value, so the layout rules are unit-testable without a DOM and the React side
  holds only the state cell.
- **One visible dock is always the left one.** Every mutation ends in
  `normalizeDocks`, so a layout is never left-empty-and-right-full. With a single
  pane on screen "left" and "right" name nothing, and the distinction surfaced as
  a tab menu offering *Move to the left pane* with nothing to the left of
  anything. With one dock that action is a split, and it is labelled as one.
- **Terminals live outside React** (`panes/terminalHost.ts`). Unmounting a
  terminal would close its socket and kill the shell, and React unmounts freely
  — on a tab switch, and on every worktree switch, since each worktree has its
  own layout. So the xterm instance and its container element sit in a
  module-level registry keyed by tab id, and the component only *reparents* that
  element into itself. This is also why a tab id must be unique for longer than
  the page: it doubles as the daemon session id.
- **A shell outliving the daemon is only useful if the tabs naming it do too.**
  The PTY belongs to a holder process (see the decision log), so a daemon restart
  leaves the shells running — but reachable only if the layout holding their
  session ids survived as well. A main window's layout therefore lives in the
  daemon's database (`pane_layouts`, migration v15), which survives the app, the
  browser, and the daemon alike; a *detached* window's lives in a slot-keyed
  durable store beside `sessionStorage` (`layoutSlotKey` in `panes/model.ts`,
  `layoutSlot` in `shell.ts`). Two clients must never restore one layout: an
  attach *takes over*, so they would ping-pong every shell between them — which
  is what the daemon's claim registry prevents, and why the slot (for the windows
  that still use one) comes from the shell instead of being assumed.
- **Which shells were *expected* to still be running is a client-side fact, and
  it now travels with the layout.** A terminal that cannot reattach has to say
  so rather than quietly opening a fresh prompt, which needs the answer to "did I
  think this one was alive?" — `noteExpectedResumes` in `panes/terminalHost.ts`,
  fed by every layout the daemon hands over. It used to be read once at module
  load from this page's own storage, which is precisely why a browser tab said
  nothing: it had no storage to read, so every one of the app's live terminals
  looked brand new to it.
- **A worktree's default layout starts no shell.** `defaultLayout` seeds a `new`
  pane rather than a terminal: a terminal tab's id *is* a daemon session id, so
  seeding one made merely selecting a worktree start a real shell — and now a
  holder process with it — against a cap of 48.
- **Removing a tab from a layout is what ends a shell** — not closing it, and not
  intending to. `pruneTerminals` runs off the `[layouts]` effect and disposes any
  session the layouts no longer name, which is the whole collection mechanism.
  Anything that moves a tab *somewhere else* must therefore call
  `releaseTerminal` first: it tears down this page's half of the session (socket,
  xterm, element) without the `DELETE` that hangs up the shell, so by the time
  the prune runs there is nothing left for it to collect. That is the difference
  between detaching a pane and closing one, and it is one function call.
- **`splitWithTab` is the operation `moveTab` cannot express.** With both docks
  on screen, "put this on the right" is a dock index. With one, making a tab the
  *left* pane means everything else becomes the right one, and no index says
  that. Dropping on a pane edge means the former when there are two panes and the
  latter when there is one, so it is one function rather than a branch at the
  call site.
- **Shift+Enter is a key handler, not a preference** (`panes/terminalKeys.ts`).
  A terminal cannot distinguish it from Enter — there is one carriage return on
  the wire and no modifier byte for it — so nothing on the daemon side could
  implement it. The handler sends `ESC CR`, which is what Claude Code's
  `/terminal-setup` configures iTerm2 and VS Code to send, so a coding agent's
  composer reads it as a newline with no setup inside Veld. `preventDefault` is
  load-bearing: without it the browser still delivers the key to xterm's hidden
  textarea and the shell gets a bare `CR` as well — a newline *and* a submit.
  Alt+Enter is left alone, and other modifier combinations pass through, because
  swallowing them would be eating someone else's keybinding.
- **A URL a terminal produces is routed by the daemon, not by the renderer**
  (`veld_core::ide::route_url`, `POST /api/pty/sessions/{id}/open-url`). Two
  entry points reach it — a click on a link in the output
  (`@xterm/addon-web-links`, which is worth the dependency because it stitches a
  URL back together across the rows a terminal wrapped it onto) and `$BROWSER` in
  the session's environment, which a process in the shell invokes and which lands
  in `veld ide open-url`. Both ask the same question, and half the answer is
  `ide.externalOrigins` in the project's `veld.json`, which the renderer does not
  read: a policy copy on this side would be a second implementation of it.
  The URL is parsed **once**, in the daemon, with `url::Url` — the same standard the
  renderer's `new URL()` and Chromium implement — and the **canonical serialisation**
  is what travels onward. Routing on the caller's spelling and opening something else
  was a real hole rather than untidiness: a hand-rolled parser ended the authority at
  `/?#` only, so `https://accounts.google.com\@evil.com` routed on `evil.com` (not
  exempt → a pane) while a browser loads `accounts.google.com`, and a tab character in
  the host did the same — either one silently sidesteps an `externalOrigins` entry,
  which is the one control the feature offers for SSO hosts.
  Delivery is a new `open_url` control frame on **that session's socket**, so the
  socket *is* the routing decision — the page attached to a session is the window
  whose dock holds that terminal, and no window id has to be invented, stored, or
  kept correct across a detach. Placement then follows `onBrowserOpenRequest`'s
  shape exactly: find the dock holding the tab whose id is the session id, and add
  a browser tab to it.
- **`$BROWSER` is not enough, because the case that matters does not read it.**
  An agent's shell tool runs `open <url>` directly (`Bash(open "https://…")`), and
  Claude Code sets `BROWSER=true` for its children on top of that. So the shim
  directory has to be on `PATH` — and `PATH` set in the spawn environment does not
  survive a login shell, which is measured rather than assumed: macOS
  `/etc/zprofile` runs `path_helper`, which rebuilds `PATH` with the system
  directories first, so a prepended entry lands behind `/usr/bin` and `open` still
  resolves to `/usr/bin/open`; Debian's `/etc/profile` overwrites `PATH` outright.
- **So veld owns exactly one file in a shell's startup, and hands control back
  immediately** (`pty/shims.rs`, `zshenv`). `ZDOTDIR` points at a veld directory
  holding a single `.zshenv`, which (1) restores `ZDOTDIR` to the user's value —
  unsetting it when they had none, since `ZDOTDIR` is conventionally set *in*
  `~/.zshenv` — (2) sources the user's `.zshenv`, whose place in the order it took,
  and (3) registers a `precmd` hook that prepends the shim directory. Everything
  after that stage is the user's own file, read in the normal order, with their own
  `$ZDOTDIR` visible to it. Nothing of the user's is edited or wrapped.
  **A hook, not an assignment**, and that is the whole point: an assignment in
  `.zshenv` is what `path_helper` undoes two steps later, while `precmd` runs
  before the first prompt — after every rc file. It stays registered and is
  idempotent, so a later `PATH` rebuild (a venv, a version manager) cannot silently
  drop the shim. Pinned by a test that drives a real `zsh -l -i` whose `.zshrc`
  rebuilds `PATH` from scratch; note that the test has to feed **stdin** rather than
  use `-c`, because `zsh -i -c` prints no prompt and therefore runs no `precmd` —
  a `-c` version of that test passes while the mechanism does nothing.
- **zsh only, and the reason is structural**: it is the one shell with a startup
  file that runs *before* `$ZDOTDIR` matters and a hook array that runs *after*
  every rc file. bash has no env-only interactive hook (`BASH_ENV` is
  non-interactive shells only) and reaching one through `--rcfile` means veld
  reimplementing the user's login-startup order. bash, fish and the rest get
  `$BROWSER` plus the documented `$VELD_SHIM_DIR` line.
  `terminal.interceptSystemOpen` turns the whole thing off, because anything that
  runs inside a shell's startup gets a switch; it is read at **ticket** time, where
  the database is already open, so nothing puts a `Db::open()` on the
  session-spawn path.
- **Three features ride that one file, and each gates its own half of it.**
  `terminal.shellIntegration` adds the OSC 133 prompt marks that mark a worktree's
  row in the rail, and `terminal.agentIntegration` puts an agent wrapper (`claude`,
  `codex`) in the shim directory (so it needs the directory on `PATH` even when the browser
  feature is off). `terminal.claudeIntegration = mod` adds `VELD_CLAUDE_INTEGRATION`
  and `CLAUDE_CODE_PLUGIN_DIRS`, naming the Claude Code mod written beside the
  wrappers; the `claude` wrapper then passes straight through. All three settings are read at ticket time into one
  `shims::SessionOptions`, and the generated file decides what to run from the
  **variables in the environment** (`VELD_SHIM_DIR`, `VELD_SHELL_INTEGRATION`,
  `VELD_AGENT_HOOKS`) rather than from a file that exists or does not. That is what
  keeps the switches independent without three files, and it is why a settings
  change needs no directory rewrite: the shim directory is written once per daemon
  start, so a gate keyed on a file's absence would be wrong for every shell
  already open. The first version gated shell integration on
  `terminal.interceptSystemOpen` and made the badge vanish when the *other* switch
  was turned off.
- **The coding-agent wrapper is the one shim that stands in front of a command the
  user types deliberately**, so it is built to be unreachable for anything but a
  plain interactive launch: no arguments, or a first argument beginning with `-`,
  and no `-p`/`--print`/`--settings`. Every Claude Code subcommand is a bare first
  word, which is what keeps `anthropics/claude-code#42485` — a wrapper injecting
  flags ahead of a subcommand's argv — out of reach. It resolves the real binary at
  run time (a user may install the agent after the daemon started) by walking `PATH`
  and comparing **physical** directories, using shell builtins only: the first
  version used `$(dirname "$0")`, and on a `PATH` without `/usr/bin` the missing
  `dirname` left the self-exclusion empty and the wrapper `exec`ed itself until an
  rlimit killed it. That one guard therefore **fails closed** — a wrapper that
  cannot establish its own directory refuses — while every other failure path
  `exec`s the real binary untouched. Adding a second agent is covered by
  `veld_core::agent`'s module docs; the invariants are in the repo's AGENTS.md.
- **A shim may shadow a real tool; it may never invent one.** `xdg-open` does not
  exist on macOS, and generating a shim for it put a command on `PATH` whose only
  answer is "no system opener" — so the portable idiom
  `command -v xdg-open >/dev/null && xdg-open "$f"` stopped finding nothing and
  started finding something broken, for every file type rather than just URLs. A shim
  is written only where `real_opener` finds something behind it, and a stale one is
  removed when the tool disappears. `veld-open` is the exception: `$BROWSER` is a
  variable veld sets itself, so it shadows no name.
- **The `$BROWSER` half is re-asserted once, after the rc files.** A user whose
  `.zshrc` exports its own `BROWSER` would otherwise switch that half off silently;
  the `veld_browser` hook takes it back on the first prompt and keeps their value in
  `VELD_BROWSER_ORIGINAL` so a fall-through opens the browser they chose. **Once**,
  not every prompt: an rc file is startup, but `export BROWSER=lynx` typed at a prompt
  is a deliberate act and veld does not argue with it.
- **`veld self doctor` reports it**, because the failure mode is silence: the shims are
  written once at daemon start and a `OnceLock` means a failure is never retried, so a
  daemon with no sibling `veld` (a moved install, an interrupted update) leaves the
  feature off with only one line in a log. The row checks the script exists *and* that
  the CLI path baked into it is still there.
- **Every branch that is not "one http(s) URL, in a Veld terminal, that the daemon
  routed" ends in `exec`ing the real tool with the original argv** — `open .`,
  `open report.pdf` and `open -a Safari …` must behave exactly as they did before
  veld was in the picture, and a wrapper around a command people use dozens of
  times a day has no other acceptable failure mode.
- **Never write into a live shell.** A `[veld] …` notice injected into a running
  terminal lands in the middle of whatever full-screen program is redrawing
  (Claude Code, vim, top) and corrupts it. Notices are for shells that have
  *ended*; anything about a live one goes on the pane's status chip.
- **Replayed scrollback is bracketed, and input is gated inside the bracket.**
  Recorded output can contain queries the shell once made (device attributes,
  cursor position, colour). Parsing them again makes the emulator answer them
  again, and that answer reaches a shell that asked nothing — arriving as
  keystrokes. The symptom was a `1;2c` fragment at the prompt after every
  reload. The gate lifts on xterm's `write` completion callback rather than on
  `replay_end`, because the answers are emitted while parsing, not on receipt.
- **`fit-addon` sizes the grid from the computed height of the terminal's
  parent element**, which with border-box sizing includes that parent's own
  padding. Padding there therefore buys a row that doesn't fit and the bottom
  line renders off-pane; the padding belongs on the wrapper *outside* the
  measured element (`.term-slot`, not `.term-host`).
- **Focus** is shown with `:focus-within` on the dock rather than the layout's
  `focused` field — that field only says where a new tab would open, while the
  CSS tracks real DOM focus and picks up xterm's hidden textarea for free. Only
  the focused dock's terminal claims the keyboard on mount; both docks mount on
  load, so focusing unconditionally handed it to whichever mounted last.

#### Run diagnostics and sharing (`ui/src/shared/`, `panes/RunPanes.tsx`)

- **`ui/src/shared/` is what both modes render.** `RunViews.tsx` is the unit of
  reuse — `NodesView` and `LogsView`, over `NodeList`/`nodeRows` and `LogsPanel` —
  with the sharing pieces (`ShareControls`, `PeerShareStrip`, `WebShareStrip`,
  `JoinRequestRow`, `RunSharePanel`) and the formatting helpers beside them. Runs
  mode is now *only* a head, run controls and a Nodes|Logs switcher over those
  views; IDE mode is the same two behind pane tabs. Anything host-specific is a
  prop: `fill` (own the parent's height vs. sit in a card), `visible` (a card keeps
  a hidden view mounted so its filters and scroll survive; a pane unmounts), and
  `selected` (whether the *host* owns the history choice — a card's head picker
  does, a pane has none, so the view grows its own). When the nodes view gets
  scrubbable resource timelines, it gets them once.
- **Errors are toasts, everywhere** (`shared/notify.ts`), which is why no shared
  component takes an error-reporting prop: there is one behaviour, not one per
  host. It replaced `window.alert` in runs mode (blocks the page, steals the
  keyboard) and a banner in IDE mode (reflows the panes on every failure). Each
  toast carries `data-veld-overlay`, because a native browser pane paints over DOM
  — an unmarked toast is an error nobody sees. The attribute goes on the
  notification, never on the always-mounted container.
- **The daemon omits empty arrays.** `veld_core::share::ShareInfo` marks
  `public_urls` and `connections` `skip_serializing_if = "Vec::is_empty"`, so a
  peer share with no joiners arrives with neither key while the TS type claims
  both — and `s.public_urls.length` is a TypeError that takes the view down.
  `normalizeShare` in `api.ts` fills them once, at the boundary; the declared type
  describes what consumers get, and the comment says why it is not what the wire
  carries.
- **Two error shapes on one API.** The management and desktop routers answer
  `{"error": …}`; the share router returns a bare `text/plain` body. The client
  read only the first, so sharing's refusals — the ones that tell you exactly what
  to add to `veld.json` — surfaced as `400 Bad Request`, which reads as a bug in
  Veld rather than as a config that has not opted in. `errorMessage` handles both.
- **The nodes view is a card per node, not a table.** The same view renders in a
  300px pane and in a 1080px card, and columns cannot survive that range: they
  either squeeze every cell to two characters or get dropped as the width shrinks,
  which loses a fact (the pid, the URL) exactly when someone needed it. Container
  queries doing the dropping was the first attempt and it is the wrong shape. A card
  has nothing to lose — the long values get their own line, and width only decides
  where things wrap. Ordered by how often each part is read: identity and state,
  then the URL with its actions, then what is wrong, then what you can do about it;
  resources sit on the opposite edge of the first line, because that is the column
  people scan *down*. With no header row to carry meaning, units travel with the
  values (`pid 21672`, an `aria-label` of "Memory 212 MB").
- **Opening a node's URL in a pane is a prop, not a capability check.** The card
  shows that button when the host passes `onOpenPane`, which only IDE mode does —
  runs mode has no panes, and a control saying "open here" with no *here* is worse
  than no control. It is deliberately not gated on Electron: a pane is a pane in
  the browser build too (an iframe there), and all three entry points — this
  button, the URL launcher and ⌘K — go through the same `addTabToFocused`, so none
  of them invents its own placement.
- **Tabs shrink before the strip scrolls.** Only the tabs are in the scroll box, so
  the `+` follows the last tab while there is room and pins to the end of the strip
  once there is not — one layout, not a second mode. Labels are clamped (a browser
  pane's label is the *page title*, which can be a sentence, and one wrapped to two
  lines deformed the whole strip), tabs shrink to a floor that still shows the kind
  glyph and the close button, and past that the strip scrolls. The active tab
  scrolls itself into view, because a tab can become active without being clicked —
  ⌘K, a drop, or closing its neighbour. There is no scrollbar (30px has no room for
  one), so each edge carries a **fade that appears only while something is past
  it** — otherwise a scrolled strip has a hidden state with nothing to announce it,
  and a permanent gradient would dim the first and last tab of a strip that fits,
  saying the opposite of what it means. The edges are measured (`ResizeObserver` for
  the tab count and the dock's width, the scroll event for the position) rather than
  inferred. The fade is three layers, because one colour gradient is nearly
  invisible in both themes for opposite reasons — in the dark theme an unselected
  tab *is* the strip's colour, in the light one the tones are close: the strip
  colour hides the tab's edge, a black wash dims what is under it (the text, which
  is what the eye reads as cut off), and a 1px line marks where the cut is. One trap when wrapping the tabs in a scroll box: `.pane-tabs` centres
  its items, so the scroller needs `align-self: stretch` or it stops filling the
  strip and every tab in it renders as a floating chip — which is exactly how it
  shipped for one round.
- **`LogsPanel` has two shapes, one implementation.** In a card it is a
  fixed-height area that stays mounted while its tab is hidden (filters and scroll
  survive); in a pane (`fill`) it is the whole dock body, with the toolbar fixed
  and the log area taking the rest. The pane variant is keyed by run instance, so
  a restart or a worktree switch does not carry another run's node filter in.
- **The logs viewer decodes ANSI, and the terminal's palette is the one it uses.**
  A log line is written for a terminal — the CLI colours its own output and dev
  servers colour far more — so `shared/ansi.ts` turns SGR into styled spans, drops
  every other escape sequence (there is no cursor to move in a line), and treats a
  carriage return as the line starting over, because otherwise a 40-step progress
  bar renders as all forty frames at once. Three consequences worth keeping: the
  16-colour palette **moved out of `terminalHost.ts`** into that module and is now
  shared, since the same output coloured one way in a shell and another in the logs
  reads as a bug in whichever you saw second; `stripAnsi` is *defined* as the spans
  joined, so search can never match text no span contains; and search runs over the
  **joined** text rather than per span, because `ERROR` bold followed by a plain
  message is the commonest colouring there is and a per-span search cannot see a
  word that straddles the boundary. Searching the raw line was the previous
  behaviour and silently missed any word with a colour change inside it.
- **A tab strip is one keyboard stop, and its arrows do not select.** Tabs carry
  `role="tab"` inside a `role="tablist"` scroller with a roving `tabIndex`, so Tab
  reaches the strip once and `←`/`→`/`Home`/`End` move within it; `Delete` closes,
  which is why the close button is deliberately *not* a tab stop (with both docks
  full, tabbing through every close button on the way to the content is worse).
  **Manual activation** is the load-bearing half: the ARIA pattern's other variant
  selects as focus moves, which here would mount a `WebContentsView` for every
  browser pane walked past and replace what you were looking at on the way. Only
  the selected tab carries `aria-controls`, because a dock has one panel and it
  shows the active tab — pointing an unselected tab at it would send a screen
  reader to another tab's content. The key-to-index arithmetic is
  `panes/tabKeys.ts`, pure and tested; the DOM half reads the tablist's own
  children, which already hold what a threaded index would have to reproduce.
- **A browser pane refuses Veld's own UI.** `/ide` inside `/ide` is the first thing
  anyone tries, and the reason to catch it is not the joke: a nested instance is a
  second complete copy of this app against the *same* daemon — its own pane
  registry, its own PTY session ids spending the 48-session cap, and the shared
  worktree layout store and the shell's claim map written from a place no window
  knows about. `isVeldOwnUi` matches `/` or `/ide` on **this document's origin or
  `veld.localhost`**, deliberately not on any loopback host: previewing a dev server
  on `localhost:3000` is the pane's whole job, and a project with its own `/ide`
  route is not far-fetched. The refusal is `nested` on the pane's state rather than
  an `error` (nothing failed) and it is read by `paneCovers`, which stays the single
  decision about whether a view is hidden. No `WebContentsView` is created while refused —
  creating the thing being refused in order to keep it hidden would mint the very
  sessions this prevents. (The browser build does create its `<iframe>` element,
  because a forced navigation assigns `src` to it, but leaves that `src` unset, so
  it loads nothing either way.) and the screen offers both ways out: the system browser,
  and loading it here anyway, which addresses the *refused* URL rather than whatever
  the address bar currently holds.
- **The panes poll through the app, not themselves.** `/api/shares` and
  `/api/stats` ride IDE mode's existing 5s tick, `allSettled` beside the two calls
  that decide the offline banner — a stats hiccup must keep the last values rather
  than blank the view, and runs mode already polls its own on its own cadence, so
  the extra two reads are skipped while it is the mode on screen.
- **A share action is not a `PendingAction`.** Those markers clear when the
  *run signature* moves, which a share never touches; one taken out for a share
  would sit spinning until its 60s TTL. The poll is what confirms a share, and a
  failure surfaces as a toast, like every other action's.

#### Browser panes (`ui/src/panes/browserHost.ts`, `BrowserPane.tsx`)

- **Two backends behind one registry**, chosen once at module load by whether
  `window.veldDesktop.browser` exists. Views live outside React for the same
  reason terminals do, one notch weaker: a remount would reload the page and
  discard scroll position, form state and anything the dev server had
  hot-reloaded in.
- **Nothing may render on top of the slot.** Under Electron the content is a
  native view at the slot's screen rect — chrome goes above it, status below it,
  and the empty-pane placeholder only exists while there is no page. A `position:
  absolute` decoration over the slot would be invisible in the browser build and
  cover the page in the desktop one.
- **The renderer owns the geometry.** A `ResizeObserver` on the container covers
  resizes; a 400 ms tick catches a pane that *moved* without resizing (a banner
  appears above the dock, a transition settles after the observer fired), and only
  sends IPC when the box actually differs. A native view left behind does not
  glitch subtly — it covers the wrong part of the window.
- **Only `http(s)` reaches a view**, checked in `normalizeBrowserUrl` *and* again
  in the shell (`safeUrl`), because a renderer is not a trust boundary. The
  renderer copy is what turns a bad address into an error instead of a silently
  ignored Enter; restored layouts are re-validated on the way in, since storage
  is where a hand-edited `javascript:` URL would sit waiting.
- **A focused native view swallows every keystroke**, so the app's accelerators
  are dead while a pane has focus. The shell intercepts `Ctrl/⌘+Shift+P` only,
  moves focus back to the page, and forwards it — `⌘K` is left to the previewed
  page, which is likelier to want it.
- **A URL row's primary action is opening it here**, with copy and
  open-externally as siblings rather than the row's only affordances. Siblings,
  not nested: a `<button>` inside a `<button>` is invalid HTML and browsers
  resolve it by dropping the inner one.
- **The session set is per worktree**, so two worktrees can each hold the same
  slot (their runs are on different hostnames, so the shared jar never shows).
  Removing a session returns its panes to Default rather than being refused —
  refusing meant the session you were looking at was the one you could never
  remove. Only this worktree's panes move, because the sets are per worktree.
- **A pane's own slot is unioned into its menu** (`sessionSetFor`). A restored
  layout can name a session the stored set has lost, and a pane missing from its
  own menu is worse than an extra row.
- **A session is a colour, in three places** — the tab's own kind glyph (a globe,
  tinted; one marker rather than an icon *and* a dot at tab size), the pane's
  session control, and the chrome's bottom edge. The edge rather than a strip above the
  view: a strip would move the native view's box every time the session changed.
  The colours are literal hexes in the model, not theme tokens, because an
  identity marker that changes with the theme identifies nothing.
- **`target=_blank` becomes a tab in the same dock**, carrying the pane's
  profile, because the shell denies the native popup and defers placement to the
  layout. A popup that relies on `window.opener` therefore breaks; the OAuth
  flows that need one are the known cost.

#### Device emulation, zoom and DevTools (`ui/src/panes/devices.ts`)

- **The state lives in the layout, and is re-asserted on create.** Emulation, page
  zoom and the user agent are per-`WebContents`, and a pane switching session
  *destroys and recreates its view* — so `PaneTab.emulation` and `PaneTab.zoom` are
  the record, `browserHost` holds the live copy, and both go in with the shell's
  `create` call rather than in a follow-up. A device that arrived one round trip
  late would be visible as the page laying out at pane size and then jumping.
- **The presets are size classes, not model names.** Small/medium/large phone,
  three tablet sizes, a 14″ laptop, a 24″ monitor, a 27″ widescreen — each carrying
  the metrics a current device of that class reports. A list of named handsets is
  the disliked part of every browser's version of this feature: it is long, it is
  out of date within a year of shipping, and the name never answers the question
  being asked, which is *how wide*. It also keeps the table short enough that
  nobody has to maintain a device database.
- **Metrics are stored, not a preset id.** A tab could store `device: "phone"` and
  look the numbers up, but then a layout written by a build whose preset table has
  since moved restores as a different device — silently, and only for the presets
  that changed. The id is kept for the *label* only, and an emulation whose id no
  longer exists reads as "Custom", which is what it now is. Two ids are not in the
  table and still mean something: `custom` (a hand-entered size) and `responsive`,
  which `sanitizeEmulation` therefore has to know about or a dragged pane would
  silently demote itself on reload.
- **The screen is draggable, and the page reflows live while it is.** A fixed list
  cannot contain the width a layout actually breaks at, so any emulated screen can
  be resized from handles on its right edge, bottom edge and corner — the
  `Responsive` entry is that with nothing else claimed, starting at the pane's own
  size. Dragging a preset lands on `custom` and keeps its flags; dragging the
  responsive viewport stays responsive. The screen grows about its **centre**
  (`deviceLayout` again — one placement rule, not a second one for drags), so the
  edge under the cursor moves half of what the size does, and the pointer delta is
  doubled to keep the edge glued to the cursor.
- **The pointer is the hard part of that, in both backends, for one reason: the
  thing being resized owns the events that land on it.** A `WebContentsView` is an
  OS-level sibling, so a mouse event inside its rect belongs to the guest and the
  /ide document never sees it; a cross-origin iframe consumes the ones on it too.
  Either way a drag whose pointer crossed the page would lose its moves *and* never
  see `pointerup` — a gesture that cannot end. The handles being *outside* the
  screen (in the inset) is what makes the common case work; the rest is:
  - under Electron, the shell forwards the view's own mouse events while a drag is
    live (`webContents.on('input-event')` → `veld:browser:pointer`), which is what
    lets the view stay **visible**. The coordinates come from
    `screen.getCursorScreenPoint()` minus the window's content origin, divided by the
    zoom factor — deliberately *not* from the event's own `x`/`y`, whose coordinate
    space the docs never state. That makes them the exact inverse of the CSS→DIP
    conversion the bounds handler does, so the page receives what its own
    `pointermove` would have carried;
  - the iframe backend has no such channel, so its frame goes `pointer-events: none`
    for the gesture. It cannot be hidden — there the frame *is* the thing being
    resized.
  An earlier version hid the native view for the whole drag instead. That was
  reliable and it was worse: you were resizing a rectangle rather than watching a
  layout reflow, which is the entire point of doing this in a pane.
- **Applied sizes are coalesced to one animation frame.** Each one is an
  `enableDeviceEmulation`, which relayouts *the user's page* and fires its `resize`
  handlers; a mouse emits several moves per painted frame, and there is no sense
  relayouting someone's app twice for one frame. The layout write happens once, on
  release. `syncGeometry` also stands down while a drag is live — it draws from the
  applied emulation on a 400 ms tick, so it was a second writer of the one element
  the drag owns, and it won whenever the pointer went still.
- **No DOM readout over the screen.** The size being dragged to goes in the chrome's
  chip, where the emulated size lives anyway. A label over the screen would be
  painted over by the native view in the desktop app and visible in a browser tab,
  which is the worst of both.
- **The renderer computes `scale`; the shell only clamps it.** Fitting a 1920-wide
  viewport into a 600px pane is the entire argument for doing this inside the dock,
  and the arithmetic lives in `deviceLayout` (`panes/devices.ts`) with the rest of
  the placement — where the screen sits, how far it is scaled and what radius that
  leaves are one calculation, and they are pushed together with the bounds. The shell
  applies what it is handed (`safeScale`, `safeRadius`) and deliberately re-derives
  nothing: an earlier version had the shell compute the factor from the box it was
  given, which is one number with two owners and a half-off-screen device waiting to
  happen. Both dimensions bind: the emulated screen *is* the view, so a viewport
  scaled to the width but taller than the box is clipped with nothing to scroll it
  into sight. Note the one thing the renderer cannot see — a native view's bounds are
  device-independent pixels while the renderer measures CSS pixels — which is why the
  *bounds* are converted in the shell (`rect * getZoomFactor()`) even though the
  factor is not.
- **The mobile user agent is the string only.** `setUserAgent` takes a string and
  Electron exposes no metadata argument, so `navigator.userAgentData` and the
  `Sec-CH-UA*` request headers keep reporting the host desktop while
  `navigator.userAgent` claims a phone — a stack that branches on client hints still
  serves its desktop bundle. The pane's device menu says so, in the same spirit as the
  iframe backend's gaps. Closing it properly means `Emulation.setUserAgentOverride`
  with `userAgentMetadata` over CDP, which would put the user agent behind a debugger
  attach that DevTools can take away; that is a trade worth its own increment rather
  than a quiet half-fix.
- **Zoom is re-asserted after every navigation.** Chromium's zoom policy is
  per *origin*, not per view: navigating adopts whatever that origin was last
  viewed at — including a level set by a different pane on the same session — so a
  pane that does not re-assert changes zoom on its own as you browse. That also
  means two panes on the same origin and session cannot hold different zooms
  indefinitely; the last one set wins on the next navigation. Documented rather
  than worked around, because the workaround is a partition per pane.
- **The emulation calls need a committed frame — or the app dies.**
  `enableDeviceEmulation` *and* `disableDeviceEmulation` on a `WebContentsView`
  that has not navigated yet **SIGSEGV the whole process**: not an exception, so
  there is nothing to catch, and the window is simply gone. That includes the
  `disable` call on a view where emulation was never enabled, which is what the
  no-device path did on every pane — the first version of this feature killed
  Electron on startup for exactly that reason. So the metrics are applied on the
  first `did-navigate` (or a main-frame `did-fail-load`, since an error page is a
  normal place to set a device from) and directly thereafter, tracked by
  `frameReady`; a `render-process-gone` clears it again. `setUserAgent` and
  `setZoomFactor` *are* safe before a load, which is the half that matters —
  a document reads `navigator.userAgent` once, while it loads. All of this was
  measured against the installed Electron rather than read, because the docs say
  nothing about it.
- **Touch is the one thing that can be taken away.** There is no Electron API for
  it: `Emulation.setTouchEmulationEnabled` (which makes `ontouchstart` exist) and
  `setEmitTouchEventsForMouse` (which turns a drag into `touchstart`) are CDP, so
  it needs `webContents.debugger.attach()`. Electron's docs say the built-in
  DevTools takes that session — on Electron 43 it does not, and the two coexist
  (measured; `isAttached()` is still true with the inspector open). Both worlds are
  handled rather than either being trusted: nothing is detached pre-emptively (an
  earlier version did, and threw touch away for a conflict this Electron does not
  have), a `detach` from any cause flips `touchActive` to false, and
  `devtools-closed` retries the attach. The pane therefore reports what it
  *achieved* — `touchActive`, separate from the `touch` it asked for — and its menu
  says touch is paused without claiming to know why. Both CDP calls are sent,
  because a page asks both questions: feature detection and behaviour.
- **A user-agent change reloads the pane; a size change does not.** The emulated
  viewport is live — Chromium relays out and the media queries follow — but a
  document read `navigator.userAgent` and tested for `ontouchstart` once, while it
  was loading. Picking "iPhone" and being handed the desktop bundle is the
  confusing half of that, so the UA and touch flags reload and nothing else does.
  On a *fresh* view the order avoids it entirely: emulation is applied before the
  first `loadURL`, so the page's first request already carries the emulated UA.
- **DevTools is always detached** (`openDevTools({ mode: "detach" })`). A docked
  inspector resizes the view from the inside while the renderer mirrors the pane's
  box from the outside, and the two fight — every resize the inspector makes is
  undone by the next `setBounds`, which arrives on a 400 ms tick.
- **The user agent is validated in the shell**, not only in the renderer
  (`safeUserAgent` in `desktop/src/validate.js`). It is the one field of an
  emulation that leaves the process as *protocol* rather than as geometry:
  `setUserAgent` takes a header value, so a CR or LF in one is header injection
  against every origin the pane visits. Printable ASCII, bounded, and rejected
  rather than repaired.
- **The quick switches are reach, not capability — so they are a preference.**
  The responsive viewport and the page's colour scheme are the two things people
  change dozens of times an hour while working on a layout, and both were three
  levels deep in the device menu. They are now one click each in the pane's
  chrome, beside the device button, and the menu keeps every control it had: a
  switch turned off costs a shortcut and nothing else. Which of them appears is
  `browser.quickSwitch.responsive` / `browser.quickSwitch.colorScheme` in the
  settings store, and both default **on**, since a control defaulted off is a
  control nobody finds and reach was the whole point. The keys say whether the
  *switch is shown*; the emulation itself stays per pane in the layout. They live
  in the settings store rather than the layout for the same reason the font size
  does: this is a preference about the app, not state belonging to one pane.
  **Which also means it is not the answer to the 300px pane**, and should not be
  read as one: the document is global, so a switch turned off is off in every pane,
  every window and every browser tab, while bar width is per pane and changes on
  every split. Hiding the switches below a *measured* bar width would answer that
  case directly and would need no key at all — it is the better answer to that
  specific problem, and deliberately not what this is. What the preference actually
  answers is "do I want this shortcut on my toolbar at all".
- **The colour scheme is a three-state cycle, not a dark toggle.**
  System → Dark → Light → System (`nextColorScheme` in `panes/devices.ts`, pure
  and tested). The first version toggled dark against System, which is the shape
  the roadmap described, and it was wrong for one reason: a light-only layout bug
  is as ordinary as a dark one, so half the feature's audience was still going
  three levels into the menu. **System stays the absence of an override** rather
  than becoming a third stored value — it is what `withMediaFeature(…, null)`
  produces, and therefore what lets the CDP session be released, so it has to be
  reachable *by cycling* and not only from the menu. An unrecognised scheme (one a
  newer build wrote) returns System, which is the same answer `light` gets — that is
  the function being total, **not** a guard against a reachable state:
  `sanitizeMedia` already drops any scheme outside `MEDIA_FEATURES` on every layout
  load, so the real defence is upstream and this is not licence to weaken it.
- **`data-disabled`, not `disabled`, on the inert colour-scheme switch.** A real
  `<button disabled>` dispatches no pointer events, and Mantine puts a Tooltip's
  hover handlers on the child element itself while adding no `pointer-events` rule of
  its own — so a disabled button's tooltip never opens, and the browser build would
  get a grey button with its one explanation unreachable. That is precisely the
  "control that silently does nothing" this feature was told to avoid. `data-disabled`
  drives the styling through `mod` and leaves the element hoverable, which moves the
  refusal into the click handler and the semantics into `aria-disabled`. The device
  menu never hit this because it states its gaps in a `Menu.Label`, which renders
  regardless of any item's state. **The same defect still exists on the chrome's
  Back/Forward buttons** ("History needs the desktop app" is unreachable in the
  iframe backend) — pre-existing, out of that diff's scope, worth fixing next.
- **Sun and moon, but not the top bar's System glyph.** The lit states reuse the
  app's own theme icons because they answer the same question, and the tooltip says
  *the page's* colour scheme because Veld themes itself too. System deliberately
  does **not** reuse `IconDeviceDesktop`: one button away sits the device picker,
  and two monitor shapes side by side read as two device controls.
- **A switch's off is one definite state, never menu history.** Responsive's off is
  **no emulation at all**, deliberately not the device that was selected before: the
  switch then answers exactly one question ("am I in the resizable viewport"), and a
  lit switch means the same thing every time. Restoring a previous device would have
  made the control's meaning depend on menu history that nothing on screen shows.
  The cost, stated because it is not obvious: a *dragged* preset or a hand-entered
  size is `custom`, not `responsive` (`resizeEmulation`), so the switch reads off
  over a viewport that already has draggable edges, and clicking it replaces that
  size with a pane-measured one that the layout cannot undo. An off-looking toggle
  reads as costless, so the tooltip names what the click will replace rather than
  leaving it to be discovered.
- **They report `mediaActive`, not what was asked for.** The colour-scheme switch
  shows as *paused* rather than as set while Chromium's debugger is held elsewhere,
  for the same reason `touchActive` exists: a switch claiming Dark over a page that
  is still light is the exact lie those flags were added to prevent. Responsive has
  no equivalent — nothing can take a viewport size away — so it reads straight off
  `emulation.device`, the same source the menu's own checkmark uses. Entering the
  state is `enterResponsive`, shared with the menu item, so the "measured from the
  pane's own box, skipped when there is no box" rule has one owner.
- **The browser build gets the layout half and says so.** An iframe's own width
  *is* a real viewport, so a page in a 393px frame sees 393px in its media queries,
  and a CSS `transform` scales the rendered result to fit the pane. What a frame has
  no API for is the rest — no user agent, no touch, no device pixel ratio, no page
  zoom — so the device menu states the gap instead of implying parity. (A CSS
  transform is not zoom: it scales the *rendered result* rather than the viewport,
  which is exactly why it is the right tool for `fit` and the wrong one for zoom.)

### `desktop/` — the Electron wrapper

Minimal by design. Main process only does:

1. Own the app's **windows** (`src/windows.js`, with the pure half — slot naming,
   the persisted window set, suffix allocation — in `src/windowState.js` so
   `node --test` can reach it). A `main` window is frameless
   (`titleBarStyle: 'hiddenInset'`) and loads
   `${VELD_DESKTOP_URL ?? http://127.0.0.1:19899}/ide?shell=electron`; it is
   titled by the app and `page-title-updated` is cancelled — the UI arrives over
   HTTP, so otherwise the window takes whatever `<title>` that bundle carries, and
   a reload could rename it. `app.setName("Veld")` for the same reason: an
   unpackaged run would call itself "Electron" in the macOS application menu.
   A `detached` window is the opposite on both counts: it keeps a **normal frame**
   (a bare dock has no title-bar row of its own to drag by) and the page owns its
   title, because with one dock in it the active tab is the most useful thing a
   title bar could say. Both carry `--veld-layout-slot`, `--veld-window-kind` and
   `--veld-window-restored` in argv (short, fixed-charset, not secret); the seed
   is deliberately **not** there. The window set is persisted to
   `userData/windows.json` (written to a temp file and renamed, since a torn file
   reopens as one window and the next persist makes that permanent) and reopened
   on launch, because a detached window holds live shells and reopening only the
   main one abandons them to the detach grace. The file also carries
   `lastMainBounds` — the last main window's size and position, kept apart from
   the window set so a macOS red-X close (which empties the set while the tray
   keeps the app alive) still lets the next fresh main window open at the size it
   had. It is the fallback bounds for any main window opened with no explicit
   bounds (the reopen, a restore fallback, ⌘N), clamped onto a display so a
   monitor that has since been unplugged cannot strand the title bar off-screen;
   a quit/relaunch path doesn't need it, because there the per-window bounds in
   the set already survive. It is not a base — it is never reopened, only
   recalled.
   `before-quit` stops both the hand-back and the persist: a quit is not a series
   of window closes, and treating it as one would record the app as having one
   window and reopen exactly that. That latch is **one-way**, cleared only by
   callers that know the app survived — opening a window, `activate`, and the
   updater's `onQuitCancelled`. Two versions tried to infer it from
   `browser-window-focus` and were wrong in opposite directions, the second
   only by assuming an Electron event ordering nobody here can check.
2. If the daemon isn't reachable, show a local retry page (embedded data URL —
   install/start instructions) and poll until it appears.
3. macOS tray (template icon): shows running-run count, per-run stop/restart
   later; click focuses the window. **Optional, and the switch is the daemon's**
   — `desktop.menuBarIcon` (on) in the settings document every client shares, not
   a preference of this shell's own, so it can be flipped from a browser tab or
   `veld self settings set`. The main process therefore re-reads it on the same 10s
   tick that rebuilds the menu, and the renderer nudges it over
   `veld:app:settings-changed` so a toggle in the dialog is not a ten-second
   wait. The nudge carries **no value**: a page's copy of the document can be a
   stale `localStorage` mirror, and acting on that would put back an icon the
   daemon says is off — so the renderer says only *when*. That sync is
   **serialised** (`src/trayVisibility.js`), because the tick and a nudge
   overlapping across the read's own `await` both saw "no tray yet" and both
   created one. A failed read keeps the last answer: only an explicit `false`
   from a daemon that replied takes the icon away, so a daemon that is down or
   older than the key cannot. Hiding it costs ambient status, not access — `window-all-closed`
   keeps the app alive on macOS regardless of the tray, and the Dock icon is
   still there to bring a window back.
   The **Dock badge** (`src/dockBadge.js`, macOS only) is split the other way:
   the *page* says what is unread, because the page holds the inbox, and the
   *shell* reads the style (`desktop.dockBadge`) from the daemon on the same read
   as `desktop.menuBarIcon` — a page re-reads settings only on focus, so an
   unfocused window's style is stale. Every window reports its unread sessions
   with their worktrees, plus the worktrees it holds a layout for, over
   `veld:app:set-badge`. The main process counts distinct session ids (a session
   two windows both know is one thing waiting), and for a worktree some window
   holds it counts **only that window's** answer: every main window files every
   relayed agent hook, but only the holder can read one, so a plain union kept a
   read event lit forever. A worktree nobody holds counts from anyone, and a
   detached window never claims to hold one (it files no relayed hooks, like
   `channel.holds` leaves it out) — it reports `own` instead, and its entries,
   its panes' own terminal events that no other window sees, always count. A report is dropped when its renderer crashes
   or its `webContents` is destroyed, and ten seconds after a page change unless
   the new page has reported — a reloading page holds nothing until its layouts
   arrive, so dropping at once would count other windows' stale copies. Nothing
   shows before the style's first read, and `app.dock.setBadge` is only called
   when the text changes.
4. `contextIsolation: true`, `nodeIntegration: false`, preload exposing
   `veldDesktop.shell` metadata, `veldDesktop.window` (open, detach, snapshot,
   title, close, adopt) and `veldDesktop.browser` — the embedded browser panes
   (`src/browserViews.js`) — which are the two things a page cannot do for
   itself. Every method is a fixed channel with a fixed shape: the page
   never names a channel, so it cannot reach a handler the preload doesn't list.
   Both handler sets resolve their target window from `event.sender` and require
   the main frame, so an iframe inside a pane can reach none of them and a
   renderer acts on its own window — with **four deliberate exceptions, all
   because the state behind them is process-wide, not per window**:
   `veld:browser:clear-session` clears a `persist:` partition, which every
   window's panes share, so it reloads all of them (scoping only the *repair* to
   the sender left another window rendering a signed-in page whose jar was
   already gone), and it resolves an explicit `true` once the jar is empty —
   the renderer forgets a removed session only on that, and a refused sender
   also resolves, with nothing; `veld:window:detach` opens a new window by definition;
   `veld:window:legacy-claim` raises whichever window currently holds a worktree
   the sender names — unless the sender passes `focusHolder: false`, which is how
   a bundle asks about several worktrees in a row without raising anything — for
   an `/ide` bundle older than this shell; and
   `veld:window:cycle-tab` may raise a *different* window and push
   `veld:window:activate-tab` at it, because the tab order it answers from spans
   every window showing the worktree. `senderFrame` still gates who may *ask*;
   the exception is only in which window the ask acts on.

   Two things keep that last one narrow, and it is worth being precise because an
   earlier draft of this paragraph overstated the first and omitted
   `legacy-claim` entirely. **The sender never names a window** — there is no
   window id in the request and none is handed back, so it can only step to
   whatever the order says comes next. But naming a *worktree* is most of the way
   to naming a window, so the handler also checks `ownsWorktree`: a window may
   only cycle a worktree it is itself showing, the same test drop routing and
   `legacy-claim` make.
   `veld:window:seed` is resolved from `event.sender` without the frame check,
   because it is answered during preload where `senderFrame` is not yet
   populated; nothing else can reach it, since Electron runs a preload in the
   main frame only and the embedded panes have no preload at all.
5. Own the browser panes' lifetime: views are keyed by (window, view id), so a
   renderer can only address its own. They are disposed when the window closes,
   and otherwise only when the page asks — it calls `reset()` as it boots, before
   creating any, because a view outliving its renderer's registry paints over the
   new page with nothing able to close it. Disposing from a navigation event in
   this process instead is a race against the renderer's first `create`, and
   losing it destroys the view the new page just asked for.
   Views run sandboxed with no preload, in a `persist:veld-browser-<profile>`
   partition, with only `http(s)` accepted and every permission answered by the
   policy in `src/permissions.js` (see the *Browser pane permissions* row in the
   decision log).
6. Own the update story (`src/updater.js`, `src/updatePolicy.js`) — see
   *Packaging and updates* below.
7. An application menu and a single-instance lock, both of which only matter once
   there is a bundle: Electron's default menu has nowhere to put *Check for
   Updates…* (and on Linux there is no tray to put it in instead), and a second
   launch of an installed app would otherwise open a window that fights the first
   one over the same daemon, tray and browser partitions. The lock is taken only
   when packaged — two *dev* instances are a normal thing to want, and they would
   share one lock because they share one `appId`.
8. Answer `veld://session/<id>` (`src/sessionLinks.js`). A coding agent ends a
   pull request with an https link to the user's own daemon (`/session/<id>`),
   because GitHub renders no other scheme; that page asks the daemon to send a
   window to the session, and only when no window takes it and the app is
   installed does it hand the link here as `veld://` — the one way a link can
   *start* the app. The app then makes the page's own request
   (`POST /api/session-links/<id>/open`) and repeats it until one of its windows
   has connected and taken the jump, which is what makes a cold start work
   without a second delivery path. The URL is caught at module load (macOS
   delivers it before `ready` on a cold launch) and held until `restoreWindows`
   has run. Registered by the bundle's `protocols` on macOS and by
   `setAsDefaultProtocolClient` on Linux — never from a dev run, which would take
   the scheme away from the installed app. Anything that changes state waits for
   a native dialog whose default is "Not now": resuming an ended conversation,
   and taking the link's worktree out of the Trash (`restore: true`, offered only
   when the daemon answers `deleting: false` — a daemon from before link restores
   sends no `deleting`, and the app points at the sidebar instead).

## Packaging and updates

Config: `desktop/electron-builder.yml`. Local build: `just desktop-package`
(output in `desktop/dist/`, and `desktop/dist-deb/` on Linux — both gitignored).

Linux takes **two electron-builder invocations**, into separate output
directories. `FpmTarget` writes a `package-type` file naming its format into
`<out>/linux-unpacked/resources`, which is the same directory the AppImage packs
from, and the two targets run concurrently — so a single invocation can produce
an AppImage that claims to be a .deb. electron-updater dispatches on exactly that
file, so the one self-updating Linux build would download a .deb and run
`dpkg -i` while never replacing itself. CI asserts the marker is absent.

The .deb is then **moved into `dist/`**, so everything published comes from one
directory (`upload-artifact` roots an artifact at the least common ancestor of
its patterns, and a second directory silently nests every file a level deeper).
What stays behind in `dist-deb/` is that invocation's own `latest-linux.yml`,
describing the .deb — publishing it would overwrite the AppImage's feed and point
the one self-updating Linux build at a package it cannot install. Only `dist/`'s
feed is ever uploaded, and both workflows assert it exists.

### Artifacts

Named `veld-desktop-<version>-<os>-<arch>.<ext>` (`artifactName` in
`electron-builder.yml`). A release is one flat list of assets, and the CLI's are
`veld-<version>-<os>-<arch>.tar.gz` — the previous `Veld-` prefix sorted itself
away from them while still reading as "the veld download", so the two were told
apart by file extension alone. Nothing else has to agree with this string: the
release workflow's globs match on extension, `checksums.txt` is generated from
whatever is there, and the update feed beside the file is written from this same
pattern.

| Platform | Targets | Self-updates? |
|---|---|---|
| macOS arm64 + x64 | `.dmg` (install) and `.zip` (the update payload Squirrel.Mac reads). The app inside both, and the `.dmg` itself, are Developer ID signed, notarized and stapled | Through the CLI (`"cli"` mode); Squirrel.Mac self-install stays off until `MACOS_SIGNED` is flipped |
| Linux x64 | `.AppImage` | Yes, in place |
| Linux x64 | `.deb` | No — the files belong to dpkg |

Alongside them, `latest-mac.yml` / `latest-linux.yml` (electron-updater's feed)
and the `.blockmap` files it uses to download a delta rather than 120 MB. The
feed is only written when a publish provider is configured, which is why
`electron-builder.yml` has a `publish:` block even though CI always packages with
`--publish never` and attaches the files through the release workflow's own
`publish` job. That same block is baked into the bundle as `app-update.yml`,
which is how an installed app knows where to look.

### Version flow

The app and the CLI are one release. `.github/workflows/release.yml`:

1. `plan` — a semantic-release dry run computes the next version.
2. `build` (CLI binaries) and `desktop` (the app) both write that version into
   their manifest and build. The checkout never carries the released version
   (releases are tags only) — the same reason the CLI job stamps its own.
3. `release` — needs **both**, then tags. A broken app build blocks the tag
   rather than producing a release the app is missing from. A tag that is not
   the version `plan` stamped (an overlapping release moved the count) is deleted
   again and the run stops.
4. `publish` — attaches everything to the GitHub release and checksums it.

A release is only a tag and a GitHub release: nothing is committed back to
`main`, so `desktop/package.json` and `Cargo.toml` keep their checked-in version
and the stamped one exists only in the shipped artifacts. A Rust build from a
checkout reports the newest release tag instead (`crates/veld-core/build.rs`).

CI verifies packaging on every PR (`desktop-package` in `ci.yml`) rather than
finding out at release time: Linux builds the real installers, macOS builds
`--dir` and asserts the ad-hoc signature verifies. macOS stops short of the
dmg/zip because most PRs here never touch `desktop/` and that runner is billed at
10×; the full macOS build runs at release, where it is also signed, notarized and
asserted (identifier, team, timestamp, hardened runtime, stapled ticket, `spctl`)
before anything is uploaded. The signing scripts themselves run on every PR in
`apple-signing-smoke`, against a throwaway certificate.

### Installing a local (ad-hoc signed) macOS build

Release builds are notarized and open normally. A local `just desktop-package`
build is not: copied to another Mac through a browser or chat it carries
`com.apple.quarantine`, and Gatekeeper refuses its first launch. Let the warning
appear, then **System Settings → Privacy & Security → *Open Anyway***; `xattr -dr
com.apple.quarantine /Applications/Veld.app` is the scriptable equivalent.
Right-click → *Open* is the instruction everyone remembers and it is no longer
true — macOS 15 removed that bypass for apps that aren't notarized. A local
build also has a different code identity from a release one, so macOS keeps
separate permission entries for it.

### What the app tells the user

Two different mismatches, deliberately reported differently:

- **A newer release exists.** Checked 15 s after launch and then on the interval
  the user's tier asks for, silent unless it finds something. A user-initiated
  *Check for Updates…* (tray on macOS, application menu everywhere) reports every
  outcome including "up to date", and outranks every gate below.

  **How often it *asks* is a setting, `desktop.updateFrequency`, and that is a
  different question from how often it checks.** The app used to check every six
  hours and offer whatever it found, which on a release train that ships several
  times a day is several dialogs a day — each one individually correct, and
  collectively the complaint. The three tiers live in `updatePolicy.js`'s
  `UPDATE_TIERS`, and each is four numbers rather than an interval, because
  "how often" turned out to be four questions:

  | | check every | release must be | …or this many waiting | gap between prompts |
  |---|---|---|---|---|
  | `eager` | 1 h | — | 1 | — |
  | `balanced` (default) | 6 h | 36 h old | 4 | 24 h |
  | `relaxed` | 12 h | 72 h old | 8 | 48 h |

  The *age* gate is what the tiers are really for: the release that follows a bad
  one lands within hours, so a tier that waits skips the dialog for both. The
  version count is the escape hatch that stops a quiet tier sitting out a week,
  and it overrides the age gate only — never the prompt gap, because a burst of
  releases is not a reason to prompt twice in an hour.

  Two things about that count are worth knowing before trusting the labels. It
  counts **releases this app has seen go past**, not releases that exist: the
  feed names only the newest one, and the true count needs a second, rate-limited
  request to the source the handoff already avoids (`handoffCommand`'s
  `--target-version`). And on a train that ships several times a day it is the
  gate that actually fires, because the newest release is never old enough to
  clear `minReleaseAgeMs` — the age gate is for the quiet weeks, the count for
  the busy ones. Measured over 14 simulated days at a release every 8 h (42
  releases): 42 prompts before this change, 42 on `eager`, 13 on `balanced`,
  6 on `relaxed`.

  A release's age comes from the feed's `releaseDate` where it has one and from
  when this app first recorded the version otherwise, whichever is older — so a
  release published before this app ever saw it keeps its real age rather than
  starting its clock at first sight.

  The state behind it — when the last prompt was, which versions have been seen,
  which have been answered and when — is `update-nudges.json` in `userData`, beside
  `windows.json`, and written the same way they are (temp file, then rename: a
  torn one parses as nothing, which here means every answer and the
  one-a-day floor are gone). It has to survive restarts or the promise is about
  uptime rather than about days, and it is pruned to the running version on the
  first read of each process — every time it can matter, since a running app's
  version cannot change under it — so it neither grows without bound nor counts
  releases the app has installed.

  **One clock answers "have I already asked about this version", and it is
  persisted.** `REOFFER_AFTER_MS` is a week. Getting there took two review rounds
  and both wrong answers are worth recording, because each looked right on its
  own. A session `Set` suppressed a version until the process exited — weeks, on
  a machine nobody reboots. A persisted *decline* list suppressed it forever,
  because the feed only ever names the newest release, so on a quiet week "the
  next version" never comes and a button labelled *Later* meant *never*. And
  while both existed, the `Set` ran first and silently defeated the expiry that
  had just been added to fix exactly that.

  The clock records **every** answer, not only a decline: closing the dialog with
  the window button counts, and so does clicking Download and Install, because an
  install that then fails would otherwise be re-offered an hour later forever on
  `eager`, whose prompt gap is zero.

  A **manual** *Check for Updates…* is outside all of this: it answers
  immediately, it re-offers a version already answered for, it does not spend the
  tier's prompt budget, and it does not re-arm the background timer. The setting is
  about the channel that interrupts you unasked; a question you asked is not
  that channel.

  The tier is re-read from `GET /api/settings` on every automatic check *and* on
  the renderer's `veld:app:settings-changed` nudge, and the schedule is a
  self-rescheduling `setTimeout` rather than a `setInterval` so a changed setting
  takes effect at once instead of at the end of an interval that may be twelve
  hours long. Two consequences of that swap are paid for explicitly: the nudge
  re-arms to `min(what is already pending, the new interval)`, because it arrives
  inside the first check's fifteen seconds and a plain re-arm pushed that first
  check out to a full hour on `eager` and twelve on `relaxed`; and the timer
  callback catches, because a chain of timeouts — unlike an interval — can stop
  for good on one rejection.

  The tier names are **half of a cross-language contract**: the other half is
  `UPDATE_FREQUENCIES` in `crates/veld-core/src/db/settings_catalog.rs`, which is
  what the settings dialog offers and what the validator accepts. Both halves
  fail silently alone — a tier only in the JS is unreachable from Settings, a
  choice only in the Rust is stored and then read as `balanced` forever — so
  `updatePolicy.test.js`'s *the tier names match the Rust allow-list* reads that
  file and compares, in the same spirit as the schema/example drift gate.

  On the `"cli"` route the prompt is about the **release**, not the app —
  *"veld 16.8.0 is available"*, *"Quit and Update veld"* — because that is what
  the button does: `veld self update`, both halves, one restart. The wording is
  derived, not written twice: `primaryAction()` in `updatePolicy.js` maps the
  mode to the label, so a route that can only move the app can only say so. That
  matters more than it sounds, because the two-step shape it replaced (update the
  app, then be told by the skew notice to go and run `veld self update`) is exactly the
  thing users read as the app nagging about someone else's release.
- **The app and the daemon disagree.** A notification once per session, plus a
  row in the application menu (and in the tray, which is macOS-only — Linux is
  the platform whose app can update itself and so the likelier one to drift, so
  the row cannot live only there). `/api/health` carries the daemon's version and the
  shell already polls it, so this costs one field; it is polled on a minute so a
  `veld self update` performed while the app is open both raises and clears the
  notice.

### The waiting screen asks before it advises

The app is a shell around a daemon it does not ship, so when the daemon does not
answer the screen has to say something useful with no daemon to ask. It used to
say one thing to everybody: install veld, then run setup. That is right exactly
once, on a fresh machine, and wrong in the case that happens most — `veld self update`
restarts the daemon and relaunches the app, the app wins the race by a second,
and a working install is told to go and install itself. Following that advice
means re-running an installer over a machine that is mid-update.

So `waitingScreen.js` asks one question first: **is the veld CLI on this machine
at all?** Existence and the execute bit over `cliCandidatePaths` — deliberately
not the updater's `--version`-and-check-the-output probe, which is asking a
different question because it is about to *run* what it found.

- **No binary** → the commands, immediately. Nothing is coming, and this is the
  first-impression case the original screen was written for. Both steps are named
  because the installer deliberately does not run setup (`install.sh` → "no
  auto-run of veld self setup"), and setup is what installs the daemon agent
  (`commands/setup/unprivileged.rs`).
- **A binary, under a minute** → *"Starting Veld… If you just updated, the daemon
  is restarting."* No commands at all.
- **A binary, over a minute** (`STALL_AFTER_MS`) → the fault page: where veld is
  installed, what is not answering, `veld self setup unprivileged` for an install that
  never ran setup, and `veld self doctor` for one that did. Never the installer — this
  machine demonstrably has veld.

The probe is re-run per render rather than cached at startup, because in between
two renders the user may have done exactly what the page told them to. Be exact
about what that costs: `windows.js`'s retry loop renders on **every two-second
tick** while the daemon is unreachable, so this is three `accessSync` calls every
two seconds per waiting window — a `stat` on three fixed paths, on a window doing
nothing else. The loop only calls `loadURL` when the rendered HTML actually
changes, so the page itself is not reloaded on the tick; and `shownHtml` is
recorded only *after* that load resolves, or one failed escalation would leave
the window on "Starting Veld…" for good.

The minute is counted in **attempts × the tick, not wall clock**. The escalation
claims the app has genuinely tried, and a laptop asleep on "Starting Veld…" makes
no attempts while its clock runs — a wall-clock reading would wake straight onto
the diagnostic page having retried zero extra times.

One honest limit: `installedCliPath` knows only the three directories
`install.sh` prefers, and `install.sh` will install elsewhere — `VELD_INSTALL_DIR`,
or an existing veld found anywhere and updated in place. So it can say "no binary"
about a machine that has one. That is why the `not-installed` page still carries
a `veld self doctor` line: being wrong has to cost a redundant instruction, never a
dead end.

## Data model

Desktop **repo** ≠ veld **project**. Veld keys its `projects` table by "any
directory containing veld.json" — so *every worktree with a veld.json is its
own veld project*. The desktop model sits one level above:

- `repos` — a git repository the user imported (its main checkout root).
- `worktrees` — checkouts of that repo (`git worktree`), each with a
  user-editable `alias` and, since v13, a `display_name`. The main checkout
  itself appears as a worktree row so the rail has one list.
- `lanes` — user-named groups the rail renders as sections (v10). Keyed
  `(repo_root, name)` with **no surrogate id**; `worktrees.lane` stores the name.

**A worktree has two names and they are not interchangeable.** `alias` is the
*identifier*: bounded to `[A-Za-z0-9._-]`, unique among the repo's checkouts, and
the default run name — which is what puts it inside the hostname
`{service}.{run}.{project}.localhost`. `display_name` (v13) is the *label*: free
text, not unique, and what every surface renders — the rail row, the window title,
menu items, the tray. `worktreeLabel(w)` in `ui/src/shared/worktreeName.ts` is the
one place the fallback (`display_name || alias`) is spelled, and the Electron main
process repeats the rule by hand in `worktreeMarks()` because it shares no code
with the React app. Anything that is a *key* — the run name, the collision check,
an API argument — keeps using the alias directly.

The two exist separately rather than the alias simply being relaxed, because
their rules genuinely differ: one has to survive DNS, the other only has to be
readable in a 236px column. Deriving the label back out of the slug was the
alternative and is not possible — the derivation drops capitals, punctuation and
non-ASCII, so `Hello test` and `hello-test` are indistinguishable by then. `''` is
the "no separate name" sentinel (a NULL would make every reader handle an absence
meaning the same thing), which is the state every pre-v13 row is in and the state
clearing the field returns a row to.

`WT_ORDER`'s final tie-break sorts on the **label**, not the alias, since the
label is the string on screen; the alias follows it so the order stays total when
two rows render the same label.

v10 also puts four columns on `worktrees`: `lane` and `sort_position` (rail
organisation — stored *on the row* so nothing points at a worktree, which is what
makes reused rowids harmless), plus `trashed_at` and `trash_error` (the trash).
`trashed_at` is a timestamp rather than a flag because it is also the **retention
clock**: the checkout stays on disk until `worktree.trashRetentionDays` elapses from
it, or until the user deletes it explicitly. The row records the bin and nothing more
— it is deliberately *not* also the work queue, because at boot "in the bin" and
"queued for removal" are indistinguishable on the row, and a daemon that resumed every
trashed row deleted the whole trash on every restart. What a restart *does* re-run is
the retention sweep, so nothing depends on the daemon having been up when a period
expired. A removal interrupted by the daemon going away is not resumed: git deletes a
checkout in readdir order and leaves no reliable trace of a half-finished removal, so
there is nothing honest to detect, and the worktree simply stays in the bin.

Migrations v5 + v6 (`crates/veld-core/src/db/mod.rs`, `user_version` 4 → 6):

```sql
CREATE TABLE repos (
  root       TEXT PRIMARY KEY,          -- absolute path, main checkout
  name       TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE TABLE worktrees (
  id         INTEGER PRIMARY KEY,
  repo_root  TEXT NOT NULL REFERENCES repos(root) ON DELETE CASCADE,
  path       TEXT NOT NULL UNIQUE,      -- absolute checkout path
  branch     TEXT NOT NULL,
  alias      TEXT NOT NULL,
  emoji      TEXT NOT NULL DEFAULT '',  -- v6: stable visual identifier
  is_main    INTEGER NOT NULL DEFAULT 0,-- 1 = the repo's main checkout
  created_at TEXT NOT NULL
  -- v13 adds: display_name TEXT NOT NULL DEFAULT ''  ('' = render the alias)
);
```

The `emoji` (v6) is one glyph from a curated animal set — hash-seeded by
alias, probed to stay unique across ALL repos' worktrees, assigned at
insert, backfilled for pre-v6 rows on sync, preserved across renames. It is
the collapsed rail's identifier.

Uniqueness is a property of *assignment*, not an invariant: "Change emoji…"
lets the user pick a glyph another worktree already holds (the picker marks
which, so the ambiguity is visible before it's created) — an explicit choice
outranks the heuristic. Sync only backfills an *empty* emoji, so a chosen one
survives every later reconciliation **of an unmoved worktree** — `git worktree
move` changes the path, which is the sync key, so the row is pruned and
re-inserted with a fresh id, a re-assigned emoji and a default alias (the
path-keyed `veld.start.<path>` entry is orphaned by the same move).

Run/health/URL state is **not** duplicated: the UI joins a worktree to veld
state by path (`worktrees.path` = veld `projects.root`, string equality) via
`/api/environments`. Both sides are physical (symlink-resolved) paths — git
porcelain emits them and `veld orchestrator start` derives roots from `getcwd`; the daemon
additionally canonicalizes discovered paths at sync time to keep the key
stable. A worktree without a veld.json simply has no run controls.

Known limitation: a veld.json living in a *subdirectory* of the worktree is
not detected (`has_veld_config` checks the checkout root only), matching how
the desktop keys projects; such setups get no run controls.

UI selection state (project, worktree) lives in the URL (`?repo=…&wt=…`) with
localStorage as fallback — every view is addressable, which is the foundation
for later multi-window / split layouts (one URL per window).

Switching *project* resolves through a third input: `veld.lastWorktree.<root>`
(`crates/veld-daemon/ui/src/ide/lastWorktree.ts`), per window slot with the
unscoped key as the seed, so a project reopens on the worktree that window was
last granted there rather than on its main checkout. It stores a worktree *path*
because rowids are reused, and it is only ever a selection — the daemon's claim
registry and the acquire hunt still decide what a client may show.

## Daemon API additions

All under the existing management router (`crates/veld-daemon/src/management.rs`
delegating to a new `desktop` module), same conventions as today: CSRF header
on mutations, JSON errors, `202 Accepted` for fire-and-forget CLI spawns.

| Endpoint | Behavior |
|---|---|
| `GET /api/repos` | A read — the database plus each worktree's config, parsed through the daemon's config cache (validated on mtime, ctime, size and inode) (`crates/veld-daemon/src/config_cache.rs`), all on the blocking pool; it spawns nothing and writes nothing. Repos with their worktrees, each worktree annotated with `has_veld_config`, `presets`, and `nodes` (startable nodes with variants + default variant — the custom-selection source). Each repo also carries its `lanes` (name + position). `presets` are full records (`name`, `key`, `pinned`, `label`, `when_to_use`, `group`, `selections`, `is_default`) in display order, produced by `veld_core::presets::resolve` — the same resolver the CLI picker uses, so a preset's key means the same thing in both surfaces. Ordering is the resolver's, never a sort here. **`presets` is `null` when the config exists but did not parse**, which is not the same as `[]` (declares none): a client comparing a run's recorded preset against an empty list concludes the preset was deleted, so a mid-edit `veld.json` made every healthy run read "preset dev (no longer defined)". **`presets` is also `null`, and `nodes` empty, for a trashed worktree**, which cannot be started until it is restored; its `ide` section is kept, because its terminals outlive the trashing. Each entry also carries `expansion`, a three-state answer to what the preset expands to *now* — `{state:"ok", tokens}` (comparable to `RunInfo.started_from.selections`; empty tokens is a real answer), `{state:"failed"}` (exists, does not expand — what `veld orchestrator status` calls "cannot be expanded — see `veld orchestrator lint`"), or `{state:"skipped"}` (past this listing's per-poll expansion cap, so nothing is known and nothing is wrong). The three are separate because folding any two makes a surface state something false, and expansion is recursion over a config that arrives with a checked-out branch — hence the cap on an ungated, polled GET. (run state is NOT joined here — the UI joins `/api/environments` client-side by path). `available` is only the cheap directory-exists check; git reconciliation lives in `POST /api/repos/refresh` below. |
| `POST /api/repos/import` `{path}` | Accepts any directory inside the repo; resolves the main checkout via `git worktree list --porcelain`, derives the name, registers it, and syncs the worktree rows. Idempotent. |
| `DELETE /api/repos` `{root}` | Unregisters (never touches the filesystem). |
| `POST /api/worktrees` `{repo_root, branch, alias?, display_name?, lane?, path?, source?, create_branch?, emoji?, marker_color?}` → `WorktreeView` + `carry_over?` + `outfit?` + `git_cow?` | `git worktree add`. Default path (no explicit `path`): `<storage root>/<project slug>/<alias>`. The storage root is the configured directory when `worktree.storageMode`/`worktree.storageDir` say `"custom"` (`Db::worktree_storage_dir`), else `<repo_parent>/_worktrees` — today's only behaviour, and the fallback whenever `"custom"` is chosen but no folder has been picked yet. `project_slug` is `<slugified repo dir name>-<8 hex chars of a hash of the canonicalized repo root>`: the hash exists because `repos.name` (a bare basename) carries no uniqueness constraint, only `repos.root` does, so two differently-located repos sharing a directory name would otherwise be handed the same bucket — permanently blocking each other's common aliases (`main`, `feat`) with the `409` below, an outcome that can happen in `sibling` mode when they share a parent directory and is guaranteed in `custom` mode, which funnels every repo into one folder. Existing checkouts are never moved by changing the setting; it only decides where the *next* one lands. An explicit `alias` a sibling already holds is a `409`. The check runs *before* `git worktree add`, so the common case creates nothing; it is a plain read though, so a create that races another one (or a sibling on disk not yet synced) still 409s on the authoritative check after the checkout exists — what survives then is a registered worktree under its branch-derived alias, not an orphan. `lane` is pre-checked the same way and for the same reason (a `400` that created nothing beats a checkout filed in the wrong section), with `Db::patch_worktree`'s transaction still the authority. `display_name` is trimmed server-side and bounded by `validate_display_name`: ≤80 **characters** (not bytes), nothing that misrenders its neighbours (`is_forbidden` — control characters, U+2028/U+2029, bidi overrides and isolates, BOM), and at least one **visible** character. That last clause is the one a per-character blocklist cannot express and the one that matters: `""` means "render the alias", so a non-empty name of nothing but zero-width characters would render blank everywhere while defeating the sentinel. Zero-width joiners *beside* a visible character stay legal — they are the glue in emoji like `👩‍💻` and are orthographically required in Persian and Hindi. `emoji`/`marker_color` are the create dialog's marker pick, validated up front. The name and the marker are applied in one `patch_worktree` after the sync assigns its own, and *before* the alias rename, so a checkout that loses the alias race still wears them. **The lane is a deliberate second write**: it is the only one of the four validated inside `patch_worktree`'s transaction, so folding it in made that write fallible and a lane deleted mid-flight discarded the name and marker with it. Omit the marker and the daemon assigns. **`source` is a tagged enum** (`{kind}` + per-variant fields) naming where the checkout starts: `new_branch` `{start_point?}` (the default, and what an absent `source` plus `create_branch: true` still means). Without a `start_point`, `git.createFrom = "origin"` cuts from `refs/remotes/origin/<default>` whenever the repo has it (freshly fetched, or as of the last fetch when offline), else `refs/heads/<default>`, else the main checkout's HEAD; `"local"` cuts from the main checkout's HEAD. `<default>` comes from `default_branch_candidates()`, read after the fetch: `origin/HEAD`'s target while that ref still exists, then `main`, then `master` — **never** the main checkout's current branch, which is often a feature branch. When the fetch reached the remote, a candidate whose remote-tracking ref the remote no longer has is skipped (`ls-remote`, read-only): that is a renamed default, which a non-pruning fetch leaves frozen, `origin/HEAD` included, since git only ever *creates* that ref; when every candidate was skipped, `ls-remote --symref origin HEAD` names the new one. Nothing rewrites `origin/HEAD`, so one set on purpose stands. A `start_point` cuts from that ref instead, used as given (no fetch, no fallback); a malformed one is `400 invalid start point`, and one that does not resolve to a commit is a `400` before anything is created. Start points are full refnames — the daemon's own, and the dialog's, which come from the branch list's `refname` fields: `worktree add` refuses an ambiguous short name (a tag, or a local branch `origin/x`) and forwards the start point to `git branch` past the `--`, where a leading `-` reads as an option. `local_branch` (check out the existing `branch`; `create_branch: false`), `remote_branch` `{remote_ref}` (refuse unless `refs/remotes/<remote_ref>` exists — `git fetch <name>` treats an unconfigured name as a URL — then fetch that remote and `worktree add --track -b branch … remote_ref`), and `worktree` `{from_path, carry_over?}` (a spin-off: same-repo and non-trashed only, branch cut from that checkout's `HEAD` read **once** so the trees and the branch cannot describe different bases). **The source is a path, not a `worktrees.id`** — that column is a rowid with no `AUTOINCREMENT`, so SQLite reuses it, and the create dialog can sit open for minutes: a reused id would sail past both guards to branch off a checkout the user never picked. Same rule, same reason, as the two order endpoints below. Tagged rather than flat optionals so a remote ref on a local checkout, or a carry-over with nothing to carry from, is unrepresentable; an unknown `kind` is a `422` from axum's extractor rather than a silent fall-through to the default. `carry_over` captures the source's uncommitted state as **two tree objects** built from *copies* of its index (`GIT_INDEX_FILE` + `add -A` + `write-tree`), reconstituted with `read-tree -u --reset` then `read-tree` — which reproduces the staged/unstaged split exactly, carries deletions and untracked files, and excludes ignored ones because `add -A` does. It writes nothing of the source's but shared objects (`git stash create` is the tempting alternative and is disqualified: it rewrites the source's index under `index.lock` even with `--no-optional-locks`), and the scratch directory is `0700` outside the checkout, since after `add -A` that index holds the repo's whole path inventory. An unmerged index (`write-tree` exits 128, and the merge itself is per-worktree state no tree carries) and a sparse checkout (out-of-cone files read as deletions) are **refused before anything is created**. A failure *after* the checkout exists is reported in `carry_over: {files, drifted, error?}` rather than raised, because a 4xx would deny a worktree that is really there; `files` counts what arrived and can be non-zero beside an `error` (a partial apply), and `drifted` means the source's working tree changed between two stagings — measured by comparing the two trees, since porcelain status is byte-identical when an already-modified file's *contents* change. The count reuses the shared dirty-file **parser** against its own `status … -z -uall` invocation: the shared *helper* collapses an untracked directory to one record and honours `status.showUntrackedFiles=no` (which `-uall` overrides), while the parser is what knows a rename's origin field is not a second file — counting raw NUL fields instead got both of those wrong in turn. Every git call on this router now also strips `GIT_DIR`/`GIT_WORK_TREE`/`GIT_COMMON_DIR`/`GIT_INDEX_FILE` from the inherited environment, because `GIT_DIR` beats `-C` and the daemon can be auto-started from inside a hook or a `git bisect run`. **git-cow** (`worktree.gitCow`, `auto` by default): when a `git-cow` binary is on the user's `PATH` or at `~/.cargo/bin/git-cow`, and neither the setting is `off` nor the daemon's own environment has `GIT_COW=0`, the checkout is made by `git -c branch.autoSetupMerge=<false\|always> [-c cow.base=<template>] cow add [-b <branch>] <path> [<start>]`, run from the main checkout (git-cow treats its cwd as the repo and warms the template from that checkout's gitignored directories — all but hidden tool folders, so a new worktree starts with copies of `secrets/`-style ignored folders too). No `--`, and no option git-cow does not handle, because git-cow hands any other option to plain git. The template is the repo's own `cow.base`/`cow.template` when configured (Veld passes nothing), else the most recently warmed registered, detached `.git-cow` checkout with git-cow's `.<name>.lock` beside it, on the new checkout's volume and not named like the main checkout (sharing the template a repo script already made), else `<checkout parent>/.git-cow/<project slug>` — named per repository because an explicit `path` can put two repositories' checkouts in one parent. git-cow's directory goes on `PATH` only when `git cow` would not already find that binary, and relative `PATH` entries are never searched. A new branch git-cow creates tracks nothing; `remote_branch` uses `autoSetupMerge=always` in place of `--track`. After a real clone, `.next` directories up to three levels deep are removed (git-cow shares them deliberately; a Next.js cache from another checkout is stale). A failing git-cow is the create's error, never retried with plain git; git-cow's own fallback (any clone failure short of a refusal — a volume that cannot clone, a template it could not refresh) succeeds and is reported as `git_cow: {template?, fallback}`. git-cow fills the checkout with `reset --hard`, which runs no hook, so after a real clone Veld runs the `post-checkout` hook itself (`rev-parse --git-path hooks/post-checkout`, so `core.hooksPath` holds) from the checkout with `<null> <HEAD> 1` and no `GIT_DIR`, as `git worktree add` would have (outfit's default profile hangs off it) — not `git hook run`, which exports `GIT_DIR` to the hook and needs git 2.36. A real clone is told by git-cow printing the new path on stdout, never by parsing its notice; a failing hook is reported as `git_cow.post_checkout_error`, not raised, since the checkout exists. Because the template warm can take minutes, `create_worktree` now always runs `create_checkout` detached, as it already did with an outfit pick and as hand-offs do. Templates have no lifecycle in Veld: remove one with `git worktree remove --force <template>` (git-cow's `.<name>.lock`/`.warmed` beside it go too). Templates never reach the rail: [`parse_worktree_list`] skips detached, non-main checkouts under `.git-cow`, and discovery drops a detached checkout git-cow keeps a `.<name>.lock` beside. |
| `PATCH /api/worktrees/{id}` `{alias?, display_name?, emoji?, marker_color?, lane?}` | Partial update, DB only. Every field optional (alias-only callers stay wire-compatible); an empty patch is a `400` and an unknown field a `422` (`deny_unknown_fields` — with everything optional, a client typo would otherwise be a silent `200`). Every column is written in one `UPDATE … COALESCE`, so a multi-field patch can't half-apply. An alias a sibling checkout of the same repo already holds is a `409`: `unique_alias` establishes that invariant at insert and the rename path must not be a hole in it, since the alias becomes the default run name. The check and the write share one transaction, so two concurrent renames can't both win. Cross-repo duplicate aliases stay legal — forbidding them would break importing two repos that are both on `main`. **`display_name` carries no such rule** — it is a label, two checkouts sharing one collide in nothing, and `""` is a *clear* rather than a no-op (the only way back to rendering the alias). `emoji` is checked against the curated set — an allowlist rather than a "one grapheme?" test, which keeps the rail uniform and leaves no room for a multi-codepoint or zero-width payload; the rule lives in `veld_core::db::is_worktree_emoji`, beside the constant, so no caller can bypass it. The Rust side takes a `WorktreePatch` struct rather than five positional `Option<&str>`s, because four of them are the same type and a transposed pair would write the lane into the alias and still compile. |
| `GET /api/repos/branches?repo_root=` | The branches a worktree can be created from, for the create dialog's source picker: `{local: [{name, refname, checked_out_in, upstream}], remote: [{name, refname, local_name, has_local}], default_branch}` (`refname` because git disambiguates a short name a tag shares — `heads/main` — so the full ref is not derivable from it) from two `for-each-ref` calls, plus `default_branch()` — what a default create cuts from in origin mode, so the dialog's *Starts from* names it rather than guessing from the main checkout. `checked_out_in` is the load-bearing field — git allows one checkout per branch, so without it the picker offers choices that fail on click. Symbolic refs are skipped (`refs/remotes/origin/HEAD` shortens to the bare remote name, which is not a branch). Registered repos only, like every other repo-scoped endpoint, since it spawns git in a caller-supplied directory. **It does not fetch** — a GET on this router is side-effect-free by contract — so the remote half is as fresh as the last fetch, and only `origin` is kept fresh by `refresh_repos`' throttled `maybe_fetch`; the create path fetches the chosen ref's own remote, so a stale list never produces a stale checkout. Uncapped, with the pickers capping what they *render* instead, so search still reaches every branch. |
| `GET /api/worktree-emoji` | The curated glyph list, for the picker. Served rather than duplicated in TypeScript, because the same constant is the server-side allowlist; the picker fetches it once on open instead of riding the 5s poll. |
| `DELETE /api/worktrees/{id}?force=` | **Moves the worktree to the trash and returns `202`.** Nothing is deleted: `worktrees.trashed_at` is set, the checkout stays on disk, and no work is queued — which is why the request is fast. With `?force=true` it instead deletes **inline** (`204`/`422`), because the user is answering a refusal they have already been shown, and refuses with `409` if a run is still live since the forced path does not stop runs. Never touches the main checkout (`Db::trash_worktree` enforces that). Prunes git bookkeeping if the checkout was already gone. |
| `POST /api/worktrees/{id}/restore` | Takes it out of the trash. A real undo for the whole retention period; `409` once a deletion has actually started (past that point the directory is going and no write brings it back, so refusing is the honest answer), `404` if the row is already gone. The check and the write share one lock, so a deletion cannot start between them. |
| `POST /api/worktrees/{id}/delete` | Delete a trashed worktree now instead of waiting for its retention (`202`). `409` if it is not in the trash — not a shortcut past the confirmation. Queues the same worker the retention sweep uses, so exactly one code path runs `git worktree remove`. |
| `DELETE /api/trash?repo_root=` | Empty the trash: queue every trashed worktree of a repo. Returns `{queued}`. |
| `DELETE /api/worktrees/{id}/trash-error` | Clears a recorded deletion failure (the user has read it). |
| `POST /api/worktree-order` `{repo_root, order}` | Rewrites the manual rail order from the **full** list of worktree paths being displayed; omitted paths go back to unplaced (`sort_position = NULL`), except trashed ones. Paths, not ids — rowids are reused. At most `MAX_ORDER_LEN` entries. Not `/api/worktrees/order`, so it cannot shadow `/api/worktrees/{id}`. |
| `GET /api/lanes?repo_root=` / `POST /api/lanes` `{repo_root, name}` | Rail lanes: user-named groups of worktrees, per repo. Names are trimmed, ≤32 chars, reject control characters, and are unique per repo **case-insensitively** (`409`). Max 32 per repo. Lanes also ride along on `GET /api/repos` so the rail never renders a worktree whose lane it has not heard of. **One extra row may be present and is not a lane:** the reserved, NUL-prefixed `UNGROUPED_LANE`, which records where the ungrouped "Worktrees" section sits in the rail order. It is exempt from the 32 cap, cannot be created, renamed, deleted or filed into (all four are refused), and a client that lists groups must filter it out — the UI's `realLanes` does. It is absent until the user first reorders; absence means "Worktrees renders first". |
| `PATCH /api/lanes/{name}` `{repo_root, name}` / `DELETE /api/lanes/{name}?repo_root=` | Rename carries the members (two statements, one transaction — `worktrees.lane` stores the *name*, not an id). Delete **ungroups** its members and removes no checkout. |
| `POST /api/lane-order` `{repo_root, order}` | Lane display order, by name. The list may include the reserved `UNGROUPED_LANE`, which is how the ungrouped section's place is set; this is the one name the endpoint will **insert** rather than only update, and the one whose omission leaves its row alone instead of sweeping it to the tail with the other unmentioned lanes (a client that omits it has not heard of it, and must not silently relocate it for everyone else). Deliberately **not** `/api/lanes/order`: a static segment beats a dynamic one, so that path would shadow `/api/lanes/{name}` and make a lane called "order" impossible to rename or delete. |
| `POST /api/worktrees/{id}/start` `{preset?, selections?, run_name?}` | Starts a run through the engine (`engine::start_unattended`): a non-interactive preflight against the worktree's veld.json, then an engine worker. Two mutually-exclusive start modes: `preset` or explicit `selections` (`node:variant`, validated per half); the UI always sends one. Sending neither is **not** a safe probe: the preflight takes the project's `default_preset` when one is declared, and only refuses when there isn't one — so an empty body may spawn a run. A start the preflight refuses (unknown preset, a machine var with no answer, a hostname another project serves) is **`422`** with the reason as the error text, which the IDE shows; `500` if the worker could not be spawned; `503` during `veld self update`. `run_name` names the environment and defaults to the worktree alias; the UI always sends it explicitly, because a name nobody typed is how "two runs in one directory" became confusing in the first place. **`409` when that environment is already live** — `veld orchestrator start`'s takeover of a live same-named run is right for the CLI and never what a UI meant, and the client cannot close that race itself (it computes names from a run list up to one poll stale, so ▶ on an "ended" run an agent has restarted, or two windows proposing the same next-free name, would kill the loser silently). Otherwise `202 Accepted`; progress observed via `/api/environments`. |
| `POST /api/repos/refresh` | The UI's poll target: reconciles every repo's worktree rows with `git worktree list`, then returns the same payload as `GET /api/repos`. POST (CSRF-gated) because it spawns git and writes; debounced daemon-side. The plain GET stays a pure read. It also kicks the background dirty sweep (`spawn_dirty_sweep`), one `git status` per checkout, serially, each re-measured no sooner than 100× what its last one cost — 15s floor, 5min ceiling — so a monorepo checkout whose status takes seconds is asked once every few minutes instead of every 15s. A visible window polls every 5s and a hidden one every 60s (`ui/src/shared/pollCadence.ts`), catching up at once when shown; both cadences exist because an open window was keeping a core busy (#400). |
| `POST /api/pick-directory?purpose=` | Opens the native OS folder picker (the daemon runs in the user's GUI session — macOS `osascript`, Linux `zenity`/`kdialog`) and returns `{path}`; `204` on cancel, `409` while a picker is already open (single-flight), `408` after the 10-minute timeout, `500` on backend failure (no GUI session / permission denial), `501` without a picker backend. Works for the plain-browser build too — the web platform never exposes absolute paths. Reused by the settings dialog's worktree-storage-location Browse… button, the same as the "Import repository" dialog — `purpose` (`pick_directory_prompt`) picks the dialog's prompt from a small fixed server-side set matched against the query value, never interpolated from it, so the folder picker asks for the right thing without becoming a second place to inject text into an AppleScript string. |
| `POST /api/open-worktree-storage-dir` | Opens the *effective* worktree storage directory (`Db::worktree_storage_dir`) in the OS file manager — macOS `open`, Linux `xdg-open`, detached rather than awaited to completion (a short grace window still catches an immediate exec failure). Takes no path from the caller. `204` on success, `404` when the configured directory doesn't exist or isn't a directory, `409` in the default "next to each repository" mode (there is no single directory to open there, only each repo's own sibling folder), `500` if the file manager itself fails to launch. |

Terminals live in their own module (`crates/veld-daemon/src/pty.rs`) rather than
the `desktop` one, because they cannot use that router's CSRF layer — a
WebSocket upgrade is a GET, which a method-keyed layer waves through, and a
handshake can carry neither a custom header nor a CORS preflight.

| Endpoint | Behavior |
|---|---|
| `POST /api/pty/tickets` `{worktree_id, session_id}` | CSRF-gated, and the only place a worktree id is resolved to a directory — so the socket below never accepts a path from the client. Returns a single-use ticket (122 bits from the OS CSPRNG, 30s TTL) plus `resumed`, true when a live session already answers to `session_id`. The client names the session (`crypto.randomUUID()`), which is what lets a reload ask for the same shell; the name is an identifier, not a credential. `409` if that session belongs to a different worktree. |
| `GET /api/pty/attach?ticket=&cols=&rows=` | The WebSocket. Requires an allowlisted `Origin`, failing closed when absent, **and** an unredeemed ticket; a rejected origin does not burn the ticket. Binary frames are terminal bytes in both directions, text frames are JSON control (`resize` up; `replay_begin`/`replay_end`/`ready`/`exit`/`taken_over`/`lagged` down). A second attach takes the session over and tells the displaced socket why. Note that a browser can read neither the status nor the body of a *failed* handshake, so anything a legitimate client can trip over (capacity, a missing directory) is pre-checked at ticket time instead; the client distinguishes a refused upgrade from a dropped connection by whether `ready` ever arrived. |
| `POST /api/pty/sessions/{id}/open-url` `{url}` | CSRF-gated. Parses the URL once and routes on — and sends — its **canonical** form, so what was checked against the exempt list is what gets loaded. Answers `{target: "pane" \| "system", reason?}` for a URL that terminal produced, and for `pane` has already pushed the `open_url` frame down that session's socket by the time it returns. `system` means the *caller* opens it (the CLI `exec`s the real opener; the renderer `window.open`s), which is also the answer when no socket is attached — a frame is deliberately not queued for a future attach, because a login page that arrives ten minutes late is worse than one that opened in the wrong browser. A non-`http(s)` URL is a `400` rather than a `system`: the one caller for which that is expected (`veld ide open-url` standing in for `open report.pdf`) never asks. |
| `DELETE /api/pty/sessions/{id}` | CSRF-gated. Ends the shell now — the distinction the detach model rests on, since a socket closing means "come back later". `204` even when the session is already gone. |

The shell is the user's `$SHELL -l`, which is this module's stated exception to
the AGENTS.md `resolve_user_path()` rule: that helper *is* a login shell
spawned to scrape `PATH`, so calling it here would add a second shell's startup
cost to every terminal to compute what this one computes anyway.

Git subprocesses follow the AGENTS.md daemon rule: resolved user login-shell
`PATH` via `veld_core::user_path::resolve_user_path()`.

Stop/restart reuse the existing `/api/environments/{run}` endpoints, which
take the target project as a **required** `?project_root=` query parameter.

Runs are keyed per project root in the database (`UNIQUE(project_root, name)`),
but the *name* is not globally unique, and the endpoints originally took the
name alone: the daemon resolved it by scanning the registry and taking the
first project that held it. Two repos both checked out on `main` each default
to an environment called `main` (the start endpoint derives the run name from
the alias, and `unique_alias` de-duplicates only within one repo), so a stop on
one could tear down the other — see issue #168. The UI sends the worktree path,
which is already its join key into `/api/environments`; a project that does not
run the named environment is a `404`. `/api/logs/{run}` and
`/api/environments/{run}/action` take the same parameter.

`POST /api/shares` takes `project_root` too, but **optional** rather than
required, because its callers are separately-invoked binaries (the CLI) rather
than JS compiled into this daemon: the CLI sends its own project root, and a
request without one still resolves by name — rejecting an ambiguous one with a `409`
instead of publishing an unrelated project's URLs. When a project *is* named it
is authoritative: a run that project doesn't hold is a `404` naming where it does
run, never a silent fallback to another project (that fallback was tried and
reverted — with `--web` it published a project the caller never named). Sharing
additionally requires a live run, since `Db::registry()` carries each
environment's latest run whatever its status.

The corollary for anything else that needs global identity: use `worktrees.id`,
the checkout path, or a `run_id` — never an alias or a run name.

The name-addressed endpoints above are the deliberate exception, not a
counter-example: `veld orchestrator stop --name` / `veld orchestrator restart --name` is the CLI's own
contract, so the daemon spawns the CLI *in the project directory* and lets the
cwd disambiguate rather than inventing a second addressing scheme. That also
makes the address instance-agnostic — a stop re-resolves the name inside the
project, so it acts on whatever run is current, not necessarily the instance the
user was looking at. Harmless while an environment has at most one live run
(`idx_runs_one_live` enforces that), but it is the reason, and it is why the
share *responses* report each share's `run_id`, so a UI attaches a share to the
exact instance it was minted from rather than to whatever run currently answers
to the name. (The share *request* is name+project addressed like the others —
`POST /api/shares` resolves the project's latest run.)

The layer below — the proxy store — is keyed by **hostname**, not by run name:
`veld_core::url::run_route_id(hostname)` is the one place the id is built, so a
route id collides exactly when the URL does, and the helper re-keys any route a
pre-#170 build persisted when it starts. Two checkouts that share a project name
*and* a run name do still mint one hostname; `veld orchestrator start` now refuses that up
front rather than overwriting the other project's route. Shares are released when
a live run is replaced, and both dashboards list a hosted share whose run they no
longer know about, so it stays stoppable. The tray marks a run with its worktree
emoji + alias (falling back to the checkout path) only when another shown run
carries the same project name — which is exactly what two clones of one repo
produce, the name coming from `veld.json`; unambiguous rows keep the plain label
and cost no extra request. The emoji picker
compares worktree ids for the same reason, and `/api/shares` reports each share's
`run_id` so the dashboards attach a share to its own run card instead of to a
same-named run in another repo.

## Local dev setup

Prereqs: Rust stable, Node 22+, a working `veld` install (`veld self doctor`).

```sh
veld orchestrator start --preset dev
```

That is the whole thing: the root `veld.json` declares the dev daemon, the vite
dev server for `/ide`, and the Electron shell as three nodes, so veld builds
them, starts them in order, watches them, and tears them down together. Every
port, database, hostname and wrapper is keyed to the run, so **a second worktree
can have its own stack up at the same time** — which the three-step flow below
could not do, because it hardcoded one of each.

`veld orchestrator start --preset dev-headless` leaves Electron out; `veld orchestrator logs dev-ui
--follow` and `veld orchestrator stop` do what you expect. `dev-electron` is the config's
worked example of `"ports": null`: a supervised process that binds nothing.

**Quit the app freely — the stack stays up, and this comes back:**

```sh
veld orchestrator action open --node dev-electron
```

The node is a supervisor (`scripts/dev/electron.sh`), not `electron .`, because
veld's health monitor treats any node process dying as a crash of the whole run
and SIGTERMs the survivors — so a bare Electron node made Cmd+Q take the dev
daemon and vite with it. The action covers both cases: it activates the process
when Electron is running but windowless (macOS keeps the app alive on
`window-all-closed`, so `app.on("activate")` is what reopens a window), and asks
the supervisor to relaunch when it has exited.

### The three-step flow, for bootstrapping

Still here, still a singleton, and the right answer in exactly two cases: the
thing you broke is `veld orchestrator start` itself, or this is a first clone with nothing to
start a run with.

```sh
# 0. optional: npm deps for ui/ and desktop/ up front (also how you refresh them
#    after a dependency bump). Every recipe below installs what it needs first,
#    so a fresh worktree can skip straight to step 1.
just setup-ui

# 1. dev daemon — a full parallel instance alongside the installed one:
#    own DB (.veld-dev/veld.db), own port (19898), https://veld-dev.localhost
just dev-daemon

# 2. UI with HMR — vite dev server on :5199, proxies /api → the dev daemon
just dev-ui

# 3. Electron shell pointed at the dev server
just dev-desktop
```

The dev-instance isolation (see CONTRIBUTING.md → Local development) is what
makes this safe: this branch adds a schema migration, and a schema-ahead
binary migrates whatever database it opens — on the real `veld.db` that would
lock out every released binary until `veld self update`. The dev daemon runs on
its own database copy-free; to rehearse the migration against real data, use
`just dev-db-from-real` first. Runs started with `just dev` land in the same
dev instance, so the worktree rail picks them up.

> **Ran this branch before it was rebased onto the environments×runs split?**
> Your dev `veld.db` then has `user_version 3` holding the desktop tables —
> a numbering this branch now assigns to main's environments migration. No
> migration path can recover that database; wipe it once
> (`just dev-db-reset`) and re-import.

Without step 2/3: the dev daemon's embedded UI is at
`http://127.0.0.1:19898/ide` (or `https://veld-dev.localhost/ide`); once a
release ships these endpoints, the installed daemon serves the same at
`https://veld.localhost/ide`. Without step 3: everything works browser-only;
Electron adds the native shell (`just dev-desktop-embedded` points it at the
dev daemon without vite).

`just` recipes: `build-ui`, `test-ui`, `lint-ui`, `dev-desktop`,
`dev-desktop-embedded`, `desktop`, `desktop-package` mirror the existing frontend recipes; each
depends on a guarded deps step, so a checkout with no `node_modules` installs them
instead of failing on a missing binary. For `desktop/` that step also fetches the
Electron binary explicitly: npm defers install scripts it has not been told to
allow, which otherwise leaves a complete `node_modules` whose `electron` reports
`command not found`. CI
runs typecheck + vitest + build for `ui/`, and for `desktop/` a syntax check, the
`node --test` suite, the icon drift gate and a packaging build
(see `.github/workflows/ci.yml`); the Rust build jobs install `ui/` npm deps
because `veld-daemon`'s build.rs builds the `ui/` package.

## Native shell (GPUI + CEF)

`crates/veld-desktop` is a second implementation of the shell this document
describes, built **beside** the Electron app and not yet replacing it. It is
GPUI windows around Chromium Embedded Framework (CEF) browsers, it loads the same
daemon-served `/ide`, and it exposes the same `window.veldDesktop` object. It is
built by CI (`desktop-native`) and **not released**: nothing in `release.yml`,
`install.sh` or `veld self update` knows it exists, and `desktop/` remains the
app users install. A later swap PR retires `desktop/`; *What the swap PR must
do* below lists what that PR inherits, because several contracts are still owned
by the Electron app and the native one deliberately does not touch them.

Two crates, split on one question — *can the rule be tested without a window
system?*

- `crates/veld-desktop-core` — pure policy and state, in the **root** workspace,
  so `cargo test --workspace` and every CI platform run its tests. Ported from the
  testable modules of `desktop/src/` (`validate`, `window_state`, `window_set`,
  `permissions`, `browser_menu`, `browser_pane`, `accelerators`, `dock_badge`,
  `tray_menu`, `tray_visibility`, `skew_notice`, `update_policy`, `session_links`,
  `waiting_screen`, `safe_area`, `base_background`, `focus_steal`,
  `drag_region`). No GPUI, no Chromium, no I/O beyond the files the shell
  persists.
- `crates/veld-desktop` — the app: GPUI, CEF, AppKit/X11. Its **own Cargo
  workspace**, excluded from the root one. Two binaries: `veld-desktop` (the
  browser process) and `veld-desktop-helper` (every CEF subprocess).

### Decisions

| Decision | Choice | Why |
|---|---|---|
| Engine | **CEF for everything**: `/ide` and every browser pane are CEF browsers. Not wry/WKWebView for `/ide` plus something else for panes | The page contract (`window.veldDesktop`) exists because Electron *is* Chromium: panes need CDP emulation, `Page.captureScreenshot`, per-profile cookie jars, find, DevTools. Re-implementing that over WKWebView on macOS and WebKitGTK on Linux would be two different engines with two different gaps, and the pane that renders the user's own dev server is exactly where an engine difference shows up as "works in Electron, blank in native". One engine makes the bridge a re-implementation rather than a translation. Cost: a ~145 MB Chromium download at build time and a bundle roughly the size of Electron's. |
| Cargo workspace | `crates/veld-desktop` is **its own workspace**; the root `Cargo.toml` has `exclude = ["crates/veld-desktop"]`, and its `Cargo.lock` is committed | GPUI and CEF bring a Chromium download (`cef-dll-sys`), cmake and ninja, and GUI system libraries (Linux: GTK 3, Vulkan, X11, ALSA, fontconfig). The CLI's four-target release build and every `cargo test --workspace` must not pay for any of it. The price is that `just check`, root clippy and the root licence report do not see the native tree — which is what `desktop-native` and the `core` split are for: the rules worth testing everywhere live in `veld-desktop-core`, which *is* in the root workspace. |
| NSApp and CrAppProtocol | On macOS the process **adds `isHandlingSendEvent` / `setHandlingSendEvent:` / a `sendEvent:` override to GPUI's `GPUIApplication` class at runtime**, adopts `CrAppProtocol`, `CrAppControlProtocol` and `CefAppProtocol`, and instantiates `NSApp` as that class before `cef::initialize` (`platform/mac/nsapp.rs`) | Chromium asserts that the application object tracks whether it is inside `sendEvent:`. GPUI creates its own `NSApplication` subclass in a constructor, so the only place left to satisfy CEF is that class. It is a runtime patch rather than a fork of GPUI because GPUI is a dependency we pin, not a tree we carry. Found in the spike that preceded the crate and fatal if skipped. |
| Message loop | **`external_message_pump = 1`**, driven from GPUI's foreground executor (`pump.rs`): CEF's `on_schedule_message_pump_work` requests (newest delayed request supersedes older ones) plus a ~30 Hz fallback tick | AppKit's loop and Chromium's both want the main thread. `multi_threaded_message_loop` is not available on macOS and `do_message_loop_work` in a tight loop spins a core; the external pump is CEF's own answer. The fallback exists because a request can be lost across the threads it travels through, and a browser that stops being pumped looks exactly like a frozen app. |
| Quit | **`[NSApp stop:]`, then `cef::shutdown()` in `main`** — never `terminate:` → `exit()`. `applicationShouldTerminate:` is added to GPUI's delegate and answers `NSTerminateCancel`, turning every `terminate:` (Cmd+Q, Dock → Quit, logout) into the shell's quit sequence; SIGTERM raises a flag the 50 ms tick turns into the same sequence | `/ide` keeps state in `localStorage` (a detached window's layouts, the browser-session registry), and DOM storage is flushed by CEF's own shutdown. An `exit()` without `cef::shutdown()` loses it, and with it the layouts the shells survive by. The sequence closes every browser, waits for each `on_before_close` (5 s cap), stops the AppKit loop so `Application::run` returns, pumps for a further 500 ms, then shuts CEF down. SIGTERM matters because `veld self update` ends the running app with a polite Apple Event and then SIGTERM; the default action would skip the flush. |
| Sandbox | **On**, everywhere (`features = ["sandbox"]`, `no_sandbox: 0`). The one exception is a Linux development escape hatch, `VELD_DESKTOP_NO_SANDBOX=1`, which logs that the sandbox is off | Electron sandboxed every renderer and this keeps that. A shell that renders arbitrary dev-server pages and third-party sites with the sandbox off is a regression no feature buys back. On Linux it costs an AppArmor profile (below). |
| Bridge authorisation | **By registered browser, main frame and origin — all three, on every request, with no caching** (`bridge::authorise`) | CEF has no isolated world: `cefQuery` is a global the page can call with any channel name. So the protection is the dispatch, not the page. A request is answered only if its browser is a registered `/ide` browser, the frame is the main frame, and the frame's *current* origin equals the daemon's; a frame can navigate between two requests, so nothing is remembered. The channel table is the list of capabilities, as `ipcMain.handle` only answering registered names was. The window a call is about comes from the registry, never from the payload. Browser panes are never registered, and the renderer injects `veldDesktop` only into a browser created with the `ide` role, so a pane has neither the object nor `cefQuery`. |
| `sendSync` | **A synchronous same-origin XHR** to `GET /__veld_desktop/sync/<name>` that the browser process intercepts (`RequestHandler::get_resource_request_handler`) and answers from shell state, for registered `/ide` browsers' main frames only | `seed`, `fullscreen` and `zoom` must be true in the page's first render (a seed arriving one tick late reads as "these shells are orphans"). CEF has no `sendSync`. Baking values into the browser at creation was rejected: a renderer process can be swapped under a page and a baked value would replay stale. Any other browser asking that path gets the daemon's ordinary 404, and the origin is compared as well as the path. |
| `?shell=electron` | The URL keeps **`shell=electron`**, not `native` | Released daemons ship a `/ide` that only knows that value, and the frameless top bar keys off it (`shell.ts`). The shell's real identity is `veldDesktop.shell`, which the bridge sets to `"native"` and which nothing in a URL can forge. The layout slot and window kind are never in the URL, for the reason the Pane layout row gives; only `chrome=none` is (it hides UI and grants nothing). |
| Keychain | The **real keychain** by default (cookie encryption at rest, as Electron had). `--use-mock-keychain` is appended **only** in `--selftest` | Chromium's keychain-backed cookie encryption blocks on a CI machine with no keychain, and shutdown blocks with it. The self-test is the only run that must work there, and it uses a throwaway profile, so there is nothing to protect. The flag is appended in `cef_host.rs` (`on_before_command_line_processing`, browser process only), not passed by the caller, so a self-test cannot be run without it by accident. |
| Identity | Bundle id **`dev.veld.desktop.native`**, product name **Veld Native**, data in `~/Library/Application Support/Veld Native` (macOS) / `~/.config/veld-native` (Linux), helper bundles `dev.veld.desktop.native.helper[.gpu\|.renderer\|.plugin\|.alerts]` | So it can sit next to the installed Electron `Veld.app` (`dev.veld.desktop`) without fighting it over LaunchServices, the `veld://` scheme, notifications, TCC grants or the profile directory. The scheme is **not declared** in the bundle unless the bundler is run with `VELD_NATIVE_REGISTER_SCHEME=1`: LaunchServices gives a scheme to whichever bundle registered last, and a development bundle that carried it would take every session link away from the app the user actually runs. The swap PR takes over `dev.veld.desktop` (and must never change it afterwards — see `docs/macos-signing.md`). |
| Updater | **Deliberately absent.** `veld-desktop-core::update_policy` is ported and tested; no shell code calls it | Nothing native is released, and the CLI handoff (`veld update` / `veld desktop update --app-path …`) replaces `Veld.app`, which is the Electron app. A native updater that existed before there was a release would either update the wrong bundle or offer an update to something no release contains. It lands with the swap PR, against the real artifact. |
| Window chrome | macOS: transparent title bar, traffic lights at Electron's inset and re-centred as the page zooms, `-webkit-app-region` honoured through `DragHandler::on_draggable_regions_changed` plus a local `NSEvent` monitor. Linux: the native frame | A page-drawn title bar needs a way to drag by it; on macOS that is `performWindowDragWithEvent:` from a mouse-down monitor. On X11 there is no equivalent in reach (the monitor is a no-op there), so a Linux window keeps its OS frame and the UI's top bar is below it. |

### Components

```
┌──────────────────────────────────────────────────────────────────────┐
│ veld-desktop (browser process, one per app)                          │
│   GPUI  — app, windows, menus, dialogs; owns the main thread         │
│   CEF   — one /ide browser per window + one child browser per pane   │
│   pump  — CEF's loop driven from GPUI's foreground executor          │
│   bridge/ + registry — authorise, dispatch, sync reads, pushes       │
│   windows / app / panes — what the channels do                       │
└───────────────┬───────────────────────────────┬──────────────────────┘
                │ spawns, same CEF `App`        │ HTTP, as a browser tab
┌───────────────▼───────────────┐   ┌───────────▼──────────────────────┐
│ veld-desktop-helper           │   │ veld-daemon  /ide  /api/health   │
│  GPU, renderer, utility, …    │   └──────────────────────────────────┘
│  renderer: injects bridge.js  │
└───────────────────────────────┘
```

| Module (`crates/veld-desktop/src/`) | Role |
|---|---|
| `lib.rs` | `run_browser_process` / `run_helper_process`: library load, `prepare_process`, CEF `initialize` (external pump, sandbox, per-process `root_cache_path`), the GPUI application, then the quit tail. `--selftest [url]` and `--selftest-pane <url>` are parsed here |
| `cef_host.rs` | The CEF `App`. **One implementation serves both binaries** on purpose: CEF asks the *process* for its handlers, and the render-process handler (the bridge injection) has to exist in the renderer subprocess, which is the helper |
| `pump.rs`, `signals.rs`, `commands.rs` | The pump; SIGTERM as a quit request; the queue through which a bridge handler (running inside CEF's pump, with no GPUI context) asks the shell to do window work. A reply therefore describes what the shell *accepted*, which is the contract Electron's `close` / `focus-self` handlers already had |
| `bridge/` + `bridge.js` + `render.rs` | The trust boundary. `bridge/mod.rs` is pure: `authorise`, the `Dispatch` table, `sync_value`. `bridge/cef.rs` is thin CEF glue (message router, the sync-XHR interceptor, the push message). `bridge/channels.rs` is the channel table. `bridge.js` is the page side; `render.rs` runs in the renderer and decides which context gets it |
| `registry.rs` | What any thread may ask about browsers and windows: **the UI thread writes, everyone reads, nothing holds a handle.** Resource-request callbacks run on CEF's IO thread and must not touch GPUI or a `Browser` |
| `shell.rs`, `windows.rs` | The GPUI half: windows, browser layout, the waiting-screen flow, menus, the quit sequence, the 50 ms tick; and the window set — slots, `windows.json`, seed and adopt queue, drag carry, drop routing, cycle-tab, quit latch. The rules are `veld_desktop_core::window_set` |
| `client.rs`, `guard.rs` | The `/ide` browser's CEF handlers; the pure navigation, popup and download rules behind them |
| `app.rs`, `daemon.rs` | Notifications, the Dock badge, the menu-bar icon, the version-skew notice and `veld://session/<id>` links; where the daemon is and whether it answers |
| `panes/` | Embedded browser panes (below) |
| `platform/{mac,linux}`, `native/{mac,other}` | Attaching CEF windowed children to GPUI windows (AppKit views / X11 windows) and the thin OS layer (pointer position, Dock, tray, notifications). Nothing outside these directories is conditional on the OS |

`--selftest [url]` opens a window on a **throwaway profile**, loads the URL
(default `about:blank`; the daemon is never contacted), prints `LOADED …`,
lingers 1.5 s, quits through the real quit path, prints `QUIT clean` and exits 0.
`--selftest-pane <url>` additionally creates one pane through the bridge's own
entry points and prints `PANE_LOADED`, `PANE_PLACED` and `PANE_CAPTURE`. A hang is
the failure mode, so CI runs it under a watchdog.

Profile and slot rules: a **packaged** run (executable inside `…app/Contents/MacOS/`)
uses the data directory and owns the `main` layout slot. Anything else — `cargo
run`, an unbundled binary, a self-test — gets a per-process temp profile
(`veld-native-<pid>`, deleted on a clean exit) and the slot `dev-<pid>`, so a
development run never shares state or terminals with an installed app. The
temp profile is also why two development instances do not trip CEF's
process-singleton lock. A packaged second launch is handed to the first through
that singleton (`on_already_running_app_relaunch`).

### The page bridge

The contract is `desktop/src/preload.js`: same names, same shapes, same
feature-detection, so one `/ide` works against both shells and the two update
independently. A method the native shell does not implement is not removed — it
resolves to what an older shell's absence would have led the page to — because
`/ide` has no error boundary and a `TypeError` inside an effect is worse than a
no-op. At present every preload channel has a handler.

| Electron (`preload.js`, `main.js`) | Native |
|---|---|
| `contextBridge.exposeInMainWorld("veldDesktop", …)` | `RenderProcessHandler::on_context_created` evaluates `bridge.js` as a function expression in the **main frame's context only**, when the browser was created with the `ide` role and the frame is at the daemon's origin. The message router's renderer half is attached to that context and no other. The expression's value is the push entry point, so nothing leaks a global |
| `ipcRenderer.invoke` | `cefQuery` carrying `{channel, payload}`; routed by CEF's message router to `BridgeHandler`, which authorises (browser, main frame, origin), looks the channel up in the table and runs the payload through `veld_desktop_core::validate` |
| `ipcRenderer.sendSync` (`veld:window:seed`, `…:fullscreen`, `…:zoom`) | Synchronous XHR to `/__veld_desktop/sync/{seed,fullscreen,zoom}` (see the decision row). A fourth read, `dragged-paths`, is native-only |
| `webContents.send` | A `veld:push` process message `{channel, payload}`; the renderer dispatches to the listeners `bridge.js` registered |
| `senderFrame` check | The router callback's frame: `is_main()` and origin equal to the daemon's, every time |
| `webUtils.getPathForFile` | `DragHandler::on_drag_enter` records the file paths of the current OS drag per browser; `pathForFile(file)` asks the `dragged-paths` read and returns the path whose basename equals `file.name` when **exactly one** matches, else `null` (the UI then uploads, as in a browser tab). Looser than Electron, which resolves the exact `File` |
| `veldDesktop.shell`, `.version` | `"native"`; the CEF version string |
| `layoutSlot`, `restored` | From the browser's `extra_info` at creation (the slot is derived by the shell, never from a URL) |
| `-webkit-app-region` | `DragHandler::on_draggable_regions_changed` stores regions per browser; macOS only acts on them (above) |
| Navigation guard (`will-navigate`, `setWindowOpenHandler`) | `on_before_browse`: a main-frame navigation of an `/ide` browser is allowed only to the daemon origin's **`/ide`** or a URL the shell itself loaded (the waiting page's `data:` URL). Stricter than Electron, which allowed anything on the daemon's origin: the daemon also serves its dashboard and API responses and none of that should run with the bridge. Anything else is cancelled and, for `http`/`https`/`mailto`, handed to the OS. Popups from `/ide` are cancelled and opened externally. A renderer crash reloads |
| Downloads | Saved to `~/Downloads` under the suggested name, never overwriting and never leaving the folder (`../x` saves as `x`). CEF cancels a download with no handler |

The two caveats worth knowing: CEF gives a page no isolated world, so the
guarantees above are server-side by construction rather than hidden from the
page; and a pane's navigations, popups and downloads are governed by the pane
rules below, not these.

### Browser panes on CEF

`veldDesktop.browser` is present, so `/ide` uses native panes rather than its
iframe fallback. The page owns every pane's geometry and intent; `panes/` is the
applier. A pane is a CEF **windowed child browser** stacked above its window's
`/ide` browser and placed at the rect the page sends, in a per-profile
`RequestContext` whose `cache_path` sits under the root cache (Electron's
`persist:` partition). It has no bridge, is never registered as an `/ide`
browser, and may navigate only to `http`/`https` (the self-test's one `data:`
page excepted). Panes live in thread-locals on the UI thread and are found by a
**serial** that is never reused, not by view id: a session switch recreates a view
under the same id, and the old browser's late callbacks must not land on the new
one.

Same behaviour, one for one: create/destroy/reset, bounds and visibility (the
page's rect, the device-pixel-to-point conversion, one call carrying the corner
radius), navigate/back/forward/reload/stop, title, URL and loading state pushes,
load and certificate errors (a certificate error is reported and the load
refused — never trusted), renderer-crash notice, `window.open` / `target=_blank`
routed up as `veld:browser:open-request` (the UI decides where a tab opens),
find with match counts, per-profile cookie jars that survive a restart,
`veld:browser:accelerator` forwarding of the chords a focused pane hands back to
the app, the focus guard (a page that grabs the keyboard it was not asked for does
not get it), the permission *prompt flow* in the pane's own chrome, and the
native right-click menu built from `veld_desktop_core::browser_menu`.

What is **approximated** — it works, by a different mechanism:

- **Device emulation, user agent, touch, media features and the safe-area
  override** all go over the DevTools protocol (`send_dev_tools_message`:
  `Emulation.*`), where Electron used `enableDeviceEmulation` for metrics and the
  UA and CDP only for touch. One applier replaces the others' state on every
  call. The protocol session CEF opens for the observer is what holds an override,
  so the observer lives as long as the pane. The pane reports what was achieved
  (`touchActive`, `mediaActive`, safe-area), not what was asked.
- **Capture** is `Page.captureScreenshot` as a JPEG data URL; a hidden pane
  answers `null` and the page keeps its own still.
- **Clear session** is a job, not a call. Cookies and the HTTP cache have their
  managers; local storage, IndexedDB, service workers and cache storage go
  through the DevTools `Storage` domain one origin at a time, and that needs a live
  browser *in that profile*, so a job may first create a hidden carrier pane. It
  resolves `true` only once the jar is empty. Origins are known from a per-profile
  log of committed main-frame URLs, because CEF cannot list them.
- **Zoom** is Chromium's logarithmic zoom level (`1.2^level`) re-asserted on
  every committed navigation, since Chromium keeps it per origin.
- **DevTools** always opens in a window of its own, never docked into the pane's
  box; *Inspect Element* opens it at the click point.
- **Page-driven pointer forwarding** (the pane resize drag) works through a local
  mouse monitor on macOS only.
- **Pane corner radius** on macOS clips through the CEF view's own layer
  (`cornerRadius` + `masksToBounds`).

What **fails closed or is a documented gap**:

- **`getDisplayMedia` is always refused.** CEF's media-access callback carries no
  user-gesture flag, and the core's rule is that a stored *Allow* must never
  become a script-callable screen capture, which cannot be proven without it. The
  consequence is visible: a page that screenshots itself through
  `getDisplayMedia({ preferCurrentTab: true })` — the case the Electron
  permission policy was written for — does not work in a native pane. Device
  capture (`getUserMedia`) goes through the policy normally.
- **No synchronous permission check.** CEF has no counterpart to Electron's
  `setPermissionCheckHandler`; Chromium answers `navigator.permissions.query()`
  and `enumerateDevices` labels from its own content settings and veld cannot
  veto them. The grants that matter sit behind a request that does reach the
  policy, so a denied capability stays denied; only `query()` can read `prompt`
  where Electron said `denied`.
- **Requesting frame unknown on a permission prompt.** Prompts are attributed to
  the requesting *origin* with `main_frame: false`, which only matters for an
  origin-less request (the clipboard exemption) and that is refused.
- **Copy Image** is greyed: CEF gives no call for the bitmap.
- **Spellcheck suggestions and download-style items** (*Save … As*, *Print*) are
  not in the menu, by design (see the module doc of `browser_menu`).
- **Linux:** square pane corners (an X11 child window cannot be clipped without
  Shape on a window CEF repaints itself) and no pointer forwarding during a resize
  drag.
- A **certificate error is never offered a way through.**

### Linux

GPUI is **forced onto X11** (XWayland under Wayland), because a CEF windowed child
needs an X11 parent: `prepare_process` removes `WAYLAND_DISPLAY` — the variable
gpui 0.2.2's compositor guess consults before `DISPLAY`, and the one Chromium's
ozone auto-detection reads in every subprocess. A Wayland session with no
XWayland (`DISPLAY` unset) gets a warning on stderr; there is no native Wayland
path.

The Chromium sandbox is on and is the **user-namespace** one: the bundle ships no
setuid `chrome-sandbox` (and deletes it if present, so it is never picked
instead). Ubuntu 23.10+ sets `kernel.apparmor_restrict_unprivileged_userns=1`,
which denies user namespaces to unconfined programs unless a profile allows them,
so `scripts/bundle-linux.sh` also writes
`target/bundle/veld-desktop-native.apparmor`: an unconfined profile
(`flags=(unconfined)`, one rule: `userns,`) attached to the bundled `veld-native`
and `veld-native-helper` paths (override with `VELD_INSTALL_DIR`). An installer
places it at `/etc/apparmor.d/veld-desktop-native` and runs `sudo apparmor_parser
-r`. At startup the app says so when it detects a restricted system it is not
confined on. `VELD_DESKTOP_NO_SANDBOX=1` turns the sandbox off for a development
machine where installing the profile is not an option, and logs that it did.

Other Linux differences, all from `native/other.rs`: the OS frame (no page-drawn
title bar to drag by), no menu-bar icon, no Dock badge (`veld:app:set-badge`
answers `false`), no global pointer to poll (the shell reads a cursor of `(0, 0)` as "unknown", so
cross-window tab drags have no position to carry), an empty display list. Notifications work (`notify-rust`, with a click echoed to the page).
The layout is one flat directory — `veld-native`, `veld-native-helper`, the CEF
runtime files, `patchelf --set-rpath '$ORIGIN'` on both binaries — because CEF
re-executes the helper binary (`browser_subprocess_path`) and finds its resources
beside the main executable. There is no AppImage or `.deb`.

### Local dev

Prerequisites beyond the repo's usual: **cmake and ninja** (`cef-dll-sys` builds
`libcef_dll_wrapper` with them) and, on Linux, the system packages listed in
CONTRIBUTING.md → *Native shell prerequisites*. The first build downloads CEF
(~145 MB) into `crates/veld-desktop/target/`; `CEF_PATH` points `cef-dll-sys` (and
both bundlers) at an already-extracted distribution instead — on macOS a directory
holding `Chromium Embedded Framework.framework`, on Linux the distribution itself
(a directory holding `libcef.so`) or a cache root containing
`<version>/cef_linux_<arch>/`.

| Recipe | Does |
|---|---|
| `just desktop-native` | Bundle `Veld Native.app` (ad-hoc signed, `codesign --verify --deep --strict`) into `crates/veld-desktop/target/bundle/` and `open` it, against the installed daemon's `/ide` |
| `just dev-desktop-native` | Bundle, then run the binary directly with `VELD_DESKTOP_URL` at the dev daemon (`just dev-daemon` first). Run directly, not through `open`, so the environment reaches it |
| `just desktop-native-selftest` | Bundle, then `--selftest --use-mock-keychain "data:text/html,<h1>veld</h1>"`: prints `LOADED` and `QUIT clean`, exits non-zero otherwise |

The recipes are macOS-only (they call `bundle-macos.sh`); on Linux run
`bash crates/veld-desktop/scripts/bundle-linux.sh` and the binary in
`target/bundle/veld-native/` yourself. None of them is part of `just check` or
`just test`, because the crate is outside the root workspace; to build and test
it directly, `cd crates/veld-desktop && cargo test` (clippy with `--all-targets`).
`VELD_DESKTOP_URL` is the same variable the Electron shell reads. Neither
bundler launches anything.

### CI

Job `desktop-native` in `.github/workflows/ci.yml`, with its own draft guard (it
is independent of `desktop`): `cargo fmt --check`, `cargo clippy --all-targets -- -D
warnings`, `cargo test`, the real bundle, then the self-test. macOS is arm64 only
(the runner bills 10x and a second arch would test the same code); Linux carries
the breadth (Ubuntu 24.04, Xvfb, `--disable-gpu`, lavapipe for GPUI). Per leg:
macOS verifies the ad-hoc signature; Linux checks the AppArmor profile parses,
lifts `apparmor_restrict_unprivileged_userns` for the throwaway runner (the app
is **not** given `--no-sandbox`: without that line the self-test fails on "No
usable sandbox", which is the point), and asserts the shared libraries resolve.
The Linux CEF distribution is cached under a key naming the pinned CEF release
(`cef-dist-linux-x64-158.0.6`; bump it with the `cef` crate); macOS caches it with
`target`. Nothing here uploads an artifact or touches `release.yml`.

### What the swap PR must do

Facts, not a plan: each of these is a contract the Electron app still owns and
the native one deliberately leaves alone.

- **Bundle id.** `dev.veld.desktop` (Electron) vs `dev.veld.desktop.native`.
  `install.sh` refuses a replacement whose `CFBundleIdentifier` is not
  `dev.veld.desktop`, and TCC grants, Login Items and the designated requirement
  key on it (`docs/macos-signing.md`: never change an identifier). The native
  bundle's helper ids and `CFBundleName` follow.
- **Product name and paths.** `Veld Native.app` vs `Veld.app`;
  `veld-core`'s `setup.rs` looks for a bundle named `Veld.app` (the install
  directory, then `/Applications`) and `desktop_app_pids` matches processes by the bundle's
  `Contents/MacOS/` prefix. Data directory `Veld Native` vs the Electron
  `userData`: a swap has to decide whether to adopt the Electron profile
  (`windows.json`, the `persist:` session cookie jars, `localStorage` layouts) or
  start clean.
- **Artifact names and formats.** Release assets are
  `veld-desktop-<version>-<os>-<arch>.<ext>` (`.dmg` + `.zip` on macOS, `.AppImage`
  + `.deb` on Linux, plus `latest-*.yml` and blockmaps). `install.sh` downloads
  `veld-desktop-${VERSION}-mac-<arch>.zip`. The native bundler produces a bare
  `.app` and a flat Linux directory; no dmg, zip, AppImage, deb or feed exists.
- **`install.sh` and the CLI.** The installer, `veld self desktop install|update`,
  `veld desktop status --json` and `desktop_pref` (`~/.veld/desktop.json`) are all
  written against the Electron bundle.
- **`release.yml` signing.** The `desktop` job packages with electron-builder,
  Developer ID signs and notarizes `dev.veld.desktop`, and verifies the
  identifier and authority. The native bundler signs ad-hoc only and has no
  hardened runtime, entitlements or notarization step. CEF's helper apps need
  their entitlements reviewed when that arrives.
- **The updater.** `update_policy` is ported and unused. The macOS `"cli"` handoff
  (the app spawns `veld update` / `veld desktop update` and quits), the Linux
  AppImage self-update, `capabilities`-based route selection and the previous-update
  report all live in `desktop/src/` and have no native counterpart.
- **`veld://` and notifications.** The scheme is declared only under
  `VELD_NATIVE_REGISTER_SCHEME=1`. Linux has no scheme registration at all.
- **`THIRD-PARTY-LICENSES.md`.** It is generated from the root workspace, which
  excludes `crates/veld-desktop`, so the native tree (GPUI, CEF bindings) is not in
  it, and Chromium's own notices ship inside the CEF distribution rather than in
  that file. `about.toml` already accepts the two extra licences that tree
  reaches. A shipped native app needs its licence output regenerated and bundled.
- **Removing `desktop/`.** Besides the directory: the `desktop-package` and
  `desktop` jobs in CI and release, `just desktop*` / `dev-desktop*` recipes,
  `dev-electron` and `scripts/dev/electron.sh` in `veld.json`, the Electron icon
  generator (`desktop/assets/icon.png` is also what `bundle-macos.sh` builds the
  native icon from), and — only once no released daemon needs it — the `?shell=electron` value that
  the page's frameless top bar keys off.
- **Parity the native shell lacks today:** the `getDisplayMedia` refusal and the
  Linux and `pathForFile` differences above, no tray or Dock badge on Linux, and
  no packaged Linux install.

## Target shape: one app, two modes

The end state is a single React/Mantine app replacing the hand-written v1
dashboard, with two modes and a view switcher in the top bar:

- **Runs mode** (served at `/`) — what the v1 management dashboard does
  today: environments/runs across all projects, health, logs, stats,
  sharing.
- **Worktree mode** (served at `/ide`) — this increment's cockpit: rail,
  run controls, terminals, previews, scoped to one worktree.

Worktree mode already lives at its final route (`/ide`); once runs mode
reaches v1 parity the app also takes over `/` and `assets/management-ui.html`
is retired. Selection
already lives in the URL, so modes are just routes.

## Later increments (explicitly out of scope here)

1. **Runs mode** (v1-dashboard parity in React/Mantine) + view switcher +
   `/` / `/ide` routing as above.
2. ~~Embedded webviews + isolated sessions~~ — shipped as the `browser`
   `PaneKind`; see the decision log and the browser-panes notes above.
3. ~~Terminal panes~~ — shipped; see the decision log above.
4. ~~`veld network share` from the UI~~ — shipped as IDE mode's Sharing surface; see the
   decision log. Start-run UX beyond preset picking is still open.
5. ~~Device emulation + DevTools for browser panes~~ — shipped; see the decision
   log and the emulation notes above.
6. Extension system (`veld-ui.json` badges), PR/CI badges, overview board.
7. ~~Packaging, auto-update~~ — shipped; see *Packaging and updates* above.
   macOS Developer ID signing + notarization shipped (`docs/macos-signing.md`).
   Still open: flipping `MACOS_SIGNED` so Squirrel.Mac self-installs where there
   is no CLI, and installing the veld CLI *from* the app rather than pointing at
   the install command.

The sequencing and the transport/renderer decisions for these live in
[issue #167](https://github.com/prosperity-solutions/veld/issues/167).
