// Where the user writes. It takes text at any time: while the agent starts, while it works (then a message steers it,
// or waits for the turn's end), with pictures pasted, dropped or picked.

import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ClipboardEvent, type DragEvent, type KeyboardEvent } from "react";
import { Icon } from "../icons";
import { createStore, useStore } from "../lib/store";
import { ContextMeter, ModelChip, ThinkingChip } from "./Pickers";
import { agent, commands, errorText, handed, prompts, run, send, session, stop, type Img, type SlashCommand } from "./session";

/** Asks the composer to take the keyboard, with a text to start from if given. */
export const composerFocus = createStore<{ text?: string; n: number }>({ n: 0 });

function picture(file: File): Promise<Img> {
  const { promise, resolve, reject } = Promise.withResolvers<Img>();
  const reader = new FileReader();
  reader.onerror = () => reject(reader.error);
  reader.onload = () => resolve({ mimeType: file.type, data: String(reader.result).split(",")[1] ?? "" });
  reader.readAsDataURL(file);
  return promise;
}

/** Commands whose name starts with what is typed come first, then those that hold it. */
function matching(all: readonly SlashCommand[], typed: string): SlashCommand[] {
  const q = typed.toLowerCase();
  const starts = all.filter((c) => c.name.toLowerCase().startsWith(q));
  const holds = all.filter((c) => !c.name.toLowerCase().startsWith(q) && c.name.toLowerCase().includes(q));
  return [...starts, ...holds].slice(0, 8);
}

export function Composer() {
  const [text, setText] = useState("");
  const [images, setImages] = useState<Img[]>([]);
  const [over, setOver] = useState(false);
  const [problem, setProblem] = useState("");
  /** The command in the list the keyboard is on; the list shows while a `/name` is being typed. */
  const [at, setAt] = useState(0);
  const [dismissed, setDismissed] = useState(false);
  /** Where in the earlier prompts the arrow keys are; -1 is the user's own draft. */
  const [back, setBack] = useState(-1);
  const draft = useRef("");
  const box = useRef<HTMLTextAreaElement>(null);
  const listId = useId();

  const status = useStore(agent);
  const ready = useStore(session).ready && status.state === "running";
  const busy = useStore(run).busy;
  const all = useStore(commands);
  const want = useStore(composerFocus);
  const given = useStore(handed);

  const typed = /^\/(\S*)$/.exec(text)?.[1];
  const offers = useMemo(() => (typed === undefined || dismissed ? [] : matching(all, typed)), [all, typed, dismissed]);
  const choice = offers[Math.min(at, offers.length - 1)];

  // As tall as its text, up to where the conversation would lose too much room.
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    el.style.height = "0";
    el.style.height = `${el.scrollHeight}px`;
  }, [text]);

  useEffect(() => {
    if (!want.n) return;
    if (want.text !== undefined) setText(want.text);
    box.current?.focus();
  }, [want]);

  // A queue taken back on Stop, or a text an extension hands over, joins what is already written.
  useEffect(() => {
    if (!given) return;
    setText((was) => (was.trim() ? `${was.trimEnd()}\n\n${given.text}` : given.text));
    box.current?.focus();
  }, [given]);

  const attach = async (files: Iterable<File>): Promise<void> => {
    const paths: string[] = [];
    for (const file of files) {
      if (file.type.startsWith("image/")) {
        const image = await picture(file);
        setImages((was) => [...was, image]);
      } else {
        const path = window.yard.pathOf(file);
        if (path) paths.push(path);
      }
    }
    // Other files go as their paths, which the agent can read itself.
    if (paths.length) setText((was) => `${was}${was && !was.endsWith(" ") ? " " : ""}${paths.map((p) => (p.includes(" ") ? `"${p}"` : p)).join(" ")} `);
  };

  const pick = async (): Promise<void> => {
    const picked = await window.yard.pickFiles();
    setImages((was) => [...was, ...picked.flatMap((f) => (f.image ? [f.image] : []))]);
    const paths = picked.filter((f) => !f.image).map((f) => f.path);
    if (paths.length) setText((was) => `${was}${was && !was.endsWith(" ") ? " " : ""}${paths.join(" ")} `);
    box.current?.focus();
  };

  const submit = (how: "steer" | "followUp"): void => {
    if (!ready || (!text.trim() && !images.length)) return;
    const message = text;
    const sent = images;
    setText("");
    setImages([]);
    setBack(-1);
    setProblem("");
    send(message, sent, how).catch((e: unknown) => {
      // Not taken: what was written comes back.
      setProblem(errorText(e));
      setText((now) => now || message);
      setImages((now) => (now.length ? now : sent));
    });
  };

  const complete = (command: SlashCommand): void => {
    setText(`/${command.name} `);
    setAt(0);
  };

  /** Walks the earlier prompts, newest first; past the newest is the draft again. */
  const recall = (step: 1 | -1): boolean => {
    const earlier = prompts();
    const to = back + step;
    if (to < -1 || to >= earlier.length) return false;
    if (back === -1) draft.current = text;
    setBack(to);
    setText(to === -1 ? draft.current : earlier[earlier.length - 1 - to]!);
    return true;
  };

  const key = (e: KeyboardEvent<HTMLTextAreaElement>): void => {
    // Enter that confirms a word of an input method is not a send.
    if (e.nativeEvent.isComposing) return;
    if (offers.length) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        setAt((Math.min(at, offers.length - 1) + (e.key === "ArrowDown" ? 1 : offers.length - 1)) % offers.length);
        e.preventDefault();
        return;
      }
      if ((e.key === "Tab" || e.key === "Enter") && choice && `/${choice.name}` !== text.trim()) {
        complete(choice);
        e.preventDefault();
        return;
      }
      if (e.key === "Escape") {
        setDismissed(true);
        e.preventDefault();
        return;
      }
    }
    const el = e.currentTarget;
    if (e.key === "Enter" && !e.shiftKey) {
      submit(e.altKey ? "followUp" : "steer");
      e.preventDefault();
    } else if (e.key === "ArrowUp" && el.selectionStart === 0 && el.selectionEnd === 0 && (back >= 0 || !text.includes("\n"))) {
      if (recall(1)) e.preventDefault();
    } else if (e.key === "ArrowDown" && back >= 0 && el.selectionStart === text.length) {
      if (recall(-1)) e.preventDefault();
    }
  };

  const paste = (e: ClipboardEvent): void => {
    const files = [...e.clipboardData.files].filter((f) => f.type.startsWith("image/"));
    if (!files.length) return;
    e.preventDefault();
    void attach(files);
  };

  const drop = (e: DragEvent): void => {
    e.preventDefault();
    setOver(false);
    void attach(e.dataTransfer.files);
    box.current?.focus();
  };

  const starting = status.state === "starting" || (status.state === "running" && !ready);
  return (
    <div
      className={over ? "composer over" : "composer"}
      onDragOver={(e) => {
        if (!e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setOver(true);
      }}
      onDragLeave={() => setOver(false)}
      onDrop={drop}
    >
      {offers.length > 0 && (
        <ul className="slash glass" id={listId} role="listbox" aria-label="Commands">
          {offers.map((c, i) => (
            <li key={c.name} id={`${listId}-${i}`} role="option" aria-selected={c === choice} className={c === choice ? "on" : undefined} onPointerDown={(e) => e.preventDefault()} onClick={() => complete(c)}>
              <span className="slash-name">/{c.name}</span>
              <span className="slash-what">{c.description}</span>
            </li>
          ))}
        </ul>
      )}
      {images.length > 0 && (
        <ul className="attached" aria-label="Pictures to send">
          {images.map((image, i) => (
            <li key={i}>
              <img src={`data:${image.mimeType};base64,${image.data}`} alt={`Picture ${i + 1}`} />
              <button type="button" aria-label={`Remove picture ${i + 1}`} onClick={() => setImages(images.filter((_, n) => n !== i))}>
                <Icon name="x" />
              </button>
            </li>
          ))}
        </ul>
      )}
      <textarea
        ref={box}
        rows={1}
        value={text}
        placeholder={busy ? "Tell it more, or what to do next" : starting ? "The agent is starting. Write ahead." : "Ask for a part, a change or a print"}
        aria-label="Message to the agent"
        role="combobox"
        aria-expanded={offers.length > 0}
        aria-controls={offers.length ? listId : undefined}
        aria-activedescendant={choice ? `${listId}-${offers.indexOf(choice)}` : undefined}
        aria-autocomplete="list"
        onChange={(e) => {
          setText(e.target.value);
          setDismissed(false);
          setBack(-1);
        }}
        onKeyDown={key}
        onPaste={paste}
      />
      {problem && (
        <div className="composer-problem" role="alert">
          Not sent: {problem}
        </div>
      )}
      <div className="composer-bar">
        <button type="button" className="key" aria-label="Add pictures or files" data-tip="Add pictures or files" onClick={() => void pick()}>
          <Icon name="paperclip" />
        </button>
        <ModelChip />
        <ThinkingChip />
        <span className="grow" />
        <ContextMeter />
        {busy && (
          <button type="button" className="send stop" aria-label="Stop the agent" data-tip="Stop" data-keys="⌘." onClick={() => void stop()}>
            <Icon name="square" />
          </button>
        )}
        {(!busy || text.trim() || images.length > 0) && (
          <button type="button" className="send" disabled={!ready || (!text.trim() && !images.length)} aria-label={busy ? "Send to the working agent" : "Send"} data-tip={busy ? "Send now; ⌥Enter sends after this turn" : "Send"} data-keys="↵" onClick={() => submit("steer")}>
            <Icon name="arrow-up" />
          </button>
        )}
      </div>
      {over && <div className="composer-drop">Drop pictures or files</div>}
    </div>
  );
}
