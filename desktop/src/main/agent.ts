import { spawn } from "node:child_process";
import { cp, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { createInterface } from "node:readline";
import type { AgentStatus, RpcFrame } from "../shared/ipc";
import type { Environment } from "./environment";
import { Decoder, Requests } from "./rpc";

// Portable Agent Plugins only substitute PLUGIN_ROOT and PLUGIN_DATA, not YARD_PORT.
export async function preparePlugin(source: string, profile: string, url: string) {
  const file = "mcp.json";
  const config = JSON.parse(await readFile(join(source, file), "utf8"));
  const target = `${url}/mcp`;
  if (config.mcpServers.yard.url === target) return { path: source };
  const path = await mkdtemp(join(profile, "agent-"));
  await cp(source, path, { recursive: true });
  config.mcpServers.yard.url = target;
  await writeFile(join(path, file), JSON.stringify(config));
  return { path, clean: () => rm(path, { force: true, recursive: true }) };
}

type Session = { rpc: Requests; close: () => Promise<void> };
type Callbacks = { status: (status: AgentStatus) => void; frame: (frame: RpcFrame) => void };

export class Agent {
  status: AgentStatus = { state: "starting" };
  private events: Callbacks;
  private session?: Session;
  private current?: string;
  private stopping = Promise.resolve();
  private generation = 0;

  constructor(events: Callbacks) {
    this.events = events;
  }

  request(command: RpcFrame) {
    if (!this.session || this.status.state !== "running") throw new Error("The agent is not running");
    return this.session.rpc.request(command);
  }

  send(frame: RpcFrame) {
    this.session?.rpc.send(frame);
  }

  async open(cwd: string, settings: Promise<Environment>, plugin: string, restart = false) {
    if (this.current === cwd && !restart) return;
    const pending = this.close();
    this.current = cwd;
    const generation = this.generation;
    this.events.status(this.status = { state: "starting" });
    await pending;
    const { omp, env } = await settings;
    if (generation !== this.generation) return;
    const sessionDir = join(cwd, ".agent");
    const child = spawn(omp, ["--mode", "rpc-ui", "--plugin-dir", plugin, "--skill", join(plugin, "skills"),
      "--append-system-prompt", join(plugin, "prompt.txt"), "--session-dir", sessionDir], { cwd, env });
    const rpc = new Requests(line => child.stdin.write(line));
    const decoder = new Decoder();
    const closed = Promise.withResolvers<void>();
    let stderr = "";
    let ending = false;
    const stop = (error: Error) => {
      if (ending) return closed.promise;
      ending = true;
      clearTimeout(startup);
      rpc.close(error);
      if (child.exitCode === null && child.signalCode === null && child.pid) {
        if (child.stdin.writable) child.stdin.end('{"type":"abort"}\n');
        const kill = setTimeout(() => child.kill("SIGKILL"), 4000);
        void closed.promise.then(() => clearTimeout(kill));
      }
      if (generation === this.generation) {
        this.events.status(this.status = { state: "stopped", why: error.message });
      }
      return closed.promise;
    };
    const startup = setTimeout(() => stop(new Error("omp did not start in time")), 60000);
    this.session = { rpc, close: () => stop(new Error("Agent session closed")) };
    child.on("error", stop);
    child.stdin.on("error", stop);
    child.stderr.setEncoding("utf8").on("data", text => { stderr = (stderr + text).slice(-2048); });
    child.once("close", (code, signal) => {
      closed.resolve();
      stop(new Error(stderr.trim() || `omp exited (${signal ?? code})`));
    });
    const ready = async (frame: RpcFrame) => {
      if (!Array.isArray(frame.supportedProtocolVersions) || !frame.supportedProtocolVersions.includes(2)) {
        throw new Error("This omp does not speak RPC protocol v2");
      }
      await rpc.request({ type: "negotiate_protocol", protocolVersion: 2 });
      await rpc.request({ type: "set_event_filter", events: null, messageUpdates: "delta" });
      const session = await rpc.request({ type: "open_session", sessionDir }) as { cancelled: boolean; sessionId: string };
      if (session.cancelled) throw new Error("omp could not open this project's conversation");
      if (!ending) {
        clearTimeout(startup);
        this.events.status(this.status = { state: "running", sessionId: session.sessionId });
      }
    };
    const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
    lines.on("line", line => {
      if (ending || !line) return;
      try {
        const frame = decoder.decode(line);
        if (!frame || rpc.accept(frame)) return;
        if (frame.type === "ready") void ready(frame).catch(stop);
        else this.events.frame(frame);
      } catch (error) {
        stop(error as Error);
      }
    });
    lines.on("close", () => {
      try { decoder.finish(); } catch (error) { stop(error as Error); }
    });
  }

  close() {
    this.generation++;
    this.current = undefined;
    if (this.session) this.stopping = this.session.close();
    this.session = undefined;
    return this.stopping;
  }
}
