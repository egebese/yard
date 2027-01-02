//! What things are made of, and the tests that ask how they hold up: load, tipping, falling.

use bytemuck::{cast_slice, pod_collect_to_vec};
use serde::{Deserialize, Serialize};

use crate::{Contact, Doc, MeshData, Op, Pick, Purpose, SliceChoices, Values};

/// Typical values for judging a design; a real board or print differs. Where they come from: `STRENGTH.md`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub id: &'static str,
    pub name: &'static str,
    /// Young's modulus in MPa: how much it resists bending. Of printed plastics, along the layers.
    pub stiffness: f64,
    /// MPa where it breaks or stays bent, pulled for a moment at 23 °C. Of printed plastics, along the layers.
    pub strength: f64,
    /// g/cm³
    pub density: f64,
    /// The share of its strength that a poor piece of it lacks: two standard deviations.
    pub spread: f64,
    /// The share of its strength that is left under a load that stays for years.
    pub keeps: f64,
    /// °C where it gives way under little load.
    pub softens: f64,
    /// Of what is printed in layers.
    pub layers: Option<Layers>,
}

/// What a printed plastic is like across its layers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layers {
    pub stiffness: f64,
    pub strength: f64,
    pub spread: f64,
}

const fn material(id: &'static str, name: &'static str, stiffness: f64, strength: f64, density: f64, [spread, keeps, softens]: [f64; 3]) -> Material {
    Material { id, name, stiffness, strength, density, spread, keeps, softens, layers: None }
}

const fn printed(of: Material, stiffness: f64, strength: f64, spread: f64) -> Material {
    Material { layers: Some(Layers { stiffness, strength, spread }), ..of }
}

pub const MATERIALS: [Material; 15] = [
    printed(material("pla", "PLA", 2580.0, 35.0, 1.24, [0.23, 0.2, 57.0]), 2060.0, 31.0, 0.2),
    printed(material("petg", "PETG", 1810.0, 34.0, 1.27, [0.24, 0.25, 69.0]), 1540.0, 23.0, 0.35),
    printed(material("abs", "ABS", 2200.0, 33.0, 1.04, [0.18, 0.25, 87.0]), 1960.0, 28.0, 0.15),
    printed(material("asa", "ASA", 2450.0, 37.0, 1.07, [0.17, 0.25, 100.0]), 2120.0, 31.0, 0.26),
    // Moist, as it is in a room after some weeks.
    printed(material("nylon", "Nylon", 720.0, 34.0, 1.13, [0.1, 0.25, 70.0]), 590.0, 20.0, 0.2),
    printed(material("pc", "PC", 2110.0, 62.0, 1.2, [0.07, 0.4, 112.0]), 1450.0, 56.0, 0.07),
    printed(material("tpu", "TPU", 10.0, 15.0, 1.21, [0.1, 0.2, 60.0]), 7.4, 12.0, 0.1),
    material("birch-plywood", "Birch plywood", 7000.0, 40.0, 0.68, [0.3, 0.5, 100.0]),
    material("mdf", "MDF", 3000.0, 25.0, 0.75, [0.3, 0.3, 100.0]),
    material("pine", "Pine", 9000.0, 35.0, 0.5, [0.4, 0.5, 100.0]),
    material("oak", "Oak", 11000.0, 60.0, 0.72, [0.4, 0.5, 100.0]),
    material("aluminium", "Aluminium", 69000.0, 145.0, 2.7, [0.1, 1.0, 300.0]),
    material("steel", "Steel", 205000.0, 235.0, 7.85, [0.1, 1.0, 600.0]),
    material("acrylic", "Acrylic", 3000.0, 60.0, 1.19, [0.2, 0.25, 90.0]),
    material("glass", "Glass", 70000.0, 30.0, 2.5, [0.5, 0.3, 500.0]),
];

impl Material {
    pub fn find(id: &str) -> Option<&'static Material> {
        MATERIALS.iter().find(|m| m.id == id)
    }

    /// What a filament is by its name: "Bambu PETG HF" is PETG.
    pub fn named(filament: &str) -> Option<&'static Material> {
        let words = filament.to_lowercase();
        MATERIALS.iter().find(|m| words.split(|c: char| !c.is_alphanumeric()).any(|w| w == m.id))
    }
}

impl Doc {
    /// What an object is made of: its own material, that of the group it is in, or what the printer is loaded with.
    pub fn material_of(&self, id: &str) -> Material {
        let mut at = self.node(id);
        while let Some(node) = at {
            if let Some(m) = node.material.as_deref().and_then(Material::find) {
                return *m;
            }
            at = node.parent.as_deref().and_then(|p| self.node(p));
        }
        let loaded = Material::named(&self.printer.material).unwrap_or(&MATERIALS[0]);
        Material { density: self.printer.density, ..*loaded }
    }
}

/// How long a load stays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lasts {
    /// A push or a pull now and then, for seconds or minutes.
    Moments,
    /// Up to a day at a time, with rests as long.
    Hours,
    /// Months and years.
    #[default]
    Always,
    /// On and off many times a day, up to 100 000 times.
    Often,
}

/// What happens if it breaks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stakes {
    /// Nothing: it is printed again.
    Little,
    /// A mess, something cheap falls.
    #[default]
    Normal,
    /// Something dear breaks, or it could bruise someone.
    High,
    /// Someone could be hurt. A print is never rated for that.
    People,
}

/// The shares of its short-time strength that a material may be used to. Their product is the share a design may count on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Allowed {
    pub time: f64,
    pub heat: f64,
    /// 1 over the safety factor; 0 where nothing is rated.
    pub safety: f64,
}

impl Allowed {
    pub fn share(&self) -> f64 {
        self.time * self.heat * self.safety
    }
}

/// Decades of time from a pull of a minute to a year, and to a day.
const YEAR: f64 = 5.7;
const DAY: f64 = 3.16;

impl Material {
    /// Yard's standard for what a material may be used to: `STRENGTH.md` says why.
    pub fn allowed(&self, lasts: Lasts, celsius: f64, stakes: Stakes) -> Allowed {
        let time = match lasts {
            Lasts::Moments => 1.0,
            // Every tenfold of time costs the same share.
            Lasts::Hours => 1.0 - (1.0 - self.keeps) * DAY / YEAR,
            Lasts::Always => self.keeps,
            Lasts::Often => {
                if self.layers.is_some() {
                    0.17
                } else {
                    0.35
                }
            }
        };
        let heat = ((self.softens - celsius) / (self.softens - 23.0)).clamp(0.0, 1.0);
        // Near where it softens, plastic under a lasting load does not stop giving way.
        let creeps = lasts == Lasts::Always && self.keeps < 1.0 && self.softens - celsius < 15.0;
        let safety = match stakes {
            Stakes::Little => 1.0 / 1.5,
            Stakes::Normal => 0.5,
            Stakes::High => 0.25,
            Stakes::People => 0.0,
        };
        Allowed { time, heat: if creeps { 0.0 } else { heat }, safety }
    }

    /// How many times further it bends once the load has been on for its time.
    pub fn creep(&self, lasts: Lasts) -> f64 {
        match lasts {
            _ if self.keeps == 1.0 => 1.0,
            Lasts::Always => 2.0,
            Lasts::Hours => 1.25,
            Lasts::Moments | Lasts::Often => 1.0,
        }
    }
}

/// `POST /api/test/load`: bends objects under a weight and judges by Yard's standard whether they may carry it. Answers `LoadResult`. The objects are taken for firmly joined where they touch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoadRequest {
    pub ids: Vec<String>,
    pub kg: f64,
    /// Where it presses, a world point on the surface; else spread over everything that faces it.
    pub at: Option<[f64; 3]>,
    /// How wide the foot of the weight is, in mm.
    pub foot: f64,
    /// The way it presses or pulls.
    pub toward: [f64; 3],
    /// What is held still: `bottom` (where it rests on something that is not in `ids`, else its lowest points), `top`, `left`, `right`, `front`, `back`; or `screws`: clamped around
    /// its screw holes, with the wall behind only pushing back; or the same around world points.
    pub hold: Pick,
    pub lasts: Lasts,
    /// The warmest it gets, in °C.
    pub warmth: f64,
    pub stakes: Stakes,
    /// How the printed parts are sliced.
    pub print: SliceChoices,
    /// Also works out what other settings, layers another way and other plastics would carry. Done anyway where it does not hold.
    pub compare: bool,
}

impl Default for LoadRequest {
    fn default() -> Self {
        LoadRequest {
            ids: vec![],
            kg: 10.0,
            at: None,
            foot: 60.0,
            toward: [0.0, 0.0, -1.0],
            hold: Pick::Named("bottom".into()),
            lasts: Lasts::default(),
            warmth: 25.0,
            stakes: Stakes::default(),
            print: SliceChoices { purpose: Purpose::Strong, ..SliceChoices::default() },
            compare: false,
        }
    }
}

/// What a sliced part is like inside: a solid skin around infill.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Printing {
    pub walls: u32,
    /// Percent.
    pub infill: u32,
    pub pattern: Infill,
    /// mm of solid plastic at the sides, the top and the bottom.
    pub side: f64,
    pub top: f64,
    pub bottom: f64,
}

impl Printing {
    /// Bambu's line widths and shells, for a nozzle of `nozzle` mm.
    pub fn new(walls: u32, infill: u32, nozzle: f64) -> Printing {
        let wide = nozzle / 0.4;
        Printing { walls, infill, pattern: Infill::Grid, side: (0.42 + 0.45 * walls.saturating_sub(1) as f64) * wide, top: 1.0, bottom: 0.6 * wide }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Infill {
    /// Upright walls two ways at 45° to the bed's edges, Bambu's standard: stiff upwards, sideways only along the walls.
    #[default]
    Grid,
    /// Upright walls three ways, as triangles or honeycomb.
    Triangles,
    /// Gyroid and cubic: the same every way.
    Even,
}

/// How something gives way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Break {
    /// The material itself, along its layers.
    #[default]
    Through,
    /// The layers come apart.
    Layers,
    /// The infill or its bond gives in.
    Infill,
    /// Slender parts bow out sideways.
    Bows,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LoadResult {
    pub rev: u64,
    /// The coloured shape: `GET /api/test/load/{id}`, `LoadField::encode` bytes.
    pub id: String,
    pub kg: f64,
    /// The kg it may carry by Yard's standard, for its time, warmth and stakes. `None`: not rated, `notes` say why.
    pub rated: Option<f64>,
    /// What the standard leaves of the weakest part's strength.
    pub allowed: Allowed,
    /// The kg at which it first gives way when loaded for a moment: a poor print of it, and a good one.
    pub breaks: [f64; 2],
    /// The kg at which slender parts would bow out sideways, loaded for a moment; `None` where nothing is pressed together.
    pub bows: Option<f64>,
    /// The highest stress in the plastic, in MPa (von Mises), but for right beside what is held: there it only tells how fine the boxes are.
    pub stress: f64,
    pub how: Break,
    /// Where it first gives way.
    pub weakest_at: [f64; 3],
    /// The furthest any point moves, in mm, and where; and how far it will be after its time.
    pub sag: f64,
    pub sag_at: [f64; 3],
    pub sag_later: f64,
    /// Other places the weight was put: the ends of the part and where it bends most. They are samples, not every place it could get to.
    pub tried: Vec<[f64; 3]>,
    /// The rated kg at the worst of them; `None` when none is worse.
    pub slipped: Option<Slipped>,
    /// What each screw has to hold.
    pub screws: Vec<Screw>,
    /// The trial that shows it on the real part; only where it is `Verdict::Enough`.
    pub proof: Option<Proof>,
    /// That trial for each kg asked, whatever the verdict.
    pub trial: Proof,
    /// How the printed parts were taken to be sliced; `None` when nothing is printed.
    pub printing: Option<Printing>,
    /// What would carry more or less, best first.
    pub tries: Vec<Try>,
    pub notes: Vec<String>,
    /// Weakest first.
    pub parts: Vec<LoadPart>,
}

/// What a `LoadResult` comes to for the weight asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Rated for it where it was put and at every other place tried.
    Enough,
    /// Rated for it where it was put, but not at another place tried.
    IfItStays,
    Short,
    Unrated,
}

impl LoadResult {
    /// The kg it is rated for at the worst place tried.
    pub fn least(&self) -> f64 {
        self.slipped.as_ref().map_or(self.rated.unwrap_or(0.0), |s| s.rated)
    }

    pub fn verdict(&self) -> Verdict {
        match self.rated {
            None => Verdict::Unrated,
            Some(kg) if kg < self.kg => Verdict::Short,
            _ if self.slipped.as_ref().is_some_and(|s| s.rated < self.kg) => Verdict::IfItStays,
            _ => Verdict::Enough,
        }
    }

    /// The same test with another weight. Everything grows with the weight, so nothing has to be worked out again; `tries` and `notes` stay as they are.
    pub fn with_weight(&self, kg: f64) -> LoadResult {
        let by = kg / self.kg;
        let mut r = self.clone();
        r.kg = kg;
        for v in [&mut r.stress, &mut r.sag, &mut r.sag_later].into_iter().chain(r.parts.iter_mut().flat_map(|p| [&mut p.sag, &mut p.used])).chain(r.screws.iter_mut().flat_map(|s| [&mut s.pull, &mut s.side])) {
            *v *= by;
        }
        r.proof = (r.verdict() == Verdict::Enough).then_some(Proof { kg: r.trial.kg * kg, ..r.trial });
        r
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slipped {
    pub rated: f64,
    pub at: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Screw {
    pub at: [f64; 3],
    /// Newtons that pull it out, and that press on it sideways, at the tested weight.
    pub pull: f64,
    pub side: f64,
}

/// Hang `kg` on the real part for `hours`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Proof {
    pub kg: f64,
    pub hours: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Try {
    /// "Layers along the arm", "PETG", "Solid".
    pub what: String,
    /// The lower one of where the weight was put and the worst place tried on the part as it is.
    pub rated: f64,
    /// The edits that make the scene so; empty where it is about slicing.
    pub fix: Vec<Op>,
    /// Walls and infill to slice with, where it is about slicing.
    pub walls: Option<u32>,
    pub infill: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoadPart {
    pub id: String,
    /// An id of `MATERIALS`.
    pub material: String,
    pub sag: f64,
    /// The share of a poor print's strength that the weight uses; 1 is where it gives way.
    pub used: f64,
    pub how: Break,
}

/// `POST /api/lighten`: takes away what a flat printed part, like a hook, a bracket or an arm, does not need to carry its weight. Openings go straight through its layers, so it prints
/// without supports. Starts looking and answers `LightenState`; it changes nothing by itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LightenRequest {
    /// The weight and the use, as for the load test. `ids` names the part.
    pub load: LoadRequest,
    /// mm that everything left is thick, at least; else as thick as its walls fill.
    pub strut: Option<f64>,
    /// Keeps its outline, for a part that others touch: openings only inside it.
    pub outline: bool,
}

/// How far a search is. `GET /api/lighten/{id}` answers it, `DELETE` stops the search; another one that starts does so too.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LightenState {
    /// Which search it is.
    pub id: String,
    /// The `State::path` and `State::rev` it looks at: what its edits are for, as `OpsRequest::only_at`.
    pub path: String,
    pub rev: u64,
    pub running: bool,
    /// Counts up with every shape tried.
    pub step: u32,
    /// Grams of plastic: of the part as it is, and of the shape tried now.
    pub before: f64,
    pub grams: f64,
    /// The shape tried now: `GET /api/test/load/{id}`, `LoadField::encode` bytes.
    pub shape: Option<String>,
    pub found: Option<Lightened>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lightened {
    /// Grams of plastic as sliced, without supports, before and after.
    pub grams: [f64; 2],
    /// Of the part as it was, at the worst place tried.
    pub was_rated: f64,
    /// The load test of the lighter part.
    pub load: LoadResult,
    /// The edits that make it.
    pub fix: Vec<Op>,
    pub notes: Vec<String>,
}

/// The surface of what was loaded, in the world, with what the load does to each point of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadField {
    /// Its `faces` count through `LoadResult::parts`.
    pub mesh: MeshData,
    /// How far each vertex moves, in mm.
    pub moved: Vec<[f32; 3]>,
    /// Share of a poor print's strength at each vertex: 1 is where it gives way.
    pub used: Vec<f32>,
    /// Stress in the plastic at each vertex, in MPa (von Mises).
    pub stress: Vec<f32>,
}

impl LoadField {
    /// The mesh as `MeshData::encode` after its length as u32, then `moved`, `used` and `stress`.
    pub fn encode(&self) -> Vec<u8> {
        let mesh = self.mesh.encode();
        let mut out = Vec::with_capacity(4 + mesh.len() + self.used.len() * 20);
        out.extend((mesh.len() as u32).to_le_bytes());
        out.extend(mesh);
        out.extend_from_slice(cast_slice(&self.moved));
        out.extend_from_slice(cast_slice(&self.used));
        out.extend_from_slice(cast_slice(&self.stress));
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<LoadField> {
        let (len, rest) = bytes.split_first_chunk::<4>()?;
        let (mesh, rest) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
        let mesh = MeshData::decode(mesh)?;
        let n = mesh.positions.len();
        let (moved, rest) = rest.split_at_checked(n * 12)?;
        let (used, stress) = rest.split_at_checked(n * 4)?;
        (stress.len() == n * 4).then(|| LoadField { mesh, moved: pod_collect_to_vec(moved), used: pod_collect_to_vec(used), stress: pod_collect_to_vec(stress) })
    }
}

/// `POST /api/test/shake`: how something swings when it is pushed and let go. Answers `ShakeResult`. The objects are taken for firmly joined where they touch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShakeRequest {
    pub ids: Vec<String>,
    /// What it carries while it swings; 0: nothing but itself.
    pub kg: f64,
    /// Where that stands or is fixed, a world point on the surface; else it is spread over everything that looks up.
    pub at: Option<[f64; 3]>,
    /// How wide it stands there, in mm.
    pub foot: f64,
    /// The world point of its centre of gravity, as of a camera above its mount or a screen in front of its arm; else `at`.
    pub centre: Option<[f64; 3]>,
    /// As in `LoadRequest`.
    pub hold: Pick,
    /// Newtons that push it before it is let go: 2 is a light touch.
    pub push: f64,
    /// How the printed parts are sliced.
    pub print: SliceChoices,
}

impl Default for ShakeRequest {
    fn default() -> Self {
        let LoadRequest { foot, hold, print, .. } = LoadRequest::default();
        ShakeRequest { ids: vec![], kg: 0.0, at: None, foot, centre: None, hold, push: 2.0, print }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShakeResult {
    pub rev: u64,
    pub kg: f64,
    /// What the tested parts weigh themselves, in kg.
    pub own: f64,
    /// How many times a second it swings after the push.
    pub hz: f64,
    /// The newtons of the push, and how far they move it, in mm: so far it swings at first. Both grow together.
    pub push: f64,
    pub sway: f64,
    /// It is pushed the way it gives most, of length 1, at the centre of what it carries; without that, where it swings furthest.
    pub toward: [f64; 3],
    pub at: [f64; 3],
    /// Seconds until a tenth of the swing is left, at the soonest and at the latest. Joints that rub still it sooner.
    pub still: [f64; 2],
    /// The ways it swings by itself, slowest first.
    pub swings: Vec<Swing>,
    /// The tested objects, in the order of the shapes' `faces`.
    pub parts: Vec<String>,
    /// How the printed parts were taken to be sliced; `None` when nothing is printed.
    pub printing: Option<Printing>,
    pub notes: Vec<String>,
}

/// One way in which something swings by itself: whatever shakes it at that pace makes it swing far.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Swing {
    /// Its shape: `GET /api/test/shake/{id}`, `LoadField::encode` bytes. `moved` is how it swings, the furthest point 1 mm; `used` is the share of that; no `stress`.
    pub id: String,
    pub hz: f64,
    /// The way its furthest point goes, of length 1.
    pub way: [f64; 3],
    /// The share of what the push moves that is this way of swinging.
    pub share: f64,
    /// As in `ShakeResult`.
    pub still: [f64; 2],
}

/// `POST /api/test/tip`: how firmly something stands. Answers `TipResult`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TipRequest {
    /// What stands there as one thing; empty: every visible object that is not locked.
    pub ids: Vec<String>,
    /// Drawers and arms where they are pulled to.
    pub values: Values,
    /// An extra weight and where it is.
    pub kg: f64,
    pub at: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TipResult {
    pub rev: u64,
    /// With the extra weight.
    pub kg: f64,
    pub centre: [f64; 3],
    /// The outline it stands on, and its height.
    pub base: Vec<[f64; 2]>,
    pub base_z: f64,
    /// mm from under the centre of gravity to the nearest edge of the base; below 0 it falls by itself.
    pub margin: f64,
    /// The way it tips most easily, of length 1.
    pub toward: [f64; 2],
    /// Degrees the ground can lean that way before it tips.
    pub angle: f64,
    /// Newtons at the top, that way, that tip it, and the height of the top above the base.
    pub push: f64,
    pub height: f64,
    /// Motions that can't get where they were asked to be, and what is in their way. They were taken as far as they go.
    #[serde(default)]
    pub stopped: Vec<Contact>,
}

/// `POST /api/test/fall`: lets things go, with gravity, friction and collisions. Answers `FallResult`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FallRequest {
    /// What is let go; empty: every visible object that is not locked. Everything else stays where it is and is run into.
    pub ids: Vec<String>,
    /// They hold together as glued or screwed, and move only by the document's motions. Else each falls by itself.
    pub joined: bool,
    /// Where the motions start.
    pub values: Values,
    /// Starts this many mm higher.
    pub lift: f64,
    /// Starts leaning by these degrees about x, then y, about the middle of what is let go.
    pub lean: [f64; 2],
    /// A shove at the start.
    pub push: Option<Push>,
    /// How long to watch.
    pub seconds: f64,
}

impl Default for FallRequest {
    fn default() -> Self {
        FallRequest { ids: vec![], joined: true, values: Values::new(), lift: 0.0, lean: [0.0, 0.0], push: None, seconds: 3.0 }
    }
}

/// A steady force for the first `seconds`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Push {
    pub newtons: f64,
    /// World direction, any length.
    pub toward: [f64; 3],
    /// World point it acts on, on the nearest object let go; else the top of the middle.
    #[serde(default)]
    pub at: Option<[f64; 3]>,
    #[serde(default = "half")]
    pub seconds: f64,
}

fn half() -> f64 {
    0.5
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FallResult {
    pub rev: u64,
    /// The recording: `GET /api/test/fall/{id}`, `Frames::encode` bytes.
    pub id: String,
    pub seconds: f64,
    /// One per object that was let go, in the recording's order.
    pub bodies: Vec<Fallen>,
    /// As in `TipResult`.
    #[serde(default)]
    pub stopped: Vec<Contact>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fallen {
    /// An object of `Doc::pieces`.
    pub id: String,
    /// mm and degrees between start and end.
    pub moved: f64,
    pub turned: f64,
    /// The hardest hit it took, in m/s, and what it hit.
    pub hit: f64,
    pub hit_with: Option<String>,
    pub ended: Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    /// Where it was let go, give or take a little settling.
    Stayed,
    /// Upright, somewhere else.
    Moved,
    /// On another side.
    Toppled,
    /// Lower than what it stood on.
    Fell,
    /// Still going when the time was up.
    Moving,
}

/// Where each body is over time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frames {
    /// Per second.
    pub rate: f32,
    pub bodies: usize,
    /// `bodies` per frame: what comes in front of the object's own matrix in `State`, as a translation and a rotation quaternion (x, y, z, w).
    pub poses: Vec<[f32; 7]>,
}

impl Frames {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.poses.len() * 28);
        out.extend(self.rate.to_le_bytes());
        out.extend((self.bodies as u32).to_le_bytes());
        out.extend_from_slice(cast_slice(&self.poses));
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Frames> {
        let (rate, rest) = bytes.split_first_chunk::<4>()?;
        let (bodies, rest) = rest.split_first_chunk::<4>()?;
        let bodies = u32::from_le_bytes(*bodies) as usize;
        (bodies > 0 && rest.len() % (bodies * 28) == 0).then(|| Frames { rate: f32::from_le_bytes(*rate), bodies, poses: pod_collect_to_vec(rest) })
    }

    pub fn len(&self) -> usize {
        self.poses.len().checked_div(self.bodies).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
