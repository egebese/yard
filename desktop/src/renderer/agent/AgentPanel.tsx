import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Icon, type IconName } from "../icons";
import { layout } from "../lib/layout";
import { useStore } from "../lib/store";
import { openTerminal, toggleTerminal } from "../terminal/Terminal";
import { Composer, composerFocus } from "./Composer";
import { ChatsButton } from "./Pickers";
import { Questions } from "./Questions";
import { agent, cancelLogin, errorText, login, loginProviders, newChat, order, restart, run, session, signIn, type LoginProvider } from "./session";
import { Transcript } from "./Transcript";
import { Tray } from "./Tray";

const STARTS: { icon: IconName; title: string; what: string; prompt: string }[] = [
  { icon: "cuboid", title: "Design a part", what: "Say what it holds and how big it is.", prompt: "Design a wall hook for a 2 kg bag: 40 mm wide, two screw holes, printable without supports." },
  { icon: "clipboard-check", title: "Check it for printing", what: "Walls, overhangs, what touches the bed.", prompt: "Check this project for printing, fix what you can, and show me what is left." },
  { icon: "printer", title: "Slice and print", what: "Time and filament, then over to the printer.", prompt: "Slice this in PETG, tell me the time and the filament it takes, and check that my printer is ready for it." },
];

function Empty() {
  const start = (prompt: string): void => composerFocus.set({ text: prompt, n: Date.now() });
  return (
    <div className="blank-chat">
      <h2>What are we printing?</h2>
      <p>The agent works in this project: it builds and changes parts, checks them, slices, and hands the print to your printer.</p>
      <ul>
        {STARTS.map((s) => (
          <li key={s.title}>
            <button type="button" className="start" onClick={() => start(s.prompt)}>
              <span className="start-ic">
                <Icon name={s.icon} />
              </span>
              <span>
                <strong>{s.title}</strong>
                <small>{s.what}</small>
              </span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}

interface StateProps {
  icon: IconName;
  title: string;
  children: React.ReactNode;
}

/** The panel saying where it stands instead of a conversation: what is wrong and what to do. */
function State({ icon, title, children }: StateProps) {
  return (
    <div className="blank">
      <span className="blank-ic">
        <Icon name={icon} />
      </span>
      <h2>{title}</h2>
      {children}
    </div>
  );
}

/** The way round every sign-in the window can't do itself. */
function terminalWithOmp(): void {
  openTerminal("omp");
}

/** The providers most people have an account with; the rest are found by name. */
const COMMON = ["anthropic", "openai-codex", "google", "github-copilot", "openrouter"];

function SignIn({ onBack }: { onBack?(): void }) {
  const flow = useStore(login);
  const [providers, setProviders] = useState<LoginProvider[] | null>(null);
  const [problem, setProblem] = useState("");
  const [query, setQuery] = useState("");

  useEffect(() => {
    loginProviders().then(setProviders, (e: unknown) => setProblem(errorText(e)));
  }, []);

  const shown = useMemo(() => {
    const all = providers ?? [];
    const q = query.trim().toLowerCase();
    if (q) return all.filter((p) => p.name.toLowerCase().includes(q) || p.id.includes(q)).slice(0, 8);
    return COMMON.flatMap((id) => all.find((p) => p.id === id) ?? []);
  }, [providers, query]);

  if (flow) {
    return (
      <State icon="log-in" title={`Signing in to ${flow.name}`}>
        {flow.error ? (
          <p className="state-why" role="alert">
            {flow.error}
          </p>
        ) : (
          <p>{flow.url ? "Finish in your browser, then come back here." : "Opening the sign-in page…"}</p>
        )}
        {flow.instructions && <p>{flow.instructions}</p>}
        {flow.progress && !flow.error && <p className="state-why">{flow.progress}</p>}
        <div className="acts">
          {flow.error ? (
            <button type="button" className="btn primary small" onClick={() => void signIn(flow.provider, flow.name)}>
              Try again
            </button>
          ) : (
            flow.url && (
              <button type="button" className="btn small" onClick={() => window.yard.openExternal(flow.url!)}>
                Open the page again
              </button>
            )
          )}
          <button type="button" className="btn ghost small" onClick={cancelLogin}>
            Back
          </button>
        </div>
        {flow.error && (
          <button type="button" className="link" onClick={terminalWithOmp}>
            <Icon name="terminal" />
            Sign in from the terminal instead
          </button>
        )}
      </State>
    );
  }

  return (
    <State icon="log-in" title="Sign in to a model">
      <p>The agent needs an account with a model provider. Pick yours; the sign-in opens in your browser.</p>
      {problem && (
        <p className="state-why" role="alert">
          {problem}
        </p>
      )}
      <input className="text" placeholder="Find a provider" aria-label="Find a provider" value={query} onChange={(e) => setQuery(e.target.value)} />
      <ul className="providers">
        {shown.map((p) => (
          <li key={p.id}>
            <button type="button" className="mi" onClick={() => void signIn(p.id, p.name)}>
              <span className="mi-label">{p.name}</span>
              {p.authenticated && <span className="mi-hint">Signed in</span>}
            </button>
          </li>
        ))}
        {providers && shown.length === 0 && <li className="menu-note">No provider is called that.</li>}
      </ul>
      <button type="button" className="link" onClick={terminalWithOmp}>
        <Icon name="terminal" />
        Or open the terminal with omp, and type /login
      </button>
      {onBack && (
        <button type="button" className="btn ghost small" onClick={onBack}>
          Back to the chat
        </button>
      )}
    </State>
  );
}

/** Says once, for a screen reader, that the agent started and finished; its words are read in the conversation. */
function Announcer() {
  const busy = useStore(run).busy;
  const [said, setSaid] = useState("");
  useEffect(() => setSaid(busy ? "The agent is working." : "The agent is done."), [busy]);
  return (
    <div className="sr" role="status" aria-live="polite">
      {said}
    </div>
  );
}

function Body() {
  const status = useStore(agent);
  const s = useStore(session);
  const empty = useStore(order).length === 0;
  const [signingIn, setSigningIn] = useState(false);
  const toSignIn = useCallback(() => setSigningIn(true), []);
  const toComposer = useCallback(() => composerFocus.set({ n: Date.now() }), []);
  // Signed in from a notice's offer: once a sign-in is over and there is a model, the conversation is back.
  const flow = useStore(login);
  const inFlow = useRef(false);
  useEffect(() => {
    if (inFlow.current && !flow && s.model) setSigningIn(false);
    inFlow.current = flow !== null;
  }, [flow, s.model]);

  if (status.state === "stopped") {
    return (
      <State icon="circle-alert" title="The agent stopped">
        <p className="state-why">{status.why}</p>
        <p>Your conversation is kept. Starting it again goes on where it was.</p>
        <div className="acts">
          <button type="button" className="btn primary small" onClick={restart}>
            Try again
          </button>
          <button type="button" className="btn small" onClick={terminalWithOmp}>
            Open the terminal with omp
          </button>
        </div>
      </State>
    );
  }
  if (s.problem) {
    return (
      <State icon="circle-alert" title="The conversation could not be read">
        <p className="state-why">{s.problem}</p>
        <div className="acts">
          <button type="button" className="btn primary small" onClick={restart}>
            Try again
          </button>
        </div>
      </State>
    );
  }

  const signedOut = status.state === "running" && s.ready && !s.model;
  return (
    <>
      {signedOut || signingIn ? (
        <SignIn onBack={signedOut ? undefined : () => setSigningIn(false)} />
      ) : !s.ready && empty ? (
        <div className="blank" role="status">
          <span className="spin">
            <Icon name="loader-circle" />
          </span>
          <p>Starting the agent…</p>
        </div>
      ) : empty ? (
        <Empty />
      ) : (
        <Transcript onSignIn={toSignIn} />
      )}
      <Questions onDone={toComposer} />
      <Tray />
      <Composer />
    </>
  );
}

export function AgentPanel() {
  const fold = (): void => layout.set((l) => ({ ...l, agentOpen: false }));
  const terminalOpen = useStore(layout).terminalOpen;
  return (
    <section className="agent" aria-label="Agent">
      <header className="agent-head drag">
        <h1>Agent</h1>
        <span className="grow" />
        <ChatsButton />
        <button type="button" className="key" aria-label="New chat" data-tip="New chat" data-keys="⌘N" onClick={() => void newChat()}>
          <Icon name="square-pen" />
        </button>
        <button type="button" className="key" aria-label="Terminal" aria-pressed={terminalOpen} data-tip={terminalOpen ? "Hide the terminal" : "Show the terminal"} data-keys="⌃`" onClick={toggleTerminal}>
          <Icon name="terminal" />
        </button>
        <button type="button" className="key" aria-label="Hide the agent" data-tip="Hide the agent" data-keys="⌘B" onClick={fold}>
          <Icon name="panel-left" />
        </button>
      </header>
      <Announcer />
      <Body />
    </section>
  );
}
