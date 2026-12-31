import { useSyncExternalStore } from "react";

export interface Store<T> {
  get(): T;
  set(next: T | ((prev: T) => T)): void;
  subscribe(fn: () => void): () => void;
}

export function createStore<T>(initial: T): Store<T> {
  let value = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => value,
    set(next) {
      const to = typeof next === "function" ? (next as (prev: T) => T)(value) : next;
      if (Object.is(to, value)) return;
      value = to;
      for (const fn of listeners) fn();
    },
    subscribe(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
  };
}

export function useStore<T>(store: Store<T>): T {
  return useSyncExternalStore(store.subscribe, store.get);
}

/** Values by id, each with its own listeners: a change to one redraws only what shows that one. */
export class Keyed<T> {
  private values = new Map<string, T>();
  private listeners = new Map<string, Set<() => void>>();
  private dirty = new Set<string>();
  private frame = 0;

  get = (id: string): T | undefined => this.values.get(id);

  has(id: string): boolean {
    return this.values.has(id);
  }

  /** Listeners hear of it on the next frame, so a burst of tokens is one redraw. */
  set(id: string, value: T): void {
    this.values.set(id, value);
    if (!this.listeners.has(id)) return;
    this.dirty.add(id);
    this.frame ||= requestAnimationFrame(this.flush);
  }

  delete(id: string): void {
    this.values.delete(id);
  }

  clear(): void {
    this.values.clear();
    this.dirty.clear();
  }

  subscribe(id: string, fn: () => void): () => void {
    let set = this.listeners.get(id);
    if (!set) this.listeners.set(id, (set = new Set()));
    set.add(fn);
    return () => {
      set.delete(fn);
      if (!set.size) this.listeners.delete(id);
    };
  }

  private flush = (): void => {
    this.frame = 0;
    const ids = [...this.dirty];
    this.dirty.clear();
    for (const id of ids) for (const fn of this.listeners.get(id) ?? []) fn();
  };
}

export function useKeyed<T>(store: Keyed<T>, id: string): T | undefined {
  return useSyncExternalStore(
    (fn) => store.subscribe(id, fn),
    () => store.get(id),
  );
}
