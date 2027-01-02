//! Edits. The editor and the agent change a document only through these, in batches that apply completely or not at all.

use glam::DVec3;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Axis, Dim, Doc, Env, Error, GroupOp, Mod, Motion, Node, Num, Param, Print, Shape, euler, quat, tidy};

/// A new object. `id` and `name` are made up from the shape when left out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeInit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<[Num; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rot: Option<[Num; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Num>,
    #[serde(default)]
    pub hole: bool,
    #[serde(default, skip_serializing_if = "Print::is_placed")]
    pub print: Print,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub shape: Shape,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mods: Vec<Mod>,
}

impl From<Shape> for NodeInit {
    fn from(shape: Shape) -> Self {
        NodeInit { id: None, name: None, parent: None, pos: None, rot: None, scale: None, hole: false, print: Print::Placed, material: None, weight: None, color: None, shape, mods: vec![] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Min,
    Center,
    Max,
}

// Few at a time and short-lived: a box around every new object would only be in the way.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    Add { node: NodeInit },
    /// Changes the fields in `patch` (JSON merge patch: objects merge, arrays and values replace, null resets). `id` and `parent` can't change here.
    Set { id: String, patch: Value },
    Remove { ids: Vec<String> },
    /// Copies objects with everything inside them, moved by `by`.
    Duplicate {
        ids: Vec<String>,
        #[serde(default)]
        by: [f64; 3],
    },
    /// Moves objects in world directions.
    Move { ids: Vec<String>, by: [f64; 3] },
    /// Turns objects by `deg` about a world `axis` through `about` (default: the centre of them all).
    Rotate {
        ids: Vec<String>,
        axis: Axis,
        deg: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<[f64; 3]>,
    },
    Group {
        ids: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default)]
        mode: GroupOp,
    },
    Ungroup { id: String },
    /// Puts an object into a group (`null`: the top level) before sibling number `index`, where it is in the world now.
    Reparent {
        id: String,
        parent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
    },
    /// Lines objects up with the first one.
    Align { ids: Vec<String>, axis: Axis, to: Align },
    /// Sets objects down on the bed.
    Drop { ids: Vec<String> },
    /// Creates or changes a parameter; `value` null deletes it.
    Param {
        name: String,
        value: Option<Num>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    Dim { dim: Dim },
    RemoveDim { id: String },
    /// Creates a motion, or replaces the one with its id.
    Motion { motion: Motion },
    RemoveMotion { id: String },
    /// Merge patch on the printer.
    Printer { patch: Value },
    Rename { name: String },
}

/// What a batch touched, for highlighting and for the caller to go on with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OpResult {
    /// Objects the batch created or changed, in order.
    pub ids: Vec<String>,
}

/// World bounds of an object in a document, as the kernel measures them.
pub type Bounds<'a> = &'a mut dyn FnMut(&Doc, &str) -> Result<[DVec3; 2], Error>;

/// Applies `ops` in order. On an error `doc` may be half changed: apply to a copy.
pub fn apply(doc: &mut Doc, ops: &[Op], bounds: Bounds<'_>) -> Result<OpResult, Error> {
    let mut touched: Vec<String> = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        let ids = one(doc, op, bounds).map_err(|e| if ops.len() > 1 { Error::Invalid(format!("op {}: {e}", i + 1)) } else { e })?;
        for id in ids {
            if !touched.contains(&id) {
                touched.push(id);
            }
        }
    }
    touched.retain(|id| doc.node(id).is_some());
    Ok(OpResult { ids: touched })
}

/// What `op` does, in words for someone who watches: "Adding Upper screw". `ids` are the objects it touched, `after` is the scene with it and `before` without. `None` when there is nothing to see.
pub fn told(op: &Op, ids: &[String], before: &Doc, after: &Doc) -> Option<String> {
    let names = |ids: &[String]| {
        let name = |id: &String| after.node(id).or_else(|| before.node(id)).map_or_else(|| id.clone(), |n| n.name.clone());
        match ids {
            [] => String::new(),
            [one] => name(one),
            [one, rest @ ..] => format!("{} and {} more", name(one), rest.len()),
        }
    };
    Some(match op {
        Op::Add { node } if node.hole => format!("Marking the hole {}", names(ids)),
        Op::Add { .. } => format!("Adding {}", names(ids)),
        Op::Set { id, patch } => {
            let has = |key: &str| patch.get(key).is_some();
            let what = if has("shape") {
                "Shaping"
            } else if has("mods") {
                "Finishing"
            } else if has("pos") || has("rot") || has("scale") {
                "Placing"
            } else if has("color") || has("material") {
                "Colouring"
            } else if has("hole") || has("hidden") {
                "Changing"
            } else {
                return None;
            };
            format!("{what} {}", names(std::slice::from_ref(id)))
        }
        Op::Remove { ids } => format!("Taking away {}", names(ids)),
        Op::Duplicate { ids, .. } => format!("Copying {}", names(ids)),
        Op::Move { ids, .. } => format!("Moving {}", names(ids)),
        Op::Rotate { ids, .. } => format!("Turning {}", names(ids)),
        Op::Group { ids: members, .. } if members.iter().any(|id| before.node(id).is_some_and(|n| n.hole)) => format!("Cutting the holes into {}", names(ids)),
        Op::Group { .. } => format!("Joining {}", names(ids)),
        Op::Ungroup { id } => format!("Taking {} apart", names(std::slice::from_ref(id))),
        Op::Reparent { id, .. } => format!("Placing {}", names(std::slice::from_ref(id))),
        Op::Align { ids, .. } => format!("Lining up {}", names(ids)),
        Op::Drop { ids } => format!("Setting down {}", names(ids)),
        Op::Motion { motion } => format!("Letting {} move", motion.name),
        Op::Param { .. } | Op::Dim { .. } | Op::RemoveDim { .. } | Op::RemoveMotion { .. } | Op::Printer { .. } | Op::Rename { .. } => return None,
    })
}

fn one(doc: &mut Doc, op: &Op, bounds: Bounds<'_>) -> Result<Vec<String>, Error> {
    let env = Env::new(&doc.params)?;
    match op {
        Op::Add { node } => {
            if let Some(parent) = &node.parent {
                group(doc, parent)?;
            }
            let id = match &node.id {
                Some(id) => {
                    check_id(id)?;
                    if doc.node(id).is_some() {
                        return Err(Error::Invalid(format!("there already is an object `{id}`")));
                    }
                    id.clone()
                }
                None => free_id(doc, node.shape.kind()),
            };
            let mut json = serde_json::to_value(node).expect("a node serialises");
            let map = json.as_object_mut().expect("a node is an object");
            map.insert("id".into(), id.clone().into());
            map.insert("name".into(), node.name.clone().unwrap_or_else(|| title(&id)).into());
            map.entry("color").or_insert_with(|| PALETTE[doc.nodes.len() % PALETTE.len()].into());
            let node: Node = serde_json::from_value(json).map_err(|e| Error::Invalid(e.to_string()))?;
            check_node(&node, &env)?;
            doc.nodes.push(node);
            Ok(vec![id])
        }
        Op::Set { id, patch } => {
            let node = node_mut(doc, id)?;
            let fields = patch.as_object().ok_or_else(|| Error::Invalid("patch must be an object".into()))?;
            if fields.contains_key("id") || fields.contains_key("parent") {
                return Err(Error::Invalid("`id` and `parent` can't be patched; use reparent".into()));
            }
            let mut json = serde_json::to_value(&*node).expect("a node serialises");
            // A different kind of shape has other fields: replace it instead of merging.
            let kind = |v: &Value| v.pointer("/shape/kind").cloned();
            if kind(patch).is_some_and(|k| Some(k) != kind(&json)) {
                json["shape"] = Value::Null;
            }
            merge(&mut json, patch);
            let new: Node = serde_json::from_value(json).map_err(|e| Error::Invalid(format!("{id}: {e}")))?;
            if new.is_group() != node.is_group() {
                return Err(Error::Invalid(format!("{id}: a group can't become another shape, or the reverse")));
            }
            check_node(&new, &env)?;
            *node = new;
            Ok(vec![id.clone()])
        }
        Op::Remove { ids } => {
            for id in ids {
                node_mut(doc, id)?;
            }
            let gone: Vec<String> = ids.iter().flat_map(|id| doc.subtree(id)).collect();
            doc.nodes.retain(|n| !gone.contains(&n.id));
            // A motion with nothing left to move goes too, unless it carries others.
            let mut idle: Vec<String> = Vec::new();
            for m in &mut doc.motions {
                let before = m.ids.len();
                m.ids.retain(|id| !gone.contains(id));
                if m.ids.is_empty() && before > 0 {
                    idle.push(m.id.clone());
                }
            }
            let carries: Vec<String> = doc.motions.iter().filter_map(|m| m.on.clone()).collect();
            doc.motions.retain(|m| !idle.contains(&m.id) || carries.contains(&m.id));
            Ok(vec![])
        }
        Op::Duplicate { ids, by } => {
            let mut made = Vec::new();
            for id in roots(doc, ids)? {
                let mut renamed: Vec<(String, String)> = Vec::new();
                for old in doc.subtree(&id) {
                    let mut copy = doc.node(&old).expect("subtree ids exist").clone();
                    copy.id = free_id(doc, old.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('-'));
                    if old != id {
                        copy.parent = copy.parent.and_then(|p| renamed.iter().find(|(o, _)| *o == p).map(|(_, n)| n.clone()));
                    }
                    renamed.push((old, copy.id.clone()));
                    doc.nodes.push(copy);
                }
                made.push(renamed[0].1.clone());
            }
            translate(doc, &made, DVec3::from(*by), &env)?;
            Ok(made)
        }
        Op::Move { ids, by } => {
            let ids = roots(doc, ids)?;
            translate(doc, &ids, DVec3::from(*by), &env)?;
            Ok(ids)
        }
        Op::Rotate { ids, axis, deg, about } => {
            let ids = roots(doc, ids)?;
            let centre = match about {
                Some(p) => DVec3::from(*p),
                None => {
                    let [lo, hi] = union_bounds(doc, &ids, bounds)?;
                    (lo + hi) / 2.0
                }
            };
            let turn = quat((axis.vec() * *deg).into());
            for id in &ids {
                let outer = parent_matrix(doc, id, &env)?;
                let (_, outer_rot, _) = outer.to_scale_rotation_translation();
                let world = doc.world_matrix(id, &env)?;
                let (_, rot, pos) = world.to_scale_rotation_translation();
                let pos = outer.inverse().transform_point3(centre + turn * (pos - centre));
                let node = node_mut(doc, id)?;
                node.pos = nums(pos.into());
                node.rot = nums(euler(outer_rot.inverse() * turn * rot));
            }
            Ok(ids)
        }
        Op::Group { ids, id, name, mode } => {
            let ids = roots(doc, ids)?;
            if ids.is_empty() {
                return Err(Error::Invalid("nothing to group".into()));
            }
            let parent = doc.node(&ids[0]).and_then(|n| n.parent.clone());
            if ids.iter().any(|i| doc.node(i).is_some_and(|n| n.parent != parent)) {
                return Err(Error::Invalid("objects in different groups can't be grouped together".into()));
            }
            let mut init = NodeInit::from(Shape::Group { op: *mode });
            init.id = id.clone();
            init.name = name.clone();
            init.parent = parent;
            // A group looks like its first solid.
            init.color = ids.iter().filter_map(|i| doc.node(i)).find(|n| !n.hole).map(|n| n.color.clone());
            let made = one(doc, &Op::Add { node: init }, bounds)?;
            // Keep the group where its first member was in the outline.
            let at = doc.nodes.iter().position(|n| n.id == ids[0]).expect("members exist");
            let node = doc.nodes.pop().expect("just added");
            doc.nodes.insert(at, node);
            for id in &ids {
                node_mut(doc, id)?.parent = Some(made[0].clone());
            }
            // What moved together goes on moving, now as the group.
            if let Some(m) = doc.motions.iter_mut().find(|m| ids.iter().all(|id| m.ids.contains(id))) {
                m.ids.retain(|id| !ids.contains(id));
                m.ids.push(made[0].clone());
            }
            Ok(made)
        }
        Op::Ungroup { id } => {
            group(doc, id)?;
            let parent = doc.node(id).and_then(|n| n.parent.clone());
            let kids: Vec<String> = doc.children(Some(id)).map(|n| n.id.clone()).collect();
            for kid in &kids {
                reparent(doc, kid, parent.clone(), &env)?;
            }
            doc.nodes.retain(|n| n.id != *id);
            for m in &mut doc.motions {
                if let Some(at) = m.ids.iter().position(|i| i == id) {
                    m.ids.splice(at..=at, kids.iter().cloned());
                }
            }
            Ok(kids)
        }
        Op::Reparent { id, parent, index } => {
            node_mut(doc, id)?;
            if let Some(p) = parent {
                group(doc, p)?;
                if doc.is_within(p, id) {
                    return Err(Error::Invalid("an object can't go inside itself".into()));
                }
            }
            reparent(doc, id, parent.clone(), &env)?;
            let from = doc.nodes.iter().position(|n| n.id == *id).expect("checked above");
            let node = doc.nodes.remove(from);
            let before = index.and_then(|i| doc.children(parent.as_deref()).nth(i)).map(|n| n.id.clone());
            let to = before.and_then(|b| doc.nodes.iter().position(|n| n.id == b)).unwrap_or(doc.nodes.len());
            doc.nodes.insert(to, node);
            Ok(vec![id.clone()])
        }
        Op::Align { ids, axis, to } => {
            let ids = roots(doc, ids)?;
            let edge = |[lo, hi]: [DVec3; 2]| {
                let a = axis.vec();
                match to {
                    Align::Min => lo.dot(a),
                    Align::Center => (lo + hi).dot(a) / 2.0,
                    Align::Max => hi.dot(a),
                }
            };
            let Some(first) = ids.first() else { return Ok(vec![]) };
            let target = edge(bounds(doc, first)?);
            for id in &ids[1..] {
                let by = axis.vec() * (target - edge(bounds(doc, id)?));
                translate(doc, std::slice::from_ref(id), by, &env)?;
            }
            Ok(ids)
        }
        Op::Drop { ids } => {
            let ids = roots(doc, ids)?;
            for id in &ids {
                let [lo, _] = bounds(doc, id)?;
                translate(doc, std::slice::from_ref(id), DVec3::Z * -lo.z, &env)?;
            }
            Ok(ids)
        }
        Op::Param { name, value, note } => {
            let ok = name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && name.chars().all(|c| c.is_alphanumeric() || c == '_') && name != "pi";
            if !ok {
                return Err(Error::Invalid(format!("`{name}` can't be a parameter name: use letters, digits and _")));
            }
            let at = doc.params.iter().position(|p| p.name == *name);
            match (value, at) {
                (None, Some(at)) => {
                    doc.params.remove(at);
                }
                (None, None) => return Err(Error::Invalid(format!("no parameter `{name}`"))),
                (Some(value), Some(at)) => {
                    doc.params[at].value = value.clone();
                    if let Some(note) = note {
                        doc.params[at].note = note.clone();
                    }
                }
                (Some(value), None) => doc.params.push(Param { name: name.clone(), value: value.clone(), note: note.clone().unwrap_or_default() }),
            }
            // Every dimension must still have a value.
            let env = Env::new(&doc.params)?;
            doc.nodes.iter().try_for_each(|n| check_node(n, &env))?;
            doc.motions.iter().try_for_each(|m| doc.check_motion(m, &env))?;
            Ok(vec![])
        }
        Op::Dim { dim } => {
            env.vec(&dim.a)?;
            env.vec(&dim.b)?;
            match doc.dims.iter_mut().find(|d| d.id == dim.id) {
                Some(old) => *old = dim.clone(),
                None => doc.dims.push(dim.clone()),
            }
            Ok(vec![])
        }
        Op::RemoveDim { id } => {
            let before = doc.dims.len();
            doc.dims.retain(|d| d.id != *id);
            if doc.dims.len() == before { Err(Error::Invalid(format!("no dimension `{id}`"))) } else { Ok(vec![]) }
        }
        Op::Motion { motion } => {
            check_id(&motion.id)?;
            doc.check_motion(motion, &env)?;
            match doc.motions.iter_mut().find(|m| m.id == motion.id) {
                Some(old) => *old = motion.clone(),
                None => doc.motions.push(motion.clone()),
            }
            Ok(motion.ids.clone())
        }
        Op::RemoveMotion { id } => {
            let at = doc.motions.iter().position(|m| m.id == *id).ok_or_else(|| Error::Invalid(format!("no motion `{id}`")))?;
            let gone = doc.motions.remove(at);
            for m in doc.motions.iter_mut().filter(|m| m.on.as_ref() == Some(id)) {
                m.on = gone.on.clone();
            }
            Ok(vec![])
        }
        Op::Printer { patch } => {
            let mut json = serde_json::to_value(&doc.printer).expect("a printer serialises");
            merge(&mut json, patch);
            let p: crate::Printer = serde_json::from_value(json).map_err(|e| Error::Invalid(e.to_string()))?;
            if p.bed.iter().any(|v| *v <= 0.0) || p.nozzle <= 0.0 || p.layer <= 0.0 || p.density <= 0.0 || !(0.0..90.0).contains(&p.overhang) {
                return Err(Error::Invalid("printer sizes must be above 0 and overhang below 90".into()));
            }
            doc.printer = p;
            Ok(vec![])
        }
        Op::Rename { name } => {
            if name.trim().is_empty() {
                return Err(Error::Invalid("the name is empty".into()));
            }
            doc.name = name.trim().to_owned();
            Ok(vec![])
        }
    }
}

const PALETTE: [&str; 8] = ["#ff6a1f", "#4a90d9", "#4cc38a", "#f2b53d", "#a78bfa", "#ef6f8f", "#38bdc9", "#c9ccd1"];

fn title(id: &str) -> String {
    let mut words = id.replace(['-', '_'], " ");
    if let Some(c) = words.get(..1) {
        words = c.to_uppercase() + &words[1..];
    }
    words
}

fn check_id(id: &str) -> Result<(), Error> {
    let ok = !id.is_empty() && id.len() <= 48 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if ok { Ok(()) } else { Err(Error::Invalid(format!("`{id}` can't be an id: use a-z, 0-9, - and _"))) }
}

fn free_id(doc: &Doc, base: &str) -> String {
    let base = if base.is_empty() { "object" } else { base };
    (1..).map(|i| format!("{base}-{i}")).find(|id| doc.node(id).is_none()).expect("ids never run out")
}

fn check_node(node: &Node, env: &Env) -> Result<(), Error> {
    node.matrix(env)?;
    let c = node.color.as_bytes();
    if c.len() != 7 || c[0] != b'#' || !c[1..].iter().all(u8::is_ascii_hexdigit) {
        return Err(Error::Invalid(format!("{}: colour `{}` is not #rrggbb", node.id, node.color)));
    }
    if let Some(m) = &node.material
        && crate::Material::find(m).is_none()
    {
        let known: Vec<&str> = crate::MATERIALS.iter().map(|m| m.id).collect();
        return Err(Error::Invalid(format!("{}: no material `{m}`; there are {}", node.id, known.join(", "))));
    }
    if node.weight.is_some_and(|w| !w.is_finite() || w <= 0.0) {
        return Err(Error::Invalid(format!("{}: the weight is in kg and above 0", node.id)));
    }
    // Every number of the shape must evaluate; the kernel checks what the values mean.
    check_exprs(&serde_json::to_value((&node.shape, &node.mods)).expect("a shape serialises"), env, "").map_err(|e| Error::Invalid(format!("{}: {e}", node.id)))
}

/// Strings in a shape are expressions, except under these keys.
const TEXT_KEYS: [&str; 9] = ["kind", "type", "text", "font", "asset", "op", "axis", "edges", "open"];

fn check_exprs(v: &Value, env: &Env, key: &str) -> Result<(), Error> {
    match v {
        Value::String(s) if !TEXT_KEYS.contains(&key) => env.get(&Num::Expr(s.clone())).map(|_| ()),
        Value::Array(items) => items.iter().try_for_each(|v| check_exprs(v, env, key)),
        Value::Object(map) => map.iter().try_for_each(|(k, v)| check_exprs(v, env, k)),
        _ => Ok(()),
    }
}

impl Node {
    /// The shape and its changes with every expression replaced by its value.
    pub fn resolved(&self, env: &Env) -> Result<(Shape, Vec<Mod>), Error> {
        fn fill(v: &mut Value, env: &Env, key: &str) -> Result<(), Error> {
            match v {
                Value::String(s) if !TEXT_KEYS.contains(&key) => *v = env.get(&Num::Expr(std::mem::take(s)))?.into(),
                Value::Array(items) => items.iter_mut().try_for_each(|v| fill(v, env, key))?,
                Value::Object(map) => map.iter_mut().try_for_each(|(k, v)| fill(v, env, k))?,
                _ => {}
            }
            Ok(())
        }
        let mut json = serde_json::to_value((&self.shape, &self.mods)).expect("a shape serialises");
        fill(&mut json, env, "")?;
        serde_json::from_value(json).map_err(|e| Error::Invalid(e.to_string()))
    }
}

fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Default::default());
    }
    let map = target.as_object_mut().expect("made an object above");
    for (k, v) in patch {
        if v.is_null() {
            map.remove(k);
        } else {
            merge(map.entry(k.clone()).or_insert(Value::Null), v);
        }
    }
}

fn node_mut<'a>(doc: &'a mut Doc, id: &str) -> Result<&'a mut Node, Error> {
    doc.node_mut(id).ok_or_else(|| Error::NoNode(id.to_owned()))
}

fn group(doc: &Doc, id: &str) -> Result<(), Error> {
    match doc.node(id) {
        None => Err(Error::NoNode(id.to_owned())),
        Some(n) if n.is_group() => Ok(()),
        Some(_) => Err(Error::Invalid(format!("`{id}` is not a group"))),
    }
}

/// `ids` without repeats and without objects whose group is also listed.
fn roots(doc: &Doc, ids: &[String]) -> Result<Vec<String>, Error> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        doc.node(id).ok_or_else(|| Error::NoNode(id.clone()))?;
        let covered = ids.iter().any(|other| other != id && doc.is_within(id, other));
        if !covered && !out.contains(id) {
            out.push(id.clone());
        }
    }
    Ok(out)
}

fn nums(v: [f64; 3]) -> [Num; 3] {
    v.map(|v| Num::Val(tidy(v)))
}

fn parent_matrix(doc: &Doc, id: &str, env: &Env) -> Result<glam::DMat4, Error> {
    match doc.node(id).and_then(|n| n.parent.as_deref()) {
        Some(p) => doc.world_matrix(p, env),
        None => Ok(glam::DMat4::IDENTITY),
    }
}

fn translate(doc: &mut Doc, ids: &[String], by: DVec3, env: &Env) -> Result<(), Error> {
    for id in ids {
        let local = parent_matrix(doc, id, env)?.inverse().transform_vector3(by);
        let node = node_mut(doc, id)?;
        for (p, d) in node.pos.iter_mut().zip(local.to_array()) {
            *p = p.plus(tidy(d));
        }
    }
    Ok(())
}

fn reparent(doc: &mut Doc, id: &str, parent: Option<String>, env: &Env) -> Result<(), Error> {
    let old = parent_matrix(doc, id, env)?;
    let new = match &parent {
        Some(p) => doc.world_matrix(p, env)?,
        None => glam::DMat4::IDENTITY,
    };
    let node = doc.node(id).ok_or_else(|| Error::NoNode(id.to_owned()))?;
    let moved = (old != new).then(|| node.matrix(env).map(|m| new.inverse() * old * m)).transpose()?;
    let node = node_mut(doc, id)?;
    node.parent = parent;
    if let Some(m) = moved {
        let (scale, rot, pos) = m.to_scale_rotation_translation();
        node.scale = Num::Val(tidy(scale.x));
        node.rot = nums(euler(rot));
        node.pos = nums(pos.into());
    }
    Ok(())
}

fn union_bounds(doc: &Doc, ids: &[String], bounds: Bounds<'_>) -> Result<[DVec3; 2], Error> {
    let mut all = [DVec3::INFINITY, DVec3::NEG_INFINITY];
    for id in ids {
        let [lo, hi] = bounds(doc, id)?;
        all = [all[0].min(lo), all[1].max(hi)];
    }
    if all[0].is_finite() { Ok(all) } else { Err(Error::Invalid("nothing to measure".into())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(doc: &mut Doc, ops: Value) -> Result<OpResult, Error> {
        let ops: Vec<Op> = serde_json::from_value(ops).unwrap();
        // Stands in for the kernel: every object is a 10 mm cube standing on its position.
        apply(doc, &ops, &mut |doc, id| {
            let p = doc.world_matrix(id, &Env::new(&doc.params)?)?.transform_point3(DVec3::ZERO);
            Ok([p - DVec3::new(5.0, 5.0, 0.0), p + DVec3::new(5.0, 5.0, 10.0)])
        })
    }

    fn cube(id: &str, x: f64) -> Value {
        serde_json::json!({"op": "add", "node": {"id": id, "pos": [x, 0, 0], "shape": {"kind": "box", "size": [10, 10, 10]}}})
    }

    fn world(doc: &Doc, id: &str) -> DVec3 {
        doc.world_matrix(id, &Env::new(&doc.params).unwrap()).unwrap().transform_point3(DVec3::ZERO)
    }

    #[test]
    fn parameters_drive_dimensions_and_cannot_be_broken() {
        let mut doc = Doc::new("t");
        run(&mut doc, serde_json::json!([
            {"op": "param", "name": "wall", "value": 2},
            {"op": "param", "name": "inner", "value": "wall * 10 + sin(90)"},
            {"op": "add", "node": {"id": "a", "shape": {"kind": "box", "size": ["inner + 2*wall", 10, 5]}}},
        ])).unwrap();
        let env = Env::new(&doc.params).unwrap();
        let Shape::Box { size, .. } = &doc.nodes[0].shape else { panic!() };
        assert_eq!(env.vec(size).unwrap(), [25.0, 10.0, 5.0]);
        assert!(run(&mut doc.clone(), serde_json::json!([{"op": "param", "name": "wall", "value": null}])).is_err());
        assert!(run(&mut doc.clone(), serde_json::json!([{"op": "param", "name": "wall", "value": "inner"}])).is_err());
        assert!(run(&mut doc, serde_json::json!([{"op": "set", "id": "a", "patch": {"shape": {"size": ["nope", 1, 1]}}}])).is_err());
    }

    #[test]
    fn patches_merge_and_reject_unknown_fields() {
        let mut doc = Doc::new("t");
        run(&mut doc, serde_json::json!([cube("a", 0.0), {"op": "set", "id": "a", "patch": {"shape": {"r": 3}, "hole": true}}])).unwrap();
        assert!(doc.nodes[0].hole);
        assert!(matches!(&doc.nodes[0].shape, Shape::Box { size, r } if size[0] == Num::Val(10.0) && *r == Num::Val(3.0)));
        assert!(run(&mut doc.clone(), serde_json::json!([{"op": "set", "id": "a", "patch": {"shape": {"radius": 3}}}])).is_err());
        run(&mut doc, serde_json::json!([{"op": "set", "id": "a", "patch": {"shape": {"kind": "sphere", "d": 8}}}])).unwrap();
        assert_eq!(doc.nodes[0].shape, Shape::Sphere { d: Num::Val(8.0) });
    }

    #[test]
    fn rotated_groups_keep_their_members_in_place() {
        let mut doc = Doc::new("t");
        run(&mut doc, serde_json::json!([
            cube("a", 0.0), cube("b", 30.0),
            {"op": "group", "ids": ["a", "b"], "id": "g"},
            {"op": "rotate", "ids": ["g"], "axis": "z", "deg": 90, "about": [0, 0, 0]},
        ])).unwrap();
        assert!(world(&doc, "b").distance(DVec3::new(0.0, 30.0, 0.0)) < 1e-6);
        // A move is in world directions, even inside the turned group.
        run(&mut doc, serde_json::json!([{"op": "move", "ids": ["b"], "by": [5, 0, 0]}])).unwrap();
        assert!(world(&doc, "b").distance(DVec3::new(5.0, 30.0, 0.0)) < 1e-6);
        run(&mut doc, serde_json::json!([{"op": "ungroup", "id": "g"}])).unwrap();
        assert!(world(&doc, "b").distance(DVec3::new(5.0, 30.0, 0.0)) < 1e-6);
        assert_eq!(doc.node("b").unwrap().rot[2], Num::Val(90.0));
        assert!(doc.node("g").is_none());
    }

    #[test]
    fn duplicating_a_group_copies_its_inside() {
        let mut doc = Doc::new("t");
        let made = run(&mut doc, serde_json::json!([
            cube("a", 0.0), cube("b", 30.0),
            {"op": "group", "ids": ["a", "b"], "id": "g"},
            {"op": "duplicate", "ids": ["g", "a"], "by": [0, 50, 0]},
        ])).unwrap();
        let copy = made.ids.last().unwrap();
        assert_eq!(doc.children(Some(copy)).count(), 2);
        assert_eq!(doc.children(Some("g")).count(), 2);
        assert_eq!(doc.nodes.len(), 6);
    }

    #[test]
    fn align_drop_and_reparent() {
        let mut doc = Doc::new("t");
        run(&mut doc, serde_json::json!([
            cube("a", 0.0), cube("b", 30.0),
            {"op": "move", "ids": ["b"], "by": [0, 0, 12]},
            {"op": "align", "ids": ["a", "b"], "axis": "x", "to": "max"},
            {"op": "drop", "ids": ["b"]},
            {"op": "group", "ids": ["a"], "id": "g"},
        ])).unwrap();
        assert!(world(&doc, "b").length() < 1e-9);
        run(&mut doc, serde_json::json!([{"op": "reparent", "id": "b", "parent": "g", "index": 0}])).unwrap();
        assert_eq!(doc.children(Some("g")).map(|n| n.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert!(run(&mut doc, serde_json::json!([{"op": "reparent", "id": "g", "parent": "g"}])).is_err());
    }
}
