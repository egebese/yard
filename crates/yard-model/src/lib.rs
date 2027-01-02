//! The Yard document: a parametric scene for 3D printing, shared by the kernel, the server, the CLI and the browser editor.
//!
//! Units are millimetres and degrees; Z is up and the print bed is the plane z = 0.

mod api;
mod expr;
mod mesh;
mod motion;
mod ops;
mod physics;
mod printer;

pub use api::*;
pub use expr::{Env, Num, eval, tidy};
pub use mesh::MeshData;
pub use motion::{Contact, Motion, MotionKind, Run, SimulateRequest, Simulation, Values};
pub use ops::{Align, NodeInit, Op, OpResult, apply, told};
pub use physics::*;
pub use printer::*;

use glam::{DMat4, DQuat, DVec3, EulerRot};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Expr(String),
    #[error("no object `{0}`")]
    NoNode(String),
    #[error("{0}")]
    Invalid(String),
}

pub const SCHEMA: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Doc {
    pub schema: u32,
    pub name: String,
    #[serde(default)]
    pub params: Vec<Param>,
    /// Every object, parents before or after children; `Node::parent` makes the tree, the order here is the outline's order.
    #[serde(default)]
    pub nodes: Vec<Node>,
    /// Dimensions the user or agent placed on the technical drawing.
    #[serde(default)]
    pub dims: Vec<Dim>,
    /// How parts of an assembly move: drawers, lids, arms.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub motions: Vec<Motion>,
    #[serde(default)]
    pub printer: Printer,
}

impl Doc {
    pub fn new(name: impl Into<String>) -> Doc {
        Doc { schema: SCHEMA, name: name.into(), params: vec![], nodes: vec![], dims: vec![], motions: vec![], printer: Printer::default() }
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: &str) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// Children of `parent`, or the top-level objects for `None`.
    pub fn children<'a>(&'a self, parent: Option<&'a str>) -> impl Iterator<Item = &'a Node> {
        self.nodes.iter().filter(move |n| n.parent.as_deref() == parent)
    }

    /// `id` and everything inside it.
    pub fn subtree(&self, id: &str) -> Vec<String> {
        let mut out = vec![id.to_owned()];
        let mut i = 0;
        while i < out.len() {
            let kids: Vec<String> = self.children(Some(&out[i])).map(|n| n.id.clone()).collect();
            out.extend(kids);
            i += 1;
        }
        out
    }

    /// Whether `id` is `ancestor` or inside it.
    pub fn is_within(&self, id: &str, ancestor: &str) -> bool {
        let mut at = Some(id);
        while let Some(cur) = at {
            if cur == ancestor {
                return true;
            }
            at = self.node(cur).and_then(|n| n.parent.as_deref());
        }
        false
    }

    /// The matrix from `id`'s local space to the world, its own transform included.
    pub fn world_matrix(&self, id: &str, env: &Env) -> Result<DMat4, Error> {
        let mut m = DMat4::IDENTITY;
        let mut at = Some(id);
        while let Some(cur) = at {
            let node = self.node(cur).ok_or_else(|| Error::NoNode(cur.to_owned()))?;
            m = node.matrix(env)? * m;
            at = node.parent.as_deref();
        }
        Ok(m)
    }
}

/// A named dimension other dimensions can use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Param {
    /// Letters, digits and `_`, not starting with a digit.
    pub name: String,
    pub value: Num,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// One object. Applied in order: `shape`, `mods`, then `scale`, `rot` (about X, then Y, then Z) and `pos`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub name: String,
    /// The group this object is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default = "zero3")]
    pub pos: [Num; 3],
    #[serde(default = "zero3")]
    pub rot: [Num; 3],
    #[serde(default = "one")]
    pub scale: Num,
    /// A hole is cut out of the group it is in; at the top level it is only shown.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hole: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Print::is_placed")]
    pub print: Print,
    /// What it is made of, an id of `MATERIALS`; else as the group it is in, else what the printer prints with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Its weight in kg when known, as of something bought; else worked out from its volume and material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    /// `#rrggbb`
    #[serde(default = "default_color")]
    pub color: String,
    pub shape: Shape,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mods: Vec<Mod>,
}

/// How a top-level object is printed. An assembly shown put together has parts that are printed one by one, and parts that are bought.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Print {
    /// Where it stands in the scene, on the bed with the others.
    #[default]
    Placed,
    /// By itself and set down on the bed: turned by these degrees about X, then Y, then Z from how it was made, whichever way it is turned in the scene.
    Apart([f64; 3]),
    /// Never: it is only there to be seen or measured against.
    Never,
}

impl Print {
    pub fn is_placed(&self) -> bool {
        *self == Print::Placed
    }
}

fn zero3() -> [Num; 3] {
    [Num::ZERO, Num::ZERO, Num::ZERO]
}
fn one() -> Num {
    Num::Val(1.0)
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn default_color() -> String {
    "#c9ccd1".into()
}

impl Node {
    pub fn is_group(&self) -> bool {
        matches!(self.shape, Shape::Group { .. })
    }

    /// From this object's local space to its parent's.
    pub fn matrix(&self, env: &Env) -> Result<DMat4, Error> {
        let scale = env.get(&self.scale)?;
        if scale <= 0.0 {
            return Err(Error::Invalid(format!("{}: scale must be above 0", self.name)));
        }
        Ok(DMat4::from_scale_rotation_translation(DVec3::splat(scale), quat(env.vec(&self.rot)?), DVec3::from(env.vec(&self.pos)?)))
    }
}

/// Rotation of `[x, y, z]` degrees applied about X, then Y, then Z (fixed axes, as in OpenSCAD).
pub fn quat(deg: [f64; 3]) -> DQuat {
    DQuat::from_euler(EulerRot::ZYX, deg[2].to_radians(), deg[1].to_radians(), deg[0].to_radians())
}

/// The `[x, y, z]` degrees `quat` turns back into `q`.
pub fn euler(q: DQuat) -> [f64; 3] {
    let (z, y, x) = q.to_euler(EulerRot::ZYX);
    [x, y, z].map(|r| tidy((r.to_degrees() * 1e4).round() / 1e4))
}

/// The geometry of an object in its own space. Unless noted, it is centred on x = y = 0 and stands on z = 0.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    /// `r` rounds the four vertical edges.
    Box {
        size: [Num; 3],
        #[serde(default = "Num::zero", skip_serializing_if = "Num::is_zero")]
        r: Num,
    },
    Cylinder {
        d: Num,
        h: Num,
    },
    /// `d1` at the bottom, `d2` at the top; either may be 0.
    Cone {
        d1: Num,
        d2: Num,
        h: Num,
    },
    Tube {
        od: Num,
        id: Num,
        h: Num,
    },
    Sphere {
        d: Num,
    },
    /// `d` is the ring's centre-line diameter, `t` the thickness of its body.
    Torus {
        d: Num,
        t: Num,
    },
    /// A regular polygon `flats` wide across its flats (a hex nut: sides 6, flats 5.5).
    Prism {
        sides: u32,
        flats: Num,
        h: Num,
    },
    /// A ramp: full height at -y, zero at +y.
    Wedge {
        size: [Num; 3],
    },
    /// The sketch pushed up from z = 0 to `h`.
    Extrude {
        sketch: Sketch,
        h: Num,
    },
    /// The sketch turned about Z: its x is the radius (0 or more), its y the height.
    Revolve {
        sketch: Sketch,
        #[serde(default = "full_turn")]
        angle: Num,
    },
    /// The sketch carried along a path whose corners are rounded by `bend`. The sketch's plane is square to the path's start.
    Sweep {
        sketch: Sketch,
        path: Vec<[Num; 3]>,
        #[serde(default = "Num::zero")]
        bend: Num,
    },
    /// A smooth solid through sketches at different heights, lowest first.
    Loft {
        sections: Vec<Section>,
        /// Straight walls between sections instead of smooth ones.
        #[serde(default)]
        ruled: bool,
    },
    /// Raised lettering lying on z = 0. `size` is the capital height.
    Text {
        text: String,
        size: Num,
        h: Num,
        /// A font file's path; empty uses the built-in face.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        font: String,
    },
    /// An ISO metric thread as a solid rod. As a hole, set `clearance` (0.3–0.4 mm for FDM) to widen it.
    Thread {
        d: Num,
        pitch: Num,
        h: Num,
        #[serde(default = "Num::zero", skip_serializing_if = "Num::is_zero")]
        clearance: Num,
    },
    /// An imported STL, OBJ, 3MF or GLB in the project's assets.
    Mesh {
        asset: String,
        #[serde(default = "one3")]
        stretch: [Num; 3],
    },
    /// An imported STEP file in the project's assets: stays an exact CAD body. Keeps the file's own origin.
    Step {
        asset: String,
    },
    /// The objects inside, combined. Keeps their own positions.
    Group {
        #[serde(default)]
        op: GroupOp,
    },
}

fn full_turn() -> Num {
    Num::Val(360.0)
}
fn one3() -> [Num; 3] {
    [one(), one(), one()]
}

impl Num {
    fn zero() -> Num {
        Num::ZERO
    }
    pub fn is_zero(&self) -> bool {
        *self == Num::ZERO
    }
}

impl Shape {
    pub fn kind(&self) -> &'static str {
        match self {
            Shape::Box { .. } => "box",
            Shape::Cylinder { .. } => "cylinder",
            Shape::Cone { .. } => "cone",
            Shape::Tube { .. } => "tube",
            Shape::Sphere { .. } => "sphere",
            Shape::Torus { .. } => "torus",
            Shape::Prism { .. } => "prism",
            Shape::Wedge { .. } => "wedge",
            Shape::Extrude { .. } => "extrude",
            Shape::Revolve { .. } => "revolve",
            Shape::Sweep { .. } => "sweep",
            Shape::Loft { .. } => "loft",
            Shape::Text { .. } => "text",
            Shape::Thread { .. } => "thread",
            Shape::Mesh { .. } => "mesh",
            Shape::Step { .. } => "step",
            Shape::Group { .. } => "group",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupOp {
    /// Solids fused, then holes cut out.
    #[default]
    Union,
    /// What all solids share, then holes cut out.
    Intersect,
    /// Parts kept separate (holes still cut every part).
    Assembly,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub z: Num,
    pub sketch: Sketch,
}

/// Closed 2D outlines. An outline inside another is a hole in it, one inside that is solid again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sketch {
    pub loops: Vec<Loop>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Loop {
    /// `at` is the centre, `r` rounds the corners.
    Rect {
        #[serde(default = "zero2")]
        at: [Num; 2],
        size: [Num; 2],
        #[serde(default = "Num::zero", skip_serializing_if = "Num::is_zero")]
        r: Num,
    },
    Circle {
        #[serde(default = "zero2")]
        at: [Num; 2],
        d: Num,
    },
    Polygon {
        #[serde(default = "zero2")]
        at: [Num; 2],
        sides: u32,
        flats: Num,
        #[serde(default = "Num::zero", skip_serializing_if = "Num::is_zero")]
        rot: Num,
    },
    /// A stadium: `len` overall, `d` wide, lying along x before `rot`.
    Slot {
        #[serde(default = "zero2")]
        at: [Num; 2],
        len: Num,
        d: Num,
        #[serde(default = "Num::zero", skip_serializing_if = "Num::is_zero")]
        rot: Num,
    },
    /// Lines and arcs through points; it closes by itself.
    Path { pts: Vec<Pt> },
}

fn zero2() -> [Num; 2] {
    [Num::ZERO, Num::ZERO]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pt {
    pub x: Num,
    pub y: Num,
    /// Rounds this corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r: Option<Num>,
    /// Makes the segment arriving at this point an arc through `via`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<[Num; 2]>,
}

/// A change to the shape, in the object's own space. Applied in list order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mod {
    /// CAD bodies only.
    Fillet { r: Num, edges: Pick },
    /// CAD bodies only.
    Chamfer { d: Num, edges: Pick },
    /// Hollows a CAD body, leaving walls `t` thick inside the outline and removing the faces `open`.
    Shell { t: Num, open: Pick },
    /// `count` copies, each `step` from the last.
    Array { count: Num, step: [Num; 3] },
    /// `count` copies about `axis` through the origin, spread over `angle` degrees (360: evenly round).
    Polar {
        count: Num,
        #[serde(default = "axis_z")]
        axis: Axis,
        #[serde(default = "full_turn")]
        angle: Num,
    },
    /// Adds the mirror image across the plane where `axis` = 0; `only` keeps just the image.
    Mirror {
        axis: Axis,
        #[serde(default, skip_serializing_if = "is_false")]
        only: bool,
    },
    /// Cuts everything `above` (else below) the plane where `axis` = `at`.
    Trim {
        axis: Axis,
        at: Num,
        #[serde(default)]
        above: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    X,
    Y,
    Z,
}

fn axis_z() -> Axis {
    Axis::Z
}

impl Axis {
    pub fn vec(self) -> DVec3 {
        match self {
            Axis::X => DVec3::X,
            Axis::Y => DVec3::Y,
            Axis::Z => DVec3::Z,
        }
    }
}

/// Which edges or faces. Edges: `all`, `vertical`, `top`, `bottom`. Faces: `top`, `bottom`, `left` (-x), `right`, `front` (-y), `back`, `none`.
/// `near` picks the edge or face closest to each point, in the object's own space.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Pick {
    Named(String),
    Near { near: Vec<[f64; 3]> },
}

/// A dimension on the technical drawing, measured between two world points as `view` shows them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dim {
    pub id: String,
    pub view: View,
    pub a: [Num; 3],
    pub b: [Num; 3],
    /// Distance of the dimension line from the points on paper, in mm; negative goes to the other side.
    #[serde(default = "dim_offset")]
    pub offset: f64,
    /// Replaces the measured value.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

fn dim_offset() -> f64 {
    8.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    Iso,
}

impl View {
    pub const ALL: [View; 7] = [View::Front, View::Back, View::Left, View::Right, View::Top, View::Bottom, View::Iso];

    /// From the model towards the viewer, and the direction that is up on the page.
    pub fn frame(self) -> (DVec3, DVec3) {
        match self {
            View::Front => (-DVec3::Y, DVec3::Z),
            View::Back => (DVec3::Y, DVec3::Z),
            View::Left => (-DVec3::X, DVec3::Z),
            View::Right => (DVec3::X, DVec3::Z),
            View::Top => (DVec3::Z, DVec3::Y),
            View::Bottom => (-DVec3::Z, -DVec3::Y),
            View::Iso => (DVec3::new(1.0, -1.0, 0.82).normalize(), DVec3::Z),
        }
    }
}

/// The printer and material the checks and estimates assume.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Printer {
    pub name: String,
    pub bed: [f64; 3],
    pub nozzle: f64,
    pub layer: f64,
    /// Steepest overhang printed without support, in degrees from vertical.
    pub overhang: f64,
    pub material: String,
    /// g/cm³
    pub density: f64,
}

impl Default for Printer {
    fn default() -> Self {
        Printer { name: "Bambu Lab P2S".into(), bed: [256.0, 256.0, 256.0], nozzle: 0.4, layer: 0.2, overhang: 45.0, material: "PLA".into(), density: 1.24 }
    }
}
