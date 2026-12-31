import { useRef, type KeyboardEvent, type PointerEvent } from "react";
import { createStore } from "./store";

export interface Layout {
  agentOpen: boolean;
  agentWidth: number;
  terminalOpen: boolean;
  terminalHeight: number;
}

export const AGENT_MIN = 320;
export const AGENT_MAX = 640;
export const TERMINAL_MIN = 120;
/** What the editor keeps beside the agent panel, however narrow the window. */
export const EDITOR_MIN = 420;

const fresh: Layout = { agentOpen: true, agentWidth: 400, terminalOpen: false, terminalHeight: 260 };

function remembered(): Layout {
  try {
    return { ...fresh, ...(JSON.parse(localStorage.getItem("yard.layout") ?? "{}") as Partial<Layout>) };
  } catch {
    return fresh;
  }
}

export const layout = createStore<Layout>(remembered());
layout.subscribe(() => localStorage.setItem("yard.layout", JSON.stringify(layout.get())));

interface DividerProps {
  /** `x` stands between columns, `y` between rows. */
  axis: "x" | "y";
  label: string;
  value: number;
  min: number;
  max: number;
  /** A row's divider is on top of what it sizes, so dragging up makes it larger. */
  invert?: boolean;
  onChange(value: number): void;
}

/** The edge between two parts of the window: dragged, or moved with the arrow keys. */
export function Divider({ axis, label, value, min, max, invert, onChange }: DividerProps) {
  const from = useRef<{ at: number; value: number } | null>(null);
  const clamp = (v: number): number => Math.round(Math.min(max, Math.max(min, v)));
  const point = (e: PointerEvent): number => (axis === "x" ? e.clientX : e.clientY);

  // The pointer is captured: the editor's frame would otherwise swallow the move as soon as it is over it.
  const down = (e: PointerEvent<HTMLDivElement>): void => {
    e.currentTarget.setPointerCapture(e.pointerId);
    from.current = { at: point(e), value };
  };
  const move = (e: PointerEvent<HTMLDivElement>): void => {
    if (!from.current) return;
    const by = point(e) - from.current.at;
    onChange(clamp(from.current.value + (invert ? -by : by)));
  };
  const up = (): void => {
    from.current = null;
  };
  const key = (e: KeyboardEvent): void => {
    const step = e.shiftKey ? 48 : 16;
    const more = axis === "x" ? "ArrowRight" : invert ? "ArrowUp" : "ArrowDown";
    const less = axis === "x" ? "ArrowLeft" : invert ? "ArrowDown" : "ArrowUp";
    if (e.key === more) onChange(clamp(value + step));
    else if (e.key === less) onChange(clamp(value - step));
    else return;
    e.preventDefault();
  };

  return (
    <div
      className={`divider ${axis}`}
      role="separator"
      tabIndex={0}
      aria-label={label}
      aria-orientation={axis === "x" ? "vertical" : "horizontal"}
      aria-valuenow={value}
      aria-valuemin={min}
      aria-valuemax={max}
      onPointerDown={down}
      onPointerMove={move}
      onPointerUp={up}
      onPointerCancel={up}
      onKeyDown={key}
    />
  );
}
