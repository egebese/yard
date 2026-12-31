import { app, dialog, Notification } from "electron";
import { readFile } from "node:fs/promises";
import { extname, join, resolve } from "node:path";
import { Agent, preparePlugin } from "./agent";
import { environment } from "./environment";
import { Server } from "./server";
import { Terminals } from "./terminal";
import { createWindow, external } from "./window";

const images: Record<string, string> = { ".png": "image/png", ".jpeg": "image/jpeg", ".jpg": "image/jpeg", ".webp": "image/webp", ".gif": "image/gif" };

async function launch() {
  const port = Number(process.env.YARD_PORT ?? 4870);
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("Invalid YARD_PORT");
  if (process.env.YARD_HOME) process.env.YARD_HOME = resolve(process.env.YARD_HOME);
  const resources = app.isPackaged ? process.resourcesPath : app.getAppPath();
  const binary = app.isPackaged ? join(resources, "bin/yard") : resolve(resources, "../target/release/yard");
  const omp = app.isPackaged ? join(resources, "bin/omp") : join(resources, "vendor/omp");
  const settings = environment(binary, omp, port);
  const terminals = new Terminals();
  const agent = new Agent({ status: state => send("agent:status", state), frame: frame => send("agent:frame", frame) });
  const server = new Server(binary, port, settings, {
    status(state) {
      send("server:status", state);
      if (state.state === "running") void agent.open(state.project.path, settings, plugin.path);
    },
    ask: text => send("ask", text),
    print(title, body) {
      if (!win.isDestroyed() && !win.isFocused() && Notification.isSupported()) {
        const notification = new Notification({ title, body });
        notification.on("click", focus);
        notification.show();
      }
    },
  });
  const source = join(resources, app.isPackaged ? "agent" : "out/agent");
  const plugin = await preparePlugin(source, app.getPath("userData"), server.url);
  const { win, url } = createWindow(server.url);
  const contents = win.webContents;
  function focus() {
    if (win.isDestroyed()) return;
    if (win.isMinimized()) win.restore();
    win.show();
    win.focus();
  }
  app.on("second-instance", focus);
  app.on("activate", focus);
  function send(channel: string, ...args: unknown[]) {
    if (!contents.isDestroyed()) contents.send(channel, ...args);
  }
  // The editor and any nested content must never be able to reach the shell or the agent.
  function handle<T extends unknown[]>(name: string, fn: (...args: T) => unknown) {
    contents.ipc.handle(name, (event, ...args) => {
      if (event.senderFrame !== contents.mainFrame) throw new Error("Only the Yard window can do that");
      return fn(...args as T);
    });
  }
  function on<T extends unknown[]>(name: string, fn: (...args: T) => void) {
    contents.ipc.on(name, (event, ...args) => {
      if (event.senderFrame === contents.mainFrame) fn(...args as T);
    });
  }
  handle("server:status", () => server.status);
  handle("server:restart", () => server.start());
  handle("agent:status", () => agent.status);
  handle("agent:request", agent.request.bind(agent));
  on("agent:send", agent.send.bind(agent));
  handle("agent:restart", () => {
    if (server.status.state !== "running") throw new Error("No open project");
    return agent.open(server.status.project.path, settings, plugin.path, true);
  });
  handle("terminal:open", async (size: { cols: number; rows: number }) => {
    const login = await settings;
    if (server.status.state !== "running" || win.isDestroyed()) throw new Error("No open project");
    return terminals.open(server.status.project.path, size, login, join(resources, "shell"), send);
  });
  on("terminal:write", terminals.write.bind(terminals));
  on("terminal:resize", terminals.resize.bind(terminals));
  on("terminal:close", terminals.close.bind(terminals));
  on("external", external);
  handle("pick-files", async () => {
    const { filePaths } = await dialog.showOpenDialog(win, { properties: ["openFile", "multiSelections"] });
    return Promise.all(filePaths.map(async path => {
      const mimeType = images[extname(path).toLowerCase()];
      return mimeType ? { path, image: { mimeType, data: await readFile(path, "base64") } } : { path };
    }));
  });

  // will-quit comes after Chromium has released the editor's WebSocket.
  let shuttingDown = false;
  app.on("will-quit", event => {
    event.preventDefault();
    if (shuttingDown) return;
    shuttingDown = true;
    void Promise.all([agent.close(), terminals.closeAll(), server.close().catch(console.error)])
      .then(() => plugin.clean?.()).catch(console.error).finally(() => app.exit());
  });
  await win.loadURL(url);
  if (!shuttingDown) await server.start();
}

if (!app.requestSingleInstanceLock()) app.quit();
else {
  app.on("window-all-closed", () => app.quit());
  void app.whenReady().then(launch).catch(error => {
    dialog.showErrorBox("Yard could not start", error.message);
    app.quit();
  });
}
