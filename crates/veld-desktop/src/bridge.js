// The page side of the bridge: `window.veldDesktop`, as `desktop/src/preload.js`
// defines it for the Electron shell, re-implemented over CEF.
//
// This is a *function expression*, not a script. The renderer process
// (`render.rs`) evaluates `(<this file>)(<boot json>)` in the main frame's
// context at `OnContextCreated`, so the boot values are an argument rather than
// a global, and nothing here leaks a name into the page. The value of that
// expression is the push entry point (`push`, below), which the renderer keeps
// and calls when the browser process sends a `veld:push` message.
//
// **Same names and shapes as preload.js, on purpose.** The daemon serves /ide
// to this shell and to the Electron one, and the two update independently, so
// every method the Electron preload offers exists here. The ones this shell
// does not implement (yet) are not removed: they resolve to the answer an older
// shell's absence would have led the page to, which `bridge::channels` documents
// per channel. Removing one would turn a pairing into a `TypeError` inside a
// `useEffect`, and /ide has no error boundary.
//
// **What this file cannot do that preload.js could.** Electron's contextBridge
// puts the API in an isolated world, so the page never holds the underlying
// `ipcRenderer` and cannot name a channel. CEF has no such world: `cefQuery` is
// a global the page can call with any channel it likes. The protection is
// therefore on the other side, not here. The browser process authorises every
// request by browser, frame and origin and answers only channels in its table
// (`bridge.rs`), exactly as `ipcMain.handle` only answered registered ones.
//
// `veldDesktop.browser` is the embedded browser panes (`src/panes`): native child
// browsers above this page. /ide feature-detects it and falls back to an iframe in
// a plain browser tab.
(function (boot) {
  "use strict";

  // Captured now: `cefQuery` is read-only and non-deletable on `window`, but a
  // reference held here also survives anything the page does to the global.
  const cefQuery = window.cefQuery;

  /** `ipcRenderer.invoke`. Resolves with the handler's JSON result. */
  function invoke(channel, payload) {
    return new Promise((resolve, reject) => {
      cefQuery({
        request: JSON.stringify({ channel, payload: payload === undefined ? null : payload }),
        persistent: false,
        onSuccess: (response) => {
          try {
            resolve(response === "" ? undefined : JSON.parse(response));
          } catch (err) {
            reject(err);
          }
        },
        onFailure: (code, message) => reject(new Error(message || `veld bridge error ${code}`)),
      });
    });
  }

  /**
   * `ipcRenderer.sendSync`, for the three reads that must be true in the page's
   * first render: a synchronous XHR to the page's own origin, which the browser
   * process answers from current shell state (`bridge::sync`). `undefined` when
   * anything is off, which every caller treats as "an older shell".
   *
   * An XHR rather than a value injected at creation because a renderer process
   * can be swapped under a page (a crash reload, a cross-site navigation and
   * back), and a value baked in then would replay stale.
   */
  function readSync(name) {
    try {
      const xhr = new XMLHttpRequest();
      xhr.open("GET", new URL(`/__veld_desktop/sync/${name}`, location.href).href, false);
      xhr.send(null);
      return xhr.status === 200 ? JSON.parse(xhr.responseText) : undefined;
    } catch {
      return undefined;
    }
  }

  const listeners = new Map();

  /** Subscribe to a main-to-page channel, returning an unsubscribe. */
  function on(channel, fn) {
    let set = listeners.get(channel);
    if (!set) listeners.set(channel, (set = new Set()));
    set.add(fn);
    return () => set.delete(fn);
  }

  /** `webContents.send`: the browser process's `veld:push` lands here. */
  function push(channel, payloadJson) {
    const set = listeners.get(channel);
    if (!set) return;
    let payload;
    try {
      payload = payloadJson === "" ? undefined : JSON.parse(payloadJson);
    } catch {
      return;
    }
    for (const fn of [...set]) {
      try {
        fn(payload);
      } catch (err) {
        console.error(err);
      }
    }
  }

  /**
   * The layout this window boots with after a detach. Synchronous for the reason
   * preload.js gives: the page prunes every terminal its layouts do not name, so
   * a seed that arrives a tick late reads as "these sessions are orphans".
   */
  function windowSeed() {
    const raw = readSync("seed");
    return typeof raw === "string" && raw !== "" ? raw : null;
  }

  /** Native full screen as the page starts; the traffic-light gutter depends on it. */
  function windowFullScreen() {
    return readSync("fullscreen") === true;
  }

  /** The page zoom factor now; the top bar's traffic-light inset divides by it. */
  function windowZoom() {
    const z = readSync("zoom");
    return typeof z === "number" && Number.isFinite(z) && z > 0 ? z : 1;
  }

  /**
   * The path of a dragged-in `File`, or `null`.
   *
   * CEF does not give a renderer the path of a dropped file. The browser process
   * does see it, at drag-enter, and records the paths of the current drag; this
   * asks for them and accepts one only when it is unambiguous: exactly one path
   * whose basename is the file's name. Two dropped files of one name, or a name
   * the last drag did not contain, answer `null`, and /ide then uploads the bytes
   * as it does in a browser tab, which is the safe direction.
   */
  function pathForFile(file) {
    try {
      const paths = readSync("dragged-paths");
      if (!Array.isArray(paths) || !file || typeof file.name !== "string") return null;
      const want = file.name.normalize("NFC");
      const hits = paths.filter(
        (p) => typeof p === "string" && p.split(/[\\/]/).pop().normalize("NFC") === want,
      );
      return hits.length === 1 ? hits[0] : null;
    } catch {
      return null;
    }
  }

  const windowApi = {
    /** `"main"` (a full /ide) or `"detached"` (a bare dock). */
    kind: boot.kind === "detached" ? "detached" : "main",
    /** Whether the shell reopened this window on a slot it owned before. */
    restored: boot.restored === true,
    seed: windowSeed(),
    fullScreen: windowFullScreen(),
    onFullScreen: (fn) => on("veld:window:fullscreen", fn),
    zoom: windowZoom(),
    onZoom: (fn) => on("veld:window:zoom", fn),
    newWindow: (payload) => invoke("veld:window:new", payload ?? {}),
    showsWorktree: (worktreeId) => invoke("veld:window:shows", { worktreeId }),

    // Retired in Electron too (worktree ownership is the daemon's now); kept as
    // stubs for the older /ide bundles that still call them unguarded.
    claimWorktree: (worktreeId, focusHolder = true) =>
      invoke("veld:window:legacy-claim", { worktreeId, focusHolder }),
    claimedElsewhere: () => invoke("veld:window:legacy-elsewhere"),
    onClaimsChanged: () => () => {},
    holdsWorktrees: () => Promise.resolve(true),
    worktreesGone: () => Promise.resolve(true),
    onYieldWorktree: () => () => {},
    yielded: () => Promise.resolve(true),
    yieldsReady: () => Promise.resolve(true),

    focusSelf: () => invoke("veld:window:focus-self"),
    dragBegin: () => invoke("veld:window:drag-begin"),
    dragEnd: () => invoke("veld:window:drag-end"),
    onDragBegin: (fn) => on("veld:window:drag-begin", fn),
    onDragEnd: (fn) => on("veld:window:drag-end", fn),
    onDragOver: (fn) => on("veld:window:drag-over", fn),
    onDragOut: (fn) => on("veld:window:drag-out", fn),
    onDropHere: (fn) => on("veld:window:drop-here", fn),
    dropsReady: (ready) => invoke("veld:window:drops-ready", { ready }),
    dropApplied: (dropId, accepted) => invoke("veld:window:drop-applied", { dropId, accepted }),
    dropOut: (payload) => invoke("veld:window:drop-out", payload),
    detach: (payload) => invoke("veld:window:detach", payload),
    snapshot: (payload) => invoke("veld:window:snapshot", payload),
    tabs: (payload) => invoke("veld:window:tabs", payload),
    cycleTab: (payload) => invoke("veld:window:cycle-tab", payload),
    onActivateTab: (fn) => on("veld:window:activate-tab", fn),
    setTitle: (title) => invoke("veld:window:set-title", { title }),
    close: () => invoke("veld:window:close"),
    takeAdopted: () => invoke("veld:window:take-adopted"),
    onAdopt: (fn) => on("veld:window:adopt", fn),
  };

  const appApi = {
    onOpenSettings: (fn) => on("veld:app:settings", fn),
    onTabCommand: (fn) => on("veld:app:tab-command", fn),
    notify: (payload) => invoke("veld:app:notify", payload),
    onNotifyClick: (fn) => on("veld:app:notify-click", fn),
    settingsChanged: () => invoke("veld:app:settings-changed"),
    setBadge: (payload) => invoke("veld:app:set-badge", payload),
  };

  const browserApi = {
    reset: () => invoke("veld:browser:reset"),
    create: (viewId, options) => invoke("veld:browser:create", { viewId, ...options }),
    setBounds: (viewId, rect, scale, radius) =>
      invoke("veld:browser:bounds", { viewId, rect, scale, radius }),
    setVisible: (viewId, visible) => invoke("veld:browser:visible", { viewId, visible }),
    navigate: (viewId, url) => invoke("veld:browser:navigate", { viewId, url }),
    command: (viewId, command) => invoke("veld:browser:command", { viewId, command }),
    emulate: (viewId, emulation) => invoke("veld:browser:emulate", { viewId, emulation }),
    setMedia: (viewId, media) => invoke("veld:browser:media", { viewId, media }),
    setBackground: (background) => invoke("veld:browser:background", { background }),
    setZoom: (viewId, zoom) => invoke("veld:browser:zoom", { viewId, zoom }),
    devTools: (viewId, action) => invoke("veld:browser:devtools", { viewId, action }),
    drag: (dragging) => invoke("veld:browser:drag", { dragging }),
    onPointer: (fn) => on("veld:browser:pointer", fn),
    destroy: (viewId) => invoke("veld:browser:destroy", { viewId }),
    clearSession: (profile) => invoke("veld:browser:clear-session", { profile }),
    capture: (viewId) => invoke("veld:browser:capture", { viewId }),
    onState: (fn) => on("veld:browser:state", fn),
    onOpenRequest: (fn) => on("veld:browser:open-request", fn),
    onClosed: (fn) => on("veld:browser:closed", fn),
    onAccelerator: (fn) => on("veld:browser:accelerator", fn),
    onFocused: (fn) => on("veld:browser:focused", fn),
    find: (viewId, action, text) => invoke("veld:browser:find", { viewId, action, text }),
    onFindResult: (fn) => on("veld:browser:find-result", fn),
    setPolicy: (rules, trustedOrigins) => invoke("veld:browser:policy", { rules, trustedOrigins }),
    onPermissionRequest: (fn) => on("veld:browser:permission-request", fn),
    answerPermission: (requestId, verdict) =>
      invoke("veld:browser:permission-reply", { requestId, verdict }),
    abandonPermission: (requestId) => invoke("veld:browser:permission-abandon", { requestId }),
    onPermissions: (fn) => on("veld:browser:permissions", fn),
    permissions: (viewId) => invoke("veld:browser:permissions", { viewId }),
    setPermission: (viewId, origin, permission, verdict) =>
      invoke("veld:browser:set-permission", { viewId, origin, permission, verdict }),
  };

  Object.freeze(windowApi);
  Object.freeze(appApi);
  Object.freeze(browserApi);

  // Non-writable and non-configurable, as contextBridge's export is: the page
  // reads the bridge, it does not get to swap it.
  Object.defineProperty(window, "veldDesktop", {
    value: Object.freeze({
      shell: "native",
      version: boot.version,
      pathForFile,
      layoutSlot: boot.slot ?? null,
      window: windowApi,
      app: appApi,
      browser: browserApi,
    }),
    enumerable: true,
    writable: false,
    configurable: false,
  });

  return push;
})
