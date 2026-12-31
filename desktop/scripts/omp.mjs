// Fetches the omp that Yard carries as its agent. What the agent panel relies on changes between omp's versions,
// so a newer one is a change made here, and tried.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync } from "node:fs";

const version = "19.9.0";
const sha256 = "6e0f56d78081aedd269e9fe80fa2e21b8729c9a175b21eba3071db4ff8c451eb";
const url = `https://github.com/can1357/oh-my-pi/releases/download/v${version}/omp-darwin-arm64`;
const hash = path => createHash("sha256").update(readFileSync(path)).digest("hex");

if (!existsSync("vendor/omp") || hash("vendor/omp") !== sha256) {
  mkdirSync("vendor", { recursive: true });
  execFileSync("curl", ["-fL", "--retry", "3", "-o", "vendor/omp.part", url], { stdio: "inherit" });
  if (hash("vendor/omp.part") !== sha256) throw new Error(`${url} is not the omp ${version} Yard was made with`);
  chmodSync("vendor/omp.part", 0o755);
  renameSync("vendor/omp.part", "vendor/omp");
}
