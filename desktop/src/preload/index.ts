import { contextBridge, ipcRenderer, webUtils } from "electron";
import type { YardApi } from "../shared/ipc";

function subscribe<T extends unknown[]>(channel: string, fn: (...args: T) => void) {
  const listener = (_event: Electron.IpcRendererEvent, ...args: T) => fn(...args);
  ipcRenderer.on(channel, listener);
  return () => ipcRenderer.off(channel, listener);
}

const api: YardApi = {
  server: {
    status: () => ipcRenderer.invoke("server:status"),
    onStatus: fn => subscribe("server:status", fn),
    restart: () => ipcRenderer.invoke("server:restart"),
  },
  agent: {
    status: () => ipcRenderer.invoke("agent:status"),
    onStatus: fn => subscribe("agent:status", fn),
    request: command => ipcRenderer.invoke("agent:request", command),
    send: frame => ipcRenderer.send("agent:send", frame),
    onFrame: fn => subscribe("agent:frame", fn),
    restart: () => ipcRenderer.invoke("agent:restart"),
  },
  terminal: {
    open: size => ipcRenderer.invoke("terminal:open", size),
    write: (id, data) => ipcRenderer.send("terminal:write", id, data),
    resize: (id, size) => ipcRenderer.send("terminal:resize", id, size),
    close: id => ipcRenderer.send("terminal:close", id),
    onData: fn => subscribe("terminal:data", fn),
    onExit: fn => subscribe("terminal:exit", fn),
  },
  onAsk: fn => subscribe("ask", fn),
  onMenu: fn => subscribe("menu", fn),
  pickFiles: () => ipcRenderer.invoke("pick-files"),
  pathOf: file => webUtils.getPathForFile(file),
  openExternal: url => ipcRenderer.send("external", url),
};
if (process.isMainFrame) contextBridge.exposeInMainWorld("yard", api);
