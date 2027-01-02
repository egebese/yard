# Yard HTTP API

`yard serve` listens on `127.0.0.1:4870`. Bodies and answers are JSON of the types in `crates/yard-model/src/api.rs` unless noted.
A failed request answers 4xx/5xx with `Failure`.

| Request | Does |
| --- | --- |
| `GET /` | The editor (`ui/dist`) |
| `GET /ws` | Editor WebSocket: `State` on connect and after changes; `ShowMessage` and `PrintersMessage` between states |
| `GET /ws/host` | Agent host WebSocket: receives `AskMessage` (`{"ask":"…"}`). The latest connected host wins. Connecting or leaving republishes `State`; `agent` stays true while any host is connected |
| `GET /api/version` | `ServerVersion`: `build` (lowercase SHA-256 of the running executable) and `home` (projects folder) |
| `GET /api/state` | `State` |
| `GET /api/mesh/{hash}` | `MeshData::encode` bytes; immutable |
| `POST /api/ops` | `OpsRequest` → `OpResult` |
| `POST /api/undo`, `POST /api/redo` | 204 |
| `GET /api/versions` | `[Version]`: the project as it was earlier, latest first |
| `POST /api/restore` | `Restore`: goes back to one of them, as a step that can be undone → 204 |
| `POST /api/stop` | Ends the server between two changes → 204. With `?if_idle=true`, leaves it running if editors or agent hosts are connected (409) |
| `POST /api/selection` | `Selection` → 204 |
| `GET /api/slicer` | `Slicer`: whether Bambu Studio is there, and its printers, materials and qualities for the project's printer |
| `POST /api/slice` | `SliceRequest` → `Sliced`: G-code for the project's printer, with time and weight per plate. `choices.purpose` (`draft`, `everyday`, `strong`, `fine`) sets what the other choices leave open |
| `POST /api/slice/plan` | `SliceRequest` → `SlicePlan`: the settings that slice would use and why, without slicing |
| `GET /api/slices/{id}/{plate}` | `Toolpaths::encode`: the lines of plastic of a plate, for the layer preview |
| `POST /api/slices/{id}/open` | shows the result in Bambu Studio, which sends it to the printer → 204 |
| `GET /api/printers` | `Printers`: linked printers and live status |
| `POST /api/printers` | `AddPrinter` → `Printers`. The LAN access code stays in the system keychain |
| `DELETE /api/printers/{serial}` | Forget the printer → `Printers` |
| `POST /api/printers/discover` | Listen for printer announcements on the LAN → `Printers` |
| `GET /api/slices/{id}/preflight?serial=…` | `Preflight`: check a slice, optionally against one linked printer |
| `POST /api/slices/{id}/send` | `SendPrint` → `PrintRecord`. Opens Bambu Connect or Studio; the user presses Print there |
| `GET /api/prints` | `[PrintRecord]`: this project's prints, latest first |
| `POST /api/prints/{id}` | `PrintUpdate` → `PrintRecord`: record an outcome or note |
| `POST /api/show` | `Show` → 204: point open editors at objects without changing the document. Unknown object or motion ids give 400. Example: `{"panel":"inspect","frame":["base"],"select":["base"],"from":"front"}`. `"place":"wall"` opens the Scene view there |
| `POST /api/assets?name=part.stl` | Raw file bytes → `Asset` (the stored name may differ) |
| `GET /api/assets/{name}` | The file |
| `POST /api/import?asset=NAME&x=0&y=0` | Places a mesh, STEP or drawing asset on the bed → `OpResult` |
| `POST /api/generate` | `Generate` → `Job`; progress arrives in `State::jobs`. Costs money |
| `POST /api/agent` | `{"text": "…"}` → 204: sends the request, with project and selection context, to the latest agent host; an error when none is connected |
| `GET /api/geometry/{id}` | `Geometry`: edges and faces of a CAD body, in its own space |
| `GET /api/check` | `Report` |
| `POST /api/simulate` | `SimulateRequest` → `Simulation`: how far each motion gets and what it hits |
| `GET /ws`, `{"live": …}` | `WatchMessage`: what an agent does, for editors to show while it happens: how its edits came together step by step, what it is at, the load it tested, the search it started |
| `POST /api/lighten` | `LightenRequest` → `LightenState`: starts looking for a lighter shape of one part; `GET /api/lighten/{id}` tells how far it is and what was found, `DELETE` stops it, as does another search. Changes nothing: `found.fix` has the edits, to be sent with `only_at` |
| `POST /api/test/load` | `LoadRequest` → `LoadResult`: what the parts may carry by [STRENGTH.md](STRENGTH.md), in a few seconds; its coloured shape is `GET /api/test/load/{id}` (`LoadField::encode`) |
| `POST /api/test/shake` | `ShakeRequest` → `ShakeResult`: how something swings when it is pushed and let go, as in [STRENGTH.md](STRENGTH.md#does-it-swing); the shape of each way it swings is `GET /api/test/shake/{id}` (`LoadField::encode`) |
| `POST /api/test/tip` | `TipRequest` → `TipResult` |
| `POST /api/test/fall` | `FallRequest` → `FallResult`; its recording is `GET /api/test/fall/{id}` (`Frames::encode`) |
| `GET /api/drawing.svg?views=front,top&…` | The drawing sheet (`DrawingOptions` as query), black on white |
| `GET /api/render.png?view=iso&w=1200&h=900&ids=&overhang=0&clip=&pose=&place=&person=true` | A picture; `clip` is like `x:12.5`, `pose` like `pull:120`. `place` is `desk`, `wall`, `warehouse` or `auto` and shows the design standing there at true size, as the editor's Scene view does; `person=false` leaves the 1.75 m figure out of the warehouse |
| `POST /api/picture?place=desk` | A PNG as body → `Exported`: keeps the picture the Scene view took in the project's exports |
| `POST /api/export` | `ExportRequest` → `Exported` |
| `POST /api/reveal` | `{"path": "…"}`: shows an exported file in Finder → 204 |
| `GET /api/projects` | `[Project]` |
| `POST /api/projects` | `{"name": "Phone stand"}` creates and opens, `{"path": "…"}` opens → `State` |

Printer types are in `crates/yard-model/src/printer.rs`. From the CLI, `yard point --panel inspect --select base --frame base --from front` sends `Show`; `yard show base` reads the object.

## MCP

Use one transport. With Yard running, connect to `http://127.0.0.1:4870/mcp` (stateless Streamable HTTP, including handshake-era clients). For stdio, `yard mcp` starts or reuses the local server. Both work on the same project as the editor.

For omp, add this to `.omp/mcp.json`:

```json
{"mcpServers":{"yard":{"type":"http","url":"http://127.0.0.1:4870/mcp"}}}
```

For stdio, replace the `yard` entry with `{"type":"stdio","command":"yard","args":["mcp"]}`. For Claude Code run `claude mcp add --transport http yard http://127.0.0.1:4870/mcp` or `claude mcp add --transport stdio yard -- yard mcp`.

Start with `state`, read `help` for edit syntax, then `edit`, `check`, `render` and `show`. `image` and `model` use paid fal credits and require an explicit user request. `send_print` hands over a slice; it never starts the printer.
