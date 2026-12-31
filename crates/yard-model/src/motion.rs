//! How parts of an assembly move. The document keeps them as they were modelled; a pose is only looked at, never saved.

use std::collections::BTreeMap;

use glam::{DMat4, DVec3};
use serde::{Deserialize, Serialize};

use crate::{Doc, Env, Error, GroupOp, Node, Num, Shape};

/// How far each motion is from where things were modelled, by its id: mm or degrees. One that is not listed is at 0.
pub type Values = BTreeMap<String, f64>;

/// Objects that slide or turn together. Axis and point are in the world, with everything as it was modelled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub id: String,
    pub name: String,
    /// What moves. Each object belongs to one motion; none is right for one that only carries others.
    #[serde(default)]
    pub ids: Vec<String>,
    pub kind: MotionKind,
    /// The way it slides, or the axis it turns about by the right-hand rule. Any length.
    pub axis: [f64; 3],
    /// A point on the axis of a turn.
    #[serde(default)]
    pub at: [f64; 3],
    /// The ends of its travel in mm or degrees. 0 is as modelled and lies between them.
    pub from: Num,
    pub to: Num,
    /// The motion that carries this one along: the arm on a mast that goes up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// Stays where it is put, by a knob or a tight fit; else gravity and pushes move it in the fall test.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub held: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionKind {
    Slide,
    Turn,
}

impl Motion {
    /// The axis with length 1.
    pub fn direction(&self) -> DVec3 {
        DVec3::from(self.axis).normalize_or_zero()
    }

    /// What this motion alone does at `value`.
    pub fn matrix(&self, value: f64) -> DMat4 {
        match self.kind {
            MotionKind::Slide => DMat4::from_translation(self.direction() * value),
            MotionKind::Turn => {
                let at = DVec3::from(self.at);
                DMat4::from_translation(at) * DMat4::from_axis_angle(self.direction(), value.to_radians()) * DMat4::from_translation(-at)
            }
        }
    }

    pub fn range(&self, env: &Env) -> Result<[f64; 2], Error> {
        Ok([env.get(&self.from)?, env.get(&self.to)?])
    }
}

impl Node {
    /// A group that only holds its parts together: taking it apart changes nothing.
    fn is_loose(&self, doc: &Doc) -> bool {
        matches!(self.shape, Shape::Group { op: GroupOp::Assembly }) && self.mods.is_empty() && !doc.children(Some(&self.id)).any(|n| n.hole)
    }
}

impl Doc {
    pub fn motion(&self, id: &str) -> Option<&Motion> {
        self.motions.iter().find(|m| m.id == id)
    }

    /// The motion that moves an object, by itself or with the group it is in.
    pub fn motion_of(&self, id: &str) -> Option<&Motion> {
        self.motions.iter().find(|m| m.ids.iter().any(|own| self.is_within(id, own)))
    }

    /// Whether `motion` is `carrier` or carried by it.
    pub fn is_carried(&self, motion: &str, carrier: &str) -> bool {
        let mut at = Some(motion);
        // As many steps as there are motions: a circle ends too.
        for _ in 0..=self.motions.len() {
            match at {
                Some(id) if id == carrier => return true,
                Some(id) => at = self.motion(id).and_then(|m| m.on.as_deref()),
                None => return false,
            }
        }
        false
    }

    /// Where a motion and those that carry it take things, in front of their own place in the world.
    pub fn carry(&self, motion: &str, values: &Values) -> DMat4 {
        let mut all = DMat4::IDENTITY;
        let mut at = self.motion(motion);
        for _ in 0..self.motions.len() {
            let Some(m) = at else { break };
            all = m.matrix(values.get(&m.id).copied().unwrap_or(0.0)) * all;
            at = m.on.as_deref().and_then(|id| self.motion(id));
        }
        all
    }

    /// The objects that together show the scene with everything that moves apart from the rest. Groups that hold something moving are opened, and those `open` asks for.
    pub fn pieces(&self, open: impl Fn(&Node) -> bool) -> Vec<&Node> {
        let mut out: Vec<&Node> = Vec::new();
        let mut todo: Vec<&Node> = self.children(None).filter(|n| !n.hidden).collect();
        todo.reverse();
        while let Some(node) = todo.pop() {
            let moves = |id: &String| *id != node.id && self.is_within(id, &node.id);
            if node.is_loose(self) && (open(node) || self.motions.iter().any(|m| m.ids.iter().any(moves))) {
                let at = todo.len();
                todo.extend(self.children(Some(&node.id)).filter(|n| !n.hidden));
                todo[at..].reverse();
            } else {
                out.push(node);
            }
        }
        out
    }

    /// Checks a motion that is about to be added to the document or to replace the one with its id.
    pub(crate) fn check_motion(&self, m: &Motion, env: &Env) -> Result<(), Error> {
        let fail = |why: String| Err(Error::Invalid(format!("{}: {why}", m.id)));
        if m.direction() == DVec3::ZERO || !m.at.iter().all(|v| v.is_finite()) {
            return fail("the axis is a direction like [0,-1,0]".into());
        }
        let [from, to] = m.range(env)?;
        if from > 0.0 || to < 0.0 || from >= to {
            return fail(format!("it can't go from {from} to {to}: 0 is where things stand as modelled and must lie between"));
        }
        for (i, id) in m.ids.iter().enumerate() {
            let node = self.node(id).ok_or_else(|| Error::NoNode(id.clone()))?;
            let mut parent = node.parent.as_deref().and_then(|p| self.node(p));
            while let Some(p) = parent {
                if !p.is_loose(self) {
                    return fail(format!("{} is joined with the rest of {}: only parts of an assembly move by themselves", node.name, p.name));
                }
                parent = p.parent.as_deref().and_then(|p| self.node(p));
            }
            let meets = |other: &String| self.is_within(id, other) || self.is_within(other, id);
            if m.ids[..i].iter().any(meets) {
                return fail(format!("{} is listed twice", node.name));
            }
            if let Some(other) = self.motions.iter().find(|o| o.id != m.id && o.ids.iter().any(meets)) {
                return fail(format!("{} already moves with {}; put one motion `on` the other instead", node.name, other.name));
            }
        }
        if let Some(on) = &m.on {
            if self.motion(on).is_none() {
                return fail(format!("no motion `{on}` to be carried by"));
            }
            if self.is_carried(on, &m.id) {
                return fail("a motion can't carry itself".into());
            }
        }
        Ok(())
    }
}

/// `POST /api/simulate`: what every motion runs into, with the others at `values`. Answers `Simulation`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SimulateRequest {
    pub values: Values,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Simulation {
    /// `State::rev` it was worked out for.
    pub rev: u64,
    /// One per motion, in the document's order.
    pub runs: Vec<Run>,
    /// What overlaps with everything at `values`.
    pub overlaps: Vec<Contact>,
    /// Pairs that already overlap as modelled, like an arm sunk into its joint. They are taken for joined and not followed, so a real collision between them goes unseen.
    pub joined: Vec<[String; 2]>,
}

/// One motion taken from 0 to both ends.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub motion: String,
    /// The travel asked for.
    pub from: f64,
    pub to: f64,
    /// How far it gets each way before the first thing stops it.
    pub free: [f64; 2],
    /// What it hits, each thing once per way, nearest first.
    pub hits: Vec<Contact>,
    /// What it passes closely without touching, closest first.
    pub near: Vec<Contact>,
    /// Why it could not be tried.
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Contact {
    /// The object that moves.
    pub part: String,
    pub with: String,
    /// The motion's value there.
    pub value: f64,
    /// mm between the two; 0 when they touch.
    pub gap: f64,
    /// Where they touch, in the world.
    pub at: Option<[f64; 3]>,
}
