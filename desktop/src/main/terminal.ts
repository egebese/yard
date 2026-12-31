import { randomUUID } from "node:crypto";
import { basename } from "node:path";
import { spawn, type IPty } from "node-pty";
import { shell, type Environment } from "./environment";

type Size = { cols: number; rows: number };

export class Terminals {
  private sessions = new Map<string, IPty>();

  open(cwd: string, size: Size, settings: Environment, integration: string, send: (channel: string, ...args: unknown[]) => void) {
    const id = randomUUID();
    const env = { ...settings.env, TERM_PROGRAM: "Yard", COLORTERM: "truecolor", PWD: cwd };
    if (basename(shell) === "zsh") {
      Object.assign(env, { ZDOTDIR: integration, YARD_ZDOTDIR: settings.env.ZDOTDIR, YARD_BIN: settings.bin });
    }
    const pty = spawn(shell, ["-l"], { cwd, cols: size.cols, rows: size.rows, env, name: "xterm-256color" });
    this.sessions.set(id, pty);
    pty.onData(data => send("terminal:data", id, data));
    pty.onExit(({ exitCode }) => {
      this.sessions.delete(id);
      send("terminal:exit", id, exitCode);
    });
    return id;
  }

  write(id: string, data: string) {
    this.sessions.get(id)?.write(data);
  }

  resize(id: string, { cols, rows }: Size) {
    if (cols > 0 && rows > 0) this.sessions.get(id)?.resize(cols, rows);
  }

  close(id: string) {
    this.sessions.get(id)?.kill();
    this.sessions.delete(id);
  }

  async closeAll() {
    await Promise.all(Array.from(this.sessions, ([id, pty]) => {
      const exited = Promise.withResolvers<void>();
      const force = setTimeout(() => pty.kill("SIGKILL"), 1000);
      pty.onExit(() => { clearTimeout(force); exited.resolve(); });
      this.close(id);
      return exited.promise;
    }));
  }
}
