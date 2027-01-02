import { spawn, type ChildProcess } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { createReadStream } from "node:fs";
import { resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import type { ServerStatus } from "../shared/ipc";
import type { Environment } from "./environment";

type Version = { build: string; home: string };
type Printer = { serial: string; name: string; status: { link: string; phase?: string; job?: string } };
type Callbacks = {
  status: (status: ServerStatus) => void;
  ask: (text: string) => void;
  print: (title: string, body: string) => void;
};

export function takeover(build: string, current: Version | null, home?: string) {
  if (!current) return "start";
  if (home && resolve(home) !== resolve(current.home)) return "conflict";
  return current.build === build ? "reuse" : "replace";
}

export class Server {
  status: ServerStatus = { state: "starting" };
  readonly url: string;
  private readonly binary: string;
  private readonly settings: Promise<Environment>;
  private readonly events: Callbacks;
  private readonly phases = new Map<string, string>();
  private child?: ChildProcess;
  private closing = false;
  private socket?: WebSocket;
  private host?: WebSocket;
  private starting?: Promise<void>;
  private retry?: NodeJS.Timeout;
  private reconnect?: NodeJS.Timeout;

  constructor(binary: string, port: number, settings: Promise<Environment>, events: Callbacks) {
    this.binary = binary;
    this.settings = settings;
    this.url = `http://127.0.0.1:${port}`;
    this.events = events;
  }

  /** Which server answers; `null` when none does. */
  private async version(): Promise<Version | null> {
    const get = (path: string) => fetch(this.url + path, { signal: AbortSignal.timeout(5000), redirect: "error" });
    const asked = Date.now();
    let response: Response;
    while (true) {
      try {
        response = await get("/api/version");
        break;
      } catch (error) {
        const code = ((error as Error).cause as NodeJS.ErrnoException)?.code;
        if (code === "ECONNREFUSED") return null;
        // One that opens a big project takes the call and answers once that is done.
        const opening = (error as Error).name === "TimeoutError";
        // A server that is going down, like that of the app this one replaces, drops connections before it refuses them.
        if (!code && !opening || Date.now() - asked > (opening ? 120000 : 5000)) throw error;
        await delay(100);
      }
    }
    if (response.ok) {
      const value = await response.json() as Version;
      if (typeof value.build === "string" && typeof value.home === "string") return value;
    }
    // Servers from before /api/version are still Yard. Never POST stop to an unrelated listener.
    if (response.status === 404) {
      const state = await (await get("/api/state")).json() as { path?: string; doc?: { name: string } };
      if (state.path && state.doc?.name) return { build: "legacy", home: resolve(state.path, "..") };
    }
    throw new Error(`Another program is listening on ${this.url}`);
  }

  start(): Promise<void> {
    if (this.starting) return this.starting;
    clearTimeout(this.retry);
    this.socket?.close();
    this.socket = undefined;
    this.events.status(this.status = { state: "starting" });
    this.starting = this.connect().catch(error => {
      if (!this.closing) this.events.status(this.status = { state: "failed", why: error.message });
    }).finally(() => { this.starting = undefined; });
    return this.starting;
  }

  private async connect() {
    const hash = createHash("sha256");
    for await (const bytes of createReadStream(this.binary)) hash.update(bytes);
    const build = hash.digest("hex");
    const action = takeover(build, await this.version(), process.env.YARD_HOME);
    if (this.closing) return;
    if (action === "conflict") throw new Error(`A different Yard home is open at ${this.url}. Choose another YARD_PORT.`);
    if (action === "replace") {
      // It may be gone before it has answered; whether it is shows below.
      const response = await fetch(`${this.url}/api/stop`, { method: "POST", redirect: "error", signal: AbortSignal.timeout(3000) }).catch(() => null);
      if (response && !response.ok) throw new Error("Could not stop the old Yard server");
      const deadline = Date.now() + 5000;
      while (await this.version()) {
        if (Date.now() > deadline) throw new Error("The old Yard server did not stop");
        await delay(100);
      }
    }
    // An app opened from the Finder has a bare PATH, on which the server would not find genmedia.
    const { env } = await this.settings;
    if (action !== "reuse" && !this.closing) {
      // A browser or another editor can outlive this window.
      const child = this.child = spawn(this.binary, ["serve"], { detached: true, stdio: "ignore", env });
      child.unref();
      let failed: Error | undefined;
      child.once("error", error => { failed = error; });
      child.once("exit", () => { if (this.child === child) this.child = undefined; });
      const deadline = Date.now() + 15000;
      while (true) {
        await delay(100);
        if (failed) throw failed;
        const version = await this.version();
        if (version) {
          if (takeover(build, version, process.env.YARD_HOME) !== "reuse") throw new Error("Another Yard server started");
          break;
        }
        if (this.child !== child || Date.now() > deadline) throw new Error(`Yard did not start at ${this.url}`);
      }
    }
    if (this.closing) return;
    const socket = this.socket = new WebSocket(`${this.url}/ws`);
    socket.onmessage = ({ data }) => {
      if (this.socket !== socket) return;
      const { path, doc, printers } = JSON.parse(data);
      if (path && doc && (this.status.state !== "running" || this.status.project.path !== path || this.status.project.name !== doc.name)) {
        this.events.status(this.status = { state: "running", url: this.url, project: { name: doc.name, path } });
      }
      if (printers) this.updatePrinters(printers.printers);
    };
    socket.onclose = () => {
      if (this.socket !== socket || this.closing) return;
      this.socket = undefined;
      this.events.status(this.status = { state: "starting" });
      this.retry = setTimeout(() => void this.start(), 500);
    };
    this.listenForAsk();
  }

  private listenForAsk() {
    if (this.host || this.closing) return;
    const socket = this.host = new WebSocket(`${this.url}/ws/host`);
    socket.onmessage = ({ data }) => this.events.ask(JSON.parse(data).ask);
    socket.onclose = () => {
      this.host = undefined;
      if (!this.closing) this.reconnect = setTimeout(() => this.listenForAsk(), 1000);
    };
  }

  private updatePrinters(printers: Printer[]) {
    for (const { name, serial, status } of printers) {
      if (status.link !== "online" || !status.phase || status.phase === "unknown") continue;
      const previous = this.phases.get(serial);
      this.phases.set(serial, status.phase);
      if (!previous || previous === status.phase) continue;
      if (status.phase === "finished" || status.phase === "failed") {
        this.events.print(`Print ${status.phase}`, status.job ? `${status.job} on ${name}` : name);
      }
    }
  }

  async close() {
    this.closing = true;
    clearTimeout(this.retry);
    clearTimeout(this.reconnect);
    await this.starting;
    await Promise.all([this.socket, this.host].map(socket => {
      if (!socket || socket.readyState === WebSocket.CLOSED) return;
      const closed = once(socket, "close", { signal: AbortSignal.timeout(2000) });
      socket.close();
      return closed;
    }));
    if (this.child?.pid) {
      const response = await fetch(`${this.url}/api/stop?if_idle=true`, { method: "POST", redirect: "error", signal: AbortSignal.timeout(2000) });
      // A new editor can connect during the server's grace period and cancel shutdown.
      if (response.ok && this.child) await Promise.race([once(this.child, "exit"), delay(1000)]);
    }
  }
}
