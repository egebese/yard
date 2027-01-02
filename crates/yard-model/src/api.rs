//! What the server and its clients (the browser editor, the CLI) say to each other.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Doc, LightenRequest, LoadRequest, LoadResult, Op, ShakeRequest, ShakeResult, Values, View};

/// Everything a client shows. The server pushes the whole state on every change; meshes travel separately, by hash.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Goes up with every change of the document.
    pub rev: u64,
    /// The project folder.
    pub path: String,
    pub doc: Doc,
    /// The parameters' values.
    pub params: BTreeMap<String, f64>,
    /// One per object.
    pub eval: BTreeMap<String, NodeEval>,
    /// What undo and redo would take back or repeat; `None` when there is nothing.
    pub undo: Option<String>,
    pub redo: Option<String>,
    /// The latest change, for "the agent just did this".
    pub last: Option<Change>,
    pub selection: Selection,
    pub assets: Vec<Asset>,
    pub jobs: Vec<Job>,
    /// Whether an agent is connected, so `POST /api/agent` reaches it.
    pub agent: bool,
}

/// What the kernel made of an object.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeEval {
    /// Hash of the mesh in the object's own space: `GET /api/mesh/{hash}`. `None` when it failed or is empty.
    pub mesh: Option<String>,
    /// Column-major, from the object's own space to the world.
    pub matrix: [f32; 16],
    /// The object's own `pos`, `rot` and `scale` with expressions worked out.
    pub pos: [f64; 3],
    pub rot: [f64; 3],
    pub scale: f64,
    /// World bounds.
    pub min: [f64; 3],
    pub max: [f64; 3],
    /// mm³
    pub volume: f64,
    /// Exact CAD geometry (takes fillets, exports to STEP) rather than triangles.
    pub exact: bool,
    pub triangles: usize,
    /// Why there is no shape, or what was left out of it.
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub author: String,
    pub label: String,
    pub ids: Vec<String>,
}

/// What the user has selected; the agent sees it too.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Selection {
    pub ids: Vec<String>,
    /// Points on picked edges of the first selected object, in its own space: usable as `{"near": [...]}`.
    pub edges: Vec<[f64; 3]>,
    /// The same for picked faces.
    pub faces: Vec<[f64; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    /// File name in the project's assets, served at `/api/assets/{name}`.
    pub name: String,
    pub kind: AssetKind,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Image,
    Mesh,
    Step,
    /// DXF or SVG outlines, which import as a sketch.
    Drawing,
}

impl AssetKind {
    pub fn of(name: &str) -> Option<AssetKind> {
        Some(match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "webp" => AssetKind::Image,
            "stl" | "obj" | "3mf" | "glb" => AssetKind::Mesh,
            "step" | "stp" => AssetKind::Step,
            "dxf" | "svg" => AssetKind::Drawing,
            _ => return None,
        })
    }
}

/// A generation on fal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub request: Generate,
    pub endpoint: String,
    pub status: JobStatus,
    /// Seconds since the epoch.
    pub started: u64,
    pub seconds: Option<u64>,
    /// The image or model it made.
    pub asset: Option<String>,
    /// The object it placed in the scene.
    pub node: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Running,
    Done,
    Failed,
}

/// `POST /api/generate`. Costs money on fal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "make", rename_all = "snake_case", deny_unknown_fields)]
pub enum Generate {
    /// A picture, from words and optionally from pictures already in the assets (an edit).
    Image {
        prompt: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        from: Vec<String>,
        /// Adds instructions that make the picture a good source for a printable model: one object, whole, plain background, no thin parts.
        #[serde(default)]
        printable: bool,
    },
    /// A model of the object in a picture, placed on the bed `height` mm tall.
    Model {
        image: String,
        #[serde(default)]
        engine: Engine,
        height: f64,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    #[default]
    Tripo,
    Hunyuan,
    Trellis,
}

/// `POST /api/ops`. Answers `OpResult`, or 400 with `Failure`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpsRequest {
    pub ops: Vec<Op>,
    /// `you` from the editor, `agent` from the CLI.
    pub author: String,
    /// Names the step in undo: "Move Lid".
    pub label: String,
    /// Merges into the last undo step when that has the same key: a slider drag is one step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coalesce: Option<String>,
    /// For edits that were worked out from a scene: they are only made while it is still that one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_at: Option<OnlyAt>,
}

/// A project as it was: its `State::path` and `State::rev`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OnlyAt {
    pub path: String,
    pub rev: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    pub error: String,
}

/// `GET /api/check`: will it print?
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub issues: Vec<Issue>,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub level: Level,
    /// `broken`, `not_watertight`, `off_bed`, `too_big`, `floating`, `unjoined`, `thin_wall`, `overhang`, `small_contact`, `overlap`, `loose_parts`, `loose_hole`
    pub code: String,
    pub node: Option<String>,
    pub message: String,
    /// Where, in the world.
    pub at: Option<[f64; 3]>,
    /// Edits that solve it, ready for `POST /api/ops`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fix: Vec<Op>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Error,
    Warning,
    Info,
}

/// One visible top-level object as it would print.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub id: String,
    pub name: String,
    pub size: [f64; 3],
    pub volume_cm3: f64,
    /// Printed solid; infill makes it lighter.
    pub grams: f64,
    pub watertight: bool,
    /// The thinnest wall found, in mm.
    pub min_wall: Option<f64>,
    /// mm² steeper than the printer's overhang limit.
    pub overhang_mm2: f64,
    /// mm² touching the bed.
    pub contact_mm2: f64,
}

/// How to lay out a technical drawing: the query of `GET /api/drawing.svg`, and part of an export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DrawingOptions {
    /// Comma-separated object ids; empty draws every visible object.
    pub ids: String,
    /// Comma-separated `View`s.
    pub views: String,
    /// `a4` or `a3`, landscape.
    pub sheet: String,
    /// Paper mm per model mm; 0 picks the largest standard scale that fits.
    pub scale: f64,
    /// Dashed lines for edges behind the surface.
    pub hidden: bool,
    /// Overall sizes and hole diameters, besides the document's own dimensions.
    pub auto_dims: bool,
}

impl Default for DrawingOptions {
    fn default() -> Self {
        DrawingOptions { ids: String::new(), views: "front,top,right,iso".into(), sheet: "a4".into(), scale: 0.0, hidden: true, auto_dims: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Stl,
    #[serde(rename = "3mf")]
    ThreeMf,
    Step,
    Glb,
    /// The technical drawing.
    Svg,
    Dxf,
    Pdf,
}

/// `POST /api/export`: writes a file into the project's `exports` folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportRequest {
    pub format: Format,
    /// Empty exports every visible object.
    #[serde(default)]
    pub ids: Vec<String>,
    /// For svg, dxf and pdf; its `ids` are ignored.
    #[serde(default)]
    pub drawing: DrawingOptions,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Exported {
    pub path: String,
    pub bytes: u64,
}

/// `GET /api/projects`, latest first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub path: String,
    /// Seconds since the epoch.
    pub modified: u64,
}

/// `GET /api/versions`: the open project as it was earlier, latest first. Kept by itself while the scene is worked on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Version {
    /// Seconds since the epoch; also what names it.
    pub at: u64,
    pub objects: usize,
}

/// `POST /api/restore`: makes an earlier version the scene, as a step that can be undone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Restore {
    pub at: u64,
    pub author: String,
}

/// `GET /api/geometry/{id}`: the edges and faces of a CAD body in its own space, to aim `Pick::Near` and dimensions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    pub edges: Vec<EdgeInfo>,
    pub faces: Vec<FaceInfo>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeInfo {
    /// The point halfway along: usable as `{"near": [mid]}`.
    pub mid: [f64; 3],
    pub start: [f64; 3],
    pub end: [f64; 3],
    pub length: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceInfo {
    /// A point on the face: usable as `{"near": [at]}`.
    pub at: [f64; 3],
    pub normal: [f64; 3],
    pub area: f64,
    /// `plane`, `cylinder`, `cone`, `sphere`, `torus` or `free`
    pub kind: String,
    /// Of a cylinder or sphere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter: Option<f64>,
}

/// `POST /api/show`: points the open editors at something, for an agent that shows the user what it means. Every field left out stays as it is.
/// Editors get it over the WebSocket as `{"show": …}`. It never changes the document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Show {
    pub panel: Option<PanelName>,
    /// The technical drawing instead of the 3D view, or back.
    pub drawing: Option<bool>,
    /// The Scene view, with the design standing in `desk`, `wall` or `warehouse`, or in what fits its size (`auto`). It frames the design itself: `frame` and `from` don't count then.
    pub place: Option<String>,
    /// Selects these objects; empty selects nothing.
    pub select: Option<Vec<String>>,
    /// Brings these into view; empty brings everything.
    pub frame: Option<Vec<String>>,
    pub from: Option<View>,
    /// Leaves out what is not printed.
    pub only_printed: Option<bool>,
    /// Where the motions are, like the sliders under Simulate.
    pub values: Option<Values>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelName {
    Inspect,
    Print,
    Create,
    Simulate,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShowMessage {
    pub show: Show,
}

/// What an agent does, for editors to show while it happens. They get each over the WebSocket as `{"live": …}`; none of it changes the document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Watch {
    /// How its edits came together, step by step. Comes before the `State` that has them all, which is the last step's.
    Build(Vec<BuildStep>),
    /// What it is at that takes a moment: "Testing with 3 kg".
    Doing(String),
    /// It is done with that.
    Done,
    /// The load test it ran.
    Tested(Box<(LoadRequest, LoadResult)>),
    /// The test of how it swings that it ran.
    Shaken(Box<(ShakeRequest, ShakeResult)>),
    /// The search for a lighter part that it started, and its answer once there is one: `GET /api/lighten/{id}`.
    Lightening(Box<LightenRequest>, String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BuildStep {
    /// "Adding Upper screw"
    pub label: String,
    /// The objects it is about.
    pub ids: Vec<String>,
    pub state: State,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WatchMessage {
    pub live: Watch,
}

/// What a program that hosts an agent gets over `GET /ws/host`: a request the user typed under Ask in the editor, with what is selected.
/// While one is connected, `State::agent` is true and `POST /api/agent` goes there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AskMessage {
    pub ask: String,
}

/// `GET /api/version`: which server answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServerVersion {
    /// Changes with every build.
    pub build: String,
    pub home: String,
}

/// `GET /api/slicer`: Bambu Studio, which slices for Yard, and what it offers for the project's printer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slicer {
    /// `None`: Bambu Studio is not installed.
    pub version: Option<String>,
    /// Printers to put in `Printer::name`, with their beds.
    pub printers: Vec<SlicerPrinter>,
    /// Whether the project's printer is one of them. Otherwise the lists below are empty and slicing fails.
    pub known: bool,
    /// Names for `SliceSettings::material`, the usual ones first.
    pub materials: Vec<String>,
    /// Names for `SliceSettings::quality`, finest first.
    pub qualities: Vec<String>,
    /// What the panel starts with, for the project's material.
    pub defaults: SliceSettings,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlicerPrinter {
    pub name: String,
    pub bed: [f64; 3],
}

/// What a print is for: Yard chooses quality, walls and infill to suit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// To try a fit or a shape: thick layers, one wall, little inside.
    Draft,
    #[default]
    Everyday,
    /// Carries weight or gets knocked about: many walls.
    Strong,
    /// To be looked at: thin layers.
    Fine,
}

impl Purpose {
    /// Percent of infill, and walls.
    pub fn fill(self) -> (u32, u32) {
        match self {
            // One wall is what saves: a quarter of the plastic and 15 % of the time on typical parts. Thicker layers alone save next to nothing.
            Purpose::Draft => (10, 1),
            Purpose::Everyday | Purpose::Fine => (15, 2),
            // What Bambu's own Strength profiles have: walls carry more than infill.
            Purpose::Strong => (25, 6),
        }
    }
}

/// What the user decides about a slice. `None` leaves it to Yard, which goes by the purpose and the shape of the parts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SliceChoices {
    pub purpose: Purpose,
    pub material: Option<String>,
    pub quality: Option<String>,
    /// Percent.
    pub infill: Option<u32>,
    pub walls: Option<u32>,
    pub supports: Option<bool>,
    pub brim: Option<bool>,
    /// Lets the slicer turn each part to the side it prints best on.
    pub orient: bool,
    pub copies: u32,
}

impl Default for SliceChoices {
    fn default() -> Self {
        SliceChoices { purpose: Purpose::default(), material: None, quality: None, infill: None, walls: None, supports: None, brim: None, orient: false, copies: 1 }
    }
}

/// What parts are sliced with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SliceSettings {
    pub material: String,
    pub quality: String,
    /// Percent.
    pub infill: u32,
    pub walls: u32,
    pub supports: bool,
    pub brim: bool,
    /// Lets the slicer turn each part to the side it prints best on.
    pub orient: bool,
    pub copies: u32,
}

impl Default for SliceSettings {
    fn default() -> Self {
        SliceSettings { material: String::new(), quality: String::new(), infill: 15, walls: 2, supports: false, brim: false, orient: false, copies: 1 }
    }
}

/// `POST /api/slice`, answered with `Sliced` once done: seconds, or a minute for a full plate.
/// `POST /api/slice/plan` answers with the `SlicePlan` it would follow, at once.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SliceRequest {
    /// Empty: everything visible.
    pub ids: Vec<String>,
    pub choices: SliceChoices,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlicePlan {
    /// The choices, with the rest filled in.
    pub settings: SliceSettings,
    pub advice: Vec<Advice>,
}

/// Something about the parts that decides a setting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Advice {
    pub about: AdviceKind,
    /// The part it is about; `None`: all of them together.
    pub node: Option<String>,
    pub message: String,
    /// Edits after which the setting is not needed, like turning the part over. Ready for `POST /api/ops`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fix: Vec<Op>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdviceKind {
    /// Supports are on, unless the user chose otherwise.
    Supports,
    /// A brim is on, unless the user chose otherwise.
    Brim,
    /// The parts are of different materials, and a slice has one.
    Material,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sliced {
    pub id: String,
    /// The `.gcode.3mf` in the project's `exports` folder.
    pub path: String,
    /// The parts are spread over as many plates as they need.
    pub plates: Vec<SlicedPlate>,
    pub warnings: Vec<String>,
    pub plan: SlicePlan,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlicedPlate {
    pub seconds: u64,
    pub grams: f64,
    pub meters: f64,
    pub layers: u32,
    pub objects: Vec<String>,
}

/// What a line of plastic is for, in the order `Toolpaths` numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Feature {
    OuterWall,
    InnerWall,
    Overhang,
    Infill,
    Solid,
    Top,
    Bottom,
    Bridge,
    Support,
    Skirt,
    Other,
}

impl Feature {
    pub const ALL: [Feature; 11] = [Feature::OuterWall, Feature::InnerWall, Feature::Overhang, Feature::Infill, Feature::Solid, Feature::Top, Feature::Bottom, Feature::Bridge, Feature::Support, Feature::Skirt, Feature::Other];
}

/// `GET /api/slices/{id}/{plate}` (plates from 0): the lines of plastic, bottom layer first, in the scene's coordinates: the bed's middle is the origin.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toolpaths {
    pub layers: Vec<Layer>,
    pub lines: Vec<Toolpath>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    /// Top of the layer.
    pub z: f32,
    pub height: f32,
    /// Its lines end here in `Toolpaths::lines`; they start where the layer below ends.
    pub end: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Toolpath {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub width: f32,
    pub feature: Feature,
}

impl Toolpaths {
    const LAYER: usize = 12;
    const LINE: usize = 24;

    /// Little-endian: the counts of layers and lines as u32, the layers (z, height, end), the lines (from, to, width, feature as u32).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.layers.len() * Self::LAYER + self.lines.len() * Self::LINE);
        out.extend((self.layers.len() as u32).to_le_bytes());
        out.extend((self.lines.len() as u32).to_le_bytes());
        for l in &self.layers {
            out.extend(l.z.to_le_bytes());
            out.extend(l.height.to_le_bytes());
            out.extend(l.end.to_le_bytes());
        }
        for l in &self.lines {
            for v in [l.from[0], l.from[1], l.to[0], l.to[1], l.width] {
                out.extend(v.to_le_bytes());
            }
            out.extend((l.feature as u32).to_le_bytes());
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Toolpaths> {
        let word = |at: usize| bytes.get(at..at + 4)?.try_into().ok().map(u32::from_le_bytes);
        let float = |at: usize| word(at).map(f32::from_bits);
        let (layers, lines) = (word(0)? as usize, word(4)? as usize);
        let start = 8 + layers.checked_mul(Self::LAYER)?;
        if bytes.len() != start.checked_add(lines.checked_mul(Self::LINE)?)? {
            return None;
        }
        Some(Toolpaths {
            layers: (0..layers).map(|i| 8 + i * Self::LAYER).map(|at| Some(Layer { z: float(at)?, height: float(at + 4)?, end: word(at + 8)? })).collect::<Option<_>>()?,
            lines: (0..lines)
                .map(|i| start + i * Self::LINE)
                .map(|at| Some(Toolpath { from: [float(at)?, float(at + 4)?], to: [float(at + 8)?, float(at + 12)?], width: float(at + 16)?, feature: *Feature::ALL.get(word(at + 20)? as usize)? }))
                .collect::<Option<_>>()?,
        })
    }
}
