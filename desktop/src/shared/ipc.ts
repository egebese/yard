// What the window and the main process say to each other. The preload script offers it as `window.yard`.

/** A line of omp's RPC protocol, in either direction (omp docs: rpc.md). */
export type RpcFrame = { type: string; id?: string; [key: string]: unknown };

export type ServerStatus =
  | { state: "starting" }
  | { state: "running"; url: string; project: { name: string; path: string } }
  | { state: "failed"; why: string };

export type AgentStatus =
  | { state: "starting" }
  /** Ready for commands. The conversation belongs to the open project and goes on where it was left. */
  | { state: "running"; sessionId: string }
  /** omp ended by itself. `restart` tries again. */
  | { state: "stopped"; why: string };

export interface YardApi {
  server: {
    status(): Promise<ServerStatus>;
    onStatus(fn: (s: ServerStatus) => void): () => void;
    restart(): Promise<void>;
  };
  agent: {
    status(): Promise<AgentStatus>;
    onStatus(fn: (s: AgentStatus) => void): () => void;
    /** Sends a command and waits for its `response` frame; rejects with its error. The id is made by the main process. */
    request(command: Omit<RpcFrame, "id">): Promise<unknown>;
    /** Sends a frame nobody answers, like `extension_ui_response`. */
    send(frame: RpcFrame): void;
    /** Every other frame, in order, with chunked ones put together. */
    onFrame(fn: (f: RpcFrame) => void): () => void;
    restart(): Promise<void>;
  };
  terminal: {
    /** Starts a login shell in the project's folder; answers its id. */
    open(size: { cols: number; rows: number }): Promise<string>;
    write(id: string, data: string): void;
    resize(id: string, size: { cols: number; rows: number }): void;
    close(id: string): void;
    onData(fn: (id: string, data: string) => void): () => void;
    onExit(fn: (id: string, code: number) => void): () => void;
  };
  /** Requests typed under Ask in the editor. */
  onAsk(fn: (text: string) => void): () => void;
  /** Menu items and their shortcuts. */
  onMenu(fn: (item: "new-chat" | "toggle-agent" | "toggle-terminal" | "focus-agent" | "stop-agent") => void): () => void;
  /** Files the user chose or dropped; images come as base64 for a prompt. */
  pickFiles(): Promise<{ path: string; image?: { mimeType: string; data: string } }[]>;
  /** The real path of a dropped file. */
  pathOf(file: File): string;
  openExternal(url: string): void;
}

declare global {
  interface Window {
    yard: YardApi;
  }
}
