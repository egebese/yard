// What stands between the conversation and the composer while the agent works: what is being waited for and for how long,
// its plan, its helpers, and the messages that wait for it.

import { useEffect, useRef, useState } from "react";
import { Icon } from "../icons";
import { useStore } from "../lib/store";
import { duration, useNow } from "../lib/time";
import { cancelSubagent, dialogs, dismissToast, items, promoteQueued, queue, removeQueued, run, subagents, toasts, todos, widgets, type Dialog, type Run, type Todo } from "./session";
import { describe } from "./tools";

interface Wait {
  /** Two waits with one key are the same wait, whatever else changed. */
  key: string;
  label: string;
  /** What the label is about, quieter beside it: the command a shell runs. */
  subject: string;
  mono: boolean;
  /** When it began; 0 when nobody counted. */
  since: number;
  /** For the user to act on, or out of the ordinary: shown at once and said to a screen reader. */
  aloud: boolean;
}

const PHASE = { sending: "Sending", model: "Waiting for the model", thinking: "Thinking", writing: "Writing", calling: "Preparing the next step" } as const;

/** What the run waits for, from what omp last said and nothing else. The user comes first: nothing moves until they answer. */
function waitingFor(r: Run, asked: readonly Dialog[]): Wait {
  const ask = asked[0];
  if (ask) {
    const ok = ask.method === "confirm" || (ask.method === "select" && ask.approval);
    return { key: `ask:${ask.id}`, label: ok ? "Waiting for your OK" : "Waiting for your answer", subject: "", mono: false, since: 0, aloud: true };
  }
  if (r.note) return { key: `note:${r.note}`, label: r.note, subject: "", mono: false, since: r.phaseSince, aloud: true };
  if (r.phase !== "tool") return { key: r.phase, label: PHASE[r.phase], subject: "", mono: false, since: r.phaseSince, aloud: false };
  const running = r.tools.flatMap((id) => {
    const item = items.get(id);
    return item?.kind === "tool" ? [item] : [];
  });
  const views = running.flatMap(describe);
  const first = views[0];
  if (!first) return { key: "tool", label: "Working", subject: "", mono: false, since: r.phaseSince, aloud: false };
  const more = views.length > 1 ? `and ${views.length - 1} more` : "";
  return { key: `tool:${r.tools.join()}`, label: first.title, subject: [first.subject, more].filter(Boolean).join(" "), mono: first.mono && !more, since: running[0]!.startedAt, aloud: false };
}

const CALM_MS = 300;
const CALM_AT_MOST_MS = 1200;

/**
 * The wait the line shows. One that lasts under 300 ms never shows, so states that follow each other fast
 * (a thought ends, a call is written, the tool starts) are one change of the line and not three.
 */
function useCalm(next: Wait | null): Wait | null {
  const [shown, setShown] = useState(next);
  const latest = useRef(next);
  latest.current = next;
  /** Since when the line is behind what is true. */
  const behind = useRef(0);
  // Starting, ending and whatever is said aloud do not wait; the same wait with newer words (a tool whose arguments came) shows as it is now.
  const atOnce = !next || !shown || next.aloud || next.key === shown.key;
  const key = next?.key;
  useEffect(() => {
    if (atOnce) {
      behind.current = 0;
      return setShown(latest.current);
    }
    behind.current ||= Date.now();
    // Changes that never settle must not leave an old line standing either.
    const timer = setTimeout(() => setShown(latest.current), Math.max(0, Math.min(CALM_MS, behind.current + CALM_AT_MOST_MS - Date.now())));
    return () => clearTimeout(timer);
  }, [atOnce, key]);
  return atOnce ? next : shown;
}

function Working() {
  const r = useStore(run);
  const asked = useStore(dialogs);
  const now = useNow(r.busy);
  const wait = useCalm(r.busy ? waitingFor(r, asked) : null);
  if (!r.busy || !wait) return null;
  const spent = wait.since ? now - wait.since : 0;
  const all = now - r.since;
  return (
    <div className={wait.key.startsWith("ask:") ? "working asks" : "working"}>
      <span className="pulse" />
      <span className="working-what">
        {wait.label}
        {wait.subject && <span className={wait.mono ? "working-subject mono" : "working-subject"}> {wait.subject}</span>}
      </span>
      {spent >= 1000 && <span className="working-time">{duration(spent)}</span>}
      <span className="grow" />
      {/* The whole turn, once it is more than this one wait. */}
      {all - spent >= 1000 && <span className="working-all">{duration(all)} in all</span>}
      {/* A screen reader hears what needs the user or is out of the ordinary, never the seconds or every step. */}
      <span className="sr" role="status">
        {wait.aloud ? wait.label : ""}
      </span>
    </div>
  );
}

const TODO_ICON = { pending: "circle", in_progress: "circle-dashed", completed: "circle-check", abandoned: "circle-x" } as const;

function Plan() {
  const phases = useStore(todos);
  const [open, setOpen] = useState(false);
  const tasks = phases.flatMap((p) => p.tasks);
  if (!tasks.length) return null;
  const done = tasks.filter((t) => t.status === "completed" || t.status === "abandoned").length;
  const current: Todo | undefined = tasks.find((t) => t.status === "in_progress") ?? tasks.find((t) => t.status === "pending");
  if (done === tasks.length && !open) return null;
  return (
    <div className="plan">
      <button type="button" className="plan-head" aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name="list-todo" />
        <span className="plan-now">{current?.content ?? "Plan done"}</span>
        <span className="count">
          {done} of {tasks.length}
        </span>
        <Icon name="chevron-right" className={open ? "chev open" : "chev"} />
      </button>
      {open &&
        phases.map((phase, i) => (
          <div key={i}>
            {phases.length > 1 && <div className="menu-title">{phase.name}</div>}
            <ul className="plan-list">
              {phase.tasks.map((t, n) => (
                <li key={n} className={t.status}>
                  <Icon name={TODO_ICON[t.status]} />
                  <span>{t.content}</span>
                </li>
              ))}
            </ul>
          </div>
        ))}
    </div>
  );
}

function Helpers() {
  const all = useStore(subagents);
  const live = all.filter((s) => s.status === "running");
  if (!live.length) return null;
  return (
    <ul className="helpers" aria-label="Helpers at work">
      {live.map((s) => (
        <li key={s.id}>
          <Icon name="bot" />
          <span className="helper-name">{s.id}</span>
          <span className="helper-what">{s.doing || s.what}</span>
          <span className="step-time">{duration(s.ms)}</span>
          <button type="button" className="key" aria-label={`Stop ${s.id}`} data-tip="Stop this helper" onClick={() => void cancelSubagent(s.id)}>
            <Icon name="x" />
          </button>
        </li>
      ))}
    </ul>
  );
}

function Queued() {
  const q = useStore(queue);
  if (!q.steering.length && !q.followUp.length) return null;
  return (
    <ul className="queued" aria-label="Messages waiting for the agent">
      {q.steering.map((text, i) => (
        <li key={`s${i}`}>
          <span className="queued-when">{i < q.live ? "Being read" : "Next"}</span>
          <span className="queued-text" title={text}>{text}</span>
          {i >= q.live && (
            <button type="button" className="key" aria-label="Take the message back" data-tip="Take back" onClick={() => void removeQueued(text, "steering")}>
              <Icon name="x" />
            </button>
          )}
        </li>
      ))}
      {q.followUp.map((text, i) => (
        <li key={`f${i}`}>
          <span className="queued-when">After this</span>
          <span className="queued-text" title={text}>{text}</span>
          <button type="button" className="key" aria-label="Send it now" data-tip="Send now" onClick={() => void promoteQueued(text)}>
            <Icon name="arrow-up" />
          </button>
          <button type="button" className="key" aria-label="Take the message back" data-tip="Take back" onClick={() => void removeQueued(text, "followUp")}>
            <Icon name="x" />
          </button>
        </li>
      ))}
    </ul>
  );
}

function Notes() {
  const all = useStore(toasts);
  const lines = useStore(widgets);
  return (
    <>
      {lines.length > 0 && <pre className="widget">{lines.join("\n")}</pre>}
      {all.map((t) => (
        <div key={t.id} className={`toast ${t.level}`} role={t.level === "error" ? "alert" : "status"}>
          <Icon name={t.level === "error" ? "circle-alert" : t.level === "warning" ? "triangle-alert" : "info"} />
          <span>{t.text}</span>
          <button type="button" className="key" aria-label="Dismiss" onClick={() => dismissToast(t.id)}>
            <Icon name="x" />
          </button>
        </div>
      ))}
    </>
  );
}

export function Tray() {
  return (
    <div className="tray">
      <Notes />
      <Plan />
      <Helpers />
      <Queued />
      <Working />
    </div>
  );
}
