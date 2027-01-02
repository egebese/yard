// Signs Yard with a Developer ID, has Apple check it, and makes the disk image others download. Publishes nothing.
// Needs a "Developer ID Application" certificate in the keychain and https://asccli.sh signed in (`asc auth login`).
// YARD_IDENTITY names another certificate; --unchecked leaves Apple out, to try the rest.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, rmSync, writeFileSync } from "node:fs";

// Everyone on the Mac it ends up on has to be able to read it.
process.umask(0o022);
const { version } = JSON.parse(readFileSync("package.json", "utf8"));
const checked = !process.argv.includes("--unchecked");
const read = (tool, ...args) => execFileSync(tool, args, { encoding: "utf8" });
const run = (tool, ...args) => execFileSync(tool, args, { stdio: "inherit" });

const wanted = process.env.YARD_IDENTITY ?? "Developer ID Application:";
const identity = read("security", "find-identity", "-v", "-p", "codesigning").split("\n").find(line => line.includes(wanted) && !line.includes("REVOKED"))?.match(/([0-9A-F]{40}) "(.+)"/);
if (!identity) throw new Error(`No certificate "${wanted}" in the keychain`);
const [, print, name] = identity;
console.log(`Signing Yard ${version} as ${name}`);

const app = "dist/mac-arm64/Yard.app";
const image = `dist/Yard-${version}-arm64.dmg`;
rmSync("dist", { recursive: true, force: true });
const builder = (target, ...args) => run("pnpm", "exec", "electron-builder", "--mac", target, "--arm64", "--publish", "never", ...args);

/** Has Apple look through a file, and fastens its answer to `to`. */
function check(file, to) {
  if (!checked) return;
  const answer = JSON.parse(read("asc", "notarization", "submit", "--file", file, "--wait", "--timeout", "1h", "--output", "json"));
  const { id, attributes } = answer.data ?? answer;
  const status = attributes?.status ?? answer.status;
  if (status !== "Accepted") throw new Error(`Apple did not accept ${file} (${status}): asc notarization log --id ${id ?? answer.id}`);
  run("xcrun", "stapler", "staple", to);
}

builder("dir", "-c.mac.hardenedRuntime=true", `-c.mac.identity=${name.replace(/^Developer ID Application: /, "")}`, ...(name.startsWith("Developer ID") ? [] : ["-c.mac.type=development"]));
run("codesign", "--verify", "--deep", "--strict", app);
run("ditto", "-c", "-k", "--keepParent", app, "dist/Yard.zip");
check("dist/Yard.zip", app);
rmSync("dist/Yard.zip");

builder("dmg", "--prepackaged", app);
run("codesign", "--sign", print, "--timestamp", image);
check(image, image);
if (checked) {
  run("spctl", "--assess", "--type", "execute", "-v", app);
  run("spctl", "--assess", "--type", "open", "--context", "context:primary-signature", "-v", image);
}
const sum = createHash("sha256").update(readFileSync(image)).digest("hex");
writeFileSync(`${image}.sha256`, `${sum}  ${image.slice(5)}\n`);
console.log(`${image}\n${sum}`);
