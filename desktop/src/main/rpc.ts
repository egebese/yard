import type { RpcFrame } from "../shared/ipc";

const maxBytes = 64 * 1024 * 1024;
const utf8 = new TextDecoder("utf-8", { fatal: true });

function parse(text: string): RpcFrame {
  const frame = JSON.parse(text);
  if (typeof frame?.type !== "string") throw new Error("Invalid omp frame");
  return frame;
}

export class Decoder {
  private limit = maxBytes;
  private partial?: { id: string; count: number; next: number; bytes: Buffer; offset: number };

  decode(line: string): RpcFrame | undefined {
    const frame = parse(line);
    if (frame.type !== "rpc_chunk") {
      this.finish();
      if (frame.type === "ready" && typeof frame.maxReassembledFrameBytes === "number") {
        this.limit = Math.min(maxBytes, frame.maxReassembledFrameBytes);
      }
      return frame;
    }
    const { chunkId, count, index, byteLength, data } = frame;
    if (typeof chunkId !== "string" || !chunkId || typeof count !== "number" || !Number.isSafeInteger(count) ||
        count < 1 || typeof byteLength !== "number" || !Number.isSafeInteger(byteLength) || byteLength > this.limit ||
        byteLength < count || typeof data !== "string" || !data || data.length % 4 || /[^a-zA-Z0-9+/=]/.test(data) ||
        data.slice(0, -2).includes("=") || (data.at(-2) === "=" && !data.endsWith("="))) {
      throw new Error("Invalid omp chunk");
    }
    if (!this.partial && index === 0) {
      this.partial = { id: chunkId, count, next: 0, bytes: Buffer.allocUnsafe(byteLength), offset: 0 };
    }
    const p = this.partial;
    if (!p || p.id !== chunkId || count !== p.count || index !== p.next || byteLength !== p.bytes.length) {
      throw new Error("Out-of-order omp chunk");
    }
    const size = Buffer.byteLength(data, "base64");
    if (size + p.offset > byteLength || p.bytes.write(data, p.offset, "base64") !== size) {
      throw new Error("Invalid omp chunk length");
    }
    p.offset += size;
    if (++p.next !== count) return;
    this.partial = undefined;
    if (p.offset !== byteLength) throw new Error("Truncated omp frame");
    return parse(utf8.decode(p.bytes));
  }

  finish() {
    if (this.partial) throw new Error("Interrupted omp frame");
  }
}

export class Requests {
  private serial = 0;
  private pending = new Map<string, PromiseWithResolvers<unknown>>();
  private write: (line: string) => void;

  constructor(write: (line: string) => void) {
    this.write = write;
  }

  send(frame: RpcFrame) {
    const line = JSON.stringify(frame) + "\n";
    if (Buffer.byteLength(line) > maxBytes) throw new Error("Message too large for omp (64 MiB)");
    this.write(line);
  }

  request(command: RpcFrame) {
    const id = String(++this.serial);
    const deferred = Promise.withResolvers<unknown>();
    this.send({ ...command, id });
    this.pending.set(id, deferred);
    return deferred.promise;
  }

  accept(frame: RpcFrame): boolean {
    if (frame.type !== "response" || !frame.id) return false;
    const deferred = this.pending.get(frame.id);
    if (!deferred) return false;
    this.pending.delete(frame.id);
    if (frame.success) deferred.resolve(frame.data);
    else deferred.reject(new Error(String(frame.error)));
    return true;
  }

  close(reason: Error) {
    for (const request of this.pending.values()) request.reject(reason);
    this.pending.clear();
  }
}
