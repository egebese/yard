// The drawer under the editor: login shells in the project's folder, as tabs. A shell lives on while its tab
// is not shown or the drawer is folded.

import { FitAddon } from "@xterm/addon-fit";
import { Terminal as Xterm } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { Icon } from "../icons";
import { layout } from "../lib/layout";
import { createStore, useStore } from "../lib/store";

interface Tab {
  key: number;
  /** Typed into the shell once it is up. */
  command: string | null;
  ended: boolean;
}

const tabs = createStore<readonly Tab[]>([]);
const active = createStore(0);
let serial = 0;

function add(command: string | null = null): void {
  const key = ++serial;
  tabs.set((all) => [...all, { key, command, ended: false }]);
  active.set(key);
}

/** Opens the drawer with a new shell, running `command` in it if given. */
export function openTerminal(command?: string): void {
  layout.set((l) => ({ ...l, terminalOpen: true }));
  add(command ?? null);
}

/** Shows or folds the drawer; the first time, with a shell. */
export function toggleTerminal(): void {
  const open = !layout.get().terminalOpen;
  layout.set((l) => ({ ...l, terminalOpen: open }));
  if (open && !tabs.get().length) add();
}

function close(key: number): void {
  const all = tabs.get();
  const at = all.findIndex((t) => t.key === key);
  const rest = all.filter((t) => t.key !== key);
  tabs.set(rest);
  if (active.get() === key) active.set((rest[at] ?? rest[at - 1])?.key ?? 0);
  if (!rest.length) layout.set((l) => ({ ...l, terminalOpen: false }));
}

/** The editor's colours, read from the page so that they are said in one place. */
function theme(): Record<string, string> {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string): string => css.getPropertyValue(name).trim();
  return {
    background: v("--sunk"),
    foreground: v("--t1"),
    cursor: v("--accent"),
    cursorAccent: v("--sunk"),
    selectionBackground: "rgb(255 106 31 / 0.35)",
    black: "#1b1b1b",
    brightBlack: v("--t3"),
    red: v("--error"),
    brightRed: "#ff8a8d",
    green: v("--ok"),
    brightGreen: "#7fe0b0",
    yellow: v("--warn"),
    brightYellow: "#ffd277",
    blue: v("--agent"),
    brightBlue: "#99c0ff",
    magenta: "#c592ff",
    brightMagenta: "#dab8ff",
    cyan: "#5cc8d6",
    brightCyan: "#8fe0ea",
    white: v("--t2"),
    brightWhite: "#ffffff",
  };
}

interface ShellProps {
  tab: Tab;
  shown: boolean;
}

function Shell({ tab, shown }: ShellProps) {
  const host = useRef<HTMLDivElement>(null);
  const term = useRef<Xterm | null>(null);

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const xterm = new Xterm({ fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace", fontSize: 12, lineHeight: 1.25, cursorBlink: true, allowProposedApi: false, theme: theme(), macOptionIsMeta: true, scrollback: 5000 });
    const fit = new FitAddon();
    xterm.loadAddon(fit);
    xterm.open(el);
    fit.fit();
    term.current = xterm;

    let id: string | null = null;
    let gone = false;
    const offData = window.yard.terminal.onData((from, data) => from === id && xterm.write(data));
    const offExit = window.yard.terminal.onExit((from) => {
      if (from !== id) return;
      xterm.write("\r\n\x1b[2m[The shell ended. Close the tab, or open a new one.]\x1b[0m\r\n");
      tabs.set((all) => all.map((t) => (t.key === tab.key ? { ...t, ended: true } : t)));
    });
    const typed = xterm.onData((data) => id && window.yard.terminal.write(id, data));
    void window.yard.terminal.open({ cols: xterm.cols, rows: xterm.rows }).then((opened) => {
      if (gone) return window.yard.terminal.close(opened);
      id = opened;
      if (tab.command) window.yard.terminal.write(opened, `${tab.command}\r`);
    });

    // Hidden, it has no size: fitting then would shrink the shell to nothing.
    const watch = new ResizeObserver(() => {
      if (!el.offsetWidth || !el.offsetHeight) return;
      fit.fit();
      if (id) window.yard.terminal.resize(id, { cols: xterm.cols, rows: xterm.rows });
    });
    watch.observe(el);

    return () => {
      gone = true;
      watch.disconnect();
      offData();
      offExit();
      typed.dispose();
      if (id) window.yard.terminal.close(id);
      xterm.dispose();
    };
    // A tab is one shell for as long as it exists, whatever else about it changes.
  }, [tab.key]);

  useEffect(() => {
    if (shown) term.current?.focus();
  }, [shown]);

  return <div ref={host} className="shell" hidden={!shown} role="tabpanel" aria-label={`Terminal ${tab.key}`} />;
}

export function TerminalDrawer({ open, height }: { open: boolean; height: number }) {
  const all = useStore(tabs);
  const current = useStore(active);
  const [mounted, setMounted] = useState(open);
  // Shells start with the drawer's first opening, not with the window. A drawer remembered open comes back with one.
  useEffect(() => {
    if (!open) return;
    setMounted(true);
    if (!tabs.get().length) add();
  }, [open]);
  if (!mounted) return null;

  return (
    <section className="drawer" hidden={!open} style={{ height }} aria-label="Terminal">
      <div className="drawer-head">
        <div className="drawer-tabs" role="tablist" aria-label="Terminals">
          {all.map((t, i) => (
            <div key={t.key} className={t.key === current ? "drawer-tab on" : "drawer-tab"}>
              <button type="button" role="tab" aria-selected={t.key === current} onClick={() => active.set(t.key)}>
                <Icon name="terminal" />
                <span>{t.command ?? `Shell ${i + 1}`}</span>
                {t.ended && <span className="count">ended</span>}
              </button>
              <button type="button" className="tab-x" aria-label={`Close ${t.command ?? `shell ${i + 1}`}`} onClick={() => close(t.key)}>
                <Icon name="x" />
              </button>
            </div>
          ))}
        </div>
        <button type="button" className="key" aria-label="New terminal" data-tip="New terminal" onClick={() => add()}>
          <Icon name="plus" />
        </button>
        <span className="grow" />
        <button type="button" className="key" aria-label="Hide the terminal" data-tip="Hide the terminal" data-keys="⌃`" onClick={toggleTerminal}>
          <Icon name="chevron-down" />
        </button>
      </div>
      <div className="shells">
        {all.map((t) => (
          <Shell key={t.key} tab={t} shown={open && t.key === current} />
        ))}
      </div>
    </section>
  );
}
