//! The fields of shapes, changes and sketch outlines, laid out from a table: each is a key of the thing's JSON.

use leptos::prelude::*;
use serde_json::{Value, json};
use yard_model::Num;

use crate::widgets::{Choice, NumField, Switch, TextField};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Num,
    /// A whole number.
    Count,
    Text,
    /// Shown, not edited.
    Fixed,
    Bool,
    Choice(&'static [(&'static str, &'static str)]),
    /// Which edges (`true`) or faces: a name, or points picked in the view.
    Pick(bool),
}

#[derive(Clone, Copy)]
pub struct Field {
    pub key: &'static str,
    pub index: Option<usize>,
    pub label: &'static str,
    pub unit: &'static str,
    pub kind: Kind,
}

const fn f(key: &'static str, label: &'static str) -> Field {
    Field { key, index: None, label, unit: "mm", kind: Kind::Num }
}

const fn at(key: &'static str, index: usize, label: &'static str) -> Field {
    Field { key, index: Some(index), label, unit: "mm", kind: Kind::Num }
}

const fn of(key: &'static str, label: &'static str, unit: &'static str, kind: Kind) -> Field {
    Field { key, index: None, label, unit, kind }
}

const AXES: &[(&str, &str)] = &[("x", "X"), ("y", "Y"), ("z", "Z")];
const EDGES: &[(&str, &str)] = &[("all", "All edges"), ("vertical", "Vertical edges"), ("top", "Top edges"), ("bottom", "Bottom edges")];
const FACES: &[(&str, &str)] = &[("top", "Top"), ("bottom", "Bottom"), ("left", "Left"), ("right", "Right"), ("front", "Front"), ("back", "Back"), ("none", "Closed")];

pub fn shape_fields(kind: &str) -> Vec<Field> {
    match kind {
        "box" => vec![at("size", 0, "W"), at("size", 1, "D"), at("size", 2, "H"), f("r", "Corner radius")],
        "wedge" => vec![at("size", 0, "W"), at("size", 1, "D"), at("size", 2, "H")],
        "cylinder" => vec![f("d", "Diameter"), f("h", "Height")],
        "cone" => vec![f("d1", "Bottom ⌀"), f("d2", "Top ⌀"), f("h", "Height")],
        "tube" => vec![f("od", "Outer ⌀"), f("id", "Inner ⌀"), f("h", "Height")],
        "sphere" => vec![f("d", "Diameter")],
        "torus" => vec![f("d", "Ring ⌀"), f("t", "Thickness")],
        "prism" => vec![of("sides", "Sides", "", Kind::Count), f("flats", "Across flats"), f("h", "Height")],
        "extrude" => vec![f("h", "Height")],
        "revolve" => vec![of("angle", "Angle", "°", Kind::Num)],
        "sweep" => vec![f("bend", "Bend radius")],
        "loft" => vec![of("ruled", "Straight walls", "", Kind::Bool)],
        "text" => vec![of("text", "Text", "", Kind::Text), f("size", "Letter height"), f("h", "Thickness"), of("font", "Font file", "", Kind::Text)],
        "thread" => vec![f("d", "Diameter"), f("pitch", "Pitch"), f("h", "Length"), f("clearance", "Clearance")],
        "mesh" => vec![of("asset", "File", "", Kind::Fixed), Field { unit: "×", ..at("stretch", 0, "X") }, Field { unit: "×", ..at("stretch", 1, "Y") }, Field { unit: "×", ..at("stretch", 2, "Z") }],
        "step" => vec![of("asset", "File", "", Kind::Fixed)],
        "group" => vec![of("op", "Combine", "", Kind::Choice(&[("union", "Union"), ("intersect", "Intersection"), ("assembly", "Separate parts")]))],
        _ => vec![],
    }
}

pub fn mod_fields(kind: &str) -> Vec<Field> {
    match kind {
        "fillet" => vec![f("r", "Radius"), of("edges", "Edges", "", Kind::Pick(true))],
        "chamfer" => vec![f("d", "Distance"), of("edges", "Edges", "", Kind::Pick(true))],
        "shell" => vec![f("t", "Wall"), of("open", "Open side", "", Kind::Pick(false))],
        "array" => vec![of("count", "Copies", "", Kind::Num), at("step", 0, "X"), at("step", 1, "Y"), at("step", 2, "Z")],
        "polar" => vec![of("count", "Copies", "", Kind::Num), of("axis", "About", "", Kind::Choice(AXES)), of("angle", "Over", "°", Kind::Num)],
        "mirror" => vec![of("axis", "Across", "", Kind::Choice(AXES)), of("only", "Only the image", "", Kind::Bool)],
        "trim" => vec![of("axis", "Along", "", Kind::Choice(AXES)), f("at", "At"), of("above", "Cut what is above", "", Kind::Bool)],
        _ => vec![],
    }
}

/// A new change of each kind, as JSON.
pub fn new_mod(kind: &str) -> Value {
    match kind {
        "fillet" => json!({"type": "fillet", "r": 2, "edges": "vertical"}),
        "chamfer" => json!({"type": "chamfer", "d": 1, "edges": "top"}),
        "shell" => json!({"type": "shell", "t": 2, "open": "top"}),
        "array" => json!({"type": "array", "count": 3, "step": [30, 0, 0]}),
        "polar" => json!({"type": "polar", "count": 6, "axis": "z", "angle": 360}),
        "mirror" => json!({"type": "mirror", "axis": "x"}),
        _ => json!({"type": "trim", "axis": "z", "at": 10, "above": true}),
    }
}

pub const MODS: [(&str, &str); 7] = [("fillet", "Fillet"), ("chamfer", "Chamfer"), ("shell", "Shell"), ("array", "Array"), ("polar", "Polar array"), ("mirror", "Mirror"), ("trim", "Trim")];

pub fn loop_fields(kind: &str) -> Vec<Field> {
    match kind {
        "rect" => vec![at("at", 0, "X"), at("at", 1, "Y"), at("size", 0, "W"), at("size", 1, "H"), f("r", "Corner radius")],
        "circle" => vec![at("at", 0, "X"), at("at", 1, "Y"), f("d", "Diameter")],
        "polygon" => vec![at("at", 0, "X"), at("at", 1, "Y"), of("sides", "Sides", "", Kind::Count), f("flats", "Across flats"), of("rot", "Turned", "°", Kind::Num)],
        "slot" => vec![at("at", 0, "X"), at("at", 1, "Y"), f("len", "Length"), f("d", "Width"), of("rot", "Turned", "°", Kind::Num)],
        // A point of a path.
        _ => vec![f("x", "X"), f("y", "Y"), f("r", "Corner radius")],
    }
}

fn read(json: &Value, field: &Field) -> Value {
    match field.index {
        Some(i) => json[field.key][i].clone(),
        None => json[field.key].clone(),
    }
}

/// The JSON to store for a field's new value: for a list entry, the whole list with that entry changed.
pub fn written(json: &Value, field: &Field, value: Value) -> Value {
    match field.index {
        Some(i) => {
            let mut list = json[field.key].clone();
            list[i] = value;
            list
        }
        None => value,
    }
}

/// Fields for `json`, which changes under them. `on_set` gets the field, its new value and whether more of the same gesture follow.
#[component]
pub fn Fields(fields: Vec<Field>, #[prop(into)] json: Signal<Value>, #[prop(into)] on_set: Callback<(Field, Value, bool)>) -> impl IntoView {
    // Runs of list entries (W D H) share a row; the rest get a row each with the label on the left.
    let mut rows: Vec<Vec<Field>> = Vec::new();
    for field in fields {
        match rows.last_mut() {
            Some(row) if field.index.is_some() && row[0].index.is_some() && row[0].key == field.key => row.push(field),
            _ => rows.push(vec![field]),
        }
    }
    rows.into_iter()
        .map(|row| {
            if row[0].index.is_some() {
                let cells = row.into_iter().map(|field| view! { <NumField label=field.label title=field.label value=Signal::derive(move || json.with(|j| serde_json::from_value::<Num>(read(j, &field)).ok())) unit=field.unit on_commit=move |(n, live): (Num, bool)| on_set.run((field, json!(n), live)) /> }).collect_view();
                return view! { <div class="trio">{cells}</div> }.into_any();
            }
            let field = row[0];
            let text = Signal::derive(move || json.with(|j| read(j, &field).as_str().unwrap_or_default().to_owned()));
            let control = match field.kind {
                Kind::Num | Kind::Count => {
                    let whole = field.kind == Kind::Count;
                    let value = Signal::derive(move || json.with(|j| Some(serde_json::from_value::<Num>(read(j, &field)).unwrap_or(Num::ZERO))));
                    let commit = move |(n, live): (Num, bool)| {
                        let value = match &n {
                            Num::Val(v) if whole => json!(v.round().max(0.0) as u32),
                            _ => json!(n),
                        };
                        on_set.run((field, value, live));
                    };
                    view! { <NumField label="" title=field.label value unit=field.unit whole on_commit=commit /> }.into_any()
                }
                Kind::Text => view! { <TextField title=field.label value=text on_commit=move |t: String| on_set.run((field, json!(t), false)) /> }.into_any(),
                Kind::Fixed => view! { <span class="fixed">{move || text.get()}</span> }.into_any(),
                Kind::Bool => {
                    let on = Signal::derive(move || json.with(|j| read(j, &field).as_bool().unwrap_or(false)));
                    return view! { <Switch label=field.label on on_change=move |v: bool| on_set.run((field, json!(v), false)) /> }.into_any();
                }
                Kind::Choice(options) => {
                    let options: Vec<(String, String)> = options.iter().map(|(v, name)| ((*v).to_owned(), (*name).to_owned())).collect();
                    view! { <Choice title=field.label options value=text on_change=move |v: String| on_set.run((field, json!(v), false)) /> }.into_any()
                }
                Kind::Pick(edges) => {
                    let picked = move || json.with(|j| read(j, &field)["near"].as_array().map(Vec::len));
                    let options = Signal::derive(move || {
                        let mut all: Vec<(String, String)> = if edges { super::fields::EDGES } else { super::fields::FACES }.iter().map(|(v, name)| ((*v).to_owned(), (*name).to_owned())).collect();
                        if let Some(n) = picked() {
                            all.insert(0, ("near".into(), format!("Picked: {n}")));
                        }
                        all
                    });
                    let value = Signal::derive(move || if picked().is_some() { "near".to_owned() } else { text.get() });
                    let change = move |v: String| {
                        if v != "near" {
                            on_set.run((field, json!(v), false));
                        }
                    };
                    view! { <Choice title=field.label options value on_change=change /> }.into_any()
                }
            };
            view! {
                <div class="row">
                    <span class="row-l">{field.label}</span>
                    {control}
                </div>
            }
            .into_any()
        })
        .collect_view()
}
