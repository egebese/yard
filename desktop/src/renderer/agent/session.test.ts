// What omp's frames become: thoughts as they stream and as they are read back, and what a run is waiting for.
// The frames have the shapes omp 19.9 sent on 31 Dec 2026, from openai-codex (a headline after silence) and anthropic (words).

import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { RpcFrame, YardApi } from "../../shared/ipc";
import { connect, items, newChat, order, run, send, session, type ThinkingItem } from "./session";
import { gist } from "./tools";

type Rec = Record<string, unknown>;

/** The transcript omp answers with when a chat is opened. */
let history: Rec[] = [];
let emit: (f: RpcFrame) => void = () => undefined;

beforeAll(async () => {
  const kept = new Map<string, string>();
  vi.stubGlobal("localStorage", { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) });
  const agent: Partial<YardApi["agent"]> = {
    status: async () => ({ state: "running", sessionId: "s" }),
    onStatus: () => () => undefined,
    onFrame(fn) {
      emit = fn;
      return () => undefined;
    },
    request: async (command) => (command.type === "get_messages_page" ? { messages: history } : command.type === "get_state" ? { sessionId: "s", model: { provider: "p", id: "m" } } : {}),
    send: () => undefined,
  };
  vi.stubGlobal("window", { yard: { agent } });
  connect();
  await vi.waitFor(() => expect(session.get().ready).toBe(true));
});

beforeEach(async () => {
  history = [];
  await newChat();
});

afterEach(() => vi.useRealTimers());

const update = (mid: string, event: Rec): void => emit({ type: "message_update", messageId: mid, message: { role: "assistant" }, assistantMessageEvent: event });
const start = (mid: string, i = 0): void => update(mid, { type: "thinking_start", contentIndex: i, block: { type: "thinking", thinking: "" } });
const delta = (mid: string, text: string, i = 0): void => update(mid, { type: "thinking_delta", contentIndex: i, delta: text });
const end = (mid: string, content: string, block: Rec = {}, i = 0): void => update(mid, { type: "thinking_end", contentIndex: i, content, block: { type: "thinking", ...block } });
const ended = (mid: string, content: Rec[], stopReason = "toolUse"): void => emit({ type: "message_end", messageId: mid, message: { role: "assistant", content, stopReason } });
const thoughts = (): ThinkingItem[] => order.get().flatMap((id) => {
  const it = items.get(id);
  return it?.kind === "thinking" ? [it] : [];
});

describe("a thought as it streams", () => {
  it("grows word by word and keeps the model's own count of its time", () => {
    emit({ type: "agent_start" });
    start("m1");
    // anthropic opens with deltas that carry nothing.
    delta("m1", "");
    const empty = thoughts()[0];
    delta("m1", "");
    expect(thoughts()[0]).toBe(empty);
    delta("m1", "Lying flat, every layer ");
    delta("m1", "is the same.");
    expect(thoughts()).toMatchObject([{ text: "Lying flat, every layer is the same.", streaming: true, ms: null }]);
    expect(thoughts()[0]!.startedAt).toBeGreaterThan(0);

    end("m1", "Lying flat, every layer is the same.", { duration: 2800 });
    expect(thoughts()).toMatchObject([{ text: "Lying flat, every layer is the same.", streaming: false, ms: 2800 }]);

    // The message as omp records it settles the same item.
    const id = thoughts()[0]!.id;
    ended("m1", [{ type: "thinking", thinking: "Lying flat, every layer is the same.", duration: 2800 }]);
    expect(thoughts().map((t) => t.id)).toEqual([id]);
  });

  it("is there from its first frame, before any word, and takes a summary's headline with its duration", () => {
    emit({ type: "agent_start" });
    start("m1");
    expect(thoughts()).toMatchObject([{ text: "", streaming: true }]);
    delta("m1", "**Checking alternate orientations**");
    delta("m1", "\n\n");
    end("m1", "**Checking alternate orientations**", { summary: true, duration: 9300 });
    ended("m1", [{ type: "thinking", thinking: "**Checking alternate orientations**", summary: true, duration: 9300 }]);
    expect(thoughts()).toMatchObject([{ text: "**Checking alternate orientations**", streaming: false, ms: 9300 }]);
    expect(gist(thoughts()[0]!.text)).toBe("Checking alternate orientations");
  });

  it("measures the time itself when omp gives none", () => {
    vi.useFakeTimers({ now: 1_000_000 });
    emit({ type: "agent_start" });
    start("m1");
    delta("m1", "Hm.");
    vi.setSystemTime(1_004_000);
    end("m1", "Hm.");
    expect(thoughts()).toMatchObject([{ ms: 4000 }]);
  });

  it("leaves only its time when it ends without a word, and nothing when that was short", () => {
    emit({ type: "agent_start" });
    start("m1");
    end("m1", "", { summary: true, duration: 10_000 });
    expect(thoughts()).toMatchObject([{ text: "", streaming: false, ms: 10_000 }]);
    ended("m1", [{ type: "thinking", thinking: "", summary: true, duration: 10_000 }, { type: "text", text: "Done." }], "stop");
    expect(thoughts()).toHaveLength(1);

    start("m2");
    end("m2", "", { duration: 300 });
    expect(thoughts()).toHaveLength(1);
    ended("m2", [{ type: "thinking", thinking: "", duration: 300 }, { type: "text", text: "Done." }], "stop");
    expect(thoughts()).toHaveLength(1);
  });

  it("stops counting when the run is cut off", () => {
    vi.useFakeTimers({ now: 1_000_000 });
    emit({ type: "agent_start" });
    start("m1");
    delta("m1", "Half a th");
    vi.setSystemTime(1_003_000);
    emit({ type: "agent_end", isTerminal: true });
    expect(thoughts()).toMatchObject([{ text: "Half a th", streaming: false, ms: 3000 }]);
  });
});

it("reads past thoughts back folded: words with their time, a silent one as its time, a short silent one not at all", async () => {
  history = [
    { role: "user", content: [{ type: "text", text: "Design a hook." }] },
    {
      role: "assistant",
      stopReason: "stop",
      content: [
        { type: "thinking", thinking: "**Orienting the hook**", summary: true, duration: 5132 },
        { type: "thinking", thinking: "", summary: true, duration: 9800 },
        { type: "thinking", thinking: "", duration: 240 },
        { type: "thinking", thinking: "" },
        { type: "thinking", thinking: "No count came with this one." },
        { type: "text", text: "Here it is." },
      ],
    },
  ];
  await newChat();
  expect(thoughts().map(({ text, streaming, ms }) => ({ text, streaming, ms }))).toEqual([
    { text: "**Orienting the hook**", streaming: false, ms: 5132 },
    { text: "", streaming: false, ms: 9800 },
    { text: "No count came with this one.", streaming: false, ms: null },
  ]);
});

it("knows what a run waits for, from the frames alone", async () => {
  await send("Design a hook.", []);
  expect(run.get()).toMatchObject({ busy: true, phase: "sending" });
  emit({ type: "agent_start" });
  emit({ type: "turn_start" });
  expect(run.get().phase).toBe("model");

  start("m1");
  expect(run.get().phase).toBe("thinking");
  end("m1", "**Orienting**", { duration: 5000 });
  expect(run.get().phase).toBe("model");

  update("m1", { type: "toolcall_start", contentIndex: 1, block: { type: "toolCall", id: "c1", name: "bash", arguments: {} } });
  expect(run.get().phase).toBe("calling");
  update("m1", { type: "toolcall_end", contentIndex: 1, toolCall: { type: "toolCall", id: "c1", name: "bash", arguments: { command: "echo ok" } } });
  emit({ type: "tool_execution_start", toolCallId: "c1", toolName: "bash", args: { command: "echo ok" } });
  emit({ type: "tool_execution_start", toolCallId: "c2", toolName: "read", args: { path: "a" } });
  expect(run.get()).toMatchObject({ phase: "tool", tools: ["tool:c1", "tool:c2"] });
  emit({ type: "tool_execution_end", toolCallId: "c1", toolName: "bash", result: { content: [] } });
  expect(run.get()).toMatchObject({ phase: "tool", tools: ["tool:c2"] });
  emit({ type: "tool_execution_end", toolCallId: "c2", toolName: "read", result: { content: [] } });
  expect(run.get()).toMatchObject({ phase: "model", tools: [] });

  // A retry is said until the model speaks again.
  emit({ type: "auto_retry_start", attempt: 1, maxAttempts: 3 });
  expect(run.get().note).toBe("Trying again (1 of 3)");
  emit({ type: "turn_start" });
  expect(run.get().note).toBe("Trying again (1 of 3)");
  update("m2", { type: "text_start", contentIndex: 0, block: { type: "text", text: "" } });
  expect(run.get()).toMatchObject({ phase: "writing", note: null });
  update("m2", { type: "text_end", contentIndex: 0, content: "Done." });

  emit({ type: "agent_end", isTerminal: false, awaitingAsyncWork: true });
  expect(run.get()).toMatchObject({ busy: true, note: "Waiting for work in the background" });
  emit({ type: "agent_end", isTerminal: true });
  expect(run.get()).toMatchObject({ busy: false, tools: [] });
});

describe("what a thought was about", () => {
  it("is the headlines of a summary, each once", () => {
    expect(gist("**Orienting the hook**\n\nFlat on its back.\n\n**Sizing the plate**\n\n**Orienting the hook**")).toBe("Orienting the hook · Sizing the plate");
    expect(gist("## Plan\nFirst the plate.")).toBe("Plan");
  });
  it("is the first words otherwise, without Markdown's marks and not longer than a line", () => {
    expect(gist("\n---\n- The `rib` takes **most** of the bending.\nMore.")).toBe("The rib takes most of the bending.");
    const long = gist(`${"The bag pulls down at the tip of the arm ".repeat(6)}`);
    expect(long.length).toBeLessThanOrEqual(121);
    expect(long).toMatch(/^The bag pulls down.* \w+…$/);
    expect(gist("  \n")).toBe("");
  });
});
