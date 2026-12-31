//! Size handles change an object's real dimensions: which field a face stands for, what the drag makes of it,
//! and how far the object must move so its opposite side stays where it is.

use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use yard_model::{Node, Num, Op, tidy};

#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    /// Grows in proportion to the shape.
    Times,
    /// Grows by as many millimetres as the shape does.
    Plus,
}

#[derive(Clone, Debug)]
struct Change {
    /// Field of the shape, and the index when it is a list; `None` is the object's `scale`.
    field: Option<(&'static str, Option<usize>)>,
    start: f64,
    how: How,
}

/// What dragging one face of an object's bounds does.
#[derive(Clone, Debug)]
pub struct Plan {
    id: String,
    pub label: &'static str,
    pub unit: &'static str,
    axis: usize,
    changes: Vec<Change>,
    shape: Value,
    /// Bounds of the mesh in the object's space.
    pub lo: Vec3,
    pub hi: Vec3,
    /// The point that stays put, per axis.
    fixed: Vec3,
    /// Axes that grow together with the dragged one.
    coupled: [bool; 3],
    /// For shapes sized by a factor (a mesh's stretch, a scale): millimetres in the world per unit of the object's space, so the readout shows the size itself.
    measured: Option<f64>,
}

/// A field of the shape, the index when it is a list, and how it grows.
type Target = (&'static str, Option<usize>, How);

const XY: [bool; 3] = [true, true, false];
const ALL: [bool; 3] = [true; 3];

fn only(axis: usize) -> [bool; 3] {
    std::array::from_fn(|i| i == axis)
}

impl Plan {
    /// `Err` says why this face can't be dragged.
    pub fn new(node: &Node, scale: f64, world: f64, axis: usize, max: bool, lo: Vec3, hi: Vec3) -> Result<Plan, String> {
        use How::{Plus, Times};
        let shape = serde_json::to_value(&node.shape).expect("a shape serialises");
        let flat = axis < 2;
        let z = only(2);
        let (label, coupled, fields): (&'static str, [bool; 3], Vec<Target>) = match node.shape.kind() {
            "box" | "wedge" => (["Width", "Depth", "Height"][axis], only(axis), vec![("size", Some(axis), Times)]),
            "mesh" => (["Width", "Depth", "Height"][axis], only(axis), vec![("stretch", Some(axis), Times)]),
            "cylinder" | "thread" if flat => ("Diameter", XY, vec![("d", None, Times)]),
            "cone" if flat => ("Diameter", XY, vec![("d1", None, Times), ("d2", None, Times)]),
            "tube" if flat => ("Outer ⌀", XY, vec![("od", None, Times), ("id", None, Plus)]),
            "prism" if flat => ("Across flats", XY, vec![("flats", None, Times)]),
            "text" if flat => ("Letter size", XY, vec![("size", None, Times)]),
            "torus" if flat => ("Ring ⌀", XY, vec![("d", None, Plus)]),
            "torus" => ("Thickness", z, vec![("t", None, Times)]),
            "sphere" => ("Diameter", ALL, vec![("d", None, Times)]),
            "extrude" if flat => return Err("The sketch sets this size: double-click the object to edit it".into()),
            "cylinder" | "thread" | "cone" | "tube" | "prism" | "text" | "extrude" => ("Height", z, vec![("h", None, Times)]),
            _ => (["Width", "Depth", "Height"][axis], ALL, vec![]),
        };
        let mut changes = Vec::new();
        for (key, index, how) in fields {
            let value = index.map_or(&shape[key], |i| &shape[key][i]);
            match value.as_f64() {
                Some(start) => changes.push(Change { field: Some((key, index)), start, how }),
                None => return Err(format!("{label} is set by `{}`: change the formula or its parameter", value.as_str().unwrap_or("a formula"))),
            }
        }
        if changes.is_empty() {
            match &node.scale {
                Num::Val(_) => changes.push(Change { field: None, start: scale, how: Times }),
                Num::Expr(e) => return Err(format!("Scale is set by `{e}`: change the formula or its parameter")),
            }
        }
        // The readout shows the first dimension that is not zero (a cone may have a point at either end).
        changes.sort_by_key(|c| c.start == 0.0);
        if changes[0].start <= 0.0 || hi[axis] - lo[axis] <= 1e-6 {
            return Err(format!("{label} is 0: set it in the inspector"));
        }
        // A round shape's mesh falls a little short of its true size: where the mesh is as wide as the dimension says, the true sides are used.
        let (start, extent) = (changes[0].start as f32, hi[axis] - lo[axis]);
        let by_factor = matches!(changes[0].field, None | Some(("stretch", _)));
        let true_half = (flat && !by_factor && (extent - start).abs() < start * 0.02).then_some(start / 2.0);
        let fixed = Vec3::from(std::array::from_fn::<f32, 3, _>(|j| {
            let at = if j == axis {
                match true_half {
                    Some(half) => if max { -half } else { half },
                    None => if max { lo[j] } else { hi[j] },
                }
            } else if j == 2 {
                lo[j]
            } else {
                (lo[j] + hi[j]) / 2.0
            };
            (at * 100.0).round() / 100.0
        }));
        let measured = by_factor.then_some(world);
        Ok(Plan { id: node.id.clone(), label, unit: "mm", axis, changes, shape, lo, hi, fixed, coupled, measured })
    }

    fn extent(&self) -> f64 {
        (self.hi[self.axis] - self.lo[self.axis]) as f64
    }

    /// Keeps the drag (`by` mm in the object's space) from making any dimension vanish.
    pub fn limit(&self, by: f64) -> f64 {
        let mut least = 0.05 - self.extent();
        for c in self.changes.iter().filter(|c| c.how == How::Plus) {
            least = least.max(-c.start);
        }
        by.max(least)
    }

    fn factor(&self, by: f64) -> f64 {
        (self.extent() + by) / self.extent()
    }

    fn grown(&self, c: &Change, by: f64) -> f64 {
        tidy(match c.how {
            How::Times => c.start * self.factor(by),
            How::Plus => c.start + by,
        })
    }

    /// The dimension the readout shows after growing by `by`.
    pub fn value(&self, by: f64) -> f64 {
        match self.measured {
            Some(world) => tidy(((self.extent() + by) * world * 1000.0).round() / 1000.0),
            None => self.grown(&self.changes[0], by),
        }
    }

    /// The growth that makes the shown dimension `value`.
    pub fn by_for(&self, value: f64) -> f64 {
        let c = &self.changes[0];
        if let Some(world) = self.measured {
            return value / world - self.extent();
        }
        match c.how {
            How::Times => self.extent() * (value / c.start - 1.0),
            How::Plus => value - c.start,
        }
    }

    fn scale(&self, by: f64) -> Vec3 {
        let k = self.factor(by) as f32;
        Vec3::from(self.coupled.map(|on| if on { k } else { 1.0 }))
    }

    fn shift(&self, by: f64) -> Vec3 {
        self.fixed * (Vec3::ONE - self.scale(by))
    }

    /// The object's own space as it looks grown by `by`: multiply the object's matrix with it for a preview.
    pub fn local(&self, by: f64) -> Mat4 {
        Mat4::from_translation(self.shift(by)) * Mat4::from_scale(self.scale(by))
    }

    /// Edits that take the object from a growth of `from` to `by`. `matrix` is the object's world matrix.
    pub fn ops(&self, matrix: Mat4, by: f64, from: f64) -> Vec<Op> {
        let mut shape = serde_json::Map::new();
        let mut patch = serde_json::Map::new();
        for c in &self.changes {
            let value = self.grown(c, by);
            match c.field {
                None => {
                    patch.insert("scale".into(), json!(value));
                }
                Some((key, None)) => {
                    shape.insert(key.into(), json!(value));
                }
                Some((key, Some(i))) => {
                    let mut list = self.shape[key].clone();
                    list[i] = json!(value);
                    shape.insert(key.into(), list);
                }
            }
        }
        if !shape.is_empty() {
            patch.insert("shape".into(), Value::Object(shape));
        }
        let mut ops = vec![Op::Set { id: self.id.clone(), patch: Value::Object(patch) }];
        let moved = matrix.transform_vector3(self.shift(by) - self.shift(from));
        if moved.length() > 1e-6 {
            ops.push(Op::Move { ids: vec![self.id.clone()], by: moved.to_array().map(|v| tidy(v as f64)) });
        }
        ops
    }
}
