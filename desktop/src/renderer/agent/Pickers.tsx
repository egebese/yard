import { useCallback, useEffect, useRef, useState } from "react";
import { Icon } from "../icons";
import { useStore } from "../lib/store";
import { ago } from "../lib/time";
import { Pop } from "../lib/ui";
import { chats, errorText, models, newChat, openChat, session, setModel, setThinking, type ModelRow } from "./session";

function ModelList({ onPick }: { onPick(): void }) {
  const [query, setQuery] = useState("");
  const [rows, setRows] = useState<ModelRow[] | null>(null);
  const [problem, setProblem] = useState("");

  // omp ranks the models as its own picker does; every keystroke asks again, and a late answer for an older query is dropped.
  useEffect(() => {
    let current = true;
    models(query).then(
      (found) => current && setRows(found),
      (e: unknown) => current && setProblem(errorText(e)),
    );
    return () => {
      current = false;
    };
  }, [query]);

  const pick = (row: ModelRow): void => {
    void setModel(row.provider, row.id);
    onPick();
  };

  return (
    <>
      <div className="menu-form">
        <input className="text" data-first placeholder="Find a model" aria-label="Find a model" value={query} onChange={(e) => setQuery(e.target.value)} onKeyDown={(e) => e.key === "Enter" && rows?.[0] && pick(rows[0])} />
      </div>
      <div className="menu-list models" role="listbox" aria-label="Models">
        {problem && <div className="menu-note">{problem}</div>}
        {!problem && rows === null && <div className="menu-note">Looking…</div>}
        {rows?.length === 0 && <div className="menu-note">No model is called that.</div>}
        {rows?.map((row, i) => (
          <div key={`${row.provider}/${row.id}`}>
            {!query && i > 0 && rows[i - 1]!.recent && !row.recent && <div className="menu-sep" />}
            <button type="button" className="mi" role="option" aria-selected={row.current} aria-checked={row.current} onClick={() => pick(row)}>
              <span className="mi-ic">{row.current && <Icon name="check" />}</span>
              <span className="mi-label">{row.name}</span>
              <span className="mi-hint">{row.provider}</span>
            </button>
          </div>
        ))}
      </div>
    </>
  );
}

export function ModelChip() {
  const s = useStore(session);
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setOpen(false), []);
  return (
    <>
      <button type="button" ref={anchor} className="chip-key model" aria-haspopup="dialog" aria-expanded={open} data-tip="Model" onClick={() => setOpen(!open)}>
        <span className="chip-text">{s.model?.name ?? "No model"}</span>
        <Icon name="chevron-down" />
      </button>
      {open && (
        <Pop anchor={anchor} label="Choose a model" className="model-pop" onClose={close}>
          <ModelList onPick={close} />
        </Pop>
      )}
    </>
  );
}

const LEVELS: Record<string, string> = { off: "Off", auto: "Auto", minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra high", max: "Max", persistent: "Keeps thinking" };

export function ThinkingChip() {
  const s = useStore(session);
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setOpen(false), []);
  if (s.thinkingLevels.length < 2) return null;
  return (
    <>
      <button type="button" ref={anchor} className="chip-key" aria-haspopup="dialog" aria-expanded={open} data-tip="How hard it thinks" onClick={() => setOpen(!open)}>
        <Icon name="brain" />
        <span className="chip-text">{LEVELS[s.thinking] ?? s.thinking}</span>
      </button>
      {open && (
        <Pop anchor={anchor} label="How hard it thinks" onClose={close}>
          <div className="menu-title">Thinking</div>
          {s.thinkingLevels.map((level) => (
            <button
              type="button"
              key={level}
              className="mi"
              role="menuitemradio"
              aria-checked={level === s.thinking}
              onClick={() => {
                void setThinking(level);
                close();
              }}
            >
              <span className="mi-ic">{level === s.thinking && <Icon name="check" />}</span>
              <span className="mi-label">{LEVELS[level] ?? level}</span>
            </button>
          ))}
        </Pop>
      )}
    </>
  );
}

function tokens(n: number): string {
  return n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1)}M` : n >= 1000 ? `${Math.round(n / 1000)}K` : String(n);
}

/** How full the model's memory of the conversation is. omp makes room by itself; near the end this says so. */
export function ContextMeter() {
  const c = useStore(session).context;
  if (!c) return null;
  const percent = Math.min(100, Math.round(c.percent));
  return (
    <span className={percent >= 80 ? "meter high" : "meter"} role="img" aria-label={`Conversation memory ${percent}% full`} data-tip={`${tokens(c.tokens)} of ${tokens(c.window)} tokens of memory used`}>
      <svg viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7" />
        <circle cx="10" cy="10" r="7" pathLength="100" strokeDasharray={`${percent} 100`} />
      </svg>
      <span>{percent}%</span>
    </span>
  );
}

export function ChatsButton() {
  const all = useStore(chats);
  const current = useStore(session).id;
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setOpen(false), []);
  return (
    <>
      <button type="button" ref={anchor} className="key" aria-label="Earlier chats" aria-haspopup="dialog" aria-expanded={open} data-tip="Earlier chats" onClick={() => setOpen(!open)}>
        <Icon name="history" />
      </button>
      {open && (
        <Pop anchor={anchor} label="Chats of this project" className="chats-pop" align="end" onClose={close}>
          <button
            type="button"
            className="mi"
            onClick={() => {
              void newChat();
              close();
            }}
          >
            <span className="mi-ic">
              <Icon name="square-pen" />
            </span>
            <span className="mi-label">New chat</span>
            <span className="mi-hint">⌘N</span>
          </button>
          <div className="menu-title">This project</div>
          {all.length === 0 && <div className="menu-note">Chats you have here show up in this list.</div>}
          <div className="menu-list">
            {all.map((chat) => (
              <button
                type="button"
                key={chat.id}
                className="mi"
                aria-current={chat.id === current ? "true" : undefined}
                onClick={() => {
                  if (chat.id !== current) void openChat(chat.id);
                  close();
                }}
              >
                <span className="mi-ic">{chat.id === current && <Icon name="check" />}</span>
                <span className="mi-label">{chat.title}</span>
                <span className="mi-hint">{ago(chat.at)}</span>
              </button>
            ))}
          </div>
        </Pop>
      )}
    </>
  );
}
