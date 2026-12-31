import { useEffect, useRef, useState } from "react";
import type { ServerStatus } from "../../shared/ipc";
import { Icon } from "../icons";

/** The editor is the server's own page, told by `?app` that this window is around it. */
function page(url: string): string {
  const to = new URL(url);
  to.searchParams.set("app", "");
  return to.href.replace(/app=(&|$)/, "app$1");
}

export function EditorFrame({ status }: { status: ServerStatus }) {
  // The last page that ran stays under the notice while the server comes back, so the view does not blink away.
  const [url, setUrl] = useState<string | null>(null);
  /** Counts the server's returns: a page from before a restart talks to a server that is gone. */
  const [visit, setVisit] = useState(0);
  const was = useRef(status.state);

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
      {url && <iframe key={visit} src={page(url)} title="Yard editor" allow="clipboard-read; clipboard-write" />}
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
