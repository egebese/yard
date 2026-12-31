// What the agent asks, answered where the conversation is: a choice, a yes or no, a line, a text, a whole form,
// or leave to run a tool. One at a time, over the composer; the focus goes to it and comes back after.

import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { Icon } from "../icons";
import { useKeyed, useStore } from "../lib/store";
import { FormView } from "./Form";
import { answer, dialogs, items, type Dialog, type SelectDialog } from "./session";
import { describe } from "./tools";

interface DoneProps {
  /** Gives the focus back to the composer. */
  onDone(): void;
}

function Select({ d, onDone }: { d: SelectDialog } & DoneProps) {
  const list = useRef<HTMLDivElement>(null);
  const tool = useKeyed(items, d.toolItem ?? "");
  const about = tool?.kind === "tool" ? describe(tool)[0] : undefined;
  const pick = (value: string): void => {
    answer(d.id, { value });
    onDone();
  };

  useEffect(() => {
    list.current?.querySelectorAll<HTMLElement>("button")[Math.min(d.initial, d.options.length - 1)]?.focus();
  }, [d.id, d.initial, d.options.length]);

  const key = (e: KeyboardEvent<HTMLDivElement>): void => {
    const buttons = [...e.currentTarget.querySelectorAll<HTMLElement>("button")];
    const at = buttons.indexOf(document.activeElement as HTMLElement);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      buttons[(at + (e.key === "ArrowDown" ? 1 : buttons.length - 1)) % buttons.length]?.focus();
      e.preventDefault();
    } else if (/^[1-9]$/.test(e.key) && d.options[Number(e.key) - 1] !== undefined) {
      pick(d.options[Number(e.key) - 1]!);
      e.preventDefault();
    }
  };

  return (
    <>
      {d.approval && about && (
        <div className="ask-about">
          <Icon name={about.icon} />
          <span className="step-title">{about.title}</span>
          {about.subject && <span className={about.mono ? "step-subject mono" : "step-subject"}>{about.subject}</span>}
        </div>
      )}
      <div className="ask-title">{d.title}</div>
      <div className="ask-options" ref={list} role="group" aria-label={d.title} onKeyDown={key}>
        {d.options.map((option, i) => {
          const marked = d.marker !== null && i < d.markable;
          const on = d.checked.includes(i);
          return (
            <button type="button" key={i} className={d.approval && i === 0 ? "ask-option primary" : "ask-option"} aria-pressed={marked && d.marker === "checkbox" ? on : undefined} onClick={() => pick(option)}>
              {marked ? <span className={`ask-mark ${d.marker}${on ? " on" : ""}`} /> : <kbd>{i + 1}</kbd>}
              <span className="ask-option-text">
                {option}
                {d.descriptions[i] && <small>{d.descriptions[i]}</small>}
              </span>
            </button>
          );
        })}
      </div>
    </>
  );
}

function Line({ d, onDone }: { d: Extract<Dialog, { method: "input" | "editor" }> } & DoneProps) {
  const [text, setText] = useState(d.method === "editor" ? d.prefill : "");
  const send = (): void => {
    answer(d.id, { value: text });
    onDone();
  };
  return (
    <form
      className="ask-line"
      onSubmit={(e) => {
        e.preventDefault();
        send();
      }}
    >
      <label className="ask-title" htmlFor={`ask-${d.id}`}>
        {d.title}
      </label>
      {d.method === "editor" ? (
        <textarea id={`ask-${d.id}`} className="text area" rows={6} autoFocus value={text} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => e.key === "Enter" && (e.metaKey || e.ctrlKey) && send()} />
      ) : (
        <input id={`ask-${d.id}`} className="text" type={d.secret ? "password" : "text"} autoFocus autoComplete="off" placeholder={d.placeholder} value={text} onChange={(e) => setText(e.target.value)} />
      )}
      <div className="ask-acts">
        <button
          type="button"
          className="btn ghost small"
          onClick={() => {
            answer(d.id, { cancelled: true });
            onDone();
          }}
        >
          Skip
        </button>
        <button type="submit" className="btn primary small">
          {d.method === "editor" ? "Save" : "Send answer"}
        </button>
      </div>
    </form>
  );
}

export function Questions({ onDone }: DoneProps) {
  const all = useStore(dialogs);
  const d = all[0];
  if (!d) return null;
  const skip = (): void => {
    answer(d.id, d.method === "confirm" ? { confirmed: false } : { cancelled: true });
    onDone();
  };
  return (
    <section
      className={d.method === "select" && d.approval ? "ask approval" : "ask"}
      aria-label={d.method === "select" && d.approval ? "The agent asks for leave" : "The agent asks"}
      onKeyDown={(e) => {
        // A form or a text holds work a slip of the finger must not throw away; those are skipped by their button.
        if (e.key !== "Escape" || d.method === "form" || d.method === "editor") return;
        e.stopPropagation();
        skip();
      }}
    >
      <header className="ask-head">
        <Icon name={d.method === "select" && d.approval ? "shield-alert" : "message-circle-question"} />
        <span>{d.method === "select" && d.approval ? "Needs your OK" : "The agent asks"}</span>
        {all.length > 1 && <span className="count">1 of {all.length}</span>}
        <span className="grow" />
        <button type="button" className="key" aria-label="Skip the question" data-tip="Skip" data-keys="Esc" onClick={skip}>
          <Icon name="x" />
        </button>
      </header>
      {d.method === "select" && <Select key={d.id} d={d} onDone={onDone} />}
      {d.method === "confirm" && (
        <>
          <div className="ask-title">{d.title}</div>
          {d.message && <p className="ask-text">{d.message}</p>}
          <div className="ask-acts">
            <button type="button" className="btn ghost small" onClick={skip}>
              No
            </button>
            <button
              type="button"
              className="btn primary small"
              autoFocus
              onClick={() => {
                answer(d.id, { confirmed: true });
                onDone();
              }}
            >
              Yes
            </button>
          </div>
        </>
      )}
      {(d.method === "input" || d.method === "editor") && <Line key={d.id} d={d} onDone={onDone} />}
      {d.method === "form" && (
        <FormView
          key={d.id}
          html={d.html}
          onSubmit={(data) => {
            answer(d.id, { data });
            onDone();
          }}
          onCancel={skip}
        />
      )}
    </section>
  );
}
