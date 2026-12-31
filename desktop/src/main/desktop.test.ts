import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { Decoder, Requests } from "./rpc";
import { Server, takeover } from "./server";

const event = { type: "message_update", delta: "ş" };
const bytes = Buffer.from(JSON.stringify(event));
const split = bytes.indexOf("ş") + 1;
const chunk = (index: number, override = {}) => JSON.stringify({
  type: "rpc_chunk", chunkId: "c", count: 2, index, byteLength: bytes.length,
  data: (index ? bytes.subarray(split) : bytes.subarray(0, split)).toString("base64"), ...override,
});

describe("omp protocol", () => {
  it("reassembles UTF-8 split inside a character and resumes plain events", () => {
    const decoder = new Decoder();
    expect(decoder.decode(chunk(0))).toBeUndefined();
    expect(decoder.decode(chunk(1))).toEqual(event);
    expect(decoder.decode('{"type":"agent_end"}')).toEqual({ type: "agent_end" });
  });
  it.each([{ index: 0 }, { chunkId: "b" }, { count: 3 }, { byteLength: 1 }, { data: "YQ==" }, { type: "notice" }])("rejects broken sequences %j", override => {
    const decoder = new Decoder();
    decoder.decode(chunk(0));
    expect(() => decoder.decode(chunk(1, override))).toThrow();
  });
  it("enforces ready limits and detects premature EOF", () => {
    const decoder = new Decoder();
    decoder.decode('{"type":"ready","maxReassembledFrameBytes":100}');
    expect(() => decoder.decode(chunk(0, { byteLength: 101 }))).toThrow();
    decoder.decode(chunk(0));
    expect(() => decoder.finish()).toThrow();
  });
  it("matches out of order, leaves events alone, rejects errors and pending work on disconnect", async () => {
    const ids: string[] = [];
    const rpc = new Requests(line => ids.push(JSON.parse(line).id));
    const first = rpc.request({ type: "prompt" });
    const second = rpc.request({ type: "get_state" });
    expect(rpc.accept({ type: "notice", id: ids[0] })).toBe(false);
    rpc.accept({ type: "response", id: ids[1], success: true, data: "busy" });
    rpc.accept({ type: "response", id: ids[0], success: false, error: "bad model" });
    await expect(first).rejects.toThrow("bad model");
    await expect(second).resolves.toBe("busy");
    const pending = rpc.request({ type: "get_state" });
    rpc.close(new Error("disconnected"));
    await expect(pending).rejects.toThrow("disconnected");
  });
});

it.each([
  ["answers the stop", 0, false],
  ["drops the first question", 1, false],
  ["drops the stop as well", 1, true],
])("replaces an older server that drops connections while it stops: %s", async (_, deaf, abrupt) => {
  const dir = await mkdtemp(join(tmpdir(), "yard-server-"));
  vi.stubEnv("YARD_HOME", dir);
  let stopping = false;
  let dropped = 0;
  const old = createServer((request, response) => {
    if (deaf-- > 0) return void request.socket.destroy();
    if (stopping) {
      if (++dropped === 2) old.close();
      return void request.socket.destroy();
    }
    if (request.url === "/api/stop") {
      stopping = true;
      return void (abrupt ? request.socket.destroy() : response.writeHead(204, { connection: "close" }).end());
    }
    response.end(JSON.stringify({ build: "old", home: dir }));
  });
  await once(old.listen(0, "127.0.0.1"), "listening");
  const { port } = old.address() as AddressInfo;
  // Stands in for the yard binary: tells its own hash as its build until it is stopped.
  const binary = join(dir, "yard");
  await writeFile(binary, `#!${process.execPath}
const build = require("node:crypto").createHash("sha256").update(require("node:fs").readFileSync(__filename)).digest("hex");
require("node:http").createServer((q, r) => {
  if (q.url.startsWith("/api/stop")) r.on("close", () => process.exit());
  r.setHeader("connection", "close").end(JSON.stringify({ build, home: ${JSON.stringify(dir)} }));
}).listen(${port}, "127.0.0.1");
`, { mode: 0o755 });
  const failures: string[] = [];
  const server = new Server(binary, port, Promise.resolve({ env: process.env, bin: dir, omp: "" }), {
    status: status => { if (status.state === "failed") failures.push(status.why); }, ask() {}, print() {},
  });
  try {
    await server.start();
    expect(failures).toEqual([]);
    expect(await (await fetch(`${server.url}/api/version`)).json()).not.toMatchObject({ build: "old" });
  } finally {
    await server.close();
    old.close();
    vi.unstubAllEnvs();
    await rm(dir, { recursive: true, force: true });
  }
});

it("reuses only the same build and never takes over a different explicit home", () => {
  const version = { build: "old", home: "/one" };
  expect(takeover("new", null)).toBe("start");
  expect(takeover("old", version)).toBe("reuse");
  expect(takeover("new", version, "/one")).toBe("replace");
  expect(takeover("new", version, "/two")).toBe("conflict");
});
