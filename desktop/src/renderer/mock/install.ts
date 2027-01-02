// A stand-in for the main process, for looking at the window in a browser on the dev server: `?scene=tools`.
// Its frames have the shapes a real omp 19.9 sent (recorded on 30 Dec 2026). Never part of a build.
// `?scene=summary` and `?scene=thinking` play a turn with the pauses measured there: a model that thinks in silence
// and then tells one headline (openai-codex), and one whose thoughts stream as words (anthropic).

import type { AgentStatus, RpcFrame, ServerStatus, YardApi } from "../../shared/ipc";

type Rec = Record<string, unknown>;

const scene = new URLSearchParams(location.search).get("scene") ?? "empty";
const frameListeners = new Set<(f: RpcFrame) => void>();
const emit = (f: RpcFrame): void => frameListeners.forEach((fn) => fn(f));
const sleep = (ms: number): Promise<void> => {
  const { promise, resolve } = Promise.withResolvers<void>();
  setTimeout(resolve, ms);
  return promise;
};

let n = 0;
const user = (text: string): Rec => ({ role: "user", content: [{ type: "text", text }], timestamp: 0 });
const said = (text: string, more: Rec = {}): Rec => ({ role: "assistant", content: [{ type: "text", text }], stopReason: "stop", ...more });
function called(name: string, args: Rec, text: string, details: Rec = {}, isError = false): Rec[] {
  const id = `call_${++n}`;
  return [
    { role: "assistant", content: [{ type: "toolCall", id, name, arguments: args }], stopReason: "toolUse" },
    { role: "toolResult", toolCallId: id, toolName: name, content: [{ type: "text", text }], details, isError },
  ];
}
/** A Yard tool as omp runs it: a shell line, with the tool's own result in the details. */
function yard(tool: string, args: Rec, text: string, content: Rec[] = [{ type: "text", text }]): Rec[] {
  return called("bash", { command: `mcp__yard_${tool} -j '${JSON.stringify(args)}'` }, text, { wallTimeMs: 420, toolCommands: [{ tool: `mcp__yard_${tool}`, mode: "execute", exitCode: 0, args, inner: { serverName: "yard", mcpToolName: tool, rawContent: content } }] });
}

/** A thought as the transcript keeps it: `duration` is the model's own count, `summary` marks the headline of one told in short. */
const thought = (thinking: string, more: Rec = {}): Rec => ({ type: "thinking", thinking, ...more });
const pondered = (...blocks: Rec[]): Rec => ({ role: "assistant", content: blocks, stopReason: "toolUse" });

/** A picture that looks like a render, drawn here so that no file is needed. */
function render(): string {
  const c = document.createElement("canvas");
  c.width = 720;
  c.height = 480;
  const g = c.getContext("2d")!;
  const sky = g.createRadialGradient(360, 190, 20, 360, 240, 420);
  sky.addColorStop(0, "#2a2a2a");
  sky.addColorStop(1, "#141414");
  g.fillStyle = sky;
  g.fillRect(0, 0, 720, 480);
  g.fillStyle = "#ff6a1f";
  g.beginPath();
  g.roundRect(250, 150, 220, 60, 10);
  g.fill();
  g.fillStyle = "#d9571a";
  g.beginPath();
  g.roundRect(330, 210, 60, 150, 8);
  g.fill();
  g.beginPath();
  g.arc(360, 360, 52, 0, Math.PI);
  g.lineWidth = 26;
  g.strokeStyle = "#d9571a";
  g.stroke();
  return c.toDataURL("image/png").split(",")[1]!;
}

const CHECK = 'hook "Wall hook"  40 × 62 × 78 mm  21.4 cm³  27 g  thinnest wall 2.4 mm  overhang 310 mm²  on the bed 480 mm²\nwarning overhang: the hook\'s underside hangs over at 58° for 310 mm² at [0, 31, 12]  (fixable with `yard check --fix`)\nnote weight: 27 g of PETG\n';
const SLICE = "slice 7f3a\nplate 1: 1h 12m, 27 g, 9.1 m, 390 layers: hook\nwarning: the first layer is narrow; a brim helps it stick\n/Users/me/Yard/Hook/exports/hook.gcode.3mf\n";
const PREFLIGHT = JSON.stringify({ ready: true, items: [{ level: "ok", what: "printer", text: "P2S is online and idle" }, { level: "ok", what: "filament", text: "PETG is in slot A2" }, { level: "look", what: "plate", text: "Is the plate empty and clean?" }, { level: "warn", what: "amount", text: "The spool reports 12% left; this needs 27 g" }] });
const FORM = '<form><fieldset><legend>Which filament do you print with?</legend><label><input type="radio" name="filament" value="PLA" checked>PLA</label><label><input type="radio" name="filament" value="PETG">PETG</label><label><input type="radio" name="filament" value="ABS">ABS</label></fieldset><fieldset><legend>What may it use?</legend><label><input type="checkbox" name="aids" value="supports">Supports</label><label><input type="checkbox" name="aids" value="brim" checked>A brim</label></fieldset><label>How much does the bag weigh, in kg?<input type="number" name="kg" min="0.1" max="20" value="2" required></label><label>Anything else?<textarea name="note" placeholder="Where it hangs, what it has to clear"></textarea></label></form>';
const LONG = "Here is the hook.\n\n## What I made\n\n- A **back plate** of 40 × 78 mm, 5 mm thick, with two countersunk holes for 4 mm screws.\n- A hook arm that curves up 22 mm, so a strap can't slide off.\n- A rib under the arm: without it the arm bends 1.8 mm under 2 kg, with it `0.4 mm`.\n\n| Part | Size | Weight |\n| --- | --- | --- |\n| Wall hook | 40 × 62 × 78 mm | 27 g |\n\n```sh\nyard check --fix\n```\n\nPrinted on its back it needs no supports. Shall I slice it in PETG?";

function tools(): Rec[] {
  return [
    user("Design a wall hook for a 2 kg bag: 40 mm wide, two screw holes, printable without supports."),
    ...yard("state", {}, "Hook  /Users/me/Yard/Hook  (rev 3)\n(empty scene)"),
    ...yard("help", {}, "# Edits\n…"),
    ...yard("edit", { ops: [{ op: "add" }, { op: "add" }, { op: "add" }], label: "Make the hook" }, 'plate "Back plate" box  40 × 5 × 78 mm  x -20..20 y 0..5 z 0..78\narm "Arm" sweep  40 × 57 × 30 mm  x -20..20 y 5..62 z 0..30\nrib "Rib" wedge  6 × 40 × 24 mm  x -3..3 y 5..45 z 0..24'),
    ...yard("render", { view: "front" }, "", [{ type: "image", mimeType: "image/png", data: render() }]),
    ...yard("load", { ids: ["hook"], kg: 2 }, "2 kg bend it 0.4 mm at [0, 60, 20]; it holds about 31 kg, weakest at [0, 6, 22]\nan estimate: solid parts, firmly joined"),
    ...yard("tip", { ids: ["hook"] }, "it stands: 0.03 kg; it tips when it leans 38 degrees or is pushed with 0.2 N at 40 mm up, towards [0, 1, 0]"),
    ...yard("check", {}, CHECK),
    ...called("read", { path: "/Users/me/Yard/Hook/notes.md" }, "# Notes\nHangs in the hall."),
    ...called("edit", { path: "notes.md" }, "[notes.md]\n1:hello", { diff: "-2|Hangs in the hall.\n+2|Hangs in the hall, by the door.\n+3|Printed in PETG.", path: "/Users/me/Yard/Hook/notes.md" }),
    ...called("bash", { command: "ls -la exports" }, "total 8\n-rw-r--r--  1 me  staff  1204 Dec 30 19:22 hook.3mf\n\n\n[took 1.35s]", { wallTimeMs: 1345 }),
    ...yard("slice", { ids: ["hook"], material: "PETG", quality: "0.20mm Standard" }, SLICE),
    ...yard("preflight", { slice: "7f3a" }, PREFLIGHT),
    said(LONG),
  ];
}

const PROSE = "The bag pulls down at the tip of the arm, 57 mm from the wall, so the plate sees about 1.1 N·m.\n\nPrinted on its back the layers run along the arm, which is the strong way; standing up they would split where the arm meets the plate. The rib under the arm takes most of the bending, so it matters more than a thicker plate.\n\nTwo screws 50 mm apart share the load; the upper one pulls out, the lower one only presses.";

/** Thoughts read back from the transcript: one headline, three in a row, one without a word, and one told in full. */
function thoughts(): Rec[] {
  return [
    user("Design a wall hook for a 2 kg bag: 40 mm wide, two screw holes, printable without supports."),
    pondered(thought("**Orienting the hook**", { summary: true, duration: 5132 })),
    ...yard("state", {}, "Hook  /Users/me/Yard/Hook  (rev 3)\n(empty scene)"),
    pondered(thought("**Sizing the back plate**\n\nTwo M4 screws need 9 mm heads and 8 mm of plate around each.", { summary: true, duration: 3100 }), thought("**Checking the arm against 2 kg**", { summary: true, duration: 2200 }), thought("**Choosing the rib**", { summary: true, duration: 900 })),
    ...yard("edit", { ops: [{ op: "add" }, { op: "add" }, { op: "add" }], label: "Make the hook" }, 'plate "Back plate" box  40 × 5 × 78 mm\narm "Arm" sweep  40 × 57 × 30 mm\nrib "Rib" wedge  6 × 40 × 24 mm'),
    pondered(thought("", { summary: true, duration: 9800 })),
    said("The hook is in the project: a back plate, an arm and a rib under it."),
    user("Will it hold when it is printed on its back?"),
    pondered(thought(PROSE, { duration: 2800 }), thought("", { duration: 240 })),
    said("Yes. On its back the layers run along the arm, and the rib carries the bending."),
  ];
}

function history(): Rec[] {
  if (scene === "tools" || scene === "picture" || scene === "narrow") return tools();
  if (scene === "thoughts") return thoughts();
  if (scene === "error") return [user("Slice it in PETG."), ...called("bash", { command: "mcp__yard_slice --material PETG" }, "Bambu Studio is not installed: brew install --cask bambu-studio", {}, true), { role: "assistant", content: [], stopReason: "error", errorMessage: "529 overloaded_error: the model is overloaded. Try again in a moment.", errorStatus: 529 }];
  if (scene === "long") return Array.from({ length: 200 }, (_, i) => [user(`Change ${i + 1}: make the arm ${20 + i} mm long.`), ...yard("edit", { ops: [{ op: "set" }] }, 'arm "Arm" sweep  40 × 57 × 30 mm'), said(`Done: the arm is **${20 + i} mm** long now. ${LONG.slice(0, 180)}`)]).flat();
  if (scene === "form" || scene === "approval" || scene === "streaming") return [user("Make me a hook for my bag.")];
  return [];
}

const STATE = {
  model: scene === "signin" ? undefined : { provider: "anthropic", id: "claude-fable-5-2", name: "Claude Fable 5.2", input: ["text", "image"] },
  thinkingLevel: "high",
  configuredThinkingLevel: "high",
  thinkingLevels: ["off", "auto", "low", "medium", "high", "xhigh", "max"],
  isStreaming: false,
  sessionId: "01a2c7c2-mock",
  queuedMessages: { steering: [], followUp: [] },
  todoPhases: scene === "streaming" ? [{ name: "Tasks", tasks: [{ content: "Model the back plate", status: "completed" }, { content: "Add the arm and its rib", status: "in_progress" }, { content: "Check it for printing", status: "pending" }] }] : [],
  contextUsage: { tokens: 48200, contextWindow: 200000, percent: 24.1 },
};

const update = (mid: string, event: Rec): void => emit({ type: "message_update", messageId: mid, message: { role: "assistant" }, assistantMessageEvent: event });

/** The answer, word by word: a message of its own, or what follows the blocks `before` in theirs. */
async function stream(text: string, mid: string, pace = 18, before: Rec[] = []): Promise<void> {
  const i = before.length;
  if (!i) emit({ type: "message_start", messageId: mid, message: { role: "assistant", content: [] } });
  update(mid, { type: "text_start", contentIndex: i, block: { type: "text", text: "" } });
  for (const word of text.match(/\S+\s*/g) ?? []) {
    update(mid, { type: "text_delta", contentIndex: i, delta: word });
    await sleep(pace);
  }
  update(mid, { type: "text_end", contentIndex: i, content: text, block: { type: "text" } });
  emit({ type: "message_end", messageId: mid, message: { role: "assistant", content: [...before, { type: "text", text }], stopReason: "stop" } });
}

/** A thought as omp streams it: each piece after its pause, then `rest` of silence. Answers the block the message ends with. */
async function think(mid: string, i: number, pieces: [pause: number, text: string][], rest = 0, more: Rec = {}): Promise<Rec> {
  const began = Date.now();
  let text = "";
  update(mid, { type: "thinking_start", contentIndex: i, block: { type: "thinking", thinking: "" } });
  for (const [pause, piece] of pieces) {
    await sleep(pause);
    text += piece;
    update(mid, { type: "thinking_delta", contentIndex: i, delta: piece });
  }
  await sleep(rest);
  const block = { type: "thinking", duration: Date.now() - began, ...more };
  update(mid, { type: "thinking_end", contentIndex: i, content: text.trim(), block });
  return { ...block, thinking: text.trim() };
}

/** A Yard tool the model calls after `before`, which ends its message, and omp then runs for `ms`. */
async function run(mid: string, before: Rec[], tool: string, args: Rec, text: string, ms: number): Promise<void> {
  const call = `call_${++n}`;
  const command = `mcp__yard_${tool} -j '${JSON.stringify(args)}'`;
  update(mid, { type: "toolcall_start", contentIndex: before.length, block: { type: "toolCall", id: call, name: "bash", arguments: {} } });
  await sleep(80);
  const toolCall = { type: "toolCall", id: call, name: "bash", arguments: { command } };
  update(mid, { type: "toolcall_end", contentIndex: before.length, toolCall });
  emit({ type: "message_end", messageId: mid, message: { role: "assistant", content: [...before, toolCall], stopReason: "toolUse" } });
  emit({ type: "tool_execution_start", toolCallId: call, toolName: "bash", args: { command } });
  await sleep(ms);
  emit({ type: "tool_execution_end", toolCallId: call, toolName: "bash", result: { content: [{ type: "text", text }], details: { wallTimeMs: ms, toolCommands: [{ tool: `mcp__yard_${tool}`, mode: "execute", exitCode: 0, args, inner: { serverName: "yard", mcpToolName: tool, rawContent: [{ type: "text", text }] } }] } }, isError: false });
  emit({ type: "turn_end" });
}

/** openai-codex at high effort, as measured: a thought that is silent for nine seconds and then one headline, a tool, and a second thought that never says a word. */
async function summarised(): Promise<void> {
  await sleep(2100);
  let mid = `m${++n}`;
  emit({ type: "message_start", messageId: mid, message: { role: "assistant", content: [thought("")] } });
  const first = await think(mid, 0, [[9300, "**Checking alternate orientations**"], [0, "\n\n"]], 0, { summary: true });
  await run(mid, [first], "render", { view: "front" }, "", 900);
  emit({ type: "turn_start" });
  await sleep(2000);
  mid = `m${++n}`;
  emit({ type: "message_start", messageId: mid, message: { role: "assistant", content: [thought("")] } });
  await stream(LONG, mid, 18, [await think(mid, 0, [], 10000, { summary: true })]);
}

/** anthropic: the thought comes as words, in bursts, and is long. */
async function worded(): Promise<void> {
  await sleep(3200);
  let mid = `m${++n}`;
  emit({ type: "message_start", messageId: mid, message: { role: "assistant", content: [thought("")] } });
  const words = `${PROSE}\n\n${PROSE.replace("The bag", "Then the screws: the bag")}`.match(/\S+\s*/g) ?? [];
  const first = await think(mid, 0, words.map((w, i) => [i % 9 ? 25 : 260, w]));
  await run(mid, [first], "edit", { ops: [{ op: "add" }, { op: "add" }], label: "Make the hook" }, 'plate "Back plate" box  40 × 5 × 78 mm\narm "Arm" sweep  40 × 57 × 30 mm', 1400);
  emit({ type: "turn_start" });
  await sleep(1500);
  mid = `m${++n}`;
  emit({ type: "message_start", messageId: mid, message: { role: "assistant", content: [thought("")] } });
  await stream(LONG, mid, 18, [await think(mid, 0, [[0, "The plate and the arm are in. "], [300, "What is left is to say how it prints."]], 200)]);
}

async function reply(id: string, message: string): Promise<void> {
  // omp takes the prompt at once and starts the agent a moment later.
  await sleep(450);
  emit({ type: "agent_start" });
  emit({ type: "turn_start" });
  emit({ type: "message_start", messageId: `u${++n}`, message: user(message) });
  if (scene === "summary") await summarised();
  else if (scene === "thinking") await worded();
  else {
    const mid = `m${++n}`;
    await sleep(700);
    await run(mid, [], "state", {}, "Hook (rev 3)", 900);
    emit({ type: "turn_start" });
    await sleep(600);
    await stream(LONG, `m${++n}`);
  }
  emit({ type: "agent_end", messages: [], isTerminal: true, yielded: true });
  emit({ type: "prompt_result", id, agentInvoked: true, status: "completed", sessionSettled: true });
}

/** What a scene plays once the window has read the transcript. */
async function act(): Promise<void> {
  await sleep(500);
  if (scene === "summary" || scene === "thinking") {
    await reply("auto", "Design a wall hook for a 2 kg bag, and think about which way up it prints.");
  } else if (scene === "streaming") {
    emit({ type: "agent_start" });
    emit({ type: "queue_update", steering: ["Put the pegboard at the back, not at the side, and move the monitor to the front so there is room for the lamp"], followUp: ["Then slice it in PETG"] });
    emit({ type: "subagent_progress", payload: { agent: "task", progress: { id: "MassBee", status: "running", description: "Look up M4 countersink sizes", recentOutput: [], durationMs: 2600 } } });
    await think("th", 0, [[0, "A 2 kg bag on a 57 mm arm is about 1.1 N·m at the plate, "], [600, "so the rib matters more than the plate's thickness."]]);
    await stream(`${LONG}\n\n${LONG}`, "s1", 120);
  } else if (scene === "form") {
    emit({ type: "agent_start" });
    emit({ type: "tool_execution_start", toolCallId: "ask1", toolName: "ask", args: { html: FORM } });
    emit({ type: "extension_ui_request", id: "ui1", method: "form", html: FORM });
  } else if (scene === "approval") {
    emit({ type: "agent_start" });
    emit({ type: "tool_execution_start", toolCallId: "send1", toolName: "bash", args: { command: "mcp__yard_send_print --slice 7f3a --to connect" } });
    emit({ type: "extension_ui_request", id: "ui2", method: "select", approval: true, toolCallId: "send1", title: "Yard wants to hand hook.gcode.3mf to Bambu Connect.", options: ["Allow once", "Always allow for this project", "Don't allow"] });
  }
}

export async function install(): Promise<void> {
  const serverState = new URLSearchParams(location.search).get("server");
  const server: ServerStatus = serverState === "failed" ? { state: "failed", why: "Address already in use (os error 48)" } : serverState === "starting" ? { state: "starting" } : { state: "running", url: `${location.origin}/mock/editor.html`, project: { name: "Hook", path: "/Users/me/Yard/Hook" } };
  const status: AgentStatus = scene === "stopped" ? { state: "stopped", why: "omp ended with code 1: Could not restore model anthropic/claude-fable-5-2" } : { state: "running", sessionId: STATE.sessionId };
  const termData = new Set<(id: string, data: string) => void>();

  const api: YardApi = {
    server: { status: async () => server, onStatus: () => () => undefined, restart: async () => undefined },
    agent: {
      status: async () => status,
      onStatus: () => () => undefined,
      async request(command) {
        const id = `r${++n}`;
        switch (command.type) {
          case "get_state":
            return STATE;
          case "get_messages_page":
            return { messages: history(), totalMessages: 0 };
          case "get_available_commands":
            return { commands: [{ name: "compact", description: "Compact the conversation", source: "builtin" }, { name: "context", description: "Show context usage", source: "builtin" }, { name: "model", description: "Show current model selection", source: "builtin" }, { name: "skill:print", description: "From a finished model to a finished print", source: "skill" }] };
          case "get_model_picker":
            return { recent: 2, rows: [{ provider: "anthropic", id: "claude-fable-5-2", name: "Claude Fable 5.2", current: true }, { provider: "openai-codex", id: "gpt-6.3-astra", name: "GPT-6.3 Astra" }, { provider: "google", id: "gemini-4-pro", name: "Gemini 4 Pro" }].filter((r) => r.name.toLowerCase().includes(String(command.query ?? "").toLowerCase())) };
          case "get_session_stats":
            return { contextUsage: STATE.contextUsage };
          case "get_login_providers":
            return { providers: [{ id: "anthropic", name: "Anthropic (Claude Pro/Max)", available: true, authenticated: false }, { id: "openai-codex", name: "ChatGPT Plus/Pro (Codex Subscription)", available: true, authenticated: false }, { id: "google", name: "Gemini API key", available: true, authenticated: false }] };
          case "prompt":
            if (!("streamingBehavior" in command)) void reply(id, String(command.message));
            return undefined;
          default:
            return {};
        }
      },
      send: () => undefined,
      onFrame(fn) {
        frameListeners.add(fn);
        return () => frameListeners.delete(fn);
      },
      restart: async () => undefined,
    },
    terminal: {
      async open() {
        const id = `t${++n}`;
        setTimeout(() => termData.forEach((fn) => fn(id, "\x1b[2mme@mac\x1b[0m Hook % ")), 50);
        return id;
      },
      write: (id, data) => termData.forEach((fn) => fn(id, data === "\r" ? "\r\n\x1b[2mme@mac\x1b[0m Hook % " : data)),
      resize: () => undefined,
      close: () => undefined,
      onData(fn) {
        termData.add(fn);
        return () => termData.delete(fn);
      },
      onExit: () => () => undefined,
    },
    onAsk: () => () => undefined,
    onMenu: () => () => undefined,
    pickFiles: async () => [],
    pathOf: (file) => `/Users/me/Downloads/${file.name}`,
    openExternal: (url) => void window.open(url, "_blank"),
  };
  window.yard = api;
  void act();
}
