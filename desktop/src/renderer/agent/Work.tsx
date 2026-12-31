// What the agent did between its words: thoughts and tool calls, one line each, unfolding to what they printed.
// A thought shows its last lines while it is thought, then folds to what it was about.
// A long run folds to the steps that matter (pictures, findings, failures, whatever still runs) and its last ones.

import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { Icon } from "../icons";
import { Markdown } from "../lib/markdown";
import { createStore, useKeyed, useStore } from "../lib/store";
import { duration, useNow } from "../lib/time";
import { dialogs, items, type FileDiff, type Img, type Item, type ThinkingItem, type ToolItem } from "./session";
import { describe, gist, type Fact, type ToolView } from "./tools";

/** The picture shown large over the window. */
export const lightbox = createStore<{ image: Img; alt: string } | null>(null);

const src = (image: Img): string => `data:${image.mimeType};base64,${image.data}`;

const FACT_ICON = { ok: "circle-check", look: "eye", warn: "triangle-alert", stop: "circle-x", note: "info" } as const;

function Facts({ facts }: { facts: Fact[] }) {
  return (
    <ul className="facts-list">
      {facts.map((f, i) => (
        <li key={i} className={`fact ${f.level}`}>
          <Icon name={FACT_ICON[f.level]} />
          <span>{f.text}</span>
        </li>
      ))}
    </ul>
  );
}

function Diff({ files }: { files: FileDiff[] }) {
  return (
    <div className="diff">
      {files.map((file, i) => (
        <div key={i}>
          {files.length > 1 && <div className="diff-path">{file.path}</div>}
          <pre>
            {file.diff.split("\n").map((line, n) => (
              <span key={n} className={line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : undefined}>
                {line}
                {"\n"}
              </span>
            ))}
          </pre>
        </div>
      ))}
    </div>
  );
}

/** omp ends a shell's output with how long it took; the row already says so. */
function clean(output: string): string {
  return output.replace(/\n*\[took [\d.]+m?s\]\s*$/, "").trimEnd();
}

function tail(output: string, lines: number): string {
  const all = clean(output).split("\n");
  return all.slice(-lines).join("\n");
}

interface RowProps {
  item: ToolItem;
  view: ToolView;
  /** A question about this call waits in the dock. */
  asking: boolean;
}

function Row({ item, view, asking }: RowProps) {
  const [open, setOpen] = useState(false);
  const now = useNow(item.status === "running");
  const failed = item.status === "error";
  const output = clean(item.output);
  const body = view.body === "diff" ? item.diffs.length > 0 : view.body === "output" && output.length > 0;
  const time = item.status === "running" ? now - item.startedAt : item.ms;
  // What went wrong is said without asking for it; a running shell shows its last lines.
  const plainly = failed && output && !view.facts.length ? tail(output, 8) : item.status === "running" && item.name === "bash" && output ? tail(output, 5) : "";

  return (
    <div className={`step ${item.status} tone-${view.tone}`}>
      <button type="button" className="step-head" aria-expanded={body ? open : undefined} disabled={!body} onClick={() => setOpen(!open)}>
        <span className="step-ic">
          <Icon name={view.icon} />
        </span>
        <span className="step-title">{view.title}</span>
        {view.subject && <span className={view.mono ? "step-subject mono" : "step-subject"}>{view.subject}</span>}
        <span className="grow" />
        {asking && <span className="step-ask">Needs your OK</span>}
        {view.outcome && <span className="step-outcome">{view.outcome}</span>}
        {time !== null && time >= 1000 && <span className="step-time">{duration(time)}</span>}
        {body && <Icon name="chevron-right" className={open ? "chev open" : "chev"} />}
      </button>
      {view.pictures.length > 0 && (
        <div className="shots">
          {view.pictures.map((image, i) => (
            <button type="button" key={i} className="shot" aria-label={`${view.title}, larger`} onClick={() => lightbox.set({ image, alt: view.title })}>
              <img src={src(image)} alt={view.title} />
            </button>
          ))}
        </div>
      )}
      {view.facts.length > 0 && <Facts facts={view.facts} />}
      {!open && plainly && <pre className={failed ? "step-out plain error" : "step-out plain"}>{plainly}</pre>}
      {open && view.body === "diff" && <Diff files={item.diffs} />}
      {open && view.body === "output" && (
        <pre className="step-out" tabIndex={0}>
          {item.name === "bash" && typeof item.args.command === "string" && item.args.command.includes("\n") ? `$ ${item.args.command}\n\n` : ""}
          {output}
        </pre>
      )}
    </div>
  );
}

const Step = memo(function Step({ item, asking }: { item: ToolItem; asking: boolean }) {
  return (
    <>
      {describe(item).map((view, i) => (
        <Row key={i} item={item} view={view} asking={asking} />
      ))}
    </>
  );
});

/** How long the fold of a finished thought's last lines takes, as agent.css has it. */
const FOLD_MS = 200;

interface TailProps {
  text: string;
  /** The thought is over: the lines fold away. */
  closing: boolean;
}

/** The newest lines of a thought as they come, in a height that stops growing after a few. */
function Tail({ text, closing }: TailProps) {
  const box = useRef<HTMLDivElement>(null);
  const [over, setOver] = useState(false);
  // Older lines leave through the top; they fade out there only once there are some.
  // Measured against the bound and not the box, which is lower while it unfolds.
  useLayoutEffect(() => {
    const el = box.current;
    if (el) setOver(el.scrollHeight > parseFloat(getComputedStyle(el).maxHeight) + 1);
  }, [text]);
  return (
    <div className={closing ? "thought-live closing" : "thought-live"} aria-hidden={closing}>
      <div className={over ? "thought-tail over" : "thought-tail"} ref={box}>
        <Markdown text={text} />
      </div>
    </div>
  );
}

/**
 * Thoughts with nothing between them, as one line: a model that thinks in several short blocks is not a wall of rows.
 * While the last of them is thought, their newest lines show without a click.
 */
const Thoughts = memo(
  function Thoughts({ items: all }: { items: readonly ThinkingItem[] }) {
    const live = all.find((it) => it.streaming);
    const [open, setOpen] = useState(false);
    const now = useNow(live !== undefined);
    // The last lines stay for the moment in which they fold, so that what follows does not jump up.
    const thinking = live !== undefined;
    const [tail, setTail] = useState(thinking);
    useEffect(() => {
      if (thinking) return setTail(true);
      const timer = setTimeout(() => setTail(false), FOLD_MS + 50);
      return () => clearTimeout(timer);
    }, [thinking]);

    const said = useMemo(() => all.filter((it) => it.text.trim()), [all]);
    const text = useMemo(() => said.map((it) => it.text.trim()).join("\n\n"), [said]);
    const about = useMemo(() => gist(text), [text]);
    const ms = all.reduce((sum, it) => sum + (it.streaming ? Math.max(0, now - it.startedAt) : (it.ms ?? 0)), 0);
    const time = ms >= 1000 ? duration(ms) : "";
    const body = said.length > 0;

    return (
      <div className={live ? "step thought running" : "step thought"}>
        <button type="button" className="step-head" aria-expanded={body ? open : undefined} disabled={!body} onClick={() => setOpen(!open)}>
          <span className="step-ic">
            <Icon name="brain" />
          </span>
          {live ? (
            <span className="step-title">Thinking</span>
          ) : about ? (
            <span className="step-title">
              <span className="sr">Thought: </span>
              {about}
            </span>
          ) : (
            <span className="step-title">{time ? `Thought for ${time}` : "Thought"}</span>
          )}
          <span className="grow" />
          {time && (live || about) && <span className="step-time">{time}</span>}
          {body && <Icon name="chevron-right" className={open ? "chev open" : "chev"} />}
        </button>
        {open ? (
          <div className="thought-text">
            {said.map((it) => (
              <Markdown key={it.id} text={it.text} />
            ))}
          </div>
        ) : (
          tail && text && <Tail text={text} closing={!live} />
        )}
      </div>
    );
  },
  (a, b) => a.items.length === b.items.length && a.items.every((it, i) => it === b.items[i]),
);

/** Several items at once, as one value that changes when any of them does. */
function useItems(ids: readonly string[]): readonly (Item | undefined)[] {
  const last = useRef<readonly (Item | undefined)[]>([]);
  const subscribe = useCallback(
    (fn: () => void) => {
      const offs = ids.map((id) => items.subscribe(id, fn));
      return () => offs.forEach((off) => off());
    },
    [ids],
  );
  const get = useCallback(() => {
    const next = ids.map(items.get);
    if (next.length !== last.current.length || next.some((it, i) => it !== last.current[i])) last.current = next;
    return last.current;
  }, [ids]);
  return useSyncExternalStore(subscribe, get);
}

/** A row of a run: a tool call, or the thoughts that follow each other with nothing between. */
type Line = ToolItem | ThinkingItem[];

/** Steps a folded run still shows: what the user would miss. */
function matters(line: Line): boolean {
  if (Array.isArray(line)) return line.some((it) => it.streaming);
  if (line.status !== "done") return true;
  return describe(line).some((v) => v.pictures.length > 0 || v.facts.length > 0 || v.outcome !== "" || v.tone === "warn" || v.tone === "error");
}

const FOLD_OVER = 5;
const KEEP_LAST = 2;

export const Work = memo(
  function Work({ ids }: { ids: readonly string[] }) {
    const all: Line[] = [];
    for (const it of useItems(ids)) {
      const last = all[all.length - 1];
      if (it?.kind === "tool") all.push(it);
      else if (it?.kind === "thinking") Array.isArray(last) ? last.push(it) : all.push([it]);
    }
    const asked = useStore(dialogs);
    const [open, setOpen] = useState(false);
    const folds = all.length > FOLD_OVER;
    const rows = folds && !open ? all.filter((line, i) => i >= all.length - KEEP_LAST || matters(line)) : all;
    const hidden = all.length - rows.length;
    const tools = all.filter((line) => !Array.isArray(line)).length;

    return (
      <div className="work-run">
        {folds && (
          <button type="button" className="work-head" aria-expanded={open} onClick={() => setOpen(!open)}>
            <Icon name="chevron-right" className={open ? "chev open" : "chev"} />
            <span>{open ? `${tools} steps` : hidden ? `${hidden} more ${hidden === 1 ? "step" : "steps"}` : `${tools} steps`}</span>
          </button>
        )}
        {rows.map((row) =>
          Array.isArray(row) ? <Thoughts key={row[0]!.id} items={row} /> : <Step key={row.id} item={row} asking={asked.some((d) => d.method === "select" && d.toolItem === row.id)} />,
        )}
      </div>
    );
  },
  (a, b) => a.ids.length === b.ids.length && a.ids.every((id, i) => id === b.ids[i]),
);

export function Picture({ id }: { id: string }) {
  const item = useKeyed(items, id);
  if (item?.kind !== "picture") return null;
  return (
    <div className="shots">
      {item.images.map((image, i) => (
        <button type="button" key={i} className="shot" aria-label="Picture, larger" onClick={() => lightbox.set({ image, alt: "Picture from the agent" })}>
          <img src={src(image)} alt="Picture from the agent" />
        </button>
      ))}
    </div>
  );
}

export function Lightbox() {
  const shown = useStore(lightbox);
  if (!shown) return null;
  return (
    <div
      className="lightbox"
      role="dialog"
      aria-modal="true"
      aria-label={shown.alt}
      tabIndex={-1}
      ref={(el) => el?.focus()}
      onClick={() => lightbox.set(null)}
      onKeyDown={(e) => e.key === "Escape" && lightbox.set(null)}
    >
      <img src={src(shown.image)} alt={shown.alt} />
      <button type="button" className="key" aria-label="Close" data-tip="Close" data-keys="Esc">
        <Icon name="x" />
      </button>
    </div>
  );
}
