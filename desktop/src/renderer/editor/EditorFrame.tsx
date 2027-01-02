import { useEffect, useRef, useState } from "react";
import type { ServerStatus } from "../../shared/ipc";
import { Icon } from "../icons";

/** The editor is the server's own page, told by `?app` that this window is around it. */
function page(url: string): string {
  const to = new URL(url);
  to.searchParams.set("app", "");
  return to.href.replace(/app=(&|$)/, "app$1");
}

/** Where the editor's own strip is empty. The window can be moved only by what is its own, not by a page within it. */
type Grip = { left: number; width: number; height: number };

function grip(data: unknown): Grip | null {
  if (typeof data !== "string" || !data.startsWith('{"grip":')) return null;
  const at = (JSON.parse(data) as { grip: Grip }).grip;
  return [at.left, at.width, at.height].every(Number.isFinite) ? at : null;
}

export function EditorFrame({ status }: { status: ServerStatus }) {
  // The last page that ran stays under the notice while the server comes back, so the view does not blink away.
  const [url, setUrl] = useState<string | null>(null);
  /** Counts the server's returns: a page from before a restart talks to a server that is gone. */
  const [visit, setVisit] = useState(0);
  const was = useRef(status.state);
  const frame = useRef<HTMLIFrameElement>(null);
  const [empty, setEmpty] = useState<Grip | null>(null);

  useEffect(() => {
    const told = (e: MessageEvent): void => {
      const at = e.source === frame.current?.contentWindow ? grip(e.data) : null;
      if (at) setEmpty(at);
    };
    window.addEventListener("message", told);
    return () => window.removeEventListener("message", told);
  }, []);

  useEffect(() => {
    if (status.state === "running") {
      setUrl(status.url);
      if (was.current !== "running") setVisit((n) => n + 1);
    }
    was.current = status.state;
  }, [status]);

  const again = (): void => void window.yard.server.restart();

  return (
    <div className="editor">
      {url && <iframe ref={frame} key={visit} src={page(url)} title="Yard editor" allow="clipboard-read; clipboard-write" />}
      <div className="grip drag" style={url ? (empty ?? { width: 0 }) : undefined} />
      {status.state === "starting" && (
        <div className={url ? "editor-note over" : "editor-note"} role="status">
          <span className="spin">
            <Icon name="loader-circle" />
          </span>
          <strong>{url ? "Reconnecting to Yard" : "Starting Yard"}</strong>
          <p>{url ? "The server went away. Your project is saved; the editor comes back by itself." : "The project opens in a moment."}</p>
        </div>
      )}
      {status.state === "failed" && (
        <div className={url ? "editor-note over" : "editor-note"} role="alert">
          <span className="blank-ic">
            <Icon name="circle-alert" />
          </span>
          <strong>Yard's server did not start</strong>
          <p className="state-why">{status.why}</p>
          <p>Quit other copies of Yard that may hold port 4870, then try again. Your projects in ~/Yard are untouched.</p>
          <button type="button" className="btn primary small" onClick={again}>
            <Icon name="refresh-cw" />
            Try again
          </button>
        </div>
      )}
    </div>
  );
}
