import { execFile } from "node:child_process";
import { homedir, userInfo } from "node:os";
import { dirname } from "node:path";
import { promisify } from "node:util";

const run = promisify(execFile);
export const shell = process.env.SHELL || userInfo().shell || "/bin/zsh";

/** `bin` leads the PATH: Yard's own command and the omp it carries. */
export type Environment = { env: NodeJS.ProcessEnv; bin: string; omp: string };

export async function environment(binary: string, omp: string, port: number): Promise<Environment> {
  const env: NodeJS.ProcessEnv = {};
  for (const [key, value] of Object.entries(process.env)) {
    // Never attach a child to the launching terminal's agent or Electron runtime.
    if (!/^(TERN_|ELECTRON_|PI_SESSION_|PI_TOUCH_|PI_TERMINAL_|PI_TOOL_|OMP_BASH_|npm_|NODE_OPTIONS$|PWD$)/.test(key)) env[key] = value;
  }
  env.SHELL = shell;
  env.YARD_PORT = String(port);
  try {
    // Shell profiles can print greetings before PATH and run logout hooks afterwards.
    const { stdout } = await run(shell, ["-ilc", 'printf "\\0%s\\0" "$PATH"'], { cwd: homedir(), env, timeout: 5000 });
    env.PATH = stdout.split("\0")[1] || env.PATH;
  } catch (error) {
    console.warn("Cannot read login PATH", error);
  }
  const bin = [...new Set([dirname(binary), dirname(omp)])].join(":");
  env.PATH = `${bin}:${env.PATH}`;
  return { env, bin, omp };
}

