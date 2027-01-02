import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";

// What is given away must not tell where it was built. The flags make everything be compiled anew, so it has a folder of its own.
const target = resolve("../target/app");
const env = {
  ...process.env, CARGO_TARGET_DIR: target,
  CARGO_ENCODED_RUSTFLAGS: [`--remap-path-prefix=${homedir()}=~`, `--remap-path-prefix=${resolve("..")}=yard`].join("\x1f"),
};
execFileSync("trunk", ["build", "--release"], { cwd: "../ui", stdio: "inherit", env });
execFileSync("cargo", ["build", "--release", "-p", "yard"], { cwd: "..", stdio: "inherit", env });
const server = `${target}/release/yard`;
if (readFileSync(server).includes(homedir())) throw new Error(`${server} has ${homedir()} in it`);

// Reject builds linked to a developer's local Homebrew or SDK installation.
const libs = execFileSync("otool", ["-L", server], { encoding: "utf8" });
for (const lib of libs.trim().split("\n").slice(1)) {
  if (!/^\s*\/(System\/Library|usr\/lib)\//.test(lib)) throw new Error(`Non-system library: ${lib}`);
}

const mark = readFileSync("mark.svg", "utf8")
  .replace("<svg ", '<svg x="212" y="208" width="600" height="600" ')
  .replace("currentColor", "white");
writeFileSync("out/icon.svg", `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <linearGradient id="orange" x2="0" y2="1">
    <stop stop-color="#ff9a5c"/><stop offset="1" stop-color="#ff6a1f"/>
  </linearGradient>
  <rect x="100" y="107" width="824" height="824" rx="184" fill="#c74a14"/>
  <rect x="100" y="99" width="824" height="824" rx="184" fill="#ffcb9e"/>
  <rect x="100" y="105" width="824" height="820" rx="184" fill="url(#orange)"/>
  ${mark}
</svg>`);
execFileSync("sips", ["-s", "format", "png", "out/icon.svg", "--out", "out/icon.png"]);
