//! Yard: a 3D editor for printable parts. This binary is its server, and the command line the agent works with.

mod client;
mod fal;
mod history;
mod mcp;
mod printing;
mod project;
mod render;
mod server;
mod slicer;

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Deserialize;
use serde_json::Value;
use yard_model::*;

use client::Client;

pub const PORT: u16 = 4870;

#[derive(Parser)]
#[command(name = "yard", version, about = "A 3D editor for printable parts, for you and your agent", after_help = "Units are millimetres and degrees, Z is up, the bed is z = 0. `yard help-ops` documents shapes and edits.")]
struct Cli {
    #[arg(long, global = true, env = "YARD_PORT", default_value_t = PORT, hide = true)]
    port: u16,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show the editor: in the Yard app, or without it in the browser
    Open {
        /// A project folder, or the name of a project; default: the one last used
        project: Option<String>,
    },
    /// Create a project and open it
    New { name: String },
    /// List projects, latest first
    Projects,
    /// What is in the scene: objects, sizes, errors, parameters, the user's selection
    State {
        /// Everything, as JSON
        #[arg(long)]
        json: bool,
    },
    /// One object's full definition as JSON
    Show { id: String },
    /// Point open editors at something without changing the document
    Point {
        /// inspect, print, create or simulate
        #[arg(long)]
        panel: Option<String>,
        /// Show the drawing (false for the 3D view)
        #[arg(long, num_args = 0..=1, default_missing_value = "true")]
        drawing: Option<bool>,
        /// Show the design standing somewhere at true size: desk, wall, warehouse, or auto by its size
        #[arg(long)]
        place: Option<String>,
        /// Comma-separated object ids; empty clears selection
        #[arg(long)]
        select: Option<String>,
        /// Fit these object ids; empty fits everything
        #[arg(long)]
        frame: Option<String>,
        /// front, back, left, right, top, bottom or iso
        #[arg(long)]
        from: Option<String>,
        /// Hide non-printed objects (false to show them)
        #[arg(long, num_args = 0..=1, default_missing_value = "true")]
        only_printed: Option<bool>,
        /// Motion values, like pull:120,swing:30
        #[arg(long)]
        values: Option<String>,
    },
    /// Edit the scene: a JSON edit or list of edits (see help-ops), applied all or not at all
    Do {
        /// The JSON; `-` or nothing reads standard input
        ops: Option<String>,
        /// What this step is called in undo
        #[arg(long, short)]
        label: Option<String>,
    },
    /// Edges and faces of a CAD object in its own space, to pick with {"near": [[x,y,z]]}
    Geometry { id: String },
    /// Will it print? Walls, overhangs, bed, overlaps, weight
    Check {
        #[arg(long)]
        json: bool,
        /// Apply the fixes the check offers
        #[arg(long)]
        fix: bool,
    },
    /// Take every motion to its ends: how far it gets, what it hits and what it only just clears
    Simulate {
        /// Where the others are meanwhile, like pull=120
        pose: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Take away what a flat printed part does not need to carry its weight: openings straight through its layers, rated by Yard's standard. Takes about a minute
    Lighten {
        #[command(flatten)]
        weight: Weight,
        /// mm that everything left is thick, at least; default: as thick as its walls fill
        #[arg(long)]
        strut: Option<f64>,
        /// Keep its outline: openings only inside it
        #[arg(long)]
        outline: bool,
        /// Make the change; else only say what it would save
        #[arg(long)]
        apply: bool,
    },
    /// Test how things hold up: load, tip or fall
    Test {
        #[command(subcommand)]
        test: Test,
    },
    /// Draw a picture of the scene to look at
    Render {
        #[arg(long, short, default_value = "iso")]
        view: String,
        /// Only these objects (comma-separated)
        #[arg(long, default_value = "")]
        ids: String,
        /// Colour overhangs
        #[arg(long)]
        overhang: bool,
        /// Cut the model open: z:10 hides everything above 10 mm
        #[arg(long, default_value = "")]
        clip: String,
        /// Show motions there: pull:120,swing:30
        #[arg(long, default_value = "")]
        pose: String,
        /// Stand the design in a place at true size: desk, wall (its +y side against it), warehouse, or auto by its size
        #[arg(long, default_value = "")]
        place: String,
        /// Leave the figure for scale out of the warehouse
        #[arg(long)]
        no_person: bool,
        #[arg(long, default_value = "1200x900")]
        size: String,
        #[arg(long, short, default_value = "yard.png")]
        out: PathBuf,
    },
    /// Technical drawing with dimensions, as svg, dxf (AutoCAD, true size) or pdf
    Drawing {
        #[arg(default_value = "pdf")]
        format: String,
        #[arg(long, default_value = "front,top,right,iso")]
        views: String,
        #[arg(long, default_value = "a4")]
        sheet: String,
        /// Paper mm per model mm; 0 fits the sheet
        #[arg(long, default_value_t = 0.0)]
        scale: f64,
        #[arg(long)]
        no_hidden: bool,
        #[arg(long)]
        no_dims: bool,
        /// Only these objects (comma-separated)
        #[arg(long, default_value = "")]
        ids: String,
    },
    /// Write a model file: 3mf, stl, step or glb
    Export {
        #[arg(default_value = "3mf")]
        format: String,
        /// Only these objects (comma-separated)
        #[arg(long, default_value = "")]
        ids: String,
    },
    /// Make G-code for the project's printer with Bambu Studio: time, weight and a .gcode.3mf
    Slice {
        /// Only these objects (comma-separated); each is turned as it is in the scene
        #[arg(long, default_value = "")]
        ids: String,
        /// What it is for: draft, everyday, strong or fine. Chooses quality, infill and walls
        #[arg(long = "for", default_value = "everyday", value_parser = word::<Purpose>)]
        purpose: Purpose,
        /// A material from `yard slicer`; default: the parts'
        #[arg(long)]
        material: Option<String>,
        /// A quality from `yard slicer`
        #[arg(long)]
        quality: Option<String>,
        /// Percent
        #[arg(long)]
        infill: Option<u32>,
        #[arg(long)]
        walls: Option<u32>,
        /// Default: where the parts need them. `--supports=false` leaves them out
        #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
        supports: Option<bool>,
        /// Default: where the parts need one. `--brim=false` leaves it out
        #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
        brim: Option<bool>,
        /// Let the slicer turn each part to the side it prints best on
        #[arg(long)]
        orient: bool,
        #[arg(long, default_value_t = 1)]
        copies: u32,
        /// Show the result in Bambu Studio, which sends it to the printer
        #[arg(long)]
        open: bool,
    },
    /// The slicer's printers, materials and qualities. Choose a printer with the `printer` edit: its `name`
    Slicer,
    /// Bring in STL, OBJ, 3MF, GLB, STEP, DXF or SVG (placed on the bed) or a picture (kept as an asset)
    Import {
        file: PathBuf,
        /// Where its middle goes
        #[arg(long, default_value = "0,0", allow_hyphen_values = true)]
        at: String,
        /// Scale a mesh to this height in mm
        #[arg(long)]
        height: Option<f64>,
    },
    /// Make a picture with fal (costs credits)
    Image {
        prompt: String,
        /// Pictures in the project's assets to start from
        #[arg(long)]
        from: Vec<String>,
        /// Don't add the instructions that make it a good source for a printable model
        #[arg(long)]
        plain: bool,
        #[command(flatten)]
        wait: Wait,
    },
    /// Make a 3D model from a picture with fal and place it (costs credits)
    Model {
        /// A picture file, or the name of one in the project's assets
        image: String,
        /// Its height in mm
        #[arg(long)]
        height: f64,
        #[arg(long, value_enum, default_value_t = EngineArg::Tripo)]
        engine: EngineArg,
        #[command(flatten)]
        wait: Wait,
    },
    Undo,
    Redo,
    /// The project as it was earlier: Yard keeps a version every 20 minutes of work
    Versions,
    /// Go back to one of `yard versions`; undo brings the present scene back
    Restore { at: u64 },
    /// How to write edits: every shape, change and operation with examples
    HelpOps,
    /// Serve Yard's MCP tools over standard input and output
    Mcp,
    /// Run the server in the foreground (the other commands start it when needed)
    Serve,
    /// Stop the server
    Stop,
}

#[derive(Subcommand)]
enum Test {
    /// What may it carry? Bends objects as they are printed and used, and rates them by Yard's standard
    Load {
        #[command(flatten)]
        weight: Weight,
        #[arg(long)]
        json: bool,
    },
    /// How far something swings when it is pushed and let go, how fast, and how soon it is still
    Shake {
        /// Comma-separated; default: everything that is not locked and has no motion
        #[arg(long, default_value = "")]
        ids: String,
        /// What it carries while it swings; default: nothing but itself
        #[arg(long, default_value_t = 0.0)]
        kg: f64,
        /// Where that stands or is fixed, as x,y,z on the surface; default: spread over all that looks up
        #[arg(long, allow_hyphen_values = true)]
        at: Option<String>,
        /// How wide it stands there
        #[arg(long, default_value_t = 60.0)]
        foot: f64,
        /// Its centre of gravity, as x,y,z: a camera is above its mount, a screen in front of its arm. Default: as --at
        #[arg(long, allow_hyphen_values = true)]
        centre: Option<String>,
        /// What is held still, as in `yard test load`
        #[arg(long, default_value = "bottom", allow_hyphen_values = true)]
        hold: String,
        /// Newtons of the push: 2 is a light touch
        #[arg(long, default_value_t = 2.0)]
        push: f64,
        /// What it will be sliced for: draft, everyday, strong or fine
        #[arg(long = "for", default_value = "strong", value_parser = word::<Purpose>)]
        purpose: Purpose,
        /// Percent, when not the purpose's
        #[arg(long)]
        infill: Option<u32>,
        #[arg(long)]
        walls: Option<u32>,
        #[arg(long)]
        json: bool,
    },
    /// How far something can lean, and how hard it can be pushed, before it tips
    Tip {
        /// What stands there as one thing; default: everything that is not locked
        #[arg(long, default_value = "")]
        ids: String,
        /// Where the motions are, like pull:120
        #[arg(long, default_value = "")]
        pose: String,
        /// An extra weight
        #[arg(long, default_value_t = 0.0)]
        kg: f64,
        /// and where it is; default: the middle of the top
        #[arg(long, allow_hyphen_values = true)]
        at: Option<String>,
    },
    /// Let things go: what falls, slides, topples and how hard it hits
    Fall {
        /// Default: everything that is not locked; the rest stays where it is
        #[arg(long, default_value = "")]
        ids: String,
        /// Each falls by itself instead of holding together
        #[arg(long)]
        loose: bool,
        #[arg(long, default_value = "")]
        pose: String,
        /// Start this many mm higher
        #[arg(long, default_value_t = 0.0)]
        lift: f64,
        /// Start leaning by degrees about x,y
        #[arg(long, default_value = "0,0", allow_hyphen_values = true)]
        lean: String,
        /// Push with this many newtons for half a second
        #[arg(long)]
        push: Option<f64>,
        /// the way it pushes
        #[arg(long, default_value = "0,1,0", allow_hyphen_values = true)]
        toward: String,
        /// and where; default: the middle of the top
        #[arg(long, allow_hyphen_values = true)]
        at: Option<String>,
        #[arg(long, default_value_t = 3.0)]
        seconds: f64,
    },
}

fn point(p: Option<String>) -> Result<Option<[f64; 3]>> {
    p.map(|p| numbers::<3>(&p)).transpose()
}

/// A weight on something, and what holds that.
#[derive(Args)]
struct Weight {
    /// Comma-separated; default: everything that is not locked and has no motion
    #[arg(long, default_value = "")]
    ids: String,
    #[arg(long)]
    kg: f64,
    /// Where, as x,y,z on the surface; default: spread over all that faces the weight
    #[arg(long, allow_hyphen_values = true)]
    at: Option<String>,
    /// How wide the foot of the weight is
    #[arg(long, default_value_t = 60.0)]
    foot: f64,
    /// The way it presses
    #[arg(long, default_value = "0,0,-1", allow_hyphen_values = true)]
    toward: String,
    /// What is held still: screws (clamped at its screw holes, leaning on the wall), bottom, top, left, right, front or back, or around points: 4,0,40;4,0,78
    #[arg(long, default_value = "bottom", allow_hyphen_values = true)]
    hold: String,
    #[command(flatten)]
    service: Service,
}

impl Weight {
    fn request(self) -> Result<LoadRequest> {
        let Service { lasts, warmth, stakes, purpose, infill, walls, compare } = self.service;
        let print = SliceChoices { purpose, infill, walls, ..SliceChoices::default() };
        Ok(LoadRequest { ids: ids(&self.ids), kg: self.kg, at: point(self.at)?, foot: self.foot, toward: numbers(&self.toward)?, hold: held(&self.hold)?, lasts, warmth, stakes, print, compare })
    }
}

/// What a loaded thing goes through, and how it is printed.
#[derive(Args)]
struct Service {
    /// How long the weight stays: moments, hours, always or often (on and off many times a day)
    #[arg(long, default_value = "always", value_parser = word::<Lasts>)]
    lasts: Lasts,
    /// The warmest it gets, in °C: 25 in a room, 40 in the sun behind glass, 70 in a parked car
    #[arg(long, default_value_t = 25.0, allow_hyphen_values = true)]
    warmth: f64,
    /// What happens if it breaks: little, normal, high (dear things, bruises) or people (someone could be hurt; never rated)
    #[arg(long, default_value = "normal", value_parser = word::<Stakes>)]
    stakes: Stakes,
    /// What it will be sliced for: draft, everyday, strong or fine
    #[arg(long = "for", default_value = "strong", value_parser = word::<Purpose>)]
    purpose: Purpose,
    /// Percent, when not the purpose's
    #[arg(long)]
    infill: Option<u32>,
    #[arg(long)]
    walls: Option<u32>,
    /// Also try other settings, layers another way and other plastics; done anyway when it does not hold
    #[arg(long)]
    compare: bool,
}

#[derive(Args)]
struct Wait {
    /// Return at once instead of waiting for the result
    #[arg(long)]
    no_wait: bool,
}

#[derive(Clone, Copy, ValueEnum, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum EngineArg {
    Tripo,
    Hunyuan,
    Trellis,
}

fn main() {
    if let Err(e) = run(Cli::parse()) {
        eprintln!("yard: {e:#}");
        std::process::exit(1);
    }
}

fn output(text: &str) -> Result<()> {
    match std::io::stdout().lock().write_all(text.as_bytes()) {
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        result => Ok(result?),
    }
}

fn format_of(name: &str, allowed: &[Format]) -> Result<Format> {
    let f: Option<Format> = serde_json::from_value(name.to_ascii_lowercase().into()).ok();
    f.filter(|f| allowed.contains(f)).ok_or_else(|| anyhow!("no format `{name}` here"))
}

/// One of a few words, like `strong` or `always`; the error lists them.
fn word<T: serde::de::DeserializeOwned>(name: &str) -> Result<T, String> {
    serde_json::from_value(name.into()).map_err(|e| e.to_string())
}

fn ids(list: &str) -> Vec<String> {
    list.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

fn numbers<const N: usize>(text: &str) -> Result<[f64; N]> {
    let all: Vec<f64> = text.split(',').map(|v| v.trim().parse().map_err(|_| anyhow!("`{text}` is not {N} numbers with commas"))).collect::<Result<_>>()?;
    all.try_into().map_err(|_| anyhow!("`{text}` is not {N} numbers with commas"))
}

/// A side or `screws`, or points like `4,0,40;4,0,78`.
fn held(text: &str) -> Result<Pick> {
    if !text.contains(',') {
        return Ok(Pick::Named(text.to_owned()));
    }
    Ok(Pick::Near { near: text.split(';').map(numbers::<3>).collect::<Result<_>>()? })
}

/// Motions and values: `pull:120` or `pull=120`.
fn pose<'a>(doc: &Doc, list: impl IntoIterator<Item = &'a str>) -> Result<Values> {
    let list = list.into_iter().filter(|s| !s.trim().is_empty());
    list.map(|s| {
        let (id, v) = s.split_once([':', '=']).ok_or_else(|| anyhow!("a pose is a motion and its value, like pull:120"))?;
        doc.motion(id.trim()).ok_or_else(|| anyhow!("no motion `{id}`; there are: {}", doc.motions.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join(", ")))?;
        Ok((id.trim().to_owned(), v.trim().parse().map_err(|_| anyhow!("`{v}` is not a number"))?))
    })
    .collect()
}

fn show_editor(port: u16, url: &str) -> Result<()> {
    // Opened this way, the app looks at the usual port. A server elsewhere is somebody trying things.
    if port == PORT && std::process::Command::new("open").args(["-b", "ai.fal.yard"]).output()?.status.success() {
        return Ok(());
    }
    std::process::Command::new("open").arg(url).status()?;
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    if let Cmd::Serve = cli.command {
        return tokio::runtime::Runtime::new()?.block_on(server::serve(cli.port));
    }
    if let Cmd::HelpOps = cli.command {
        return output(OPS);
    }
    if let Cmd::Stop = cli.command {
        return client::stop(cli.port);
    }
    let c = Client::connect(cli.port)?;
    match cli.command {
        Cmd::Mcp => tokio::runtime::Runtime::new()?.block_on(mcp::stdio(c)),
        Cmd::Open { project } => {
            if let Some(p) = project {
                open_project(&c, &p)?;
            }
            // Before the app comes up: when its build differs, it replaces the server.
            let state = summary(&c.state()?)?;
            show_editor(cli.port, &c.url)?;
            output(&state)
        }
        cmd => output(&command(&c, cmd)?),
    }
}

const OPS: &str = include_str!("../OPS.md");

/// CLI and MCP share the actions, including what they tell the agent.
fn command(c: &Client, cmd: Cmd) -> Result<String> {
    let mut text = String::new();
    match cmd {
        Cmd::Mcp | Cmd::Open { .. } | Cmd::Serve | Cmd::HelpOps | Cmd::Stop => unreachable!("handled above"),
        Cmd::New { name } => return summary(&c.post_for("projects", &serde_json::json!({"name": name}))?),
        Cmd::Projects => {
            for p in c.get::<Vec<yard_model::Project>>("projects")? {
                writeln!(text, "{}  {}", p.name, p.path)?;
            }
        }
        Cmd::State { json } => {
            let s = c.state()?;
            if !json {
                return summary(&s);
            }
            text = serde_json::to_string_pretty(&s)?;
            text.push('\n');
        }
        Cmd::Show { id } => {
            let s = c.state()?;
            let node = s.doc.node(&id).ok_or_else(|| anyhow!("no object `{id}`"))?;
            writeln!(text, "{}", serde_json::to_string_pretty(node)?)?;
            line(&mut text, &s, node, 0)?;
        }
        Cmd::Point { panel, drawing, place, select, frame, from, only_printed, values } => {
            let show = Show {
                panel: panel.map(|p| serde_json::from_value(p.into())).transpose()?,
                drawing,
                place,
                select: select.as_deref().map(ids),
                frame: frame.as_deref().map(ids),
                from: from.map(|v| serde_json::from_value(v.into())).transpose()?,
                only_printed,
                values: values.map(|v| pose(&c.state()?.doc, v.split(','))).transpose()?,
            };
            return show_editors(c, show);
        }
        Cmd::Do { ops, label } => {
            let text = match ops.as_deref() {
                None | Some("-") => {
                    let mut t = String::new();
                    std::io::stdin().read_to_string(&mut t)?;
                    t
                }
                Some(t) => t.to_owned(),
            };
            let json: Value = serde_json::from_str(&text).context("that is not JSON")?;
            let list = match json {
                Value::Array(list) => list,
                one => vec![one],
            };
            return edit(c, list, label);
        }
        Cmd::Geometry { id } => writeln!(text, "{}", serde_json::to_string(&c.get::<Geometry>(&format!("geometry/{}", segment(&id)?))?)?.replace("},{", "},\n{"))?,
        Cmd::Check { json, fix } => {
            let mut report: Report = c.get("check")?;
            if fix {
                // A fix can change what else is wrong, so look again after each round.
                for _ in 0..3 {
                    let ops: Vec<Op> = report.issues.iter_mut().filter(|i| i.level != Level::Info).flat_map(|i| std::mem::take(&mut i.fix)).collect();
                    if ops.is_empty() {
                        break;
                    }
                    let changed = c.ops(ops, "Fix for printing".into())?;
                    if !json {
                        text += &touched(&c.state()?, &changed)?;
                    }
                    report = c.get("check")?;
                }
            }
            if json { writeln!(text, "{}", serde_json::to_string_pretty(&report)?)? } else { report_text(&mut text, &report)? }
        }
        Cmd::Simulate { pose: at, json } => {
            let s = c.state()?;
            let r: Simulation = c.post_for("simulate", &SimulateRequest { values: pose(&s.doc, at.iter().map(String::as_str))? })?;
            if json { writeln!(text, "{}", serde_json::to_string_pretty(&r)?)? } else { simulation_text(&mut text, &s.doc, &r)? }
        }
        Cmd::Test { test } => return run_test(c, test),
        Cmd::Lighten { weight, strut, outline, apply } => {
            let load = weight.request()?;
            let mut state: LightenState = c.post_for("lighten", &LightenRequest { load: load.clone(), strut, outline })?;
            while state.running {
                std::thread::sleep(std::time::Duration::from_millis(400));
                state = c.get(&format!("lighten/{}", state.id))?;
            }
            if let Some(e) = state.error {
                bail!("{e}");
            }
            let found = state.found.context("the search ended without an answer")?;
            let [was, now] = found.grams;
            writeln!(text, "{} g of plastic instead of {} g ({:.0} % less), without supports", figures(now), figures(was), 100.0 * (1.0 - now / was))?;
            writeln!(text, "it was rated for {} kg at the worst place tried; now:", figures(found.was_rated))?;
            let s: State = c.get("state")?;
            load_text(&mut text, &s.doc, &load, &found.load)?;
            for note in &found.notes {
                writeln!(text, "note: {note}")?;
            }
            if apply {
                let label = "Make it lighter".to_owned();
                let done: OpResult = c.post_for("ops", &OpsRequest { ops: found.fix, author: "agent".into(), label, coalesce: None, only_at: Some(OnlyAt { path: state.path, rev: state.rev }) })?;
                writeln!(text, "done as one step that `undo` takes back; changed: {}", done.ids.join(", "))?;
            } else {
                writeln!(text, "nothing is changed yet: the same with --apply does it")?;
            }
        }
        Cmd::Render { view, ids, overhang, clip, pose, place, no_person, size, out } => {
            let (w, h) = size.split_once('x').ok_or_else(|| anyhow!("size is like 1200x900"))?;
            let options = render::RenderOptions { view: serde_json::from_value(view.into())?, ids, overhang, clip, pose, place, person: !no_person, w: w.parse()?, h: h.parse()? };
            std::fs::write(&out, picture(c, options)?)?;
            writeln!(text, "{}", std::path::absolute(&out)?.display())?;
        }
        Cmd::Drawing { format, views, sheet, scale, no_hidden, no_dims, ids: list } => {
            let format = format_of(&format, &[Format::Svg, Format::Dxf, Format::Pdf])?;
            let drawing = DrawingOptions { ids: String::new(), views, sheet, scale, hidden: !no_hidden, auto_dims: !no_dims };
            return exported(c, ExportRequest { format, ids: ids(&list), drawing });
        }
        Cmd::Export { format, ids: list } => {
            let format = format_of(&format, &[Format::Stl, Format::ThreeMf, Format::Step, Format::Glb])?;
            return exported(c, ExportRequest { format, ids: ids(&list), drawing: Default::default() });
        }
        Cmd::Slice { ids: list, purpose, material, quality, infill, walls, supports, brim, orient, copies, open } => {
            let req = SliceRequest { ids: ids(&list), choices: SliceChoices { purpose, material, quality, infill, walls, supports, brim, orient, copies } };
            let s: Sliced = c.post_for("slice", &req)?;
            writeln!(text, "slice {}", s.id)?;
            let set = &s.plan.settings;
            let with = |on: bool, what: &str| format!("{} {what}", if on { "with" } else { "no" });
            writeln!(text, "{}, {}, {} % infill, walls: {}, {}, {}", set.material, set.quality, set.infill, set.walls, with(set.supports, "supports"), with(set.brim, "brim"))?;
            for a in &s.plan.advice {
                writeln!(text, "note: {}", a.message)?;
                if !a.fix.is_empty() {
                    writeln!(text, "  avoid it with: {}", serde_json::to_string(&a.fix)?)?;
                }
            }
            for (i, p) in s.plates.iter().enumerate() {
                writeln!(text, "plate {}: {}h {:02}m, {:.0} g, {:.1} m, {} layers: {}", i + 1, p.seconds / 3600, p.seconds / 60 % 60, p.grams, p.meters, p.layers, p.objects.join(", "))?;
            }
            for w in &s.warnings {
                writeln!(text, "warning: {w}")?;
            }
            writeln!(text, "{}", s.path)?;
            if open {
                c.post(&format!("slices/{}/open", s.id), &())?;
            }
        }
        Cmd::Slicer => {
            let s: Slicer = c.get("slicer")?;
            let Some(version) = s.version else { bail!("Bambu Studio is not installed: brew install --cask bambu-studio") };
            writeln!(text, "Bambu Studio {version}\nprinters: {}", s.printers.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", "))?;
            if !s.known {
                bail!("{text}the project's printer is not one of them: use the edit {{\"op\":\"printer\",\"patch\":{{\"name\":\"…\"}}}}");
            }
            writeln!(text, "materials: {}\nqualities: {}\ndefault: {}, {}", s.materials.join(", "), s.qualities.join(", "), s.defaults.material, s.defaults.quality)?;
        }
        Cmd::Import { file, at, height } => {
            let asset = c.upload(&file)?;
            if asset.kind == AssetKind::Image {
                return Ok(format!("{}\n", asset.name));
            }
            let (x, y) = at.split_once(',').ok_or_else(|| anyhow!("--at is like 20,-10"))?;
            let height = height.map(|h| h.to_string());
            let mut q = vec![("asset", asset.name.as_str()), ("x", x.trim()), ("y", y.trim()), ("author", "agent")];
            if let Some(h) = &height {
                q.push(("height", h));
            }
            let r: OpResult = c.post_query("import", &q)?;
            return touched(&c.state()?, &r);
        }
        Cmd::Image { prompt, from, plain, wait } => return generated(c, Generate::Image { prompt, from, printable: !plain }, wait),
        Cmd::Model { image, height, engine, wait } => {
            let known = c.state()?.assets.iter().any(|a| a.name == image);
            let image = if known { image } else { c.upload(image.as_ref())?.name };
            let engine = match engine {
                EngineArg::Tripo => Engine::Tripo,
                EngineArg::Hunyuan => Engine::Hunyuan,
                EngineArg::Trellis => Engine::Trellis,
            };
            return generated(c, Generate::Model { image, engine, height }, wait);
        }
        Cmd::Undo | Cmd::Redo => {
            let what = if matches!(cmd, Cmd::Undo) { "undo" } else { "redo" };
            c.post(what, &serde_json::json!({"author": "agent"}))?;
            return summary(&c.state()?);
        }
        Cmd::Versions => {
            for v in c.get::<Vec<Version>>("versions")? {
                let minutes = project::now().saturating_sub(v.at) / 60;
                let ago = if minutes < 120 { format!("{minutes} min") } else if minutes < 2880 { format!("{} h", minutes / 60) } else { format!("{} days", minutes / 1440) };
                writeln!(text, "{}  {ago} ago  {} objects", v.at, v.objects)?;
            }
            if text.is_empty() {
                text.push_str("No earlier versions.\n");
            }
        }
        Cmd::Restore { at } => {
            c.post("restore", &Restore { at, author: "agent".into() })?;
            return summary(&c.state()?);
        }
    }
    Ok(text)
}

fn segment(id: &str) -> Result<&str> {
    if id.is_empty() || matches!(id, "." | "..") || id.contains(['/', '\\', '?', '#', '%']) {
        bail!("invalid id `{id}`");
    }
    Ok(id)
}

fn show_editors(c: &Client, show: Show) -> Result<String> {
    c.post("show", &show)?;
    Ok("Sent to open editors.\n".into())
}

fn edit(c: &Client, list: Vec<Value>, label: Option<String>) -> Result<String> {
    if list.is_empty() {
        bail!("give at least one edit; see help for examples");
    }
    // One by one, so an error names the edit it is in.
    let ops = list.into_iter().enumerate().map(|(i, v)| {
        let op = v["op"].as_str().unwrap_or("no `op`");
        Op::deserialize(&v).with_context(|| format!("edit {} ({op})", i + 1))
    }).collect::<Result<Vec<_>>>()?;
    let label = label.unwrap_or_else(|| describe(&ops));
    let changed = c.ops(ops, label)?;
    touched(&c.state()?, &changed)
}

fn picture(c: &Client, o: render::RenderOptions) -> Result<Vec<u8>> {
    let view = serde_json::to_value(o.view)?;
    let flag = |on: bool| if on { "true" } else { "false" };
    c.bytes("render.png", &[("view", view.as_str().unwrap_or_default()), ("ids", &o.ids), ("clip", &o.clip), ("pose", &o.pose), ("place", &o.place), ("person", flag(o.person)), ("w", &o.w.to_string()), ("h", &o.h.to_string()), ("overhang", flag(o.overhang))])
}

fn name<'a>(doc: &'a Doc, id: &'a str) -> &'a str {
    doc.node(id).map_or(id, |n| &n.name)
}

fn simulation_text(text: &mut String, doc: &Doc, s: &Simulation) -> std::fmt::Result {
    for (m, r) in doc.motions.iter().zip(&s.runs) {
        let unit = if m.kind == MotionKind::Slide { "mm" } else { "deg" };
        writeln!(text, "{} \"{}\"  moves {}..{} of {}..{} {unit}", m.id, m.name, n(r.free[0]), n(r.free[1]), n(r.from), n(r.to))?;
        if let Some(e) = &r.error {
            writeln!(text, "  ! {e}")?;
        }
        for h in &r.hits {
            let at = h.at.map_or(String::new(), |a| format!(" near [{}, {}, {}]", n(a[0]), n(a[1]), n(a[2])));
            writeln!(text, "  hits {} \"{}\" at {} {unit} with {}{at}", h.with, name(doc, &h.with), n(h.value), h.part)?;
        }
        for p in r.near.iter().take(5) {
            writeln!(text, "  passes {} \"{}\" with {} mm to spare at {} {unit}", p.with, name(doc, &p.with), n(p.gap), n(p.value))?;
        }
    }
    for o in &s.overlaps {
        writeln!(text, "overlap there: {} and {}", o.part, o.with)?;
    }
    for [a, b] in &s.joined {
        writeln!(text, "warning: {a} and {b} overlap as modelled, so hits between them are NOT looked for; pull them apart to have them checked")?;
    }
    if doc.motions.is_empty() {
        writeln!(text, "no motions: add one with the `motion` edit (yard help-ops)")?;
    }
    Ok(())
}

/// Motions that did not get where a test should have them.
fn stopped_text(text: &mut String, doc: &Doc, stopped: &[Contact]) -> std::fmt::Result {
    for c in stopped {
        let m = doc.motion_of(&c.part).map_or("a motion", |m| m.id.as_str());
        writeln!(text, "warning: {m} only gets to {}, \"{}\" is in the way; tested there. Hide it to test beyond.", n(c.value), name(doc, &c.with))?;
    }
    Ok(())
}

fn load_text(text: &mut String, doc: &Doc, req: &LoadRequest, r: &LoadResult) -> Result<()> {
    // Rounded up to the weight asked, a rating below it would read as enough.
    let short = |kg: f64| if figures(kg).parse::<f64>().is_ok_and(|f| f < r.kg) { figures(kg) } else { format!("{}", (kg * 100.0).floor() / 100.0) };
    let (rated, asked) = (r.rated.unwrap_or_default(), n(r.kg));
    match (r.verdict(), &r.slipped) {
        (Verdict::Enough, _) => writeln!(text, "OK: rated for {} kg, {asked} kg asked", figures(rated))?,
        (Verdict::IfItStays, Some(slip)) => writeln!(text, "ONLY IF THE WEIGHT CAN NOT MOVE: rated for {} kg where it was put, but for {} kg if it slips to {}; {asked} kg asked", figures(rated), short(slip.rated), place(slip.at))?,
        (Verdict::Short | Verdict::IfItStays, _) => writeln!(text, "NOT ENOUGH: rated for {} kg, {asked} kg asked", short(rated))?,
        (Verdict::Unrated, _) => writeln!(text, "NOT RATED for {asked} kg")?,
    }
    for note in &r.notes {
        writeln!(text, "note: {note}")?;
    }
    let word = |v: serde_json::Result<Value>| v.ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let a = r.allowed;
    writeln!(
        text,
        "for: {}, up to {} C, stakes {}. That leaves {} of a poor print's strength (time {}, warmth {}, safety {})",
        word(serde_json::to_value(req.lasts)),
        n(req.warmth),
        word(serde_json::to_value(req.stakes)),
        percent(a.share()),
        percent(a.time),
        percent(a.heat),
        percent(a.safety)
    )?;
    if let Some(p) = r.printing {
        writeln!(text, "printed with: {} walls, {} % infill, {} mm of solid sides", p.walls, p.infill, n(p.side))?;
    }
    let how = match r.how {
        Break::Through => "the plastic itself gives way",
        Break::Layers => "the layers come apart",
        Break::Infill => "the infill gives in",
        Break::Bows => "slender parts bow out sideways, the most strained place being",
    };
    writeln!(text, "loaded for a moment it first gives way at {} kg (poor print) to {} kg (good print): {how} at {}", figures(r.breaks[0]), figures(r.breaks[1]), place(r.weakest_at))?;
    writeln!(text, "{} kg put up to {} MPa into the plastic", n(r.kg), figures(r.stress))?;
    writeln!(text, "{} kg bend it {} mm at {}, {} mm in the end", n(r.kg), n(r.sag), place(r.sag_at), n(r.sag_later))?;
    writeln!(text, "also tried with the weight at {}. Other places it could get to: test them with --at", r.tried.iter().map(|p| place(*p)).collect::<Vec<_>>().join(", "))?;
    if let Some(slip) = r.slipped.as_ref().filter(|_| r.verdict() != Verdict::IfItStays) {
        writeln!(text, "if the weight slips to {}: rated for {} kg", place(slip.at), figures(slip.rated))?;
    }
    for screw in &r.screws {
        writeln!(text, "screw at {}: pulled out with {:.0} N, pressed sideways with {:.0} N", place(screw.at), screw.pull, screw.side)?;
    }
    if r.parts.len() > 1 {
        for p in &r.parts {
            writeln!(text, "  {} \"{}\" {}: {} of its strength, bends {} mm", p.id, name(doc, &p.id), p.material, percent(p.used), n(p.sag))?;
        }
    }
    if !r.tries.is_empty() {
        writeln!(text, "other ways to make it, each rated at the worst place found above:")?;
        for t in &r.tries {
            let how = match (t.walls, t.infill) {
                (Some(w), Some(i)) => format!("--walls {w} --infill {i}"),
                _ => serde_json::to_string(&t.fix)?,
            };
            writeln!(text, "  {}: {} kg  {how}", t.what, figures(t.rated))?;
        }
    }
    if let Some(p) = r.proof {
        writeln!(text, "prove it before use: {} kg on the real part, in its place, for {} hours", figures(p.kg), n(p.hours))?;
    }
    Ok(())
}

fn place(p: [f64; 3]) -> String {
    format!("[{}]", p.map(n).join(", "))
}

fn percent(v: f64) -> String {
    format!("{:.0} %", v * 100.0)
}

/// Two figures: more would say more than is known.
fn figures(v: f64) -> String {
    if v <= 0.0 || !v.is_finite() {
        return "0".into();
    }
    let unit = 10_f64.powf(v.log10().floor() - 1.0);
    n((v / unit).round() * unit)
}

fn run_test(c: &Client, test: Test) -> Result<String> {
    let mut text = String::new();
    let s = c.state()?;
    match test {
        Test::Load { weight, json } => {
            let req = weight.request()?;
            let r: LoadResult = c.post_for("test/load", &req)?;
            if json {
                return Ok(serde_json::to_string(&r)? + "\n");
            }
            load_text(&mut text, &s.doc, &req, &r)?;
        }
        Test::Shake { ids: list, kg, at, foot, centre, hold, push, purpose, infill, walls, json } => {
            let print = SliceChoices { purpose, infill, walls, ..SliceChoices::default() };
            let req = ShakeRequest { ids: ids(&list), kg, at: point(at)?, foot, centre: point(centre)?, hold: held(&hold)?, push, print };
            let r: ShakeResult = c.post_for("test/shake", &req)?;
            if json {
                return Ok(serde_json::to_string(&r)? + "\n");
            }
            let way = |v: [f64; 3]| format!("[{}]", v.map(|x| n((x * 100.0).round() / 100.0)).join(", "));
            writeln!(text, "pushed with {} N towards {} at {} it gives {} mm; let go, it swings that far {} times a second and is down to a tenth after {} to {} s", n(r.push), way(r.toward), place(r.at), figures(r.sway), figures(r.hz), figures(r.still[0]), figures(r.still[1]))?;
            writeln!(text, "with {} kg on it, itself {} kg. Three printed bars measured in a lab swung 3 to 25 % slower than worked out. How far a push moves a print was not measured: by that pace perhaps 1.8 times as far, which is an estimate and no limit. A wall, desk or joint that gives adds to it", n(r.kg), figures(r.own))?;
            for s in &r.swings {
                writeln!(text, "  {} times a second, towards {}: {} of what the push does", figures(s.hz), way(s.way), percent(s.share))?;
            }
            if let Some(p) = r.printing {
                writeln!(text, "printed with: {} walls, {} % infill, {} mm of solid sides", p.walls, p.infill, n(p.side))?;
            }
            for note in &r.notes {
                writeln!(text, "note: {note}")?;
            }
        }
        Test::Tip { ids: list, pose: at_pose, kg, at } => {
            let req = TipRequest { ids: ids(&list), values: pose(&s.doc, at_pose.split(','))?, kg, at: point(at)? };
            let r: TipResult = c.post_for("test/tip", &req)?;
            stopped_text(&mut text, &s.doc, &r.stopped)?;
            let way = format!("[{}]", r.toward.map(n).join(", "));
            if r.margin <= 0.0 {
                writeln!(text, "it falls over by itself towards {way}: its centre of gravity is {} mm outside what it stands on", n(-r.margin))?;
            } else {
                writeln!(text, "it stands: {} kg; it tips when it leans {} degrees or is pushed with {} N at {} mm up, towards {way}", n(r.kg), n(r.angle), n(r.push), n(r.height))?;
            }
            writeln!(text, "centre of gravity [{}], {} mm inside the edge", r.centre.map(n).join(", "), n(r.margin))?;
        }
        Test::Fall { ids: list, loose, pose: at_pose, lift, lean, push, toward, at, seconds } => {
            let push = match push {
                Some(newtons) => Some(Push { newtons, toward: numbers(&toward)?, at: point(at)?, seconds: 0.5 }),
                None => None,
            };
            let req = FallRequest { ids: ids(&list), joined: !loose, values: pose(&s.doc, at_pose.split(','))?, lift, lean: numbers(&lean)?, push, seconds };
            let r: FallResult = c.post_for("test/fall", &req)?;
            stopped_text(&mut text, &s.doc, &r.stopped)?;
            for b in &r.bodies {
                let ended = serde_json::to_value(b.ended)?;
                let hit = if b.hit >= 0.05 { format!(", hardest hit {} m/s on {}", n(b.hit), b.hit_with.as_deref().map_or("the ground", |id| name(&s.doc, id))) } else { String::new() };
                writeln!(text, "{} \"{}\" {}: {} mm, {} degrees{hit}", b.id, name(&s.doc, &b.id), ended.as_str().unwrap_or_default(), n(b.moved), n(b.turned))?;
            }
        }
    }
    Ok(text)
}

fn open_project(c: &Client, p: &str) -> Result<()> {
    let path = PathBuf::from(p);
    let path = if path.join("scene.json").exists() {
        std::path::absolute(path)?.display().to_string()
    } else {
        let all: Vec<yard_model::Project> = c.get("projects")?;
        let found = all.iter().find(|x| x.name.eq_ignore_ascii_case(p) || x.path.ends_with(&format!("/{p}")));
        found.ok_or_else(|| anyhow!("no project `{p}`; `yard projects` lists them and `yard new` creates one"))?.path.clone()
    };
    c.post("projects", &serde_json::json!({"path": path}))
}

fn exported(c: &Client, req: ExportRequest) -> Result<String> {
    let e: Exported = c.post_for("export", &req)?;
    Ok(format!("{} ({} KB)\n", e.path, e.bytes.div_ceil(1024)))
}

fn generated(c: &Client, req: Generate, wait: Wait) -> Result<String> {
    let mut text = String::new();
    let job: Job = c.post_for("generate", &req)?;
    if wait.no_wait {
        writeln!(text, "started {} on {}; `yard state` shows when it is done", job.id, job.endpoint)?;
        return Ok(text);
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let s = c.state()?;
        let j = s.jobs.iter().find(|j| j.id == job.id).ok_or_else(|| anyhow!("another project was opened meanwhile; the result will be in the first one's assets"))?;
        match j.status {
            JobStatus::Running => {}
            JobStatus::Failed => bail!("{}", j.error.as_deref().unwrap_or("fal failed")),
            JobStatus::Done => {
                let name = j.asset.as_deref().unwrap_or_default();
                writeln!(text, "{name}  {}/assets/{name}", s.path)?;
                if let Some(id) = &j.node {
                    text += &touched(&s, &OpResult { ids: vec![id.clone()] })?;
                }
                return Ok(text);
            }
        }
    }
}

fn describe(ops: &[Op]) -> String {
    let word = |o: &Op| match o {
        Op::Add { node } => format!("Add {}", node.name.as_deref().or(node.id.as_deref()).unwrap_or(node.shape.kind())),
        Op::Set { id, .. } => format!("Change {id}"),
        Op::Param { name, .. } => format!("Set {name}"),
        o => {
            let v = serde_json::to_value(o).unwrap_or_default();
            let op = v["op"].as_str().unwrap_or("edit").replace('_', " ");
            op.chars().take(1).flat_map(char::to_uppercase).chain(op.chars().skip(1)).collect()
        }
    };
    match ops {
        [] => "Nothing".into(),
        [one] => word(one),
        [first, rest @ ..] => format!("{} and {} more", word(first), rest.len()),
    }
}

fn n(v: f64) -> String {
    format!("{}", (v * 100.0).round() / 100.0 + 0.0)
}

fn line(text: &mut String, s: &State, node: &Node, depth: usize) -> std::fmt::Result {
    let Some(e) = s.eval.get(&node.id) else { return Ok(()) };
    let size: Vec<String> = (0..3).map(|i| n(e.max[i] - e.min[i])).collect();
    let mut flags = String::new();
    for (on, f) in [(node.hole, " hole"), (node.hidden, " hidden"), (node.locked, " locked"), (node.print == Print::Never, " not-printed"), (matches!(node.print, Print::Apart(_)), " printed-apart"), (!e.exact && e.mesh.is_some(), " mesh")] {
        if on {
            flags += f;
        }
    }
    let at = format!("x {}..{} y {}..{} z {}..{}", n(e.min[0]), n(e.max[0]), n(e.min[1]), n(e.max[1]), n(e.min[2]), n(e.max[2]));
    writeln!(text, "{}{} \"{}\" {}{flags}  {} mm  {at}", "  ".repeat(depth), node.id, node.name, node.shape.kind(), size.join(" × "))?;
    if let Some(error) = &e.error {
        writeln!(text, "{}  ! {}", "  ".repeat(depth), error.replace('\n', "\n    "))?;
    }
    Ok(())
}

fn touched(s: &State, r: &OpResult) -> Result<String> {
    let mut text = String::new();
    for node in r.ids.iter().filter_map(|id| s.doc.node(id)) {
        line(&mut text, s, node, 0)?;
        // A change inside a group can break the group.
        let mut parent = node.parent.as_deref();
        while let Some(p) = parent.and_then(|p| s.doc.node(p)) {
            if s.eval.get(&p.id).is_some_and(|e| e.error.is_some()) && !r.ids.contains(&p.id) {
                line(&mut text, s, p, 0)?;
            }
            parent = p.parent.as_deref();
        }
    }
    if text.is_empty() {
        writeln!(text, "{}  (rev {})", s.doc.name, s.rev)?;
    }
    Ok(text)
}

fn summary(s: &State) -> Result<String> {
    let mut text = String::new();
    writeln!(text, "{}  {}  (rev {})", s.doc.name, s.path, s.rev)?;
    let p = &s.doc.printer;
    writeln!(text, "printer: {} bed {} × {} × {}, nozzle {}, layer {}, {}", p.name, p.bed[0], p.bed[1], p.bed[2], p.nozzle, p.layer, p.material)?;
    for p in &s.doc.params {
        let v = s.params.get(&p.name).copied().unwrap_or(f64::NAN);
        writeln!(text, "param {} = {}{}{}", p.name, p.value, if p.value.is_expr() { format!(" = {}", n(v)) } else { String::new() }, if p.note.is_empty() { String::new() } else { format!("  ({})", p.note) })?;
    }
    fn tree(text: &mut String, s: &State, parent: Option<&str>, depth: usize) -> std::fmt::Result {
        for node in s.doc.children(parent) {
            line(text, s, node, depth)?;
            tree(text, s, Some(&node.id), depth + 1)?;
        }
        Ok(())
    }
    tree(&mut text, s, None, 0)?;
    if s.doc.nodes.is_empty() {
        writeln!(text, "(empty scene)")?;
    }
    for d in &s.doc.dims {
        writeln!(text, "dimension {} on {}", d.id, serde_json::to_value(d.view).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default())?;
    }
    for m in &s.doc.motions {
        let on = m.on.as_ref().map_or(String::new(), |on| format!(", carried by {on}"));
        writeln!(text, "motion {} \"{}\" {} {}..{} moves {}{on}", m.id, m.name, if m.kind == MotionKind::Slide { "slides" } else { "turns" }, m.from, m.to, m.ids.join(", "))?;
    }
    if !s.selection.ids.is_empty() {
        writeln!(text, "selected by the user: {}", s.selection.ids.join(", "))?;
        for (what, picks) in [("edges", &s.selection.edges), ("faces", &s.selection.faces)] {
            if !picks.is_empty() {
                writeln!(text, "  picked {what}: {{\"near\": {}}}", serde_json::to_string(picks).unwrap_or_default())?;
            }
        }
    }
    if let Some(l) = &s.last {
        writeln!(text, "last change: {} by {}", l.label, l.author)?;
    }
    for j in s.jobs.iter().filter(|j| j.status == JobStatus::Running) {
        writeln!(text, "generating: {} since {} s", j.endpoint, project::now().saturating_sub(j.started))?;
    }
    for a in s.assets.iter().filter(|a| a.kind == AssetKind::Image) {
        writeln!(text, "picture: {}", a.name)?;
    }
    Ok(text)
}

fn report_text(text: &mut String, r: &Report) -> std::fmt::Result {
    for p in &r.parts {
        writeln!(text, "{} \"{}\"  {} × {} × {} mm  {} cm³  {} g  thinnest wall {}  overhang {} mm²  on the bed {} mm²", p.id, p.name, n(p.size[0]), n(p.size[1]), n(p.size[2]), n(p.volume_cm3), n(p.grams), p.min_wall.map_or("?".into(), |w| format!("{} mm", n(w))), n(p.overhang_mm2), n(p.contact_mm2))?;
    }
    for i in &r.issues {
        let level = match i.level {
            Level::Error => "ERROR",
            Level::Warning => "warning",
            Level::Info => "note",
        };
        let at = i.at.map_or(String::new(), |a| format!(" at [{}, {}, {}]", n(a[0]), n(a[1]), n(a[2])));
        writeln!(text, "{level} {}: {}{at}{}", i.code, i.message, if i.fix.is_empty() { "" } else { "  (fixable with `yard check --fix`)" })?;
    }
    if !r.issues.iter().any(|i| i.level != Level::Info) {
        writeln!(text, "{}", if r.parts.is_empty() { "nothing to print" } else { "ready to print" })?;
    }
    Ok(())
}
