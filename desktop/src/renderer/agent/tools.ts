// What a tool call is called in the panel. Yard's own tools read as what they did to the project;
// omp's built-in ones as what they did to files and the shell. A thought is called by what it was about.

import type { IconName } from "../icons";
import type { Img, ToolItem } from "./session";

export interface Fact {
  level: "ok" | "look" | "warn" | "stop" | "note";
  text: string;
}

export interface ToolView {
  icon: IconName;
  /** "Rendered from the front", "Ran", "Edited". */
  title: string;
  /** What it was about, quieter beside the title: a path, a command. */
  subject: string;
  mono: boolean;
  /** The outcome in a few words, at the row's end. */
  outcome: string;
  tone: "plain" | "ok" | "warn" | "error";
  facts: Fact[];
  pictures: Img[];
  /** Shown when unfolded: output, or nothing when the facts say it all. */
  body: "output" | "diff" | "none";
}

type Rec = Record<string, unknown>;
const isRec = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (v: unknown): string => (typeof v === "string" ? v : typeof v === "number" ? String(v) : "");
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);

/** A Yard tool as one step: several can run in one shell line. */
interface Step {
  tool: string;
  args: Rec;
  text: string;
  pictures: Img[];
  failed: boolean;
}

const plural = (n: number, one: string, many = `${one}s`): string => `${n} ${n === 1 ? one : many}`;

/** Ids as a model gives them: an array, or a comma list. */
function ids(v: unknown): string[] {
  if (Array.isArray(v)) return v.map(str).filter(Boolean);
  return str(v).split(",").map((s) => s.trim()).filter(Boolean);
}

function names(v: unknown, fallback: string): string {
  const all = ids(v);
  if (!all.length) return fallback;
  return all.length > 2 ? `${all.slice(0, 2).join(", ")} and ${all.length - 2} more` : all.join(" and ");
}

function json(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

/** The lines of `check`: ERROR, warning and note, as the CLI writes them. */
function checkFacts(text: string): Fact[] {
  const facts: Fact[] = [];
  for (const line of text.split("\n")) {
    const m = /^(ERROR|warning|note) [\w-]+: (.+?)( {2}\(fixable.*)?$/.exec(line);
    if (m) facts.push({ level: m[1] === "ERROR" ? "stop" : m[1] === "warning" ? "warn" : "note", text: m[2]! });
    else if (line === "ready to print") facts.push({ level: "ok", text: "Ready to print" });
    else if (line === "nothing to print") facts.push({ level: "note", text: "Nothing to print" });
  }
  return facts;
}

function worst(facts: Fact[]): ToolView["tone"] {
  if (facts.some((f) => f.level === "stop")) return "error";
  if (facts.some((f) => f.level === "warn" || f.level === "look")) return "warn";
  return facts.some((f) => f.level === "ok") ? "ok" : "plain";
}

function count(facts: Fact[]): string {
  const stops = facts.filter((f) => f.level === "stop").length;
  const warns = facts.filter((f) => f.level === "warn").length;
  const looks = facts.filter((f) => f.level === "look").length;
  const parts = [stops && plural(stops, "problem"), warns && plural(warns, "warning"), looks && `${looks} to look at`].filter(Boolean);
  return parts.join(", ");
}

function yardStep(s: Step, running: boolean): ToolView {
  const a = s.args;
  const view: ToolView = { icon: "cuboid", title: s.tool, subject: "", mono: false, outcome: "", tone: s.failed ? "error" : "plain", facts: [], pictures: s.pictures, body: "output" };
  const say = (doing: string, did: string): void => {
    view.title = running ? doing : did;
  };
  switch (s.tool) {
    case "state":
      view.icon = "list-tree";
      say("Reading the project", "Read the project");
      break;
    case "object":
      view.icon = "box";
      say("Looking at", "Looked at");
      view.subject = str(a.id);
      break;
    case "geometry":
      view.icon = "ruler";
      say("Reading the edges and faces of", "Read the edges and faces of");
      view.subject = str(a.id);
      break;
    case "help":
      view.icon = "book-open";
      say("Reading how to edit", "Read how to edit");
      break;
    case "edit": {
      const n = list(a.ops).length;
      view.icon = "pencil";
      say(n ? `Making ${plural(n, "change")}` : "Changing the project", n ? `Made ${plural(n, "change")}` : "Changed the project");
      const touched = s.text.split("\n").filter((l) => /^\S+ "/.test(l)).length;
      if (!running && touched) view.title = `Changed ${plural(touched, "object")}`;
      view.subject = str(a.label);
      view.facts = s.text.split("\n").filter((l) => /^\s+! /.test(l)).map((l) => ({ level: "stop" as const, text: l.trim().slice(2) }));
      break;
    }
    case "undo":
      view.icon = "undo-2";
      say("Undoing", "Undid the last change");
      break;
    case "redo":
      view.icon = "redo-2";
      say("Redoing", "Redid the change");
      break;
    case "versions":
      view.icon = "history";
      say("Looking at earlier versions", "Looked at earlier versions");
      break;
    case "restore":
      view.icon = "history";
      say("Restoring a version", "Restored an earlier version");
      break;
    case "projects":
      view.icon = "folder-open";
      say("Listing projects", "Listed projects");
      break;
    case "open":
      view.icon = "folder-open";
      say("Opening", "Opened");
      view.subject = str(a.project);
      break;
    case "new":
      view.icon = "file-plus";
      say("Starting project", "Started project");
      view.subject = str(a.name);
      break;
    case "check": {
      view.icon = "clipboard-check";
      say(a.fix === true ? "Fixing for printing" : "Checking for printing", a.fix === true ? "Fixed for printing" : "Checked for printing");
      view.facts = checkFacts(s.text);
      view.tone = s.failed ? "error" : worst(view.facts);
      view.outcome = count(view.facts) || (view.tone === "ok" ? "Ready" : "");
      break;
    }
    case "simulate": {
      view.icon = "activity";
      say("Trying the motions", "Tried the motions");
      const hits = s.text.split("\n").filter((l) => /^\s+hits /.test(l));
      view.facts = [...hits.map((l) => ({ level: "warn" as const, text: l.trim().replace(/^hits \S+ /, "Hits ") })), ...s.text.split("\n").filter((l) => /^\s+! /.test(l)).map((l) => ({ level: "stop" as const, text: l.trim().slice(2) }))];
      view.tone = s.failed ? "error" : hits.length ? "warn" : "plain";
      view.outcome = running ? "" : hits.length ? plural(hits.length, "hit") : /moves /.test(s.text) ? "Moves freely" : "";
      break;
    }
    case "load": {
      view.icon = "weight";
      say("Testing under load", "Tested under load");
      view.subject = a.kg ? `${str(a.kg)} kg` : "";
      const holds = /it holds ([^,;]+)/.exec(s.text);
      view.outcome = holds ? `Holds ${holds[1]}` : "";
      break;
    }
    case "tip": {
      view.icon = "scale";
      say("Testing if it tips", "Tested if it tips");
      const falls = /falls over by itself/.test(s.text);
      const leans = /leans ([\d.]+) degrees/.exec(s.text);
      view.tone = s.failed ? "error" : falls ? "warn" : /it stands/.test(s.text) ? "ok" : "plain";
      view.outcome = falls ? "Falls over" : leans ? `Stands, tips at ${leans[1]}°` : "";
      break;
    }
    case "fall":
      view.icon = "arrow-down-to-line";
      say(a.push ? "Pushing it" : "Dropping it", a.push ? "Push test" : "Drop test");
      view.subject = a.lift ? `from ${str(a.lift)} mm` : "";
      break;
    case "render": {
      view.icon = "camera";
      const from = str(a.view) || "iso";
      const where = from === "iso" ? "from an angle" : from === "top" ? "from above" : from === "bottom" ? "from below" : `from the ${from}`;
      say(`Rendering ${where}`, `Rendered ${where}`);
      view.subject = [names(a.ids, ""), a.overhang === true ? "overhangs" : "", str(a.clip) ? "cut open" : ""].filter(Boolean).join(", ");
      view.body = "none";
      break;
    }
    case "drawing":
      view.icon = "file-pen-line";
      say("Drawing", "Made a drawing");
      view.subject = (str(a.format) || "pdf").toUpperCase();
      break;
    case "export":
      view.icon = "package";
      say("Exporting", "Exported");
      view.subject = [(str(a.format) || "3mf").toUpperCase(), names(a.ids, "")].filter(Boolean).join(" of ");
      break;
    case "slicer":
      view.icon = "layers";
      say("Asking Bambu Studio", "Asked Bambu Studio what it prints with");
      break;
    case "slice": {
      view.icon = "layers";
      say("Slicing", "Sliced");
      view.subject = [str(a.material), str(a.quality)].filter(Boolean).join(", ");
      const plates = [...s.text.matchAll(/^plate (\d+): (\d+)h (\d+)m, ([\d.]+) g, ([\d.]+) m, (\d+) layers/gm)];
      const minutes = plates.reduce((t, p) => t + Number(p[2]) * 60 + Number(p[3]), 0);
      const grams = plates.reduce((t, p) => t + Number(p[4]), 0);
      if (plates.length) view.outcome = `${Math.floor(minutes / 60)} h ${String(minutes % 60).padStart(2, "0")} min, ${Math.round(grams)} g${plates.length > 1 ? `, ${plates.length} plates` : ""}`;
      view.facts = [...s.text.matchAll(/^warning: (.+)$/gm)].map((m) => ({ level: "warn" as const, text: m[1]! }));
      view.tone = s.failed ? "error" : view.facts.length ? "warn" : plates.length ? "ok" : "plain";
      break;
    }
    case "printers": {
      view.icon = "printer";
      say("Looking at the printer", "Looked at the printer");
      const p = json(s.text);
      const linked = isRec(p) ? list(p.printers) : [];
      view.facts = linked.flatMap((x): Fact[] => {
        if (!isRec(x)) return [];
        const status = isRec(x.status) ? x.status : {};
        const name = str(x.name) || str(x.model) || str(x.serial);
        if (status.link === "offline") return [{ level: "warn", text: `${name} is offline: ${str(status.why)}` }];
        if (status.link === "connecting") return [{ level: "note", text: `${name} is connecting` }];
        const phase = str(status.phase);
        return [{ level: phase === "failed" ? "stop" : "ok", text: phase === "printing" ? `${name} is printing ${str(status.job)}, ${str(status.percent)}%` : `${name} is ${phase || "online"}` }];
      });
      if (!running && isRec(p) && !linked.length) view.outcome = "None added";
      break;
    }
    case "preflight": {
      view.icon = "shield-alert";
      say("Checking the printer", "Checked the printer");
      const p = json(s.text);
      if (isRec(p)) {
        view.facts = list(p.items).flatMap((x): Fact[] => (isRec(x) ? [{ level: x.level === "ok" || x.level === "look" || x.level === "warn" || x.level === "stop" ? x.level : "note", text: str(x.text) }] : []));
        view.tone = p.ready === true ? worst(view.facts) : "error";
        view.outcome = p.ready === true ? count(view.facts) || "Ready to print" : count(view.facts) || "Not ready";
        view.body = "none";
      }
      break;
    }
    case "send_print": {
      view.icon = "printer";
      const to = a.to === "studio" ? "Bambu Studio" : "Bambu Connect";
      say(`Handing the print to ${to}`, `Handed the print to ${to}`);
      const record = json(s.text);
      if (isRec(record)) {
        view.outcome = "Press Print there";
        view.tone = "ok";
        view.body = "none";
      }
      break;
    }
    case "prints":
      view.icon = "printer";
      say("Reading what was printed", "Read what was printed");
      break;
    case "update_print":
      view.icon = "printer";
      say("Noting the print", "Noted how the print went");
      view.subject = str(a.outcome);
      break;
    case "show":
      view.icon = "mouse-pointer-2";
      say("Showing it in the editor", "Showed it in the editor");
      view.subject = [str(a.panel), names(a.select ?? a.frame, "")].filter(Boolean).join(", ");
      view.body = "none";
      break;
    case "import":
      view.icon = "import";
      say("Importing", "Imported");
      view.subject = str(a.path).split("/").pop() ?? "";
      break;
    case "image":
      view.icon = "image";
      say("Making a picture", "Made a picture");
      view.subject = str(a.prompt);
      break;
    case "model":
      view.icon = "wand-sparkles";
      say("Making a 3D model from", "Made a 3D model from");
      view.subject = str(a.image);
      break;
    default:
      say(`Yard: ${s.tool}`, `Yard: ${s.tool}`);
  }
  if (s.failed && !view.outcome) view.outcome = "Failed";
  return view;
}

function pictures(content: unknown): Img[] {
  return list(content).flatMap((b) => (isRec(b) && b.type === "image" && typeof b.data === "string" ? [{ mimeType: str(b.mimeType) || "image/png", data: b.data }] : []));
}

function contentText(content: unknown): string {
  return list(content).flatMap((b) => (isRec(b) && b.type === "text" ? [str(b.text)] : [])).join("\n");
}

/** `--view front --overhang -j '{"w":800}'` as arguments, as far as a card needs them. */
function flags(words: string[]): Rec {
  const out: Rec = {};
  for (let i = 0; i < words.length; i++) {
    const w = words[i]!;
    if (w === "-j" && words[i + 1]) {
      const parsed = json(words[++i]!.replace(/^'(.*)'$/s, "$1"));
      if (isRec(parsed)) Object.assign(out, parsed);
    } else if (w.startsWith("--")) {
      const next = words[i + 1];
      if (next === undefined || next.startsWith("--")) out[w.slice(2)] = true;
      else out[w.slice(2)] = words[++i]!.replace(/^(['"])(.*)\1$/s, "$2");
    }
  }
  return out;
}

/** omp puts the server's name in front of a tool's, and the plugin's before that when the server comes with one: `mcp__yard_yard_check`. */
const YARD = /^mcp__(?:yard_)+(\w+)$/;
/** The same server as one command with its tools behind it: `mcp-yard_yard check --fix`. */
const SERVER = /^mcp-yard(?:_yard)?$/;

/** The Yard tools a call ran: the call itself, or the tool commands inside a shell line. */
function yardSteps(item: ToolItem): Step[] {
  const direct = YARD.exec(item.name);
  if (direct) return [{ tool: direct[1]!, args: item.args, text: item.output, pictures: item.images, failed: item.status === "error" }];
  if (item.name !== "bash") return [];
  const ran = list(item.details.toolCommands).flatMap((c): Step[] => {
    if (!isRec(c) || c.mode !== "execute") return [];
    const inner = isRec(c.inner) ? c.inner : {};
    const name = YARD.exec(str(c.tool))?.[1] ?? (/^yard(:yard)?$/.test(str(inner.serverName)) ? str(inner.mcpToolName) : "");
    if (!name) return [];
    return [{ tool: name, args: isRec(c.args) ? c.args : {}, text: contentText(inner.rawContent), pictures: pictures(inner.rawContent), failed: (typeof c.exitCode === "number" && c.exitCode !== 0) || inner.isError === true }];
  });
  if (ran.length) return ran;
  // Still running, or it failed before a record was made: read the command line itself.
  const command = str(item.args.command);
  if (!/mcp(__|-)yard/.test(command)) return [];
  return command.split(/&&|;|\n/).flatMap((part): Step[] => {
    const words: string[] = part.trim().match(/'[^']*'|"[^"]*"|\S+/g) ?? [];
    const grouped = SERVER.test(words[0] ?? "");
    const name = grouped ? words[1] : YARD.exec(words[0] ?? "")?.[1];
    if (!name || words.includes("--help")) return [];
    return [{ tool: name, args: flags(words.slice(grouped ? 2 : 1)), text: item.output, pictures: [], failed: item.status === "error" }];
  });
}

function short(path: string): string {
  const parts = path.split("/").filter(Boolean);
  return parts.length > 3 ? `…/${parts.slice(-2).join("/")}` : path;
}

function diffStat(item: ToolItem): string {
  let add = 0;
  let del = 0;
  for (const d of item.diffs) for (const line of d.diff.split("\n")) line.startsWith("+") ? add++ : line.startsWith("-") ? del++ : 0;
  return add || del ? `+${add} −${del}` : "";
}

function builtin(item: ToolItem, running: boolean): ToolView {
  const a = item.args;
  const view: ToolView = { icon: "wrench", title: item.name, subject: "", mono: false, outcome: "", tone: item.status === "error" ? "error" : "plain", facts: [], pictures: item.images, body: "output" };
  const say = (doing: string, did: string): void => {
    view.title = running ? doing : did;
  };
  switch (item.name) {
    case "bash":
      view.icon = "terminal";
      say("Running", item.byUser ? "You ran" : "Ran");
      view.subject = str(a.command).split("\n")[0] ?? "";
      view.mono = true;
      break;
    case "eval":
      view.icon = "code";
      say("Running code", item.byUser ? "You ran code" : "Ran code");
      view.subject = str(a.title);
      break;
    case "read":
      view.icon = "file-text";
      say("Reading", "Read");
      view.subject = short(str(a.path));
      break;
    case "write":
      view.icon = "file-plus";
      say("Writing", "Wrote");
      view.subject = short(str(a.path));
      break;
    case "edit":
    case "ast_edit": {
      view.icon = "file-pen-line";
      const paths = [...new Set(item.diffs.map((d) => d.path).filter(Boolean))];
      say("Editing", "Edited");
      view.subject = paths.length > 1 ? plural(paths.length, "file") : short(paths[0] ?? str(a.path));
      view.outcome = diffStat(item);
      view.body = item.diffs.length ? "diff" : "output";
      break;
    }
    case "grep":
    case "find":
      view.icon = "search";
      say("Searching for", "Searched for");
      view.subject = str(a.pattern) || str(a.query);
      break;
    case "glob":
      view.icon = "folder-search";
      say("Listing", "Listed");
      view.subject = str(a.path) || str(a.pattern);
      break;
    case "web_search":
      view.icon = "globe";
      say("Searching the web for", "Searched the web for");
      view.subject = str(a.query);
      break;
    case "todo":
      view.icon = "list-todo";
      say("Updating the plan", "Updated the plan");
      view.body = "none";
      break;
    case "task": {
      view.icon = "users";
      const n = list(a.tasks).length || 1;
      say(`Starting ${plural(n, "helper")}`, `Started ${plural(n, "helper")}`);
      break;
    }
    case "ask":
      view.icon = "message-circle-question";
      say("Asking you", item.status === "error" ? "Asked you; not answered" : "Asked you");
      view.tone = "plain";
      break;
    case "wait":
      view.icon = "hourglass";
      say("Waiting", "Waited");
      break;
    default: {
      const mcp = /^mcp__([a-z0-9]+)_(.+)$/.exec(item.name);
      const words = (mcp ? mcp[2]! : item.name).replace(/_/g, " ");
      view.title = mcp ? `${mcp[1]}: ${words}` : words.charAt(0).toUpperCase() + words.slice(1);
      view.subject = str(item.args.intent) || str(a.path) || str(a.query) || str(a.url);
    }
  }
  if (item.status === "cancelled") view.outcome = "Stopped";
  return view;
}

/** Marks of Markdown around words, which one line of plain text does not want. */
function unmarked(line: string): string {
  return line.replace(/^\s*(?:[-*+>]|#{1,6}|\d+[.)])\s+/, "").replace(/(\*\*|__|`)/g, "").replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").trim();
}

const GIST_CHARS = 120;

/**
 * What a thought was about, for the one line it folds to. A model that only tells a summary of its thinking heads
 * each part with a line in bold ("**Checking alternate orientations**"): those headlines. Else the first words.
 */
export function gist(text: string): string {
  const lines = text.split("\n").map((l) => l.trim());
  const heads = lines.flatMap((l) => {
    const m = /^\*\*([^*]+)\*\*$/.exec(l) ?? /^#{1,6}\s+(.+)$/.exec(l);
    return m ? [unmarked(m[1]!)] : [];
  });
  if (heads.length) return [...new Set(heads)].join(" · ");
  // The first line that has a word in it, not a rule or a fence.
  const first = lines.map(unmarked).find((l) => /[\p{L}\p{N}]/u.test(l)) ?? "";
  if (first.length <= GIST_CHARS) return first;
  const cut = first.slice(0, GIST_CHARS);
  return `${cut.slice(0, Math.max(cut.lastIndexOf(" "), GIST_CHARS / 2)).replace(/[\s,;:.]+$/, "")}…`;
}

const cache = new WeakMap<ToolItem, ToolView[]>();

/** One row per thing done: a shell line that ran three Yard tools reads as three. */
export function describe(item: ToolItem): ToolView[] {
  const known = cache.get(item);
  if (known) return known;
  const running = item.status === "pending" || item.status === "running";
  const steps = yardSteps(item);
  const views = steps.length ? steps.map((s) => yardStep(s, running)) : [builtin(item, running)];
  cache.set(item, views);
  return views;
}
