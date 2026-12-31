// The conversation with omp: its frames become what the panel shows, and what the user does becomes commands.
// Protocol: omp's rpc.md. Finished items are never replaced, so nothing that shows them redraws.

import type { AgentStatus, RpcFrame } from "../../shared/ipc";
import { createStore, Keyed } from "../lib/store";

export interface Img {
  mimeType: string;
  data: string;
}

export interface UserItem {
  kind: "user";
  id: string;
  text: string;
  images: Img[];
  /** Typed under Ask in the editor. */
  fromEditor: boolean;
  state: "sending" | "sent" | "failed";
  error?: string;
}

export interface TextItem {
  kind: "text";
  id: string;
  text: string;
  streaming: boolean;
}

export interface ThinkingItem {
  kind: "thinking";
  id: string;
  text: string;
  streaming: boolean;
  /** When its first frame came, for the time that runs while it thinks; 0 when read from the transcript. */
  startedAt: number;
  /** How long it took: the model's own count where omp passes one, else measured here. */
  ms: number | null;
}

export interface PictureItem {
  kind: "picture";
  id: string;
  images: Img[];
}

export type ToolStatus = "pending" | "running" | "done" | "error" | "cancelled";

export interface FileDiff {
  path: string;
  diff: string;
}

export interface ToolItem {
  kind: "tool";
  id: string;
  callId: string;
  name: string;
  args: Record<string, unknown>;
  status: ToolStatus;
  /** What it printed, also while it runs. */
  output: string;
  images: Img[];
  /** omp's own record of the result: a diff, the todo list, the tool commands a shell line ran. */
  details: Record<string, unknown>;
  diffs: FileDiff[];
  startedAt: number;
  ms: number | null;
  /** A command the user ran themselves. */
  byUser: boolean;
}

export interface NoticeItem {
  kind: "notice";
  id: string;
  level: "info" | "warning" | "error";
  text: string;
  detail?: string;
  /** What the panel offers under it. */
  offer?: "retry" | "sign-in";
}

export type Item = UserItem | TextItem | ThinkingItem | PictureItem | ToolItem | NoticeItem;

export interface Model {
  provider: string;
  id: string;
  name: string;
  images: boolean;
}

export interface Session {
  id: string;
  /** The transcript is read and the agent takes prompts. */
  ready: boolean;
  model: Model | null;
  thinking: string;
  thinkingLevels: string[];
  context: { tokens: number; window: number; percent: number } | null;
  /** Why reading the conversation failed. */
  problem: string | null;
}

/** What a run waits for, as the last frame said: omp to take the message, the model's first word, a thought, the answer's words, a tool call being written, a tool. */
export type Phase = "sending" | "model" | "thinking" | "writing" | "calling" | "tool";

export interface Run {
  busy: boolean;
  since: number;
  /** What it does besides answering: retrying, making room. */
  note: string | null;
  phase: Phase;
  /** When the phase, or the note over it, began. */
  phaseSince: number;
  /** The tool calls that run right now, by item. */
  tools: readonly string[];
}

export interface Queue {
  steering: string[];
  followUp: string[];
  /** Leading steering messages the model already reads; they can't be taken back. */
  live: number;
}

export interface Todo {
  content: string;
  status: "pending" | "in_progress" | "completed" | "abandoned";
}

export interface TodoPhase {
  name: string;
  tasks: Todo[];
}

export interface Subagent {
  id: string;
  agent: string;
  what: string;
  status: "running" | "completed" | "failed" | "aborted";
  /** What it does right now, in its own words. */
  doing: string;
  ms: number;
}

export interface SlashCommand {
  name: string;
  description: string;
  hint: string;
  source: string;
}

interface DialogBase {
  id: string;
}
export interface SelectDialog extends DialogBase {
  method: "select";
  title: string;
  options: string[];
  descriptions: (string | undefined)[];
  initial: number;
  marker: "radio" | "checkbox" | null;
  checked: number[];
  markable: number;
  approval: boolean;
  /** The call the approval is about, as the transcript knows it. */
  toolItem: string | null;
}
export interface ConfirmDialog extends DialogBase {
  method: "confirm";
  title: string;
  message: string;
}
export interface InputDialog extends DialogBase {
  method: "input";
  title: string;
  placeholder: string;
  secret: boolean;
}
export interface EditorDialog extends DialogBase {
  method: "editor";
  title: string;
  prefill: string;
}
export interface FormDialog extends DialogBase {
  method: "form";
  html: string;
}
export type Dialog = SelectDialog | ConfirmDialog | InputDialog | EditorDialog | FormDialog;

export type Answer = { value: string } | { confirmed: boolean } | { cancelled: true } | { data: Record<string, string | number | string[]> };

export interface Toast {
  id: number;
  level: "info" | "warning" | "error";
  text: string;
}

export interface Login {
  provider: string;
  name: string;
  /** Where the browser went; shown so it can be opened again. */
  url: string | null;
  instructions: string | null;
  progress: string | null;
  error: string | null;
}

export interface Chat {
  id: string;
  title: string;
  at: number;
}

export interface ModelRow {
  provider: string;
  id: string;
  name: string;
  current: boolean;
  recent: boolean;
}

export interface LoginProvider {
  id: string;
  name: string;
  available: boolean;
  authenticated: boolean;
}

type Rec = Record<string, unknown>;

export const agent = createStore<AgentStatus>({ state: "starting" });
export const items = new Keyed<Item>();
export const order = createStore<readonly string[]>([]);
export const session = createStore<Session>({ id: "", ready: false, model: null, thinking: "", thinkingLevels: [], context: null, problem: null });
const IDLE: Run = { busy: false, since: 0, note: null, phase: "model", phaseSince: 0, tools: [] };
export const run = createStore<Run>(IDLE);
export const queue = createStore<Queue>({ steering: [], followUp: [], live: 0 });
export const todos = createStore<readonly TodoPhase[]>([]);
export const subagents = createStore<readonly Subagent[]>([]);
export const dialogs = createStore<readonly Dialog[]>([]);
export const commands = createStore<readonly SlashCommand[]>([]);
export const toasts = createStore<readonly Toast[]>([]);
export const login = createStore<Login | null>(null);
export const chats = createStore<readonly Chat[]>([]);
/** Text the composer should take over: a queue taken back, or what an extension sets. */
export const handed = createStore<{ text: string; n: number } | null>(null);
/** Lines extensions keep over the composer. */
export const widgets = createStore<readonly string[]>([]);

// ---------- reading frames

const isRec = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (v: unknown): string => (typeof v === "string" ? v : "");
const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const strings = (v: unknown): string[] => list(v).filter((x): x is string => typeof x === "string");

/** The text of a message's content, whichever of its two shapes it has. */
export function textOf(content: unknown): string {
  if (typeof content === "string") return content;
  let text = "";
  for (const block of list(content)) if (isRec(block) && block.type === "text") text += (text ? "\n" : "") + str(block.text);
  return text;
}

export function imagesOf(content: unknown): Img[] {
  const images: Img[] = [];
  for (const block of list(content)) if (isRec(block) && block.type === "image" && typeof block.data === "string") images.push({ mimeType: str(block.mimeType) || "image/png", data: block.data });
  return images;
}

/** Electron wraps what the main process throws; the user wants only the reason. */
export function errorText(e: unknown): string {
  const text = e instanceof Error ? e.message : String(e);
  return text.replace(/^Error invoking remote method '[^']*': (Error: )?/, "");
}

async function call<T = Rec>(command: Omit<RpcFrame, "id">): Promise<T> {
  const answer = await window.yard.agent.request(command);
  // The whole response frame or only its data: both are read.
  return (isRec(answer) && answer.type === "response" ? answer.data : answer) as T;
}

// ---------- the transcript

/** Message ids start over with every omp process; the epoch keeps item ids apart. */
let epoch = 0;
let serial = 0;
/** Items made for a streaming message, so its end can settle them. */
const ofMessage = new Map<string, string[]>();
/** Sent items still waiting for omp to record them. */
let waiting: string[] = [];
let lastError = "";

function push(item: Item): void {
  items.set(item.id, item);
  order.set((ids) => [...ids, item.id]);
}

function change<K extends Item["kind"]>(id: string, kind: K, patch: (was: Extract<Item, { kind: K }>) => Partial<Extract<Item, { kind: K }>>): void {
  const was = items.get(id);
  if (was?.kind === kind) items.set(id, { ...was, ...patch(was as Extract<Item, { kind: K }>) } as Item);
}

function notice(level: NoticeItem["level"], text: string, more: Pick<NoticeItem, "detail" | "offer"> = {}): void {
  if (text.trim()) push({ kind: "notice", id: `n:${++serial}`, level, text: text.trim(), ...more });
}

function clearTranscript(): void {
  items.clear();
  order.set([]);
  ofMessage.clear();
  waiting = [];
  lastError = "";
  epoch += 1;
}

const toolId = (callId: string): string => `tool:${callId}`;

/** Arguments the model left at null say nothing. */
function args(raw: unknown): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  if (isRec(raw)) for (const [k, v] of Object.entries(raw)) if (v !== null && v !== undefined) out[k] = v;
  return out;
}

function tool(callId: string, name: string, status: ToolStatus, rawArgs: unknown): ToolItem {
  return { kind: "tool", id: toolId(callId), callId, name, args: args(rawArgs), status, output: "", images: [], details: {}, diffs: [], startedAt: Date.now(), ms: null, byUser: false };
}

/** A shell's trace of every process is large and never shown. */
function details(raw: unknown): Record<string, unknown> {
  if (!isRec(raw)) return {};
  const { trace: _trace, ...rest } = raw;
  return rest;
}

function diffs(raw: unknown): FileDiff[] {
  return list(raw).flatMap((f) => (isRec(f) && typeof f.diff === "string" ? [{ path: str(f.path), diff: f.diff }] : []));
}

function finishTool(callId: string, name: string, result: unknown, isError: boolean, live: boolean): void {
  const id = toolId(callId);
  const r = isRec(result) ? result : {};
  if (!items.has(id)) push(tool(callId, name, "running", {}));
  change(id, "tool", (was) => {
    const d = details(r.details);
    const wall = num(d.wallTimeMs);
    return {
      status: isError ? "error" : "done",
      output: textOf(r.content),
      images: imagesOf(r.content),
      details: d,
      diffs: typeof d.diff === "string" ? [{ path: str(d.path), diff: d.diff }] : was.diffs,
      ms: wall || (live ? Date.now() - was.startedAt : null),
    };
  });
  if (name === "todo" && isRec(r.details)) setTodos(r.details.phases);
}

function setTodos(raw: unknown): void {
  const phases = list(raw).flatMap((p) => {
    if (!isRec(p)) return [];
    const tasks = list(p.tasks).flatMap((t) => (isRec(t) && typeof t.content === "string" ? [{ content: t.content, status: (str(t.status) || "pending") as Todo["status"] }] : []));
    return tasks.length ? [{ name: str(p.name), tasks }] : [];
  });
  todos.set(phases);
}

/** One block of an assistant message, final. */
function settle(mid: string, i: number, block: Rec): string | null {
  const id = `${mid}:${i}`;
  if (block.type === "text" || (block.type === "thinking" && block.narration === true)) {
    const text = str(block.type === "text" ? block.text : block.thinking);
    if (!text.trim()) return null;
    if (items.has(id)) change(id, "text", () => ({ text, streaming: false }));
    else push({ kind: "text", id, text, streaming: false });
    return id;
  }
  if (block.type === "thinking") {
    const text = str(block.thinking);
    const was = items.get(id);
    const ms = num(block.duration) || (was?.kind === "thinking" ? was.ms : null);
    if (!worthALine(text, ms)) return null;
    if (was) change(id, "thinking", () => ({ text, streaming: false, ms }));
    else push({ kind: "thinking", id, text, streaming: false, startedAt: 0, ms });
    return id;
  }
  if (block.type === "image") {
    if (!items.has(id)) push({ kind: "picture", id, images: imagesOf([block]) });
    return id;
  }
  if (block.type === "toolCall") {
    const callId = str(block.id);
    if (items.has(toolId(callId))) change(toolId(callId), "tool", (was) => ({ name: str(block.name) || was.name, args: args(block.arguments) }));
    else push(tool(callId, str(block.name), "pending", block.arguments));
    return toolId(callId);
  }
  return null;
}

function settleAssistant(mid: string, m: Rec): void {
  const kept = new Set<string>();
  list(m.content).forEach((block, i) => {
    const id = isRec(block) ? settle(mid, i, block) : null;
    if (id) kept.add(id);
  });
  // What streamed but is not in the final message (an empty thought, a block omp rewrote) goes.
  const gone = (ofMessage.get(mid) ?? []).filter((id) => !kept.has(id));
  if (gone.length) {
    for (const id of gone) items.delete(id);
    order.set((ids) => ids.filter((id) => !gone.includes(id)));
  }
  ofMessage.delete(mid);
  if (m.stopReason === "error") failed(str(m.errorMessage) || "The model did not answer.", num(m.errorStatus));
}

function failed(message: string, status: number): void {
  if (message === lastError) return;
  lastError = message;
  const signedOut = status === 401 || status === 403 || /\b(unauthori[sz]ed|not (logged|signed) in|no api key|credentials?|authenticat)/i.test(message);
  notice("error", message, { offer: signedOut ? "sign-in" : "retry" });
}

/** XML the model reads around a notice is not for the user. */
function plain(text: string): string {
  return text.replace(/<\/?[a-z][\w-]*(\s[^<>]*)?>/gi, "").trim();
}

/** A message as omp records it: from the transcript, or one that just ended. */
function ingest(mid: string, m: Rec, live: boolean): void {
  switch (m.role) {
    case "user":
      if (m.synthetic !== true) push({ kind: "user", id: `u:${mid}`, text: textOf(m.content), images: imagesOf(m.content), fromEditor: false, state: "sent" });
      break;
    case "assistant":
      settleAssistant(mid, m);
      break;
    case "toolResult":
      finishTool(str(m.toolCallId), str(m.toolName), m, m.isError === true, live);
      break;
    case "bashExecution":
    case "pythonExecution": {
      const shell = m.role === "bashExecution";
      const exit = num(m.exitCode);
      push({ ...tool(`${mid}`, shell ? "bash" : "eval", m.cancelled === true ? "cancelled" : exit ? "error" : "done", shell ? { command: m.command } : { code: m.code }), output: str(m.output), images: imagesOf(m.images), byUser: true });
      break;
    }
    case "custom":
    case "hookMessage":
      if (m.display === true) notice("info", plain(textOf(m.content)));
      break;
    case "compactionSummary":
      notice("info", "Earlier messages were summarised to make room.", { detail: str(m.shortSummary) || str(m.summary) });
      break;
    case "branchSummary":
      notice("info", "Summary of another branch of this chat.", { detail: str(m.summary) });
      break;
    case "fileMention": {
      const names = list(m.files).flatMap((f) => (isRec(f) ? [str(f.path)] : []));
      if (names.length) notice("info", `Attached ${names.join(", ")}`);
      break;
    }
  }
}

// ---------- streaming

function track(mid: string, id: string): void {
  const ids = ofMessage.get(mid);
  if (!ids) ofMessage.set(mid, [id]);
  else if (!ids.includes(id)) ids.push(id);
}

/** A thought without words leaves its time behind, and only when that says something. */
function worthALine(text: string, ms: number | null): boolean {
  return text.trim() !== "" || (ms ?? 0) >= 1000;
}

/** A thought is over: `duration` is the model's own count, which also covers what it thought before its first frame. */
function endThought(id: string, text: string | null, duration: number): void {
  const was = items.get(id);
  if (was?.kind !== "thinking") return;
  const ms = duration || was.ms || (was.startedAt ? Date.now() - was.startedAt : null);
  if (worthALine(text ?? was.text, ms)) items.set(id, { ...was, text: text ?? was.text, streaming: false, ms });
  else {
    items.delete(id);
    order.set((ids) => ids.filter((x) => x !== id));
  }
}

/** The run waits for something else now. Words from the model also mean that a retry got through. */
function phase(to: Phase): void {
  run.set((r) => {
    if (!r.busy) return r;
    const note = to === "thinking" || to === "writing" || to === "calling" ? null : r.note;
    return r.phase === to && r.note === note ? r : { ...r, phase: to, note, phaseSince: Date.now() };
  });
}

/** Arguments of a tool call as they stream, by item. */
const argsDraft = new Map<string, string>();
/** Which tool call a streaming block is. */
const toolAt = new Map<string, string>();

function onUpdate(f: RpcFrame): void {
  const ev = isRec(f.assistantMessageEvent) ? f.assistantMessageEvent : {};
  const mid = `${epoch}.${str(f.messageId) || "live"}`;
  const i = num(ev.contentIndex);
  const id = `${mid}:${i}`;
  // Without the delta projection every event carries the message so far, which then is the truth.
  const partial = isRec(ev.partial) ? list(ev.partial.content)[i] : undefined;
  const block = isRec(ev.block) ? ev.block : isRec(partial) ? partial : {};
  switch (ev.type) {
    case "start": {
      const stale = ofMessage.get(mid) ?? [];
      for (const s of stale) items.delete(s);
      if (stale.length) order.set((ids) => ids.filter((x) => !stale.includes(x)));
      ofMessage.delete(mid);
      break;
    }
    case "text_start":
    case "thinking_start": {
      const text = ev.type === "text_start" || block.narration === true;
      if (!items.has(id)) push(text ? { kind: "text", id, text: "", streaming: true } : { kind: "thinking", id, text: "", streaming: true, startedAt: Date.now(), ms: null });
      track(mid, id);
      phase(text ? "writing" : "thinking");
      break;
    }
    case "text_delta":
    case "thinking_delta": {
      const was = items.get(id);
      const whole = isRec(partial) ? str(partial.text ?? partial.thinking) : null;
      if (!was) {
        push(ev.type === "text_delta" ? { kind: "text", id, text: whole ?? str(ev.delta), streaming: true } : { kind: "thinking", id, text: whole ?? str(ev.delta), streaming: true, startedAt: Date.now(), ms: null });
        track(mid, id);
      } else if (was.kind === "text" || was.kind === "thinking") {
        // Some providers open a block with empty deltas: nothing changed, nothing redraws.
        const text = whole ?? was.text + str(ev.delta);
        if (text !== was.text) items.set(id, { ...was, text });
      }
      // A thought told as narration is text here.
      phase(items.get(id)?.kind === "text" ? "writing" : "thinking");
      break;
    }
    case "text_end":
      change(id, "text", () => ({ text: str(ev.content), streaming: false }));
      phase("model");
      break;
    case "thinking_end":
      change(id, "text", () => ({ text: str(ev.content), streaming: false }));
      endThought(id, str(ev.content), num(block.duration));
      phase("model");
      break;
    case "toolcall_start": {
      const callId = str(block.id);
      if (!callId) break;
      toolAt.set(id, toolId(callId));
      if (!items.has(toolId(callId))) push(tool(callId, str(block.name), "pending", {}));
      track(mid, toolId(callId));
      phase("calling");
      break;
    }
    case "toolcall_delta": {
      const at = toolAt.get(id);
      if (at) argsDraft.set(at, (argsDraft.get(at) ?? "") + str(ev.delta));
      break;
    }
    case "toolcall_end": {
      const call = isRec(ev.toolCall) ? ev.toolCall : {};
      const at = toolId(str(call.id));
      toolAt.delete(id);
      argsDraft.delete(at);
      if (items.has(at)) change(at, "tool", () => ({ name: str(call.name), args: args(call.arguments) }));
      else push(tool(str(call.id), str(call.name), "pending", call.arguments));
      track(mid, at);
      break;
    }
    case "image_end":
      if (isRec(ev.content) && !items.has(id)) {
        push({ kind: "picture", id, images: imagesOf([ev.content]) });
        track(mid, id);
      }
      break;
  }
}

/** What the user sent becomes the message omp recorded, in the place it already has. */
function recorded(mid: string, m: Rec): void {
  if (m.synthetic === true) return;
  const text = textOf(m.content);
  const sent = waiting.shift();
  if (sent) {
    // A command or a skill expands to its whole prompt; what the user typed stays.
    change(sent, "user", (was) => ({ state: "sent", text: was.text.startsWith("/") ? was.text : text }));
    return;
  }
  push({ kind: "user", id: `u:${mid}`, text, images: imagesOf(m.content), fromEditor: false, state: "sent" });
  remember(text);
}

function endRun(): void {
  run.set(IDLE);
  argsDraft.clear();
  toolAt.clear();
  // Whatever still looks alive was cut off.
  for (const id of order.get().slice(-200)) {
    const it = items.get(id);
    if (it?.kind === "tool" && (it.status === "pending" || it.status === "running")) items.set(id, { ...it, status: "cancelled" });
    else if (it?.kind === "text" && it.streaming) items.set(id, { ...it, streaming: false });
    else if (it?.kind === "thinking" && it.streaming) endThought(id, null, 0);
  }
}

/** The run goes on, or starts in `from`. A note stands over the phase until the model speaks again. */
function begin(note: string | null = null, from: Phase = "model"): void {
  const was = run.get();
  const now = Date.now();
  if (!was.busy) run.set({ busy: true, since: now, note, phase: from, phaseSince: now, tools: [] });
  else if (was.note !== note) run.set({ ...was, note, phaseSince: now });
}

function toolRuns(id: string, runs: boolean): void {
  run.set((r) => {
    if (!r.busy || r.tools.includes(id) === runs) return r;
    const tools = runs ? [...r.tools, id] : r.tools.filter((t) => t !== id);
    // After the last tool its results go back to the model. A tool that joins others does not start the wait over.
    const to: Phase = tools.length ? "tool" : "model";
    return { ...r, tools, phase: to, phaseSince: r.phase === to ? r.phaseSince : Date.now() };
  });
}

function setQueue(f: Rec): void {
  queue.set({ steering: strings(f.steering), followUp: strings(f.followUp), live: num(f.liveSteered) });
}

function onSubagent(f: RpcFrame): void {
  const p = isRec(f.payload) ? f.payload : {};
  const progress = isRec(p.progress) ? p.progress : {};
  const id = str(p.id) || str(progress.id);
  if (!id) return;
  const was = subagents.get().find((s) => s.id === id);
  const status = str(f.type === "subagent_lifecycle" ? p.status : progress.status);
  const recent = [...strings(progress.recentOutput)].pop() ?? "";
  const lastTool = [...list(progress.recentTools)].pop();
  const next: Subagent = {
    id,
    agent: str(p.agent) || was?.agent || "agent",
    what: str(p.description) || str(progress.description) || str(p.assignment) || was?.what || "",
    status: status === "completed" || status === "failed" || status === "aborted" ? status : "running",
    doing: (isRec(lastTool) ? str(lastTool.intent) || str(lastTool.tool) || str(lastTool.name) : str(lastTool)) || recent || was?.doing || "",
    ms: num(progress.durationMs) || was?.ms || 0,
  };
  subagents.set((all) => (was ? all.map((s) => (s.id === id ? next : s)) : [...all, next]));
}

function toast(level: Toast["level"], text: string): void {
  const id = ++serial;
  toasts.set((all) => [...all.slice(-2), { id, level, text }]);
  setTimeout(() => toasts.set((all) => all.filter((t) => t.id !== id)), level === "error" ? 9000 : 5000);
}

export function dismissToast(id: number): void {
  toasts.set((all) => all.filter((t) => t.id !== id));
}

const widgetLines = new Map<string, string[]>();

function onUi(f: RpcFrame): void {
  const id = str(f.id);
  switch (f.method) {
    case "select": {
      const options = strings(f.options);
      const call = str(f.parentToolCallId) || str(f.toolCallId);
      dialogs.set((all) => [
        ...all,
        {
          id,
          method: "select",
          title: str(f.title),
          options,
          descriptions: options.map((_, i) => {
            const d = list(f.optionDetails)[i];
            return isRec(d) ? str(d.description) || undefined : undefined;
          }),
          initial: num(f.initialIndex),
          marker: f.selectionMarker === "radio" || f.selectionMarker === "checkbox" ? f.selectionMarker : null,
          checked: list(f.checkedIndices).map(num),
          markable: typeof f.markableCount === "number" ? f.markableCount : options.length,
          approval: f.approval === true,
          toolItem: call && items.has(toolId(call)) ? toolId(call) : null,
        },
      ]);
      break;
    }
    case "confirm":
      dialogs.set((all) => [...all, { id, method: "confirm", title: str(f.title), message: str(f.message) }]);
      break;
    case "input":
      dialogs.set((all) => [...all, { id, method: "input", title: str(f.title), placeholder: str(f.placeholder), secret: f.secret === true }]);
      break;
    case "editor":
      dialogs.set((all) => [...all, { id, method: "editor", title: str(f.title), prefill: str(f.prefill) }]);
      break;
    case "form":
      dialogs.set((all) => [...all, { id, method: "form", html: str(f.html) }]);
      break;
    case "ask":
      // Never asked for (set_ask_dialog stays off); answered so that nothing waits on it.
      window.yard.agent.send({ type: "extension_ui_response", id, cancelled: true });
      break;
    case "cancel":
      dialogs.set((all) => all.filter((d) => d.id !== str(f.targetId)));
      break;
    case "notify": {
      const level = f.notifyType === "error" || f.notifyType === "warning" ? f.notifyType : "info";
      if (login.get()) login.set((l) => l && { ...l, progress: str(f.message) });
      else toast(level, str(f.message));
      break;
    }
    case "open_url": {
      const url = str(f.launchUrl) || str(f.url);
      login.set((l) => l && { ...l, url, instructions: str(f.instructions) || null });
      window.yard.openExternal(url);
      break;
    }
    case "set_editor_text":
      handed.set({ text: str(f.text), n: ++serial });
      break;
    case "setWidget": {
      const lines = strings(f.widgetLines);
      if (lines.length) widgetLines.set(str(f.widgetKey), lines);
      else widgetLines.delete(str(f.widgetKey));
      widgets.set([...widgetLines.values()].flat());
      break;
    }
  }
}

export function answer(id: string, response: Answer): void {
  window.yard.agent.send({ type: "extension_ui_response", id, ...response });
  dialogs.set((all) => all.filter((d) => d.id !== id));
}

function onFrame(f: RpcFrame): void {
  if (reading) {
    held.push(f);
    return;
  }
  const mid = `${epoch}.${str(f.messageId) || `m${++serial}`}`;
  const m = isRec(f.message) ? f.message : {};
  switch (f.type) {
    case "agent_start":
      lastError = "";
      begin();
      phase("model");
      break;
    case "turn_start":
      phase("model");
      break;
    case "agent_end":
      if (f.isTerminal !== false) {
        endRun();
        void usage();
      } else if (f.awaitingAsyncWork === true) {
        begin("Waiting for work in the background");
      }
      break;
    case "message_start":
      if (m.role === "user") recorded(mid, m);
      break;
    case "message_update":
      onUpdate(f);
      break;
    case "message_end":
      if (m.role === "assistant") {
        settleAssistant(mid, m);
        if (m.stopReason === "aborted") notice("info", "Stopped.");
      } else if (m.role !== "user") {
        ingest(mid, m, true);
      }
      break;
    case "tool_execution_start": {
      const id = toolId(str(f.toolCallId));
      if (items.has(id)) change(id, "tool", (was) => ({ status: "running", startedAt: Date.now(), args: Object.keys(args(f.args)).length ? args(f.args) : was.args }));
      else push(tool(str(f.toolCallId), str(f.toolName), "running", f.args));
      toolRuns(id, true);
      break;
    }
    case "tool_execution_update": {
      const partial = isRec(f.partialResult) ? f.partialResult : {};
      change(toolId(str(f.toolCallId)), "tool", () => ({ output: textOf(partial.content) }));
      break;
    }
    case "tool_stream_update": {
      const update = isRec(f.update) ? f.update : {};
      const id = toolId(str(f.toolCallId));
      if (!items.has(id)) push(tool(str(f.toolCallId), str(f.toolName), "pending", {}));
      change(id, "tool", () => ({ diffs: diffs(update.files) }));
      break;
    }
    case "tool_execution_end":
      finishTool(str(f.toolCallId), str(f.toolName), f.result, f.isError === true, true);
      toolRuns(toolId(str(f.toolCallId)), false);
      break;
    case "queue_update":
      setQueue(f);
      break;
    case "todo_updated":
      setTodos(f.phases);
      break;
    case "todo_auto_clear":
      todos.set([]);
      break;
    case "subagent_lifecycle":
    case "subagent_progress":
      onSubagent(f);
      break;
    case "extension_ui_request":
      onUi(f);
      break;
    case "prompt_result":
      if (f.status === "error" && isRec(f.error)) failed(str(f.error.message), num(f.error.httpStatus));
      if (f.sessionSettled === true) endRun();
      break;
    case "session_settled":
      endRun();
      void usage();
      break;
    case "auto_compaction_start":
    case "manual_compaction_start":
      begin("Making room in the conversation");
      break;
    case "auto_compaction_end":
    case "manual_compaction_end":
      if (run.get().busy) begin();
      if (f.type === "manual_compaction_end") endRun();
      if (str(f.errorMessage) && f.skipped !== true && f.aborted !== true) notice("warning", `Making room failed: ${str(f.errorMessage)}`);
      void usage();
      break;
    case "auto_retry_start":
      begin(`Trying again (${num(f.attempt)} of ${num(f.maxAttempts)})`);
      break;
    case "auto_retry_end":
      if (run.get().busy) begin();
      break;
    case "retry_fallback_applied":
      notice("info", `${str(f.from)} did not answer. Going on with ${str(f.to)}.`);
      void state();
      break;
    case "model_changed":
    case "config_update":
    case "thinking_level_changed":
      void state();
      break;
    case "available_commands_update":
      setCommands(f.commands);
      break;
    case "command_output":
      notice("info", str(f.text));
      break;
    case "notice":
      if (f.level === "error") notice("error", str(f.message));
      else toast(f.level === "warning" ? "warning" : "info", str(f.message));
      break;
    case "extension_error":
      toast("warning", `An extension failed: ${str(f.error)}`);
      break;
  }
}

// ---------- state the agent keeps

function setCommands(raw: unknown): void {
  commands.set(
    list(raw).flatMap((c) => (isRec(c) && typeof c.name === "string" ? [{ name: c.name, description: str(c.description), hint: isRec(c.input) ? str(c.input.hint) : "", source: str(c.source) }] : [])),
  );
}

function setState(s: Rec): void {
  const m = isRec(s.model) ? s.model : null;
  const c = isRec(s.contextUsage) ? s.contextUsage : null;
  session.set((was) => ({
    ...was,
    id: str(s.sessionId) || was.id,
    model: m ? { provider: str(m.provider), id: str(m.id), name: str(m.name) || str(m.id), images: strings(m.input).includes("image") } : null,
    thinking: str(s.configuredThinkingLevel) || str(s.thinkingLevel),
    thinkingLevels: strings(s.thinkingLevels),
    context: c && num(c.contextWindow) ? { tokens: num(c.tokens), window: num(c.contextWindow), percent: num(c.percent) } : was.context,
  }));
  if (isRec(s.queuedMessages)) setQueue(s.queuedMessages);
  setTodos(s.todoPhases);
  if (s.isStreaming === true || s.isCompacting === true) begin(s.isCompacting === true ? "Making room in the conversation" : null);
}

async function state(): Promise<void> {
  try {
    setState(await call({ type: "get_state" }));
  } catch {
    // The next change asks again.
  }
}

/** How full the context is. Counted by omp over every message, so asked for after a turn, not polled. */
async function usage(): Promise<void> {
  try {
    const stats = await call({ type: "get_session_stats" });
    const c = isRec(stats.contextUsage) ? stats.contextUsage : null;
    if (c && num(c.contextWindow)) session.set((was) => ({ ...was, context: { tokens: num(c.tokens), window: num(c.contextWindow), percent: num(c.percent) } }));
  } catch {
    // Kept as it was.
  }
}

async function transcript(): Promise<Rec[]> {
  try {
    const all: Rec[] = [];
    let cursor: string | undefined;
    do {
      const page = await call<{ messages: Rec[]; nextCursor?: string }>({ type: "get_messages_page", cursor, limit: 200 });
      all.push(...page.messages);
      cursor = page.nextCursor;
    } while (cursor);
    return all;
  } catch {
    // Busy, changed between pages, or an omp without pages: the whole of it at once.
    return (await call<{ messages: Rec[] }>({ type: "get_messages" })).messages;
  }
}

/** While the transcript is read, live frames wait so that they land after it. */
let reading = false;
let held: RpcFrame[] = [];
let round = 0;

async function sync(): Promise<void> {
  const mine = ++round;
  reading = true;
  held = [];
  session.set((s) => ({ ...s, ready: false, problem: null }));
  try {
    // Deltas instead of the whole message with every token; an omp that can't simply keeps sending both.
    await call({ type: "set_event_filter", events: null, messageUpdates: "delta" }).catch(() => undefined);
    await call({ type: "set_subagent_subscription", level: "progress" }).catch(() => undefined);
    const s = await call({ type: "get_state" });
    const messages = await transcript();
    if (mine !== round) return;
    clearTranscript();
    run.set(IDLE);
    subagents.set([]);
    dialogs.set([]);
    setState(s);
    const mark = epoch;
    messages.forEach((m, i) => ingest(`${mark}.h${i}`, m, false));
    if (!run.get().busy) endRun();
    session.set((was) => ({ ...was, ready: true }));
    void call({ type: "get_available_commands" }).then((r) => setCommands(r.commands), () => undefined);
  } catch (e) {
    if (mine === round) session.set((was) => ({ ...was, problem: errorText(e) }));
  } finally {
    if (mine === round) {
      reading = false;
      const late = held;
      held = [];
      for (const f of late) onFrame(f);
    }
  }
}

function onStatus(status: AgentStatus): void {
  const was = agent.get();
  agent.set(status);
  if (status.state === "running") {
    if (was.state !== "running" || was.sessionId !== status.sessionId || !session.get().ready) void sync();
  } else {
    round += 1;
    reading = false;
    session.set((s) => ({ ...s, ready: false }));
    dialogs.set([]);
    login.set(null);
    endRun();
  }
}

/** Connects the panel to the agent. Called once; answers how to disconnect. */
export function connect(): () => void {
  const offStatus = window.yard.agent.onStatus(onStatus);
  const offFrame = window.yard.agent.onFrame(onFrame);
  void window.yard.agent.status().then(onStatus);
  return () => {
    offStatus();
    offFrame();
  };
}

export function restart(): void {
  agent.set({ state: "starting" });
  void window.yard.agent.restart();
}

// ---------- what the user does

/** Where this project's chats and prompts are remembered. */
let project = "";

function stored<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(`${key}:${project}`);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

function store(key: string, value: unknown): void {
  localStorage.setItem(`${key}:${project}`, JSON.stringify(value));
}

export function setProject(path: string): void {
  project = path;
  chats.set(stored<Chat[]>("yard.chats", []));
}

/** Earlier prompts of this project, oldest first. */
export function prompts(): string[] {
  return stored<string[]>("yard.prompts", []);
}

function remember(text: string): void {
  const id = session.get().id;
  if (!text.trim() || !id) return;
  const known = chats.get().find((c) => c.id === id);
  const title = known?.title ?? text.trim().split("\n")[0]!.slice(0, 80);
  const next = [{ id, title, at: Date.now() }, ...chats.get().filter((c) => c.id !== id)].slice(0, 50);
  chats.set(next);
  store("yard.chats", next);
}

export async function send(text: string, images: Img[], how: "steer" | "followUp" = "steer", fromEditor = false): Promise<void> {
  const message = text.trim();
  if (!message && !images.length) return;
  const all = prompts().filter((p) => p !== message);
  if (message) store("yard.prompts", [...all, message].slice(-100));
  const content = images.length ? { images: images.map((i) => ({ type: "image", ...i })) } : {};
  if (run.get().busy) {
    // It shows as a queued message until the agent takes it.
    await call({ type: "prompt", message, ...content, streamingBehavior: how });
    return;
  }
  const id = `sent:${++serial}`;
  push({ kind: "user", id, text: message, images, fromEditor, state: "sending" });
  waiting.push(id);
  remember(message);
  begin(null, "sending");
  try {
    const ack = await call<Rec | undefined>({ type: "prompt", message, ...content });
    if (isRec(ack) && ack.agentInvoked === false) {
      // A command that ran without the model: nothing more comes for it.
      waiting = waiting.filter((w) => w !== id);
      change(id, "user", () => ({ state: "sent" }));
      endRun();
      void state();
    }
  } catch (e) {
    waiting = waiting.filter((w) => w !== id);
    change(id, "user", () => ({ state: "failed", error: errorText(e) }));
    endRun();
  }
}

/** Stops the agent. What was still queued comes back as text for the composer. */
export async function stop(): Promise<void> {
  try {
    const back = await call<{ steering?: { text: string }[]; followUp?: { text: string }[] }>({ type: "abort_and_restore_queue" });
    const texts = [...(back.steering ?? []), ...(back.followUp ?? [])].map((m) => m.text).filter(Boolean);
    if (texts.length) handed.set({ text: texts.join("\n\n"), n: ++serial });
  } catch {
    await call({ type: "abort" }).catch((e: unknown) => toast("error", errorText(e)));
  }
}

export async function removeQueued(message: string, from: "steering" | "followUp"): Promise<void> {
  await call({ type: "remove_queued_message", message, queue: from }).catch((e: unknown) => toast("error", errorText(e)));
}

/** A message waiting for the end goes to the agent now. */
export async function promoteQueued(message: string): Promise<void> {
  await call({ type: "promote_queued_message", message }).catch((e: unknown) => toast("error", errorText(e)));
}

export async function newChat(): Promise<void> {
  try {
    const r = await call<{ cancelled?: boolean }>({ type: "new_session" });
    if (!r?.cancelled) await sync();
  } catch (e) {
    toast("error", errorText(e));
  }
}

export async function openChat(id: string): Promise<void> {
  try {
    const r = await call<{ cancelled?: boolean }>({ type: "switch_session", sessionId: id });
    if (!r?.cancelled) await sync();
  } catch (e) {
    // A chat whose file is gone can't come back; it leaves the list.
    const next = chats.get().filter((c) => c.id !== id);
    chats.set(next);
    store("yard.chats", next);
    toast("error", errorText(e));
  }
}

export async function models(query: string): Promise<ModelRow[]> {
  const r = await call<{ rows?: Rec[]; recent?: number }>({ type: "get_model_picker", query, limit: 60 });
  return (r.rows ?? []).flatMap((row, i) => (typeof row.id === "string" && !row.role ? [{ provider: str(row.provider), id: row.id, name: str(row.name) || row.id, current: row.current === true, recent: i < num(r.recent) }] : []));
}

export async function setModel(provider: string, modelId: string): Promise<void> {
  try {
    await call({ type: "set_model", provider, modelId });
    await state();
  } catch (e) {
    toast("error", errorText(e));
  }
}

export async function setThinking(level: string): Promise<void> {
  try {
    await call({ type: "set_thinking_level", level });
    await state();
  } catch (e) {
    toast("error", errorText(e));
  }
}

export async function cancelSubagent(id: string): Promise<void> {
  await call({ type: "cancel_subagent", subagentId: id }).catch((e: unknown) => toast("error", errorText(e)));
}

export async function loginProviders(): Promise<LoginProvider[]> {
  const r = await call<{ providers?: LoginProvider[] }>({ type: "get_login_providers" });
  return (r.providers ?? []).filter((p) => p.available);
}

/** omp's own sign-in: it opens the provider's page and may ask for a code. */
export async function signIn(provider: string, name: string): Promise<void> {
  login.set({ provider, name, url: null, instructions: null, progress: null, error: null });
  try {
    await call({ type: "login", providerId: provider });
    login.set(null);
    toast("info", `Signed in to ${name}.`);
    await state();
  } catch (e) {
    login.set((l) => l && { ...l, error: errorText(e) });
  }
}

export function cancelLogin(): void {
  login.set(null);
}
