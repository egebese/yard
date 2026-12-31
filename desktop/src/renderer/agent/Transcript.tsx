import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Icon } from "../icons";
import { Markdown } from "../lib/markdown";
import { useKeyed, useStore } from "../lib/store";
import { items, order, send, type Img } from "./session";
import { Picture, Work, lightbox } from "./Work";

type Row = { kind: "user" | "text" | "picture" | "notice"; id: string } | { kind: "work"; id: string; ids: string[] };

/** The items as rows: thoughts and tool calls that follow each other are one run. An item's kind never changes, so this depends on the order alone. */
function rows(ids: readonly string[]): Row[] {
  const out: Row[] = [];
  for (const id of ids) {
    const kind = items.get(id)?.kind;
    if (!kind) continue;
    const last = out[out.length - 1];
    if (kind === "thinking" || kind === "tool") {
      if (last?.kind === "work") last.ids.push(id);
      else out.push({ kind: "work", id, ids: [id] });
    } else {
      out.push({ kind, id });
    }
  }
  return out;
}

const User = memo(function User({ id }: { id: string }) {
  const item = useKeyed(items, id);
  if (item?.kind !== "user") return null;
  const show = (image: Img): void => lightbox.set({ image, alt: "Picture you sent" });
  return (
    <div className={`said ${item.state}`}>
      {item.fromEditor && <div className="said-from">Asked in the editor</div>}
      {item.images.length > 0 && (
        <div className="said-images">
          {item.images.map((image, i) => (
            <button type="button" key={i} className="thumb" aria-label="Picture you sent, larger" onClick={() => show(image)}>
              <img src={`data:${image.mimeType};base64,${image.data}`} alt="" />
            </button>
          ))}
        </div>
      )}
      {item.text && <div className="said-text">{item.text}</div>}
      {item.state === "failed" && (
        <div className="said-error" role="alert">
          <Icon name="circle-alert" />
          <span>Not sent: {item.error}</span>
          <button type="button" className="link" onClick={() => void send(item.text, item.images)}>
            Send again
          </button>
        </div>
      )}
    </div>
  );
});

const Text = memo(function Text({ id }: { id: string }) {
  const item = useKeyed(items, id);
  if (item?.kind !== "text") return null;
  return <Markdown text={item.text} />;
});

interface NoticeProps {
  id: string;
  onSignIn(): void;
}

const Notice = memo(function Notice({ id, onSignIn }: NoticeProps) {
  const item = useKeyed(items, id);
  const [open, setOpen] = useState(false);
  if (item?.kind !== "notice") return null;
  return (
    <div className={`notice ${item.level}`} role={item.level === "error" ? "alert" : undefined}>
      <Icon name={item.level === "error" ? "circle-alert" : item.level === "warning" ? "triangle-alert" : "info"} />
      <div className="notice-body">
        <div className="notice-text">{item.text}</div>
        {item.detail && open && <div className="notice-detail">{item.detail}</div>}
        {(item.detail || item.offer) && (
          <div className="notice-acts">
            {item.offer === "retry" && (
              <button type="button" className="link" onClick={() => void send("/retry", [])}>
                Try again
              </button>
            )}
            {item.offer === "sign-in" && (
              <button type="button" className="link" onClick={onSignIn}>
                Sign in
              </button>
            )}
            {item.detail && (
              <button type="button" className="link" aria-expanded={open} onClick={() => setOpen(!open)}>
                {open ? "Hide the summary" : "Read the summary"}
              </button>
            )}
          </div>
        )}
      </div>
    </div>
  );
});

interface TranscriptProps {
  onSignIn(): void;
}

export function Transcript({ onSignIn }: TranscriptProps) {
  const ids = useStore(order);
  const all = useMemo(() => rows(ids), [ids]);
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  /** Whether the view follows the newest line. Scrolling up lets go; coming back to the end takes hold again. */
  const follows = useRef(true);
  const lastTop = useRef(0);
  const [away, setAway] = useState(false);

  const toEnd = (): void => {
    const el = scroller.current;
    if (el) el.scrollTop = el.scrollHeight;
  };

  // The content grows token by token without React hearing of it here; its size is what tells.
  useEffect(() => {
    const el = content.current;
    if (!el) return;
    const watch = new ResizeObserver(() => follows.current && toEnd());
    watch.observe(el);
    return () => watch.disconnect();
  }, []);

  // What the user sends is always brought into view.
  const lastUser = useMemo(() => all.findLast((r) => r.kind === "user")?.id, [all]);
  useLayoutEffect(() => {
    follows.current = true;
    setAway(false);
    toEnd();
  }, [lastUser]);

  const scrolled = (): void => {
    const el = scroller.current;
    if (!el) return;
    const atEnd = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
    // Only going up is the user leaving: rows that grow under the view also fire this, and must not let go.
    if (atEnd) follows.current = true;
    else if (el.scrollTop < lastTop.current - 2) follows.current = false;
    lastTop.current = el.scrollTop;
    setAway(!follows.current);
  };

  return (
    <div className="talk-wrap">
      <div className="talk" ref={scroller} onScroll={scrolled} tabIndex={0} role="log" aria-live="off" aria-label="Conversation">
        <div className="talk-rows" ref={content}>
          {all.map((row) => (
            <div key={row.id} className={`turn t-${row.kind}`}>
              {row.kind === "user" ? (
                <User id={row.id} />
              ) : row.kind === "text" ? (
                <Text id={row.id} />
              ) : row.kind === "work" ? (
                <Work ids={row.ids} />
              ) : row.kind === "picture" ? (
                <Picture id={row.id} />
              ) : (
                <Notice id={row.id} onSignIn={onSignIn} />
              )}
            </div>
          ))}
        </div>
      </div>
      {away && (
        <button
          type="button"
          className="to-end glass"
          onClick={() => {
            follows.current = true;
            setAway(false);
            toEnd();
          }}
        >
          <Icon name="arrow-down" />
          Latest
        </button>
      )}
    </div>
  );
}
