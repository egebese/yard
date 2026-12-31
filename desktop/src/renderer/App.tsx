import { useEffect, useState } from "react";
import type { ServerStatus } from "../shared/ipc";
import { AgentPanel } from "./agent/AgentPanel";
import { composerFocus } from "./agent/Composer";
import { connect, newChat, run, send, setProject, stop } from "./agent/session";
import { Lightbox } from "./agent/Work";
import { EditorFrame } from "./editor/EditorFrame";
import { Icon } from "./icons";
import { AGENT_MAX, AGENT_MIN, Divider, EDITOR_MIN, TERMINAL_MIN, layout } from "./lib/layout";
import { useStore } from "./lib/store";
import { TerminalDrawer, toggleTerminal } from "./terminal/Terminal";

function showAgent(): void {
  layout.set((l) => ({ ...l, agentOpen: true }));
  composerFocus.set({ n: Date.now() });
}

export function App() {
  const l = useStore(layout);
  const [server, setServer] = useState<ServerStatus>({ state: "starting" });
  const [size, setSize] = useState({ wide: window.innerWidth, tall: window.innerHeight });

  useEffect(() => {
    const off = window.yard.server.onStatus(setServer);
    void window.yard.server.status().then(setServer);
    return off;
  }, []);

  const project = server.state === "running" ? server.project : null;
  useEffect(() => {
    if (!project) return;
    setProject(project.path);
    document.title = `${project.name} · Yard`;
  }, [project?.path, project?.name]);

  useEffect(() => connect(), []);

  useEffect(() => {
    const offAsk = window.yard.onAsk((text) => {
      // What is asked in the editor is answered here, so the answer has to be in sight.
      layout.set((now) => ({ ...now, agentOpen: true }));
      void send(text, [], "steer", true);
    });
    const offMenu = window.yard.onMenu((item) => {
      if (item === "new-chat") void newChat();
      else if (item === "toggle-agent") layout.get().agentOpen ? layout.set((now) => ({ ...now, agentOpen: false })) : showAgent();
      else if (item === "toggle-terminal") toggleTerminal();
      else if (item === "focus-agent") showAgent();
      else if (item === "stop-agent" && run.get().busy) void stop();
    });
    const resized = (): void => setSize({ wide: window.innerWidth, tall: window.innerHeight });
    window.addEventListener("resize", resized);
    return () => {
      offAsk();
      offMenu();
      window.removeEventListener("resize", resized);
    };
  }, []);

  // The drawer never takes the editor's last third, however small the window gets.
  const terminalMax = Math.max(TERMINAL_MIN, Math.round(size.tall * 0.66));
  const terminalHeight = Math.min(l.terminalHeight, terminalMax);
  // Nor does the panel take the editor's room in a narrow window. The width the user chose is kept for when there is room again.
  const agentMax = Math.max(AGENT_MIN, Math.min(AGENT_MAX, size.wide - EDITOR_MIN - 1));
  const agentWidth = Math.min(l.agentWidth, agentMax);

  return (
    <div className="window">
      <aside className="side" hidden={!l.agentOpen} style={{ width: agentWidth }}>
        <AgentPanel />
      </aside>
      {l.agentOpen && <Divider axis="x" label="Width of the agent panel" value={agentWidth} min={AGENT_MIN} max={agentMax} onChange={(to) => layout.set((now) => ({ ...now, agentWidth: to }))} />}
      <main className="work">
        {!l.agentOpen && (
          <header className="strip drag">
            <button type="button" className="key" aria-label="Show the agent" data-tip="Show the agent" data-keys="⌘B" onClick={showAgent}>
              <Icon name="panel-left" />
            </button>
            <button type="button" className="key" aria-label="Terminal" aria-pressed={l.terminalOpen} data-tip={l.terminalOpen ? "Hide the terminal" : "Show the terminal"} data-keys="⌃`" onClick={toggleTerminal}>
              <Icon name="terminal" />
            </button>
            <span className="strip-name">{project?.name ?? "Yard"}</span>
          </header>
        )}
        <EditorFrame status={server} />
        {l.terminalOpen && <Divider axis="y" invert label="Height of the terminal" value={terminalHeight} min={TERMINAL_MIN} max={terminalMax} onChange={(terminalHeight) => layout.set((now) => ({ ...now, terminalHeight }))} />}
        <TerminalDrawer open={l.terminalOpen} height={terminalHeight} />
      </main>
      <Lightbox />
    </div>
  );
}
