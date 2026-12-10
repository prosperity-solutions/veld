/**
 * The New worktree dialog flying into the rail row that takes its place.
 *
 * **Why it moves at all.** Create closes the dialog on the click and puts a row
 * in the rail (`creatingWorktrees.ts`). Done as a cut, the two read as unrelated
 * events — a dialog vanishing, a row appearing somewhere else — and the eye has
 * to go looking for where the work went. A short flight from one to the other
 * says it: *this* is that, and it lives *there* now.
 *
 * Two halves, because the two ends exist at different moments:
 *
 * - [`takeOff`] runs on the click, while the dialog is still on screen. It
 *   measures the dialog, lays a copy of it over it (a "ghost", inert and hidden
 *   from assistive tech), and hides the real one, which Mantine then closes on
 *   its own schedule.
 * - [`land`] runs when the row mounts — the same commit, normally — and flies
 *   the ghost onto it: box to the row's box, the dialog's contents shrinking and
 *   fading on the way, then a brief ring on the row where it landed.
 *
 * A row that never mounts (its section is folded) gets no flight: the ghost
 * fades where it is instead ([`FIZZLE_AFTER_MS`]).
 *
 * **Reduced motion still gets the connection, without the travel.** Skipping
 * the transition there would bring back the very cut this exists to remove.
 * Instead the ghost dissolves where it is while the row it would have flown to
 * lights up — the substitute for zooms and slides that macOS itself uses under
 * Reduce Motion.
 *
 * DOM-only and best-effort: no element, no `animate`, no flight — the create is
 * the same either way.
 */

/** How long the flight takes. Long enough to follow, short enough to not wait on. */
const FLIGHT_MS = 340;
/** Decelerating: it leaves the dialog quickly and settles into the row. */
const FLIGHT_EASING = "cubic-bezier(0.2, 0, 0, 1)";
/** A take-off with no landing by then fades where it is. */
const FIZZLE_AFTER_MS = 160;

interface Flight {
  ghost: HTMLElement;
  content: HTMLElement;
  from: DOMRect;
  fizzle: number;
  /** Reduced motion, read at take-off: dissolve and light the row, no travel. */
  still: boolean;
}

const flights = new Map<string, Flight>();

function reducedMotion(): boolean {
  return (
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

/**
 * Lift the open dialog off the screen into a ghost that [`land`] can fly, under
 * `key` — the create's own key, which the row it lands on carries too.
 */
export function takeOff(key: string): void {
  if (typeof document === "undefined") return;
  // The last one: modals portal in the order they opened, so with one stacked
  // over another the dialog being sent is the topmost.
  const all = document.querySelectorAll<HTMLElement>(".mantine-Modal-content");
  const modal = all[all.length - 1];
  if (!modal || typeof modal.animate !== "function") return;
  const from = modal.getBoundingClientRect();
  if (from.width === 0 || from.height === 0) return;
  const style = getComputedStyle(modal);

  const ghost = document.createElement("div");
  ghost.className = "flight-ghost";
  // Matched by `panes/overlayGuard.ts`, so a native browser pane cannot paint
  // over the flight; inert and hidden, so nothing can focus or read the copy.
  ghost.setAttribute("data-veld-overlay", "");
  ghost.setAttribute("aria-hidden", "true");
  ghost.inert = true;
  Object.assign(ghost.style, {
    left: `${from.left}px`,
    top: `${from.top}px`,
    width: `${from.width}px`,
    height: `${from.height}px`,
    borderRadius: style.borderRadius,
    background: style.backgroundColor,
  });

  const content = modal.cloneNode(true) as HTMLElement;
  // A copy of a dialog is not a dialog: no role, no ids (the real one's
  // inputs are still in the document for the length of Mantine's exit), and
  // none of Mantine's positioning, which the ghost does instead.
  for (const el of [content, ...Array.from(content.querySelectorAll<HTMLElement>("*"))]) {
    el.removeAttribute("id");
    el.removeAttribute("role");
    el.removeAttribute("aria-modal");
  }
  content.className = "flight-ghost-content";
  content.removeAttribute("style");
  Object.assign(content.style, { width: `${from.width}px`, height: `${from.height}px` });
  ghost.append(content);
  document.body.append(ghost);
  // The ghost stands in for it from this frame on; Mantine unmounts it later.
  modal.style.visibility = "hidden";

  flights.set(key, {
    ghost,
    content,
    from,
    fizzle: window.setTimeout(() => fizzle(key), FIZZLE_AFTER_MS),
    still: reducedMotion(),
  });
}

/** Fly the ghost lifted under `key` onto `row`. A no-op without one. */
export function land(key: string, row: HTMLElement): void {
  const flight = flights.get(key);
  if (!flight) return;
  flights.delete(key);
  window.clearTimeout(flight.fizzle);
  const { ghost, content, from, still } = flight;
  row.scrollIntoView?.({ block: "nearest" });
  const to = row.getBoundingClientRect();
  if (to.width === 0 || to.height === 0) {
    fadeOut(ghost, still);
    return;
  }
  if (still) {
    fadeOut(ghost, true);
    glow(row, true);
    return;
  }
  const rowRadius = getComputedStyle(row).borderRadius || "6px";
  const box = ghost.animate(
    [
      {
        left: `${from.left}px`,
        top: `${from.top}px`,
        width: `${from.width}px`,
        height: `${from.height}px`,
        opacity: 1,
      },
      { opacity: 1, offset: 0.7 },
      {
        left: `${to.left}px`,
        top: `${to.top}px`,
        width: `${to.width}px`,
        height: `${to.height}px`,
        borderRadius: rowRadius,
        opacity: 0,
      },
    ],
    { duration: FLIGHT_MS, easing: FLIGHT_EASING, fill: "forwards" },
  );
  // The contents shrink with the box, scaled to its width so the text keeps
  // its proportions, and are gone before it arrives: what lands is a row.
  content.animate(
    [
      { transform: "scale(1)", opacity: 1 },
      { opacity: 0, offset: 0.45 },
      { transform: `scale(${to.width / from.width})`, opacity: 0 },
    ],
    { duration: FLIGHT_MS, easing: FLIGHT_EASING, fill: "forwards" },
  );
  box.onfinish = () => {
    ghost.remove();
    glow(row, false);
  };
  box.oncancel = () => ghost.remove();
}

function fizzle(key: string): void {
  const flight = flights.get(key);
  if (!flight) return;
  flights.delete(key);
  fadeOut(flight.ghost, flight.still);
}

/**
 * Light up the row the dialog became. After a flight it is a brief ring where
 * the ghost touched down; with no flight to follow (reduced motion) it is the
 * whole link between the two, so it is longer and fills the row as well.
 */
function glow(row: HTMLElement, still: boolean): void {
  const tint = "color-mix(in srgb, var(--live) 22%, transparent)";
  row.animate?.(
    still
      ? [
          { boxShadow: "inset 0 0 0 1px transparent", background: "transparent" },
          { boxShadow: "inset 0 0 0 1px var(--live)", background: tint, offset: 0.2 },
          { boxShadow: "inset 0 0 0 1px transparent", background: "transparent" },
        ]
      : [
          { boxShadow: "inset 0 0 0 1px var(--live)" },
          { boxShadow: "inset 0 0 0 1px transparent" },
        ],
    { duration: still ? 900 : 600, easing: "ease-out" },
  );
}

function fadeOut(ghost: HTMLElement, still: boolean): void {
  const fade = ghost.animate(
    still
      ? [{ opacity: 1 }, { opacity: 0 }]
      : [
          { opacity: 1, transform: "scale(1)" },
          { opacity: 0, transform: "scale(0.96)" },
        ],
    { duration: still ? 200 : 160, easing: "ease-in", fill: "forwards" },
  );
  fade.onfinish = () => ghost.remove();
  fade.oncancel = () => ghost.remove();
}
