import { useEffect, useLayoutEffect, useRef, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";

interface PopProps {
  /** What it opens from, and where the focus goes back to. */
  anchor: RefObject<HTMLElement | null>;
  label: string;
  className?: string;
  /** Which edge of the anchor it lines up with. */
  align?: "start" | "end";
  onClose(): void;
  children: ReactNode;
}

/** A menu or a small sheet over the window, as the editor's: it opens beside its button, keeps inside the window, and the arrow keys walk its items. */
export function Pop({ anchor, label, className, align = "start", onClose, children }: PopProps) {
  const ref = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const pop = ref.current;
    const from = anchor.current?.getBoundingClientRect();
    if (!pop || !from) return;
    const { width, height } = pop.getBoundingClientRect();
    const left = align === "end" ? from.right - width : from.left;
    // Above the anchor when there is more room there, as from the composer at the window's foot.
    const above = from.top > window.innerHeight - from.bottom;
    const top = above ? from.top - height - 6 : from.bottom + 6;
    pop.style.left = `${Math.max(8, Math.min(left, window.innerWidth - width - 8))}px`;
    pop.style.top = `${Math.max(8, Math.min(top, window.innerHeight - height - 8))}px`;
    (pop.querySelector<HTMLElement>("[data-first]") ?? pop.querySelector<HTMLElement>(".mi:not(:disabled)") ?? pop).focus();
  }, [anchor, align]);

  useEffect(() => {
    const outside = (e: PointerEvent): void => {
      if (!ref.current?.contains(e.target as Node) && !anchor.current?.contains(e.target as Node)) onClose();
    };
    // A click in the editor's frame never reaches this document; the window losing focus is how it shows.
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("blur", onClose);
    };
  }, [anchor, onClose]);

  const key = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onClose();
      anchor.current?.focus();
      return;
    }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp" && e.key !== "Home" && e.key !== "End") return;
    const all = [...e.currentTarget.querySelectorAll<HTMLElement>(".mi:not(:disabled)")];
    if (!all.length) return;
    const at = all.indexOf(document.activeElement as HTMLElement);
    const to = e.key === "Home" ? 0 : e.key === "End" ? all.length - 1 : e.key === "ArrowDown" ? (at + 1) % all.length : (at - 1 + all.length) % all.length;
    all[to]!.focus();
    e.preventDefault();
  };

  return createPortal(
    <div ref={ref} className={className ? `pop ${className}` : "pop"} role="dialog" aria-label={label} tabIndex={-1} onKeyDown={key}>
      {children}
    </div>,
    document.body,
  );
}

/** Tooltips as the editor's: one bubble for every element with `data-tip`, after a short rest of the pointer or on keyboard focus. */
export function installTips(): void {
  const tip = document.createElement("div");
  tip.className = "tip";
  tip.setAttribute("role", "tooltip");
  document.body.append(tip);
  let on: Element | null = null;

  const show = (target: EventTarget | null): void => {
    const el = target instanceof Element ? target.closest("[data-tip]") : null;
    if (el === on) return;
    on = el;
    tip.classList.remove("on");
    if (!el) return;
    tip.replaceChildren(el.getAttribute("data-tip") ?? "");
    const keys = el.getAttribute("data-keys");
    if (keys) {
      const kbd = document.createElement("kbd");
      kbd.textContent = keys;
      tip.append(kbd);
    }
    const r = el.getBoundingClientRect();
    const t = tip.getBoundingClientRect();
    const below = r.bottom + t.height + 10 < window.innerHeight;
    tip.style.translate = `${Math.round(Math.max(6, Math.min(r.left + r.width / 2 - t.width / 2, window.innerWidth - t.width - 6)))}px ${Math.round(below ? r.bottom + 6 : r.top - t.height - 6)}px`;
    tip.classList.add("on");
  };
  const hide = (): void => show(null);

  document.addEventListener("pointerover", (e) => show(e.target));
  document.addEventListener("focusin", (e) => {
    if (e.target instanceof Element && e.target.matches(":focus-visible")) show(e.target);
  });
  document.addEventListener("focusout", hide);
  document.addEventListener("pointerdown", hide, true);
  document.addEventListener("keydown", hide, true);
  window.addEventListener("blur", hide);
}
