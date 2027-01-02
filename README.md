# Yard

A parametric 3D editor for printable parts with an AI agent beside it, in one macOS app.
You drag, draw and type dimensions; the agent edits the same document through Yard's MCP server or the `yard` command. Both see every change live and share one undo history.

![The stress in a wall hook under 10 kg in Yard's editor, red at the bend: it is rated for 2.9 kg where the weight hangs, 1.7 kg if it slips to the tip](docs/load.webp)

**[Download Yard for macOS](https://github.com/egebese/yard/releases/latest)** (Apple silicon), signed and checked by Apple. Open the disk image and drag Yard into Applications.

- **Watch it being made**: what the agent sends appears part by part, with words for each step; its load tests and searches show in your view as well.
- **Exact CAD** (OpenCASCADE): primitives, sketches, extrude, revolve, sweep, loft, threads, text, holes, fillets, chamfers, shells, patterns, parameters and formulas. STEP in and out.
- **Meshes** (Manifold): STL, OBJ, 3MF and GLB, repaired into solids and combined with CAD bodies.
- **Simulate**: drawers, lids and arms move by hand or by themselves and stop at what they hit; tests of how a thing swings when it is touched, whether it tips, and how it falls.
- **Strength**: rates what a part may carry in its use, from layer direction, walls, infill, filament, time, warmth and stakes, by [a standard with sources](STRENGTH.md), and names the trial to do on the real part. Stress (MPa), strength used and bending show on the part with lines of equal value, and follow the weight as you change it. It is an estimate, and never meant for anything a person's safety hangs on.
- **Make it lighter**: takes away what a hook, bracket or arm does not need to carry its weight, while you watch. The result is ordinary CAD, rated and checked before it is offered.
- **Print check**: bed, walls, overhangs, floating or unjoined parts, overlaps, weight, with one-click fixes.
- **Slicing**: G-code for Bambu Lab printers through Bambu Studio's command line, with time, weight and a layer preview.
- **To the printer**: compares a slice with what is loaded, hands it to Bambu Connect or Bambu Studio, follows the print over the local network and keeps a record. Yard only reads the printer; Print is pressed in Bambu's app.
- **Technical drawings**: hidden lines, dimensions, title block, as SVG, PDF or true-size DXF.
- **Nothing gets lost**: 200 undo steps that outlive the server, and a version kept every 20 minutes of work.
- **fal**: words → picture → printable model, placed on the bed at the height you ask for.

![The same hook drawn at true size on a wall, beside a light switch](docs/wall.webp)

The engine is Rust: a native server, MCP server and CLI, and a WebAssembly editor drawn with wgpu. The app around it is Electron, with [omp](https://omp.sh) as its agent.

## Use

**The app**: the agent on the left, the editor on the right, a terminal below (<kbd>⌃</kbd><kbd>&#96;</kbd>). It brings its own `omp`: sign in once in the agent panel, or go on with the account `omp` already has on this Mac. Every project keeps its own conversation.

**The command**: the app's own terminal has `yard`. For other terminals and agents, link it:

```sh
ln -s /Applications/Yard.app/Contents/Resources/bin/yard /usr/local/bin/yard
```

**Other agents**: `yard mcp`, or `http://127.0.0.1:4870/mcp` while Yard runs ([API.md](API.md)).

The app, the `yard` command and other agents share one server and the same projects; `yard open` shows them in the app. Projects are folders in `~/Yard` (or `$YARD_HOME`): `scene.json`, `assets/`, `exports/`, and `.history/` with the undo steps and earlier versions.

## Build

It is made and tried on Macs with Apple silicon only. Needs Rust with the `wasm32-unknown-unknown` target, [trunk](https://trunkrs.dev), and the wasm-bindgen CLI in the version `Cargo.lock` has.

```sh
git clone https://github.com/egebese/yard && cd yard
./install.sh   # builds the editor and the server, then links the command and the agent skills
yard open
```

Two things are optional: slicing needs [Bambu Studio](https://bambulab.com/en/download/studio) installed, and making models from words or pictures needs the [genmedia CLI](https://genmedia.sh) with your own fal account, which it bills. Yard itself holds no keys.

The app needs Node and pnpm besides:

```sh
cd desktop && pnpm install && pnpm dist   # desktop/dist/mac-arm64/Yard.app
```

That one is signed for your Mac only; the [releases](https://github.com/egebese/yard/releases) are signed for every Mac (`pnpm release`).

| Path | Contents |
| --- | --- |
| `crates/yard-model` | The document, its edits, the API types; shared by all others |
| `crates/yard-physics` | Collisions of moving parts, and the tests: load, swinging, tipping and falls |
| `crates/yard-kernel` | Geometry, import and export, print check, drawings |
| `crates/yard-render` | wgpu renderer, camera, picking, gizmos; browser and headless |
| `crates/yard-printer` | Reading a Bambu Lab printer on the local network |
| `crates/yard` | Server, MCP server and command line ([API.md](API.md)) |
| `desktop` | The Electron app: window, agent panel, terminal |
| `ui` | The editor (Leptos) |
| `skills` | What agents know about Yard: `yard` (start here), `yard-make`, `yard-print`, `yard-strength`, `yard-simulate`, `yard-workshop`, `yard-generate`, and `yard-dev` for work on Yard itself |

```sh
cargo test --workspace --exclude yard-ui
```

## Licence

[Apache 2.0](LICENSE). Text uses [Inter](crates/yard-kernel/assets/Inter-OFL.txt) under the SIL Open Font License. What the app bundles is listed in [its notices](desktop/THIRD-PARTY-NOTICES.txt).

The certificates in `crates/yard-printer/src` are Bambu Lab's public ones, to recognise a real printer. Yard is not made or endorsed by Bambu Lab.
