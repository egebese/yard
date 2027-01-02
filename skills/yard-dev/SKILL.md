---
name: yard-dev
description: 'Use when changing Yard itself, the Rust and WebAssembly 3D editor, its Electron app and MCP server in egebese/yard: fixing its bugs, adding shapes, edits, panels or tests, installing a new build, or finding out why the editor shows an old version. Triggers: "Yard''da hata var", "Yard''a özellik ekle", "Yard''ı güncelle", yard-kernel, yard-physics, yard-render, `yard serve`, OPS.md. For designing something with Yard see yard.'
---
# Working on Yard

`skills/yard-dev` is linked from the checkout: follow the link (`readlink ~/.agents/skills/yard-dev`) to find it. Read `README.md` for the parts and `API.md` for the server.

## Where things go

- `crates/yard-model`: the document (`lib.rs`), its edits (`ops.rs`), requests and answers. Everything that crosses a border is a type here, shared by server, command line and editor. Unknown fields are refused, so a page older than its server can't read a new field: it reloads itself.
- `crates/yard-kernel`: geometry, import, export, check, drawings. `crates/yard-physics`: motions and tests, on `Piece`s, away from the project.
- `crates/yard`: server, command line, `project.rs` (saving, undo), `history.rs` (what is kept in `.history`), slicer, fal.
- `crates/yard/src/mcp.rs`: the MCP tools; they and the commands share their output. `crates/yard/src/printing.rs` and `crates/yard-printer`: the printer. It is only ever read; prints are handed to Bambu Connect.
- `desktop`: the Electron app. `src/main` runs the server, omp (`--mode rpc-ui`) and the terminals, `src/renderer` is the agent panel and the window around the editor's page, `scripts/omp.mjs` pins the omp it carries, `agent/` the plugin that gives omp the MCP server and these skills.
- `ui`: Leptos editor; its engine draws with `crates/yard-render`.
- An edit, shape or field that agents can use belongs in `crates/yard/OPS.md` (`yard help-ops`) and, when it changes how to work, in `skills/`.

A new edit: `Op` in the model with its test, then `OPS.md`, then the panel. A new test or report: types in the model, the work in physics or kernel, a route in `server.rs` and `API.md`, output in `main.rs`, then the panel.

Rules that hold the whole together: long work never holds the project's lock (see `App::stage`); a step leaves the undo list only once the change is saved; files are replaced whole (`history::write`).

## Never try things on the user's server

Theirs runs on port 4870 with `~/Yard`. Use your own:

```sh
export YARD_PORT=4871 YARD_HOME=/tmp/yard-dev
target/release/yard new Try        # starts it
target/release/yard stop           # at the end; then delete the folder
```

To try their project, copy its folder into yours. Unset both variables before running a command meant for the user.
The same two variables make a second copy of the app safe to try: `YARD_PORT=4871 YARD_HOME=… pnpm dev` in `desktop`.

## Checking

```sh
cargo test --workspace --exclude yard-ui
cargo clippy --workspace --exclude yard-ui --all-targets
cargo clippy -p yard-ui --target wasm32-unknown-unknown
```

Physics tests compare with numbers worked out by hand and published trials: when one fails, check the scene before the expectation. The load test's numbers and factors are a standard with sources, `STRENGTH.md`: change both together. The panel has no tests: build it (`cd ui && trunk build --release`, then the server, which carries the page inside), open your port in a browser with WebGPU or WebGL and look, also at 292 px panel width.

## Installing

The app: `cd desktop && pnpm install && pnpm dist` makes `desktop/dist/mac-arm64/Yard.app`. The app and the `yard` command share one server and `~/Yard`; the app replaces a server of another build. `pnpm dist` signs for this Mac only.

A release: raise the version in `Cargo.toml` and `desktop/package.json` together, commit, then `cd desktop && pnpm release`. It signs with the Developer ID in the keychain, has Apple check app and disk image through `asc`, and leaves `desktop/dist/Yard-<version>-arm64.dmg` with its checksum. Install that one and try it before publishing with `gh release create v<version>`.

The command and the skills: `./install.sh` builds editor and server, links command and skills, and stops the running server; the next `yard` command starts the new one with the project and its undo steps as they were. Then look at the user's window itself, not only at the server: an old page there has to reload (it does by itself; else ⌘R).
