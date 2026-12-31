import { app, BrowserWindow, Menu, net, protocol, screen, shell, type MenuItemConstructorOptions } from "electron";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";

protocol.registerSchemesAsPrivileged([{ scheme: "yard-app", privileges: { standard: true, secure: true, supportFetchAPI: true } }]);

export function external(url: string) {
  if (!URL.canParse(url)) return;
  const link = new URL(url);
  if (link.protocol === "https:" || link.protocol === "http:") void shell.openExternal(link.href);
}

function bounds(file: string) {
  if (existsSync(file)) {
    try {
      const { x, y, width, height } = JSON.parse(readFileSync(file, "utf8"));
      if ([x, y, width, height].every(Number.isInteger) && screen.getAllDisplays().some(({ workArea: area }) =>
        y >= area.y && y + 40 < area.y + area.height && x + 100 < area.x + area.width && x + width > area.x + 100)) {
        return { x, y, width, height };
      }
    } catch (error) { console.warn("Cannot read window bounds", error); }
  }
  const { width, height } = screen.getPrimaryDisplay().workArea;
  return { width: Math.min(width, 1480), height: Math.min(height, 940) };
}

export function createWindow(server: string) {
  const file = join(app.getPath("userData"), "window.json");
  const win = new BrowserWindow({
    ...bounds(file), minWidth: 860, minHeight: 560, titleBarStyle: "hiddenInset", title: "Yard",
    show: false, backgroundColor: "#171717",
    webPreferences: {
      preload: join(import.meta.dirname, "../preload/index.cjs"),
      contextIsolation: true, sandbox: true, nodeIntegration: false, webviewTag: false,
    },
  });
  const contents = win.webContents;
  win.on("close", () => {
    try { writeFileSync(file, JSON.stringify(win.getNormalBounds())); }
    catch (error) { console.warn("Cannot save window bounds", error); }
  });
  win.once("ready-to-show", () => win.show());
  contents.setWindowOpenHandler(({ url }) => { external(url); return { action: "deny" }; });
  contents.on("will-frame-navigate", event => {
    // The editor's page and nothing else of the server: its reload when a newer server answers comes through here too.
    const to = new URL(event.url);
    if (!event.isMainFrame && to.origin === server && to.pathname === "/") return;
    event.preventDefault();
    external(event.url);
  });
  contents.on("will-redirect", event => event.preventDefault());
  contents.session.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
  contents.session.setPermissionCheckHandler(() => false);

  const dev = !app.isPackaged && process.env.ELECTRON_RENDERER_URL;
  const policy = [
    "default-src 'none'", "base-uri 'none'", "object-src 'none'", "form-action 'none'", "frame-ancestors 'none'",
    `frame-src ${server}/`, "style-src 'self' 'unsafe-inline'", "font-src 'self'", "img-src 'self' data: blob:",
    dev ? "script-src 'self' 'unsafe-inline'" : "script-src 'self'",
    dev ? `connect-src 'self' ws://${new URL(dev).host}` : "connect-src 'none'",
  ].join("; ");
  if (dev) {
    contents.session.webRequest.onHeadersReceived({ urls: [`${new URL(dev).origin}/*`] }, (details, callback) => {
      callback({ responseHeaders: { ...details.responseHeaders, "Content-Security-Policy": [policy] } });
    });
  } else {
    const root = resolve(import.meta.dirname, "../renderer");
    protocol.handle("yard-app", async request => {
      const url = new URL(request.url);
      const path = resolve(root, decodeURIComponent(url.pathname.slice(1)));
      if (url.host !== "app" || !path.startsWith(root + sep)) return new Response(null, { status: 404 });
      const response = await net.fetch(pathToFileURL(path).href);
      const headers = new Headers(response.headers);
      headers.set("Content-Security-Policy", policy);
      return new Response(response.body, { headers, status: response.status });
    });
  }
  const item = (label: string, accelerator: string, action: string): MenuItemConstructorOptions => ({
    label, accelerator, click: () => contents.send("menu", action),
  });
  Menu.setApplicationMenu(Menu.buildFromTemplate([
    { role: "appMenu" }, { role: "editMenu" },
    { label: "Agent", submenu: [
      item("New Chat", "CmdOrCtrl+N", "new-chat"), item("Focus Agent", "CmdOrCtrl+L", "focus-agent"),
      item("Stop Agent", "CmdOrCtrl+.", "stop-agent"),
    ] },
    { label: "View", submenu: [
      item("Toggle Agent", "CmdOrCtrl+B", "toggle-agent"), item("Toggle Terminal", "Ctrl+`", "toggle-terminal"),
      { type: "separator" }, { role: "togglefullscreen" },
    ] },
    { role: "windowMenu" },
  ]));
  return { win, url: dev || "yard-app://app/index.html" };
}
