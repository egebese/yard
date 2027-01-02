//! Both transports use the same tools and the same local API client as the CLI.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use axum::Router;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rmcp::handler::server::common::{reject_cursor, schema_for_input};
use rmcp::handler::server::router::tool::{ToolRoute, ToolRouter};
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::model::{CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, IntoContents, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use schemars::JsonSchema;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use yard_model::{Lasts, Outcome, PanelName, PrintRecord, PrintUpdate, Purpose, SendPrint, Sender, Show, Stakes, Values, View};

use crate::render::RenderOptions;
use crate::{Client, Cmd, EngineArg, OPS, Service, Test, Wait, Weight, command, edit, open_project, picture, run_test, segment, server::App, show_editors, summary};

pub fn routes(port: u16) -> Router<Arc<App>> {
    let yard = Yard::new(Client::local(port));
    let config = StreamableHttpServerConfig::default().with_legacy_session_mode(false).with_json_response(true);
    let service = StreamableHttpService::new(move || Ok(yard.clone()), Arc::new(NeverSessionManager::default()), config);
    Router::new().route_service("/mcp", service)
}

pub async fn stdio(client: Client) -> Result<()> {
    Yard::new(client).serve(rmcp::transport::stdio()).await?.waiting().await?;
    Ok(())
}

struct Yard {
    client: Client,
    tools: ToolRouter<Self>,
}

impl ServerHandler for Yard {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION")))
            .with_instructions("Start with state (the user's open project), then help for edit syntax. Use edit for one undoable step, check for printability, render to inspect it, and show to point the user's editor at the result. Millimetres, degrees, Z up, bed at Z=0.")
    }

    async fn list_tools(&self, request: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        reject_cursor(request.as_ref())?;
        Ok(ListToolsResult { tools: self.tools.list_all(), ..Default::default() })
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.get(name).cloned()
    }

    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        self.tools.call(ToolCallContext::new(self, request, context)).await
    }
}

// These are synchronous CLI actions. Never run a loopback request on the executor that must answer it.
fn tool<T, U>(name: &'static str, description: &'static str, annotations: ToolAnnotations, run: fn(&Client, T) -> Result<U>) -> ToolRoute<Yard>
where
    T: DeserializeOwned + JsonSchema + 'static,
    U: IntoContents + 'static,
{
    let schema = schema_for_input::<T>().expect("tool arguments are objects");
    let attr = Tool::new(name, description, schema).with_annotations(annotations);
    ToolRoute::new_dyn(attr, move |ctx: ToolCallContext<Yard>| {
        let client = ctx.service.client.clone();
        Box::pin(async move {
            let result = tokio::task::spawn_blocking(move || {
                let input = serde_json::from_value(Value::Object(ctx.arguments.unwrap_or_default()))?;
                run(&client, input).map(IntoContents::into_contents)
            }).await;
            let answer = match result {
                Ok(Ok(content)) => CallToolResult::success(content),
                Ok(Err(e)) => CallToolResult::error(vec![ContentBlock::text(format!("{e:#}"))]),
                Err(e) => CallToolResult::error(vec![ContentBlock::text(format!("Yard could not finish the request: {e}"))]),
            };
            Ok(answer.into())
        })
    })
}

impl Yard {
    fn new(client: Client) -> Arc<Self> {
        let mut tools = ToolRouter::new();
        let read = ToolAnnotations::new().read_only(true).destructive(false).open_world(false);
        let add = read.clone().read_only(false);
        let write = add.clone().destructive(true);
        let external = add.clone().open_world(true);
        tools.add_route(tool("state", "Inspect the open scene: project, printer, parameters, objects, bounds, errors, motions, selection and generation jobs.", read.clone(), |c, a: StateArgs| command(c, Cmd::State { json: a.json })));
        tools.add_route(tool("object", "Get one object's full JSON definition and evaluated size and bounds. Use its fields to build a set patch.", read.clone(), |c, a: Object| command(c, Cmd::Show { id: a.id })));
        tools.add_route(tool("help", "Get the Yard edit reference (OPS.md): operation names, shapes, coordinates, dimensions and examples.", read.clone(), |_, _: Empty| Ok(OPS.to_owned())));
        tools.add_route(tool("edit", "Apply an ordered list of edits atomically as one agent undo step. Use help for syntax. Returns affected objects and any evaluation errors.", write.clone(), |c, a: Edit| edit(c, a.ops, a.label)));
        tools.add_route(tool("undo", "Undo the last change in the shared project, even if made by the user. Returns state.", write.clone(), |c, _: Empty| command(c, Cmd::Undo)));
        tools.add_route(tool("redo", "Reapply the last undone change. Returns state.", write.clone(), |c, _: Empty| command(c, Cmd::Redo)));
        tools.add_route(tool("versions", "List earlier project snapshots, newest first, with timestamps for restore.", read.clone(), |c, _: Empty| command(c, Cmd::Versions)));
        tools.add_route(tool("restore", "Replace the current scene with a saved version. This is undoable.", write.clone(), |c, a: Restore| command(c, Cmd::Restore { at: a.at })));
        tools.add_route(tool("projects", "List local projects and their folders, most recently changed first.", read.clone(), |c, _: Empty| command(c, Cmd::Projects)));
        tools.add_route(tool("open", "Switch all editors to an existing project and return its state.", external.clone(), |c, a: Open| {
            open_project(c, &a.project)?;
            summary(&c.state()?)
        }));
        tools.add_route(tool("new", "Create a new empty project and open it in all editors.", add.clone(), |c, a: New| command(c, Cmd::New { name: a.name })));
        tools.add_route(tool("geometry", "Read CAD edges and faces in object coordinates. Pick by edge midpoints or face points with {\"near\":[[x,y,z]]}.", read.clone(), |c, a: Object| command(c, Cmd::Geometry { id: a.id })));
        tools.add_route(tool("check", "Check printability: walls, overhangs, contact, overlaps, bed and weight. Only changes the scene if fix is true.", write.clone(), |c, a: Check| command(c, Cmd::Check { json: a.json, fix: a.fix })));
        tools.add_route(tool("simulate", "Sweep each motion through its range and report where it stops, collides or just clears another part.", read.clone(), |c, a: Simulate| command(c, Cmd::Simulate { pose: a.pose, json: a.json })));
        tools.add_route(tool("load", "Rate what a part may carry in use, by Yard's standard: bends it as it is printed (layer direction, walls, infill, filament) and held, and allows for how long, how warm and what is at stake. Also returns where it gives way first, screw forces, other ways to make it, and the trial that proves it.", read.clone(), |c, a: Load| {
            run_test(c, Test::Load { weight: a.into(), json: false })
        }));
        tools.add_route(tool("lighten", "Take away what a flat printed part (hook, bracket, arm) does not need to carry its weight: openings straight through its layers, no supports, rated by Yard's standard on the finished shape. Takes about a minute. Only changes the scene if apply is true; one undo takes it back.", write.clone(), |c, a: Lighten| {
            command(c, Cmd::Lighten { weight: a.load.into(), strut: a.strut, outline: a.outline, apply: a.apply })
        }));
        tools.add_route(tool("shake", "Tell how a part swings when it is pushed and let go, with what it carries on it: how far, how many times a second, how soon it is still, and every way it swings by itself. For monitor arms, camera and phone holders, shelves, lamps. An estimate for comparing shapes: measured prints swung slower, and how far they sway was not measured.", read.clone(), |c, a: Shake| {
            run_test(c, Test::Shake { ids: a.ids.join(","), kg: a.kg, at: a.at, foot: a.foot.unwrap_or(60.0), centre: a.centre, hold: a.hold.unwrap_or_else(|| "bottom".into()), push: a.push.unwrap_or(2.0), purpose: a.purpose.unwrap_or(Purpose::Strong), infill: a.infill, walls: a.walls, json: false })
        }));
        tools.add_route(tool("tip", "Estimate stability, centre of gravity, tilt angle and push needed to tip the assembly.", read.clone(), |c, a: Tip| {
            run_test(c, Test::Tip { ids: a.ids.join(","), pose: a.pose, kg: a.kg, at: a.at })
        }));
        tools.add_route(tool("fall", "Run a drop or push test. Reports movement, final orientation changes and hardest hits.", read.clone(), |c, a: Fall| {
            run_test(c, Test::Fall { ids: a.ids.join(","), loose: a.loose, pose: a.pose, lift: a.lift, lean: a.lean.unwrap_or_else(|| "0,0".into()), push: a.push, toward: a.toward.unwrap_or_else(|| "0,1,0".into()), at: a.at, seconds: a.seconds.unwrap_or(3.0) })
        }));
        tools.add_route(tool("render", "Inspect a PNG image of the scene or selected objects, optionally sectioned, posed or coloured by overhang, or standing in a place (desk, wall, warehouse) to show its size. Does not move the editor.", read.clone(), |c, a: RenderOptions| {
            Ok(ContentBlock::image(STANDARD.encode(picture(c, a)?), "image/png"))
        }));
        tools.add_route(tool("drawing", "Write a dimensioned technical drawing to the project's exports folder, replacing the same file. Returns its path.", write.clone(), |c, a: Drawing| {
            command(c, Cmd::Drawing { format: a.format.unwrap_or_else(|| "pdf".into()), views: a.views.unwrap_or_else(|| "front,top,right,iso".into()), sheet: a.sheet.unwrap_or_else(|| "a4".into()), scale: a.scale, no_hidden: a.no_hidden, no_dims: a.no_dims, ids: a.ids.join(",") })
        }));
        tools.add_route(tool("export", "Write a model in the project's exports folder, replacing the same file. Returns path and size.", write.clone(), |c, a: Export| {
            command(c, Cmd::Export { format: a.format.unwrap_or_else(|| "3mf".into()), ids: a.ids.join(",") })
        }));
        tools.add_route(tool("slicer", "List Bambu Studio printers, materials and qualities. Set the project printer with edit before slicing.", read.clone(), |c, _: Empty| command(c, Cmd::Slicer)));
        tools.add_route(tool("slice", "Slice with local Bambu Studio. Give the purpose; Yard chooses the settings, supports and brim from it and the parts' shape. Writes .gcode.3mf, replacing that of the same objects. Returns slice id, settings, time, grams, plates, notes and warnings. Does not print.", write.clone(), |c, a: Slice| {
            command(c, Cmd::Slice { ids: a.ids.join(","), purpose: a.purpose, material: a.material, quality: a.quality, infill: a.infill, walls: a.walls, supports: a.supports, brim: a.brim, orient: a.orient, copies: a.copies.unwrap_or(1), open: false })
        }));
        tools.add_route(tool("printers", "Read linked printers, serials, connection status, filament slots, job progress and reported errors as JSON.", read.clone().open_world(true), |c, _: Empty| Ok(String::from_utf8(c.bytes("printers", &[])?)?)));
        tools.add_route(tool("preflight", "Check a slice against a printer before handing over. Stop items block printing; ask the user to verify look items.", read.clone().open_world(true), |c, a: Preflight| {
            let serial = a.serial.as_deref().map(|s| ("serial", s));
            Ok(String::from_utf8(c.bytes(&format!("slices/{}/preflight", segment(&a.slice)?), serial.as_slice())?)?)
        }));
        tools.add_route(tool("send_print", "After preflight and the user's request, hand a slice to Bambu Connect or Studio and record it. Only the user can press Print in that app.", external.clone(), |c, a: Send| {
            let record: PrintRecord = c.post_for(&format!("slices/{}/send", segment(&a.slice)?), &SendPrint { to: a.to, serial: a.serial })?;
            Ok(serde_json::to_string(&record)?)
        }));
        tools.add_route(tool("prints", "Read the project's print records as JSON, newest first, including outcomes and notes.", read, |c, _: Empty| Ok(String::from_utf8(c.bytes("prints", &[])?)?)));
        tools.add_route(tool("update_print", "Correct the recorded outcome or replace the note for one print. Does not control a printer.", write, |c, a: Update| {
            if a.outcome.is_none() && a.note.is_none() {
                bail!("give an outcome or a note");
            }
            let record: PrintRecord = c.post_for(&format!("prints/{}", segment(&a.id)?), &PrintUpdate { outcome: a.outcome, note: a.note })?;
            Ok(serde_json::to_string(&record)?)
        }));
        tools.add_route(tool("show", "Point open editors at the result without editing the document. Omitted fields stay unchanged.", add, |c, a: Point| {
            show_editors(c, Show { panel: a.panel, drawing: a.drawing, place: a.place, select: a.select, frame: a.frame, from: a.from, only_printed: a.only_printed, values: a.values })
        }));
        tools.add_route(tool("import", "Import a local STL, OBJ, 3MF, GLB, STEP, DXF or SVG onto the bed, or store a PNG, JPEG or WebP image as an asset.", external.clone(), |c, a: Import| {
            command(c, Cmd::Import { file: a.path, at: a.at.unwrap_or_else(|| "0,0".into()), height: a.height })
        }));
        tools.add_route(tool("image", "Generate or edit a picture with fal. Costs credits and sends inputs to fal; only use when the user explicitly wants this. Returns an image asset for model.", external.clone(), |c, a: Image| {
            command(c, Cmd::Image { prompt: a.prompt, from: a.from, plain: a.plain, wait: Wait { no_wait: a.no_wait } })
        }));
        tools.add_route(tool("model", "Send an image to fal to create a 3D model and place it on the bed. Costs credits; only use when the user explicitly wants this.", external, |c, a: Model| {
            command(c, Cmd::Model { image: a.image, height: a.height, engine: a.engine.unwrap_or(EngineArg::Tripo), wait: Wait { no_wait: a.no_wait } })
        }));
        Arc::new(Self { client, tools })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct StateArgs {
    /// Return full JSON instead of the compact scene summary.
    json: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Object {
    /// Object id from state, not its display name.
    id: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Edit {
    /// Nonempty list of Yard Op objects. Each has an op field, e.g. {"op":"move","ids":["base"],"by":[0,0,2]}. See help.
    #[schemars(with = "Vec<std::collections::BTreeMap<String, Value>>", length(min = 1))]
    ops: Vec<Value>,
    /// Short name for this undo step. Defaults to a description of the edits.
    label: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Restore {
    /// Timestamp from versions, in Unix seconds.
    at: u64,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Open {
    /// Project name or absolute folder path from projects.
    project: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct New {
    /// Name of the new project.
    name: String,
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct Check {
    /// Apply available repairs, then check again. Defaults to inspection only.
    fix: bool,
    /// Include exact issue locations and proposed edits in JSON.
    json: bool,
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct Simulate {
    /// Where to hold the other motions, for example ["pull:120", "swing:30"].
    pose: Vec<String>,
    /// Return the full simulation as JSON.
    json: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Load {
    /// Objects to test. Defaults to unlocked parts without motions.
    #[serde(default)]
    ids: Vec<String>,
    /// Applied weight in kg.
    kg: f64,
    /// Surface point as x,y,z. Omit to spread the weight across facing surfaces.
    at: Option<String>,
    /// Width of the foot in mm (60 by default).
    foot: Option<f64>,
    /// Direction as x,y,z (default 0,0,-1).
    toward: Option<String>,
    /// How it is held: screws (clamped at its screw holes, leaning on the wall behind), or held fast: a face, bottom (default), top, left, right, front or back, or around points "4,0,40;4,0,78".
    hold: Option<String>,
    /// How long the weight stays: always (default), hours (up to a day at a time), moments, or often (on and off many times a day).
    #[serde(default)]
    #[schemars(with = "String")]
    lasts: Lasts,
    /// The warmest it gets in °C: 25 in a room (default), 40 in the sun behind glass, 70 in a parked car.
    warmth: Option<f64>,
    /// If it breaks: little (print another), normal (default), high (dear things, bruises), people (someone could be hurt; never rated).
    #[serde(default)]
    #[schemars(with = "String")]
    stakes: Stakes,
    /// What it will be sliced for: strong (default), everyday, fine or draft. Slice it the same way.
    #[schemars(with = "Option<String>")]
    purpose: Option<Purpose>,
    /// Infill percentage, when not the purpose's.
    infill: Option<u32>,
    /// Wall loops, when not the purpose's.
    walls: Option<u32>,
    /// Also rate other settings, layer directions and plastics. Done anyway when it does not hold.
    #[serde(default)]
    compare: bool,
}

impl From<Load> for Weight {
    fn from(a: Load) -> Weight {
        let service = Service { lasts: a.lasts, warmth: a.warmth.unwrap_or(25.0), stakes: a.stakes, purpose: a.purpose.unwrap_or(Purpose::Strong), infill: a.infill, walls: a.walls, compare: a.compare };
        Weight { ids: a.ids.join(","), kg: a.kg, at: a.at, foot: a.foot.unwrap_or(60.0), toward: a.toward.unwrap_or_else(|| "0,0,-1".into()), hold: a.hold.unwrap_or_else(|| "bottom".into()), service }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Lighten {
    /// The weight and the use, as for `load`. `ids` names the one part.
    load: Load,
    /// Least thickness in mm of everything left; else as thick as its walls fill.
    strut: Option<f64>,
    /// Keep the outline, for a part that others touch: openings only inside it.
    #[serde(default)]
    outline: bool,
    /// Make the change. Else only tell what it would save.
    #[serde(default)]
    apply: bool,
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct Shake {
    /// Objects to test. Defaults to unlocked parts without motions.
    ids: Vec<String>,
    /// What it carries while it swings, in kg (0 by default).
    kg: f64,
    /// Surface point as x,y,z where that stands or is fixed. Omit to spread it along the top.
    at: Option<String>,
    /// How wide it stands there, in mm (60 by default).
    foot: Option<f64>,
    /// Its centre of gravity as x,y,z: a camera is above its mount, a screen in front of its arm. Defaults to `at`.
    centre: Option<String>,
    /// How it is held, as for `load`.
    hold: Option<String>,
    /// Newtons of the push (default 2, a light touch).
    push: Option<f64>,
    /// What it will be sliced for: strong (default), everyday, fine or draft.
    #[schemars(with = "Option<String>")]
    purpose: Option<Purpose>,
    /// Infill percentage, when not the purpose's.
    infill: Option<u32>,
    /// Wall loops, when not the purpose's.
    walls: Option<u32>,
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct Tip {
    /// Objects that stand as one assembly. Defaults to unlocked parts.
    ids: Vec<String>,
    /// Comma-separated motion values, e.g. pull:120,swing:30.
    pose: String,
    /// Extra weight in kg.
    kg: f64,
    /// Weight location as x,y,z. Defaults to the middle of the top.
    at: Option<String>,
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct Fall {
    /// Objects to release. Defaults to unlocked parts.
    ids: Vec<String>,
    /// Release parts independently rather than as one assembly.
    loose: bool,
    /// Comma-separated motion values, e.g. pull:120,swing:30.
    pose: String,
    /// Extra starting height in mm.
    lift: f64,
    /// Initial lean about x,y in degrees (default 0,0).
    lean: Option<String>,
    /// Optional half-second push in newtons.
    push: Option<f64>,
    /// Push direction as x,y,z (default 0,1,0).
    toward: Option<String>,
    /// Push location as x,y,z. Defaults to the middle of the top.
    at: Option<String>,
    /// Duration in seconds (default 3).
    seconds: Option<f64>,
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct Drawing {
    /// Objects to include, default all visible.
    ids: Vec<String>,
    /// pdf (default), svg or dxf.
    format: Option<String>,
    /// Comma-separated views (default front,top,right,iso).
    views: Option<String>,
    /// Landscape a4 (default) or a3.
    sheet: Option<String>,
    /// Paper mm per model mm. Zero fits the sheet.
    scale: f64,
    /// Omit dashed hidden edges.
    no_hidden: bool,
    /// Omit automatic dimensions.
    no_dims: bool,
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct Export {
    /// Objects to export, default all visible.
    ids: Vec<String>,
    /// 3mf (default), stl, step or glb.
    format: Option<String>,
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct Slice {
    /// Objects to slice, default all printable.
    ids: Vec<String>,
    /// What it is for: draft (try a fit), everyday (default), strong (carries weight) or fine (to be looked at).
    #[schemars(with = "String")]
    purpose: Purpose,
    /// Material preset from slicer. Defaults to the parts' material.
    material: Option<String>,
    /// Quality preset from slicer. Defaults by purpose.
    quality: Option<String>,
    /// Infill percentage. Defaults by purpose.
    infill: Option<u32>,
    /// Wall loops. Defaults by purpose.
    walls: Option<u32>,
    /// Supports on or off. Defaults to what the parts need.
    supports: Option<bool>,
    /// Brim on or off. Defaults to what the parts need.
    brim: Option<bool>,
    /// Let the slicer choose how each part sits on the bed.
    orient: bool,
    /// Copies of each part (default 1).
    copies: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Preflight {
    /// Slice id returned by slice, not its file path.
    slice: String,
    /// Printer serial from printers. Omit to check without a specific printer.
    serial: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Send {
    /// Slice id checked with preflight.
    slice: String,
    /// Application to open: connect or studio.
    #[schemars(with = "String")]
    to: Sender,
    /// Linked printer serial from printers.
    serial: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Update {
    /// Print record id from prints or send_print.
    id: String,
    /// Recorded outcome: sent, printing, done or failed.
    #[schemars(with = "Option<String>")]
    outcome: Option<Outcome>,
    /// New note; empty clears it.
    note: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Point {
    /// Panel to open: inspect, print, create or simulate.
    #[schemars(with = "Option<String>")]
    panel: Option<PanelName>,
    /// Show the drawing (true) or 3D scene (false).
    drawing: Option<bool>,
    /// Open the Scene view with the design standing at true size in a furnished place: desk, wall (its back, the +y side, against it), warehouse, or auto by its size. Never model a wall, table or room for this.
    place: Option<String>,
    /// Select object ids; [] clears the selection.
    select: Option<Vec<String>>,
    /// Fit object ids in view; [] fits everything.
    frame: Option<Vec<String>>,
    /// Camera direction: front, back, left, right, top, bottom or iso.
    #[schemars(with = "Option<String>")]
    from: Option<View>,
    /// Hide everything not printed, or show it again.
    only_printed: Option<bool>,
    /// Motion ids and slider values in mm or degrees, e.g. {"pull":120}.
    values: Option<Values>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Import {
    /// Absolute local file path.
    path: PathBuf,
    /// Bed centre position as x,y in mm (default 0,0).
    at: Option<String>,
    /// Scale a mesh to this height in mm.
    height: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Image {
    /// What to draw or change.
    prompt: String,
    /// Existing image asset names to send as references.
    #[serde(default)]
    from: Vec<String>,
    /// Do not add guidelines for a printable 3D reference.
    #[serde(default)]
    plain: bool,
    /// Return the job id immediately; inspect jobs with state (json=true).
    #[serde(default)]
    no_wait: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Model {
    /// Image asset name or absolute local picture path to send to fal.
    image: String,
    /// Finished model height in mm.
    height: f64,
    /// Model engine (default tripo).
    engine: Option<EngineArg>,
    /// Return the job id immediately; inspect jobs with state (json=true).
    #[serde(default)]
    no_wait: bool,
}
