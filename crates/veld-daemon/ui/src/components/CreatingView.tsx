/**
 * What a worktree still being created shows when its row is opened.
 *
 * **A row being created opens like any other row.** It used to be a spinner
 * nobody could click, which left the person with a row that ignored them and
 * no way to tell a fetch from a slow hook from a hang. Opened, it says what the
 * create is doing — the steps the daemon reports (`api.createProgress`), how
 * long it has been at it — and what happens when it is done: which agent
 * starts, on which prompt and files. The window then hands this view over to
 * the worktree itself (`runCreate` in `App`).
 */
import { Loader } from "@mantine/core";
import { type ReactNode, useEffect, useRef, useState } from "react";

import { api, type CreatePhase } from "../api";
import {
  type CreatingWorktree,
  elapsedLabel,
  laterPhase,
  STEP_LABEL,
  stepState,
  stepsShown,
} from "../ide/creatingWorktrees";

/** How often the daemon is asked where the create has got to. */
const POLL_MS = 700;

export function CreatingView(props: {
  entry: CreatingWorktree;
  /** The row's marker, as the rail draws it. */
  mark: ReactNode;
}) {
  const { entry } = props;
  // The furthest phase reported so far. A `null` answer after a phase means the
  // create has answered and the view is about to be replaced: it keeps the last
  // step shown rather than falling back to "Checking".
  const [phase, setPhase] = useState<CreatePhase | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const self = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let live = true;
    const poll = async () => {
      try {
        const p = await api.createProgress(entry.progressKey);
        const reported = p.phase;
        if (live && reported !== null) setPhase((cur) => laterPhase(cur, reported));
      } catch {
        // The next tick asks again; the step list stays where it was.
      }
    };
    void poll();
    const id = window.setInterval(() => void poll(), POLL_MS);
    return () => {
      live = false;
      window.clearInterval(id);
    };
  }, [entry.progressKey]);

  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, []);

  // **Focus comes here when it opens**, so keys typed next land on this view
  // and not on a terminal that is no longer on screen.
  useEffect(() => {
    self.current?.focus({ preventScroll: true });
  }, []);

  const steps = stepsShown(entry.steps, phase);
  return (
    <div
      ref={self}
      className="creating-view"
      tabIndex={-1}
      aria-busy="true"
      aria-label={`${entry.label} — being created`}
    >
      <div className="creating-card">
        <header className="creating-head">
          <span className="wt-mark">{props.mark}</span>
          <span className="creating-title">{entry.label}</span>
          <span className="creating-elapsed">
            Being created · {elapsedLabel(now - entry.startedAt)}
          </span>
        </header>
        <p className="creating-sub">
          <code>{entry.branch}</code>
          {entry.origin && ` ${entry.origin}`}
        </p>
        <ol className="creating-steps" aria-live="polite">
          {steps.map((step) => {
            const state = stepState(step, phase);
            return (
              <li key={step} className={`creating-step ${state}`}>
                <span className="creating-step-glyph" aria-hidden={true}>
                  {state === "active" ? <Loader size={12} /> : null}
                </span>
                <span>{STEP_LABEL[step]}</span>
                {state === "done" && <span className="visually-hidden"> — done</span>}
              </li>
            );
          })}
        </ol>
        {entry.agentLabel !== null && (
          <section className="creating-next">
            <p>
              Then <strong>{entry.agentLabel}</strong> starts on your prompt
              {entry.attachmentNames.length > 0
                ? ` and ${entry.attachmentNames.length} file${entry.attachmentNames.length === 1 ? "" : "s"}`
                : ""}
              :
            </p>
            <blockquote className="creating-prompt">{entry.prompt}</blockquote>
            {entry.attachmentNames.length > 0 && (
              <ul className="creating-files">
                {entry.attachmentNames.map((name, i) => (
                  // Two files may share a name; the index keeps the keys apart.
                  // biome-ignore lint/suspicious/noArrayIndexKey: a fixed list
                  <li key={`${i}:${name}`}>{name}</li>
                ))}
              </ul>
            )}
          </section>
        )}
        <p className="creating-note">
          It opens here as soon as it is ready. You can work in another worktree
          meanwhile — a notice will say when it is done.
        </p>
      </div>
    </div>
  );
}
