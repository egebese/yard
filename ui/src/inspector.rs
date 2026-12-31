//! The inspector: exact values of the selected object, its list of changes, and tools for several objects at once.

use leptos::prelude::*;
use serde_json::{Value, json};
use yard_model::{Align, Axis, GroupOp, MATERIALS, Material, Num, Op, Print};

use crate::{
    actions, engine,
    fields::{Field, Fields, Kind, MODS, mod_fields, new_mod, shape_fields, written},
    icons,
    outline::kind_icon,
    store::{Store, fmt, store},
    widgets::{Choice, Item, Key, Menu, Segmented, TextField, icon},
};

const SWATCHES: [&str; 8] = ["#ff6a1f", "#4a90d9", "#4cc38a", "#f2b53d", "#a78bfa", "#ef6f8f", "#38bdc9", "#c9ccd1"];

fn title(kind: &str) -> &'static str {
    match kind {
        "box" => "Box",
        "cylinder" => "Cylinder",
        "cone" => "Cone",
        "tube" => "Tube",
        "sphere" => "Sphere",
        "torus" => "Torus",
        "prism" => "Prism",
        "wedge" => "Wedge",
        "extrude" => "Extrusion",
        "revolve" => "Revolution",
        "sweep" => "Sweep",
        "loft" => "Loft",
        "text" => "Text",
        "thread" => "Thread",
        "mesh" => "Imported mesh",
        "step" => "Imported CAD body",
        _ => "Group",
    }
}

/// Sends a change of one field: as part of a gesture while it is scrubbed, as a step of its own otherwise.
fn send(s: Store, id: &str, what: &str, patch: Value, live: bool) {
    let label = format!("Change {what} of {}", s.names(&[id.to_owned()]));
    let ops = vec![Op::Set { id: id.to_owned(), patch }];
    if live { s.live(&format!("field {id} {what}"), label, ops) } else { s.ops(label, ops) }
}

#[component]
pub fn Inspector() -> impl IntoView {
    let s = store();
    // What decides the inspector's layout: who is selected and what kind of shape it is.
    let subject = Memo::new(move |_| {
        let ids = s.sel.get();
        let kind = match &ids[..] {
            [id] => s.watch(|st| st.doc.node(id).map(|n| n.shape.kind())).flatten(),
            _ => None,
        };
        (ids, kind)
    });
    view! {
        <div class="inspector">
            {move || match subject.get() {
                (ids, _) if ids.is_empty() => view! { <Nothing /> }.into_any(),
                (ids, Some(kind)) => view! { <One id=ids[0].clone() kind /> }.into_any(),
                (ids, None) if ids.len() > 1 => view! { <Several /> }.into_any(),
                _ => ().into_any(),
            }}
        </div>
    }
}

#[component]
fn Nothing() -> impl IntoView {
    let s = store();
    let bed = move || s.watch(|st| st.doc.printer.bed.map(fmt).join(" × ")).unwrap_or_default();
    view! {
        <div class="blank">
            <span class="blank-ic">{icon(icons::MOUSE_POINTER_2)}</span>
            <strong>"Nothing selected"</strong>
            <p>"Click an object to see and type its exact position and size. Shift-click adds to the selection."</p>
            <dl class="facts">
                <dt>"Objects"</dt>
                <dd>{move || s.watch(|st| st.doc.nodes.len()).unwrap_or(0)}</dd>
                <dt>"Bed"</dt>
                <dd>{bed}" mm"</dd>
            </dl>
        </div>
    }
}

/// Size and volume of objects, from the server's measurements.
fn measurements(s: Store, ids: Vec<String>) -> impl IntoView {
    let stats = move || {
        s.watch(|st| {
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            let (mut volume, mut triangles, mut exact) = (0.0, 0, true);
            for ev in ids.iter().filter_map(|id| st.eval.get(id)).filter(|ev| ev.mesh.is_some()) {
                for i in 0..3 {
                    lo[i] = lo[i].min(ev.min[i]);
                    hi[i] = hi[i].max(ev.max[i]);
                }
                volume += ev.volume;
                triangles += ev.triangles;
                exact &= ev.exact;
            }
            lo[0].is_finite().then(|| (std::array::from_fn::<f64, 3, _>(|i| hi[i] - lo[i]), volume, triangles, exact))
        })
        .flatten()
    };
    view! {
        <section class="group">
            <h3>"Measured"</h3>
            {move || match stats() {
                Some((size, volume, triangles, exact)) => view! {
                    <dl class="facts">
                        <dt>"Size"</dt>
                        <dd>{size.map(|v| fmt((v * 100.0).round() / 100.0)).join(" × ")}" mm"</dd>
                        <dt>"Volume"</dt>
                        <dd>{fmt((volume / 10.0).round() / 100.0)}" cm³"</dd>
                        <dt>"Geometry"</dt>
                        <dd>{if exact { "CAD body".to_owned() } else { format!("Mesh, {triangles} triangles") }}</dd>
                    </dl>
                }
                .into_any(),
                None => view! { <p class="pane-note">"No shape to measure."</p> }.into_any(),
            }}
        </section>
    }
}

#[component]
fn One(id: String, kind: &'static str) -> impl IntoView {
    let s = store();
    let id = StoredValue::new(id);
    let node = move || s.node(&id.get_value());
    // The object's fields as JSON: the tables of fields read and write by key.
    let json = Signal::derive(move || node().and_then(|n| serde_json::to_value(n).ok()).unwrap_or_default());
    let shape = Signal::derive(move || json.with(|j| j["shape"].clone()));
    let error = move || s.eval(&id.get_value()).and_then(|ev| ev.error);
    let place = vec![
        Field { key: "pos", index: Some(0), label: "X", unit: "mm", kind: Kind::Num },
        Field { key: "pos", index: Some(1), label: "Y", unit: "mm", kind: Kind::Num },
        Field { key: "pos", index: Some(2), label: "Z", unit: "mm", kind: Kind::Num },
    ];
    let turn = place.iter().map(|f| Field { key: "rot", unit: "°", ..*f }).collect::<Vec<_>>();
    let set_node = move |(field, value, live): (Field, Value, bool)| {
        let what = match field.key {
            "pos" => "position",
            "rot" => "rotation",
            other => other,
        };
        send(s, &id.get_value(), what, json!({ field.key: written(&json.get_untracked(), &field, value) }), live);
    };
    let set_shape = move |(field, value, live): (Field, Value, bool)| {
        send(s, &id.get_value(), &field.label.to_lowercase(), json!({ "shape": { field.key: written(&shape.get_untracked(), &field, value) } }), live);
    };
    let flag = move |key: &'static str| Signal::derive(move || json.with(|j| j[key].as_bool().unwrap_or(false)));
    let toggle = move |key: &'static str, label: &'static str| actions::toggle(&[id.get_value()], key, label);
    let color = Signal::derive(move || node().map(|n| n.color).unwrap_or_default());
    let paint = move |hex: String, live: bool| send(s, &id.get_value(), "colour", json!({ "color": hex }), live);
    let sketched = matches!(kind, "extrude" | "revolve");
    view! {
        <header class="who">
            <span class="who-ic" style:color=move || color.get()>{icon(kind_icon(kind))}</span>
            <TextField title="Name" class="who-name" value=Signal::derive(move || node().map(|n| n.name).unwrap_or_default()) on_commit=move |name: String| {
                if !name.trim().is_empty() {
                    s.patch(&id.get_value(), "Rename", json!({ "name": name.trim() }));
                }
            } />
            <Key icon=icons::CIRCLE_DASHED label=Signal::derive(move || if flag("hole").get() { "A hole: cuts the group it is in".to_owned() } else { "Make a hole".to_owned() }) shortcut="H" on=flag("hole") on_click=move |_| toggle("hole", "Toggle hole on") />
            <Key icon=icons::EYE_OFF label="Hide" on=flag("hidden") on_click=move |_| toggle("hidden", "Show or hide") />
            <Key icon=icons::LOCK label="Lock" on=flag("locked") on_click=move |_| toggle("locked", "Lock or unlock") />
        </header>
        {move || error().map(|e| view! { <p class="problem" role="alert">{icon(icons::TRIANGLE_ALERT)}<span>{e}</span></p> })}
        <section class="group">
            <h3>"Colour"</h3>
            <div class="swatches">
                {SWATCHES
                    .into_iter()
                    .map(|hex| view! { <button type="button" class="swatch" style:background=hex aria-label=format!("Colour {hex}") aria-pressed=move || (color.get() == hex).to_string() on:click=move |_| paint(hex.to_owned(), false)></button> })
                    .collect_view()}
                <label class="swatch any" data-tip="Any colour">
                    <input type="color" aria-label="Any colour" prop:value=move || color.get() on:input=move |ev| paint(event_target_value(&ev), true) />
                </label>
            </div>
        </section>
        <section class="group">
            <h3>"Position"</h3>
            <Fields fields=place json on_set=set_node />
            <h3>"Rotation"</h3>
            <Fields fields=turn json on_set=set_node />
            <Fields fields=vec![Field { key: "scale", index: None, label: "Scale", unit: "×", kind: Kind::Num }] json on_set=set_node />
            <div class="acts">
                <button type="button" class="btn small" data-tip="Set down on the bed" data-key="B" on:click=move |_| actions::drop_to_bed()>{icon(icons::ARROW_DOWN_TO_LINE)}"Drop to bed"</button>
                <button type="button" class="btn small" data-tip="Duplicate" data-key="⌘D" on:click=move |_| actions::duplicate()>{icon(icons::COPY_PLUS)}"Duplicate"</button>
            </div>
        </section>
        <section class="group">
            <h3>{title(kind)}</h3>
            <Fields fields=shape_fields(kind) json=shape on_set=set_shape />
            {sketched.then(|| view! {
                <div class="acts">
                    <button type="button" class="btn small" on:click=move |_| { engine::with(|e| e.sketch_begin(Some(id.get_value()))); }>{icon(icons::PENCIL_RULER)}"Edit sketch"</button>
                </div>
            })}
            {(kind == "group").then(|| view! {
                <div class="acts">
                    <button type="button" class="btn small" on:click=move |_| {
                        s.scope.update(|scope| scope.push(id.get_value()));
                        s.select(vec![]);
                    }>{icon(icons::SQUARE_DASHED_MOUSE_POINTER)}"Work inside"</button>
                    <button type="button" class="btn small" data-key="⌘⇧G" data-tip="Ungroup" on:click=move |_| actions::ungroup()>{icon(icons::UNGROUP)}"Ungroup"</button>
                </div>
            })}
            {matches!(kind, "sweep" | "loft").then(|| view! { <p class="pane-note">"Its path and sections are edited by the agent, or in the project file."</p> })}
        </section>
        <Mods id=id.get_value() />
        <Matter id=id.get_value() />
        <Printing />
        {measurements(s, vec![id.get_value()])}
    }
}

/// What the object is made of and what it weighs, for the tests in Simulate.
#[component]
fn Matter(id: String) -> impl IntoView {
    let s = store();
    let id = StoredValue::new(id);
    let own = Memo::new(move |_| s.watch(|st| st.doc.node(&id.get_value()).map(|n| (n.material.clone().unwrap_or_default(), n.weight))).flatten().unwrap_or_default());
    // What it is made of without a material of its own, and where that comes from.
    let inherited = Memo::new(move |_| {
        s.watch(|st| {
            let parent = st.doc.node(&id.get_value()).and_then(|n| n.parent.as_deref());
            let material = st.doc.material_of(parent.unwrap_or_default()).name;
            let mut at = parent.and_then(|p| st.doc.node(p));
            while let Some(group) = at {
                if group.material.as_deref().and_then(Material::find).is_some() {
                    return format!("{material}, as {}", group.name);
                }
                at = group.parent.as_deref().and_then(|p| st.doc.node(p));
            }
            format!("{material}, as printed")
        })
        .unwrap_or_default()
    });
    let options = Signal::derive(move || {
        let mut all = vec![(String::new(), inherited.get())];
        all.extend(MATERIALS.iter().map(|m| (m.id.to_owned(), m.name.to_owned())));
        all
    });
    // What it weighs by its volume, when no weight is given.
    let worked = move || s.watch(|st| st.eval.get(&id.get_value()).map(|ev| fmt((ev.volume / 1e3 * st.doc.material_of(&id.get_value()).density).round() / 1e3))).flatten();
    let weigh = move |ev: leptos::ev::Event| {
        let field = event_target::<web_sys::HtmlInputElement>(&ev);
        let text = field.value();
        let weight = match text.trim().replace(',', ".").parse::<f64>() {
            Ok(kg) if kg > 0.0 => json!(kg),
            _ if text.trim().is_empty() => Value::Null,
            // Not a weight: the field goes back to what it was.
            _ => return field.set_value(&own.with_untracked(|own| own.1.map(fmt).unwrap_or_default())),
        };
        send(s, &id.get_value(), "weight", json!({ "weight": weight }), false);
    };
    view! {
        <section class="group">
            <h3>"Material"</h3>
            <div class="row">
                <span class="row-l">"Made of"</span>
                <Choice title="Material" options value=Signal::derive(move || own.get().0) on_change=move |to: String| send(s, &id.get_value(), "material", json!({ "material": if to.is_empty() { Value::Null } else { json!(to) } }), false) />
            </div>
            <div class="row">
                <span class="row-l">"Weight"</span>
                <label class="num">
                    <span class="num-l"></span>
                    <input
                        type="text"
                        inputmode="decimal"
                        spellcheck="false"
                        autocomplete="off"
                        aria-label="Weight"
                        placeholder=worked
                        prop:value=move || own.get().1.map(fmt).unwrap_or_default()
                        on:change=weigh
                        on:keydown=move |ev| {
                            if ev.key() == "Enter" {
                                let _ = event_target::<web_sys::HtmlElement>(&ev).blur();
                            }
                        }
                    />
                    <span class="num-u">"kg"</span>
                </label>
            </div>
        </section>
    }
}

/// "On its own" in the choice, whatever the turn.
const OWN: Print = Print::Apart([0.0; 3]);

const TURN: [Field; 3] = [
    Field { key: "apart", index: Some(0), label: "X", unit: "°", kind: Kind::Num },
    Field { key: "apart", index: Some(1), label: "Y", unit: "°", kind: Kind::Num },
    Field { key: "apart", index: Some(2), label: "Z", unit: "°", kind: Kind::Num },
];

/// Which of the three ways of printing `print` is.
fn way(print: Print) -> Print {
    if let Print::Apart(_) = print { OWN } else { print }
}

/// How the selected top-level objects are printed: one choice for all of them, and the turn of one that is printed on its own.
#[component]
fn Printing() -> impl IntoView {
    let s = store();
    // Objects inside a group print with it: only those at the top level have a say.
    let prints = Memo::new(move |_| {
        let ids = s.sel.get();
        s.watch(|st| ids.iter().filter_map(|id| st.doc.node(id)).filter(|n| n.parent.is_none()).map(|n| (n.id.clone(), n.print)).collect::<Vec<_>>()).unwrap_or_default()
    });
    // The way they share; none when they differ.
    let how = Memo::new(move |_| {
        prints.with(|p| {
            let first = way(p.first()?.1);
            p.iter().all(|(_, print)| way(*print) == first).then_some(first)
        })
    });
    let choose = move |to: Option<Print>| {
        let Some(to) = to else { return };
        // Those already printed this way stay as they are, so the ones on their own keep their turn.
        let ids: Vec<String> = prints.with_untracked(|p| p.iter().filter(|(_, now)| way(*now) != to).map(|(id, _)| id.clone()).collect());
        let label = match to {
            Print::Placed => format!("Print {} in place", s.names(&ids)),
            Print::Apart(_) => format!("Print {} on {} own", s.names(&ids), if ids.len() == 1 { "its" } else { "their" }),
            Print::Never => format!("Do not print {}", s.names(&ids)),
        };
        let print = if to.is_placed() { Value::Null } else { json!(to) };
        s.ops(label, ids.into_iter().map(|id| Op::Set { id, patch: json!({ "print": print }) }).collect());
    };
    let turn = Signal::derive(move || {
        prints.with(|p| match &p[..] {
            [(_, Print::Apart(turn))] => json!({ "apart": turn }),
            _ => Value::Null,
        })
    });
    let set_turn = move |(field, value, live): (Field, Value, bool)| {
        let Some((id, Print::Apart(mut turn))) = prints.with_untracked(|p| p.first().cloned()) else { return };
        // The turn is plain numbers: a formula is worked out before it is stored.
        let Some(degrees) = serde_json::from_value::<Num>(value).ok().and_then(|n| s.env.with_untracked(|env| env.get(&n)).ok()) else { return };
        turn[field.index.unwrap_or(0)] = degrees;
        send(s, &id, "print turn", json!({ "print": Print::Apart(turn) }), live);
    };
    let note = move || match (how.get(), prints.with(Vec::len)) {
        (Some(Print::Placed), 1) => "Printed where it stands, on the bed with the others.",
        (Some(Print::Placed), _) => "Printed where they stand, on the bed together.",
        (Some(Print::Apart(_)), 1) => "Printed by itself: the shape as it was made, turned about X, then Y, then Z, and set down on the bed.",
        (Some(Print::Apart(_)), _) => "Each is printed by itself, set down on the bed with its own turn. Select one to change its turn.",
        (Some(Print::Never), 1) => "Only there to be seen or measured against. The check and the slice leave it out.",
        (Some(Print::Never), _) => "Only there to be seen or measured against. The check and the slice leave them out.",
        (None, _) => "They are printed in different ways. Pick one for all of them.",
    };
    view! {
        <Show when=move || prints.with(|p| !p.is_empty())>
            <section class="group">
                <h3>"Printing"</h3>
                <div class="row">
                    <Segmented label="Printing" options=vec![(Some(Print::Placed), "In place"), (Some(OWN), "On its own"), (Some(Print::Never), "Not printed")] value=how on_change=choose />
                </div>
                <Show when=move || turn.with(|t| !t.is_null())>
                    <h3>"Turn for printing"</h3>
                    <Fields fields=TURN.to_vec() json=turn on_set=set_turn />
                </Show>
                <p class="pane-note">{note}</p>
            </section>
        </Show>
    }
}

/// The object's changes (fillets, shells, arrays…), in the order they apply.
#[component]
fn Mods(id: String) -> impl IntoView {
    let s = store();
    let id = StoredValue::new(id);
    let mods = Signal::derive(move || s.watch(|st| st.doc.node(&id.get_value()).and_then(|n| serde_json::to_value(&n.mods).ok())).flatten().unwrap_or_else(|| json!([])));
    // The list is rebuilt only when changes are added, removed or reordered, so a field keeps focus while it is edited.
    let kinds = Memo::new(move |_| mods.with(|m| m.as_array().map(|list| list.iter().map(|m| m["type"].as_str().unwrap_or_default().to_owned()).collect::<Vec<_>>()).unwrap_or_default()));
    let store_mods = move |label: String, list: Value, live: bool| {
        let ops = vec![Op::Set { id: id.get_value(), patch: json!({ "mods": list }) }];
        if live { s.live(&format!("mods {}", id.get_value()), label, ops) } else { s.ops(label, ops) }
    };
    let edit = move |label: &str, change: &dyn Fn(&mut Vec<Value>)| {
        let mut list = mods.get_untracked().as_array().cloned().unwrap_or_default();
        change(&mut list);
        store_mods(format!("{label} on {}", s.names(&[id.get_value()])), Value::Array(list), false);
    };
    let cards = move || {
        let count = kinds.with(Vec::len);
        kinds
            .get()
            .into_iter()
            .enumerate()
            .map(|(i, kind)| {
                let name = MODS.iter().find(|m| m.0 == kind).map_or("Change", |m| m.1);
                let json = Signal::derive(move || mods.with(|m| m[i].clone()));
                let set = move |(field, value, live): (Field, Value, bool)| {
                    let mut list = mods.get_untracked();
                    list[i][field.key] = written(&list[i], &field, value);
                    store_mods(format!("Change {} of {}", name.to_lowercase(), s.names(&[id.get_value()])), list, live);
                };
                view! {
                    <li class="mod">
                        <header>
                            <strong>{name}</strong>
                            <Key icon=icons::ARROW_UP label="Apply earlier" disabled=Signal::stored(i == 0) on_click=move |_| edit("Reorder changes", &|list| list.swap(i, i - 1)) />
                            <Key icon=icons::ARROW_DOWN label="Apply later" disabled=Signal::stored(i + 1 == count) on_click=move |_| edit("Reorder changes", &|list| list.swap(i, i + 1)) />
                            <Key icon=icons::TRASH_2 label=format!("Remove {}", name.to_lowercase()) on_click=move |_| edit(&format!("Remove {}", name.to_lowercase()), &|list| { list.remove(i); }) />
                        </header>
                        <Fields fields=mod_fields(&kind) json on_set=set />
                    </li>
                }
            })
            .collect_view()
    };
    view! {
        <section class="group">
            <h3>
                "Changes"
                <Menu label="Add a change" class="add" trigger=|| icon(icons::PLUS)>
                    {MODS.into_iter().map(|(kind, name)| view! { <Item label=name on_click=move |_| edit(&format!("Add {}", name.to_lowercase()), &|list| list.push(new_mod(kind))) /> }).collect_view()}
                </Menu>
            </h3>
            <ol class="mods">{cards}</ol>
            <Show when=move || kinds.with(Vec::is_empty)>
                <p class="pane-note">"Fillets, shells, arrays and mirrors appear here. Add one with +, or pick edges with the " <kbd>"E"</kbd> " tool."</p>
            </Show>
        </section>
    }
}

#[component]
fn Several() -> impl IntoView {
    let s = store();
    let aligner = |axis: Axis, to: Align, d: &'static str, label: &'static str| view! { <Key icon=d label=label on_click=move |_| actions::align(axis, to) /> };
    view! {
        <header class="who">
            <span class="who-ic">{icon(icons::LAYERS)}</span>
            <strong class="who-count">{move || format!("{} objects", s.sel.with(Vec::len))}</strong>
        </header>
        <section class="group">
            <h3>"Align to the first selected"</h3>
            <div class="aligns" role="group" aria-label="Align">
                <span>"X"</span>
                {aligner(Axis::X, Align::Min, icons::ALIGN_START_VERTICAL, "Left sides")}
                {aligner(Axis::X, Align::Center, icons::ALIGN_CENTER_VERTICAL, "Centres along X")}
                {aligner(Axis::X, Align::Max, icons::ALIGN_END_VERTICAL, "Right sides")}
                <span>"Y"</span>
                {aligner(Axis::Y, Align::Min, icons::ALIGN_END_HORIZONTAL, "Front sides")}
                {aligner(Axis::Y, Align::Center, icons::ALIGN_CENTER_HORIZONTAL, "Centres along Y")}
                {aligner(Axis::Y, Align::Max, icons::ALIGN_START_HORIZONTAL, "Back sides")}
                <span>"Z"</span>
                {aligner(Axis::Z, Align::Min, icons::ALIGN_END_HORIZONTAL, "Bottoms")}
                {aligner(Axis::Z, Align::Center, icons::ALIGN_CENTER_HORIZONTAL, "Centres in height")}
                {aligner(Axis::Z, Align::Max, icons::ALIGN_START_HORIZONTAL, "Tops")}
            </div>
        </section>
        <section class="group">
            <h3>"Combine"</h3>
            <div class="acts">
                <button type="button" class="btn small" data-tip="Group: solids fuse, holes cut" data-key="⌘G" on:click=move |_| actions::group(GroupOp::Union)>{icon(icons::GROUP)}"Group"</button>
                <button type="button" class="btn small" data-tip="Keep only what all share" on:click=move |_| actions::group(GroupOp::Intersect)>{icon(icons::BLEND)}"Intersect"</button>
                <button type="button" class="btn small" data-tip="Group as separate parts" on:click=move |_| actions::group(GroupOp::Assembly)>{icon(icons::LAYERS)}"Assembly"</button>
            </div>
            <div class="acts">
                <button type="button" class="btn small" data-key="H" data-tip="Make holes, or solids again" on:click=move |_| actions::toggle(&s.sel.get_untracked(), "hole", "Toggle hole on")>{icon(icons::CIRCLE_DASHED)}"Hole"</button>
                <button type="button" class="btn small" data-key="B" data-tip="Set down on the bed" on:click=move |_| actions::drop_to_bed()>{icon(icons::ARROW_DOWN_TO_LINE)}"Drop to bed"</button>
                <button type="button" class="btn small" data-key="⌘D" data-tip="Duplicate" on:click=move |_| actions::duplicate()>{icon(icons::COPY_PLUS)}"Duplicate"</button>
            </div>
        </section>
        <Printing />
        {move || measurements(s, s.sel.get())}
    }
}
