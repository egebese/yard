import { cpSync, rmSync } from "node:fs";

rmSync("out/agent", { recursive: true, force: true });
cpSync("agent", "out/agent", { recursive: true });
cpSync("../skills", "out/agent/skills", { recursive: true });
