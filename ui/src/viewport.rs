//! The 3D view and what floats on it: the shapes shelf, the toolbar, readouts and the cards of the pointing tools.

use leptos::{html, prelude::*, task::spawn_local};
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::{HtmlElement, KeyboardEvent, PointerEvent};
use yard_model::{Exported, LoadResult, Num, Op, Verdict, View};
use yard_render::{Place, RAMP};

use crate::{
    actions,
    engine::{self, Map},
    fields::{Fields, loop_fields},
    icons, in_app, net,
    store::{Measured, Mode, Shade, SketchTool, ToastKind, Tool, fmt, store, three},
    testing::{grams, rating},
    widgets::{Choice, Item, Key, Menu, NumField, Popover, Segmented, icon},
};

#[component]
pub fn Viewport() -> impl IntoView {
    let s = store();
    let canvas = NodeRef::<html::Canvas>::new();
    let mounted = StoredValue::new(false);
    let place = engine::place::controls();
    let staged = move || s.mode.get_untracked() == Mode::Scene;
    Effect::new(move |_| {
        let Some(el) = canvas.get() else { return };
        if mounted.get_value() {
            return;
        }
        mounted.set_value(true);
        engine::mount(el.clone());
        let resized = Closure::<dyn FnMut()>::new(|| {
            engine::with(|e| e.resize());
        });
        if let Ok(observer) = web_sys::ResizeObserver::new(resized.as_ref().unchecked_ref()) {
            observer.observe(&el);
            std::mem::forget(observer);
        }
        resized.forget();
        // Everywhere on the page: a pinch that starts on a panel would else magnify the whole editor.
        let page = window();
        crate::widgets::on_pinch(&page, |factor, x, y| {
            engine::with(|e| {
                e.place_touch();
                e.pinch(factor as f32, x, y);
            });
        });
        crate::widgets::listen(&page, "wheel", |ev: web_sys::WheelEvent| {
            if ev.ctrl_key() && !ev.default_prevented() {
                engine::with(|e| {
                    e.place_touch();
                    e.wheel(&ev);
                });
            }
        });
    });
    Effect::new(move |_| {
        s.state.track();
        engine::with(|e| e.sync());
    });
    Effect::new(move |_| {
        s.sel.track();
        s.scope.track();
        s.tool.track();
        s.hover.track();
        s.shade.track();
        s.grid.track();
        s.clip.track();
        s.unseen.track();
        s.picks.track();
        s.measure.track();
        s.previewing.track();
        s.plate.track();
        s.layer.track();
        s.side.track();
        s.pose.track();
        s.placed.track();
        s.clock.track();
        s.playing.track();
        engine::with(|e| {
            e.probe_check();
            e.invalidate();
        });
    });
    // A finished drag's readout belongs to the selection and tool it was made with.
    Effect::new(move |_| {
        s.sel.track();
        s.tool.track();
        engine::with(|e| {
            if e.last.take().is_some() && !matches!(e.drag, engine::Drag::Xform(_)) {
                s.hud.set(None);
            }
        });
    });
    // The Scene view comes and goes with the switch in the top bar, and follows its own bar.
    Effect::new(move |_| {
        let on = s.mode.get() == Mode::Scene;
        place.chosen.track();
        place.person.track();
        engine::with(|e| e.place_show(on));
    });
    let previewing = Memo::new(move |_| s.previewing.get() && s.plate.with(Option::is_some));
    Effect::new(move |was: Option<bool>| {
        let on = previewing.get();
        if was.unwrap_or(false) != on {
            engine::with(|e| e.preview(on));
        }
        on
    });
    view! {
        <div class="stage" class:sketching=move || s.sketch.with(Option::is_some)>
            <canvas
                node_ref=canvas
                tabindex="0"
                aria-label="3D view of the model"
                on:pointerdown=move |ev| {
                    if let Some(el) = canvas.get_untracked() {
                        let _ = el.focus();
                    }
                    // A press that takes hold of something is the user's edit beginning: it is made of what the server has, not of a step of the agent's.
                    if crate::live::playing() && engine::with(|e| e.grabs(&ev)).unwrap_or(false) {
                        crate::live::skip();
                    }
                    engine::with(|e| if staged() { e.place_down(&ev) } else { e.pointer_down(&ev) });
                }
                on:pointermove=move |ev| {
                    engine::with(|e| if staged() { e.place_move(&ev) } else { e.pointer_move(&ev) });
                }
                on:pointerup=move |ev| {
                    engine::with(|e| e.pointer_up(&ev));
                }
                on:pointercancel=move |ev| {
                    engine::with(|e| e.pointer_up(&ev));
                }
                on:pointerleave=move |_| {
                    engine::with(|e| e.pointer_leave());
                }
                on:wheel=move |ev| {
                    engine::with(|e| {
                        e.place_touch();
                        e.wheel(&ev);
                    });
                }
                on:dblclick=move |ev| {
                    if !staged() {
                        engine::with(|e| e.double_click(ev.client_x() as f64, ev.client_y() as f64));
                    }
                }
                on:contextmenu=move |ev| ev.prevent_default()
            ></canvas>
            {move || s.gpu_error.get().map(|e| view! { <div class="stage-msg" role="alert"><strong>"The 3D view could not start"</strong><span>{e}</span></div> })}
            {move || s.placing.get().then(|| view! { <div class="status low" role="status"><span class="note">{icon(icons::CROSSHAIR)}"Click the point on the model"<kbd>"Esc"</kbd></span></div> })}
            <LoadScale />
            <ShakeScale />
            <Lighter />
            // A place has the view to itself as well: nothing is edited there.
            <Show when=move || s.mode.get() == Mode::Scene>
                <SceneBar />
            </Show>
            // The layer preview has the view to itself: its own way back, slider and legend instead of the tools.
            <Show
                when=move || previewing.get() || s.mode.get() == Mode::Scene
                fallback=move || view! {
                    <div class="corner">
                        <Breadcrumb />
                        <OnlyPrinted />
                    </div>
                    <Show when=move || s.sketch.with(Option::is_none)>
                        <Shelf />
                    </Show>
                    <Empty />
                    <Readout />
                    <div class="dock">
                        <Jobs />
                        {move || match (s.sketch.with(Option::is_some), s.tool.get()) {
                            (true, _) => view! { <SketchCard /> }.into_any(),
                            (_, Tool::Pick) => view! { <PickCard /> }.into_any(),
                            (_, Tool::Measure) => view! { <MeasureCard /> }.into_any(),
                            _ => ().into_any(),
                        }}
                        <Show when=move || s.sketch.with(Option::is_some) fallback=|| view! { <Toolbar /> }>
                            <SketchBar />
                        </Show>
                    </div>
                }
            >
                <Show when=move || s.mode.get() != Mode::Scene>
                    <crate::slice::Preview />
                    <div class="dock">
                        <crate::slice::Legend />
                    </div>
                </Show>
            </Show>
            {move || s.carrying.get().map(|(kind, x, y)| {
                let shape = engine::SHAPES.iter().find(|shape| shape.0 == kind).map_or(icons::SHAPE_BOX, |shape| shape.2);
                view! { <div class="carry" style=format!("left:{x}px;top:{y}px")>{icon(shape)}</div> }
            })}
        </div>
    }
}

/// 1, 2 or 5 times a power of ten, at least `v`.
fn round_up(v: f64) -> f64 {
    let ten = 10_f64.powf(v.max(1e-9).log10().floor());
    ten * [1.0, 2.0, 5.0].into_iter().find(|m| v <= m * ten * 1.001).unwrap_or(10.0)
}

/// The colours of a tested shape from little to much, as the bar of their scale.
fn ramp() -> String {
    format!("background:linear-gradient(to right,{})", RAMP.map(|[r, g, b]| format!("rgb({r} {g} {b})")).join(","))
}

/// The numbers under that bar, from nothing to `top`.
fn ticks(top: f64) -> impl IntoView {
    // Quarters where they are round: of two figures at most.
    let round = |v: f64| {
        let figure = 10_f64.powf(v.log10().floor() - 1.0);
        ((v / figure).round() * figure - v).abs() < v * 1e-6
    };
    let parts = if round(top / 4.0) && round(top * 0.75) { 4 } else { 2 };
    (0..=parts).map(|i| view! { <span style=format!("left:{}%", 100 * i / parts)>{three(top * i as f64 / parts as f64)}</span> }).collect_view()
}

/// What the colours of a swinging shape stand for, with the push it is shown under: for as long as a shake test's result is shown.
#[component]
fn ShakeScale() -> impl IntoView {
    let s = store();
    let seen = Memo::new(move |_| s.shake.with(|shown| shown.as_ref().map(|shown| (shown.seen, shown.way == shown.main))));
    // The slider ends at ten times a light touch; a harder push typed takes it further.
    let most = move || s.shake_push.get().max(20.0);
    let pushed = move || seen.get().is_some_and(|(_, pushed)| pushed);
    view! {
        <Show when=move || seen.with(Option::is_some)>
            <div class="card glass scale swung" role="group" aria-label="How far it swings">
                <div class="scale-head"><strong>"How far it swings"</strong><span>{move || if pushed() { "mm" } else { "% of the furthest" }}</span></div>
                <div class="scale-bar" style=ramp()></div>
                <div class="scale-ticks">{move || seen.get().map(|(seen, _)| ticks(seen.top))}</div>
                <p class="card-note">
                    {move || {
                        seen.get().map(|(seen, pushed)| {
                            if pushed { format!("Each place, pushed with {} N and let go.", fmt(seen.push)) } else { "This way alone. How far it goes depends on what shakes it.".to_owned() }
                        })
                    }}
                </p>
                // The push says how far it swings: only where it is what is shown.
                <Show when=pushed>
                    <label class="slider">
                        "Push"
                        <input
                            type="range"
                            min="0.5"
                            max=most
                            step="0.5"
                            prop:value=move || s.shake_push.get()
                            on:input=move |ev| {
                                if let Ok(newtons) = event_target_value(&ev).parse::<f64>() {
                                    s.shake_push.set(newtons);
                                }
                            }
                        />
                        <output>{move || format!("{} N", fmt(s.shake_push.get()))}</output>
                    </label>
                    <ul class="legend marks"><li><i class="mark-load"></i>"Pushed to here"</li></ul>
                </Show>
            </div>
        </Show>
    }
}

/// What the colours of a loaded shape stand for, in one corner of the view, and the load's numbers with its weight in another, out of the model's way: for as long as a load test's result is shown.
#[component]
fn LoadScale() -> impl IntoView {
    let s = store();
    let map = s.load_map;
    let colour = move |by: Map| {
        map.set(by);
        engine::with(|e| e.sim_map(by));
    };
    // The top of the scale, in the map's unit.
    let top = Memo::new(move |_| s.load.with(|tested| tested.as_ref().map_or(0.0, |tested| map.get().top(tested))));
    let ticks = move || ticks(top.get());
    let ramp = ramp();
    // One of the load's numbers, as it is under the weight shown.
    let number = move |read: fn(&LoadResult) -> f64, unit: &'static str| move || s.load_now.with(|now| now.as_ref().map(|now| format!("{} {unit}", three(read(now)))));
    let held = move || s.load_now.with(|now| now.as_ref().map(|now| now.verdict()));
    // The slider ends at twice what it is rated for or was tested with, in steps that give round weights; a heavier weight typed takes it further.
    let most = Memo::new(move |_| s.load.with(|tested| tested.as_ref().map_or(1.0, |tested| round_up(2.0 * tested.rated.unwrap_or(0.0).max(tested.kg)))));
    let step = move || round_up(most.get() / 200.0);
    view! {
        // They speak of a finished test: while a lighter shape is looked for, the view shows shapes that are not one yet.
        <Show when=move || s.load_now.with(Option::is_some) && s.lighter.with(Option::is_none)>
            <div class="card glass scale" role="group" aria-label="What the colours show">
                <Segmented label="What the colours show" options=vec![(Map::Stress, "Stress"), (Map::Strength, "Strength"), (Map::Bending, "Bending"), (Map::Plain, "Plain")] value=map on_change=colour />
                {
                    let ramp = ramp.clone();
                    move || {
                        // What the red end stands for differs: it is said under the scale.
                        let (name, unit, red, means) = match map.get() {
                            Map::Stress => ("Stress", "MPa", format!("Red is {} MPa and more, ", three(top.get())), "not the breaking point."),
                            Map::Strength => ("Strength used", "%", "Red, 100 %: ".to_owned(), "a poor print gives way."),
                            Map::Bending => ("Bending", "mm", format!("Red is {} mm and more, ", three(top.get())), "not the breaking point."),
                            Map::Plain => return None,
                        };
                        Some(view! {
                            <div class="scale-head"><strong>{name}</strong><span>{unit}</span></div>
                            <div class="scale-bar" style=ramp.clone()></div>
                            <div class="scale-ticks">{ticks}</div>
                            <p class="card-note">{red}<b>{means}</b></p>
                        })
                    }
                }
                <ul class="legend marks">
                    <li><i class="mark-load"></i>"Load"</li>
                    <li><i class="mark-weak"></i>"Gives way first"</li>
                </ul>
            </div>
            <div class="card glass loaded" role="group" aria-label="The load">
                <dl class="facts">
                    <dt>"Highest stress"</dt>
                    <dd data-tip="Left out right beside what is held: there the figure only tells how fine the test's grid is.">{number(|now| now.stress, "MPa")}</dd>
                    <dt>"Furthest bend"</dt>
                    <dd>{number(|now| now.sag, "mm")}</dd>
                    <dt>"Strength used"</dt>
                    <dd data-tip="At the weakest place, of what a poor print holds for a moment.">{number(|now| now.parts.first().map_or(0.0, |part| part.used * 100.0), "%")}</dd>
                    <dt>"Rated for"</dt>
                    <dd
                        class=move || match held() {
                            Some(Verdict::Enough) => "ok",
                            Some(Verdict::IfItStays) => "warning",
                            _ => "error",
                        }
                        data-tip=move || match held() {
                            Some(Verdict::Enough) => Some("Where the weight was put, and enough at the other places tried."),
                            Some(Verdict::IfItStays) => Some("Only where the weight was put: less at another place tried."),
                            Some(Verdict::Short) => Some("Less than the weight on it."),
                            _ => None,
                        }
                    >
                        {move || s.load_now.with(|now| now.as_ref().map(|now| now.rated.map_or_else(|| "not rated".to_owned(), |kg| format!("{} kg", rating(kg, now.kg)))))}
                    </dd>
                </dl>
                <label class="slider">
                    "Weight"
                    <input
                        type="range"
                        min=step
                        max=move || most.get().max(s.load_kg.get())
                        step=step
                        prop:value=move || s.load_kg.get()
                        on:input=move |ev| {
                            if let Ok(kg) = event_target_value(&ev).parse::<f64>() {
                                s.load_kg.set(kg);
                            }
                        }
                    />
                    <output>{move || format!("{} kg", fmt(s.load_kg.get()))}</output>
                </label>
                <p class="card-note">"Estimates, for the places tried only."</p>
            </div>
        </Show>
    }
}

/// The search for a lighter shape, where a load test has its scale: the plastic it has got to, what the colours of the shapes tried are, and the way to stop it.
#[component]
fn Lighter() -> impl IntoView {
    let s = store();
    let ramp = ramp();
    view! {
        <Show when=move || s.lighter.with(Option::is_some)>
            <div class="card glass scale lighter" role="group" aria-label="Looking for a lighter shape">
                <div class="scale-head"><strong>"Looking for a lighter shape"</strong><span class="spin">{icon(icons::LOADER_CIRCLE)}</span></div>
                // Each line keeps its place and its width from shape to shape.
                <p class="lighter-now">
                    {move || match s.lighter.with(|search| search.as_ref().map(|search| search.grams)) {
                        Some([was, now]) if was > 0.0 => view! { <span>{grams(was)}</span><i>"→"</i><b>{grams(now)}</b> }.into_any(),
                        _ => view! { <small>"Testing the part as it is"</small> }.into_any(),
                    }}
                </p>
                <div class="scale-bar" style=ramp.clone()></div>
                <p class="card-note">"The colours are the stress in the plastic: blue is little, red is much."</p>
                <button type="button" class="btn small" on:click=move |_| s.stop_lighter()>{icon(icons::SQUARE)}"Stop"</button>
            </div>
        </Show>
    }
}

// Lucide, as in `icons.rs`.
const PERSON_STANDING: &str = r#"<circle cx="12" cy="5" r="1"/><path d="m9 20 3-6 3 6"/><path d="m6 8 6 2 6-2"/><path d="M12 10v4"/>"#;
const CAMERA: &str = r#"<path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z"/><circle cx="12" cy="13" r="3"/>"#;

/// Takes the picture that is seen and puts it among the project's exports.
fn save_picture(busy: RwSignal<bool>) {
    let s = store();
    let place = engine::place::controls().shown.get_untracked();
    busy.set(true);
    let taken = engine::with(|e| {
        e.place_picture(move |blob| {
            spawn_local(async move {
                let saved = match blob {
                    Some(blob) => net::post_file::<Exported>(&format!("/api/picture?place={}", place.name()), &blob).await,
                    None => Err("The picture could not be taken".to_owned()),
                };
                busy.set(false);
                match saved {
                    Ok(file) => {
                        let name = file.path.rsplit('/').next().unwrap_or(&file.path).to_owned();
                        let reveal = Callback::new(move |_| {
                            let path = file.path.clone();
                            spawn_local(async move {
                                if let Err(e) = net::post_only("/api/reveal", &json!({ "path": path })).await {
                                    s.error(e);
                                }
                            });
                        });
                        s.toast(ToastKind::Done, format!("Saved {name}"), Some(("Reveal in Finder".into(), reveal)));
                    }
                    Err(e) => s.error(e),
                }
            });
        })
    });
    if taken != Some(true) {
        busy.set(false);
        s.error("The picture could not be taken");
    }
}

/// The Scene view's bar: where the design stands, the figure beside it, and what to do with the view.
#[component]
fn SceneBar() -> impl IntoView {
    let s = store();
    let c = engine::place::controls();
    let busy = RwSignal::new(false);
    let empty = Memo::new(move |_| s.watch(|st| st.doc.nodes.is_empty()).unwrap_or(false));
    let calm = engine::place::calm();
    view! {
        <Show when=move || empty.get()>
            <div class="status" role="status"><span class="note">"Nothing in the project yet: this is the place by itself"</span></div>
        </Show>
        <div class="dock scene-dock">
            <div class="bar glass scene-bar" role="toolbar" aria-label="Scene">
                <Segmented label="Place" options=vec![(Place::Desk, "Desk"), (Place::Wall, "Wall"), (Place::Warehouse, "Warehouse")] value=c.shown on_change=move |p: Place| c.chosen.set(Some(p)) />
                <Show when=move || c.shown.get() == Place::Warehouse>
                    <Key
                        icon=PERSON_STANDING
                        label=Signal::derive(move || if c.person.get() { "Hide the figure for scale".to_owned() } else { "A figure of 1.75 m for scale".to_owned() })
                        on=c.person
                        on_click=move |_| c.person.update(|on| *on = !*on)
                    />
                </Show>
                <span class="bar-sep" aria-hidden="true"></span>
                <button
                    type="button"
                    class="key wide"
                    aria-pressed=move || c.turning.get().to_string()
                    data-tip=if calm { "Turn the view an eighth" } else { "Turn slowly about the design; stops when the view is touched" }
                    on:click=move |_| { engine::with(|e| e.place_turn()); }
                >
                    {icon(icons::ROTATE_3D)}
                    <span class="key-text">"Rotate"</span>
                </button>
                <button type="button" class="key wide" data-tip="Back to the view the place opens with, around the design as it is now" on:click=move |_| { engine::with(|e| e.place_reset()); }>
                    {icon(icons::ROTATE_CCW)}
                    <span class="key-text">"Reset view"</span>
                </button>
                <span class="bar-sep" aria-hidden="true"></span>
                <button type="button" class="key wide primary" disabled=move || busy.get() data-tip="A PNG of what is seen, at twice the size, in the project's exports" on:click=move |_| save_picture(busy)>
                    {icon(CAMERA)}
                    <span class="key-text">"Save picture"</span>
                </button>
            </div>
        </div>
    }
}

/// The groups being worked in, as a path back out.
#[component]
fn Breadcrumb() -> impl IntoView {
    let s = store();
    let leave = move |depth: usize| {
        s.scope.update(|scope| scope.truncate(depth));
        s.select(vec![]);
    };
    view! {
        <Show when=move || !s.scope.with(Vec::is_empty) && s.sketch.with(Option::is_none)>
            <nav class="crumbs glass" aria-label="Group being edited">
                <button type="button" on:click=move |_| leave(0)>"Scene"</button>
                {move || {
                    s.scope
                        .get()
                        .into_iter()
                        .enumerate()
                        .map(|(i, id)| {
                            let name = s.names(std::slice::from_ref(&id));
                            view! {
                                {icon(icons::CHEVRON_RIGHT)}
                                <button type="button" on:click=move |_| leave(i + 1)>{name}</button>
                            }
                        })
                        .collect_view()
                }}
                <kbd>"Esc"</kbd>
            </nav>
        </Show>
    }
}

/// Says that the view leaves out what is not printed, whichever panel is open, with the way back.
#[component]
fn OnlyPrinted() -> impl IntoView {
    let s = store();
    view! {
        <Show when=move || s.only_printed.get()>
            <div class="only glass" role="status">
                {icon(icons::PRINTER)}
                "Only what prints"
                <button type="button" class="node-act on" aria-label="Show everything" data-tip="Show everything" data-key="P" on:click=move |_| s.show_only_printed(false)>{icon(icons::X)}</button>
            </div>
        </Show>
    }
}

/// Shapes to drag onto the bed, or click to add in the middle of the view.
#[component]
fn Shelf() -> impl IntoView {
    let s = store();
    // Where the press began, and whether it has become a drag.
    let press = StoredValue::new(None::<(f64, f64, bool)>);
    let shapes = engine::SHAPES
        .iter()
        .map(|&(kind, name, shape)| {
            let moved = move |ev: PointerEvent| {
                let Some((x, y, carrying)) = press.get_value() else { return };
                let (cx, cy) = (ev.client_x() as f64, ev.client_y() as f64);
                if carrying || (cx - x).hypot(cy - y) > 5.0 {
                    press.set_value(Some((x, y, true)));
                    s.carrying.set(Some((kind, cx, cy)));
                    engine::with(|e| e.carry(kind, cx, cy));
                }
            };
            let released = move |ev: PointerEvent| {
                if let Some((_, _, true)) = press.get_value() {
                    s.carrying.set(None);
                    engine::with(|e| e.land(kind, ev.client_x() as f64, ev.client_y() as f64));
                } else {
                    press.set_value(None);
                }
            };
            view! {
                <button
                    type="button"
                    class="key shape"
                    aria-label=format!("Add {name}")
                    data-tip=format!("{name}: drag onto the bed")
                    on:pointerdown=move |ev| {
                        if ev.button() == 0 {
                            if let Some(el) = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                                let _ = el.set_pointer_capture(ev.pointer_id());
                            }
                            press.set_value(Some((ev.client_x() as f64, ev.client_y() as f64, false)));
                        }
                    }
                    on:pointermove=moved
                    on:pointerup=released
                    on:pointercancel=move |_| {
                        press.set_value(None);
                        s.carrying.set(None);
                        engine::with(|e| e.ghost = None);
                    }
                    on:click=move |_| {
                        // The click that ends a drag is not a request to add another.
                        if press.get_value().is_none() {
                            actions::add_shape(kind);
                        }
                        press.set_value(None);
                    }
                >
                    {icon(shape)}
                </button>
            }
        })
        .collect_view();
    view! {
        <div class="shelf glass" role="toolbar" aria-label="Shapes" aria-orientation="vertical">
            {shapes}
            <span class="shelf-sep" aria-hidden="true"></span>
            <Key icon=icons::PENCIL_RULER label="Sketch: draw an outline to extrude" shortcut="K" class="shape" on_click=move |_| actions::sketch() />
        </div>
    }
}

/// Teaches the three ways in while the bed is empty.
#[component]
fn Empty() -> impl IntoView {
    let s = store();
    let empty = Memo::new(move |_| s.watch(|st| st.doc.nodes.is_empty()).unwrap_or(false) && s.sketch.with(Option::is_none));
    view! {
        <Show when=move || empty.get()>
            <div class="empty">
                <h2>"An empty bed"</h2>
                <ul>
                    <li>{icon(icons::SHAPE_BOX)}<span><strong>"Drag a shape"</strong>" from the shelf onto the bed, or click one."</span></li>
                    <li>
                        {icon(icons::BOT)}
                        {if in_app() {
                            view! { <span><strong>"Ask the agent"</strong>" in its panel."</span> }.into_any()
                        } else {
                            view! { <span><strong>"Ask the agent"</strong>": press "<kbd>"⌘K"</kbd>"."</span> }.into_any()
                        }}
                    </li>
                    <li>{icon(icons::FILE_UP)}<span><strong>"Drop a file"</strong>": STL, STEP, 3MF, SVG, or a picture to make a model from."</span></li>
                </ul>
            </div>
        </Show>
    }
}

/// The numbers by the pointer during a drag and while sketching. Typing goes into the active one.
#[component]
fn Readout() -> impl IntoView {
    let s = store();
    view! {
        {move || {
            s.hud
                .get()
                .map(|hud| {
                    let chips = hud
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(i, f)| {
                            let active = hud.typing && hud.active == i;
                            let typed = f.typed.is_some();
                            let text = f.typed.clone().unwrap_or_else(|| fmt(f.value));
                            let spoken = format!("{} {text} {}", f.label, f.unit);
                            view! {
                                <button type="button" class="chip" class:active=active class:typed=typed tabindex="-1" aria-label=spoken on:click=move |_| { engine::with(|e| e.hud_focus(i)); }>
                                    <span>{f.label}</span>
                                    <b>{text}</b>
                                    <i>{f.unit}</i>
                                </button>
                            }
                        })
                        .collect_view();
                    // Near the right or bottom edge it goes to the other side of the pointer, to stay in view.
                    let room = engine::with(|e| e.vp.size).unwrap_or(glam::Vec2::splat(1e6));
                    let flip = (hud.x + 90.0 * hud.fields.len() as f32 + 110.0 > room.x, hud.y + 150.0 > room.y);
                    view! {
                        <div class="readout" role="status" class:left=flip.0 class:up=flip.1 style=format!("left:{}px;top:{}px", hud.x.round(), hud.y.round())>
                            {chips}
                            {(!hud.typing).then(|| view! { <span class="readout-hint">"Tab to type"</span> })}
                        </div>
                    }
                })
        }}
    }
}

/// Generations that are running or failed, as a pill above the toolbar.
#[component]
fn Jobs() -> impl IntoView {
    let s = store();
    let running = Memo::new(move |_| s.watch(|st| st.jobs.iter().filter(|j| j.status == yard_model::JobStatus::Running).count()).unwrap_or(0));
    view! {
        <Show when=move || { running.get() > 0 }>
            <button
                type="button"
                class="pill glass"
                on:click=move |_| {
                    s.side.set(crate::store::Side::Create);
                    s.right_open.set(true);
                }
            >
                <span class="spin">{icon(icons::LOADER_CIRCLE)}</span>
                {move || if running.get() == 1 { "Generating on fal…".to_owned() } else { format!("{} generations running…", running.get()) }}
                <i class="run"></i>
            </button>
        </Show>
    }
}

const STEPS: [f64; 6] = [0.0, 0.1, 0.5, 1.0, 5.0, 10.0];

#[component]
fn Toolbar() -> impl IntoView {
    let s = store();
    let tool = move |tool: Tool, d: &'static str, label: &'static str, shortcut: &'static str| {
        view! { <Key icon=d label=label shortcut=shortcut class="tool" on=Signal::derive(move || s.tool.get() == tool) on_click=move |_| actions::set_tool(tool) /> }
    };
    let shade = move |shade: Shade, label: &'static str| view! { <Item label=label checked=Signal::derive(move || s.shade.get() == shade) on_click=move |_| s.shade.set(shade) /> };
    let look = |view: View, label: &'static str, shortcut: &'static str| view! { <Item label=label shortcut=shortcut on_click=move |_| actions::look(view) /> };
    view! {
        <div class="bar glass" role="toolbar" aria-label="Tools">
            {tool(Tool::Select, icons::MOUSE_POINTER_2, "Select", "V")}
            {tool(Tool::Move, icons::MOVE_3D, "Move", "G")}
            {tool(Tool::Rotate, icons::ROTATE_3D, "Rotate", "R")}
            {tool(Tool::Size, icons::SCALING, "Size", "T")}
            <span class="bar-sep" aria-hidden="true"></span>
            {tool(Tool::Pick, icons::SQUARE_ROUND_CORNER, "Edges and faces: fillet, chamfer, shell", "E")}
            {tool(Tool::Measure, icons::RULER, "Measure", "M")}
            <span class="bar-sep" aria-hidden="true"></span>
            <Menu
                label="Snap to grid"
                class="wide keep"
                above=true
                trigger=move || {
                    view! {
                        {icon(icons::MAGNET)}
                        <span class="key-text">{move || if s.snap.get() == 0.0 { "Off".to_owned() } else { fmt(s.snap.get()) }}</span>
                    }
                }
            >
                <div class="menu-title">"Snap to grid"</div>
                {STEPS
                    .into_iter()
                    .map(|step| {
                        let label = if step == 0.0 { "Off".to_owned() } else { format!("{} mm", fmt(step)) };
                        view! { <Item label=label checked=Signal::derive(move || s.snap.get() == step) on_click=move |_| s.snap.set(step) /> }
                    })
                    .collect_view()}
                <p class="menu-note">"Turning snaps to 15°. Hold ⌘ while dragging to go free."</p>
            </Menu>
            <Menu label="View" above=true trigger=|| icon(icons::AXIS_3D)>
                <Item label="Fit to view" icon=icons::MAXIMIZE shortcut="F" on_click=move |_| { engine::with(|e| e.fit()); } />
                <div class="menu-sep"></div>
                {look(View::Front, "Front", "1")}
                {look(View::Right, "Right", "3")}
                {look(View::Top, "Top", "7")}
                {look(View::Iso, "Isometric", "0")}
                {look(View::Back, "Back", "⇧1")}
                {look(View::Left, "Left", "⇧3")}
                {look(View::Bottom, "Bottom", "⇧7")}
                <div class="menu-sep"></div>
                <Item label="Parallel projection" shortcut="5" checked=s.ortho keep=true on_click=move |_| { engine::with(|e| e.set_ortho(!e.camera.ortho)); } />
                <Item label="Grid" checked=s.grid keep=true on_click=move |_| s.grid.update(|g| *g = !*g) />
                <Item label="Only what prints" shortcut="P" checked=s.only_printed keep=true disabled=Signal::derive(move || !s.mixed.get()) on_click=move |_| actions::only_printed() />
                <div class="menu-sep"></div>
                {shade(Shade::Shaded, "Shaded with edges")}
                {shade(Shade::Smooth, "Smooth")}
                {shade(Shade::Wire, "Wireframe")}
                {shade(Shade::Overhang, "Overhangs")}
                <p class="menu-note">"W A S D move the view, as does dragging with Space held."</p>
            </Menu>
            // The desktop app's agent panel is where its agent is asked.
            {(!in_app()).then(|| view! {
                <span class="bar-sep" aria-hidden="true"></span>
                <Ask />
            })}
        </div>
    }
}

/// Sends a request to the agent. The server adds what is selected.
fn tell_agent(request: String, then: impl FnOnce() + 'static) {
    let s = store();
    spawn_local(async move {
        match net::post_only("/api/agent", &json!({ "text": request })).await {
            Ok(()) => {
                then();
                s.info("Sent to the agent");
            }
            Err(e) => s.error(e),
        }
    });
}

/// Puts a question to the agent: into the Ask field, for the user to read and send, or straight to the agent where that field is not on screen.
pub fn ask(question: String) {
    let s = store();
    if in_app() || s.sketch.with_untracked(Option::is_some) {
        return tell_agent(question, || {});
    }
    // The field is among the tools of the 3D view.
    if s.previewing.get_untracked() {
        s.previewing.set(false);
    }
    s.mode.set(Mode::Model);
    s.ask_text.set(question);
    s.ask.set(true);
}

/// The field that sends a request to the agent, with the selection as context.
#[component]
fn Ask() -> impl IntoView {
    let s = store();
    let anchor = NodeRef::<html::Button>::new();
    let text = s.ask_text;
    let has_agent = Memo::new(move |_| s.watch(|st| st.agent).unwrap_or(false));
    let send = move || {
        let request = text.get_untracked().trim().to_owned();
        if request.is_empty() || !has_agent.get_untracked() {
            return;
        }
        tell_agent(request, move || {
            text.set(String::new());
            s.ask.set(false);
        });
    };
    view! {
        <button type="button" node_ref=anchor class="key ask" aria-label="Ask the agent" aria-expanded=move || s.ask.get().to_string() data-tip="Ask the agent" data-key="⌘K" on:click=move |_| s.ask.update(|o| *o = !*o)>
            {icon(icons::BOT)}
            <span class="key-text">"Ask"</span>
        </button>
        <Popover open=s.ask anchor above=true class="ask-pop">
            <form
                on:submit=move |ev| {
                    ev.prevent_default();
                    send();
                }
            >
                <label for="ask-field">"Ask the agent"</label>
                <div class="ask-row">
                    // As many lines as a question that was written for the user takes, so that it can be read before it is sent.
                    <textarea
                        id="ask-field"
                        rows=move || text.with(|t| (t.chars().count() / 38 + 1).min(7)).to_string()
                        autofocus
                        autocomplete="off"
                        placeholder=move || if has_agent.get() { "Make the walls 2 mm thicker…" } else { "No agent" }
                        disabled=move || !has_agent.get()
                        prop:value=move || text.get()
                        on:input=move |ev| text.set(event_target_value(&ev))
                        on:keydown=move |ev: KeyboardEvent| {
                            if ev.key() == "Enter" && !ev.shift_key() && !ev.is_composing() {
                                ev.prevent_default();
                                send();
                            }
                        }
                    ></textarea>
                    <button type="submit" class="btn primary small" disabled=move || !has_agent.get() || text.with(|t| t.trim().is_empty()) aria-label="Send">{icon(icons::CORNER_DOWN_LEFT)}</button>
                </div>
                <p class="menu-note">
                    {move || {
                        if !has_agent.get() {
                            return "No agent is connected. Open the Yard app: its agent answers here too.".to_owned();
                        }
                        match s.sel.with(Vec::len) {
                            0 => "Sent to the agent. Select objects first to point at them.".to_owned(),
                            1 => format!("Sent to the agent, about {}.", s.names(&s.sel.get())),
                            n => format!("Sent to the agent, about the {n} selected objects."),
                        }
                    }}
                </p>
            </form>
        </Popover>
    }
}

/// Fillet, chamfer or shell on the edges and faces picked in the view, or on named ones.
#[component]
fn PickCard() -> impl IntoView {
    let s = store();
    #[derive(Clone, Copy, PartialEq)]
    enum What {
        Fillet,
        Chamfer,
        Shell,
    }
    let what = RwSignal::new(What::Fillet);
    let size = RwSignal::new(Num::Val(2.0));
    let named = RwSignal::new("picked".to_owned());
    // Why nothing can be picked, if so.
    let blocked = Memo::new(move |_| {
        let ids = s.sel.get();
        match &ids[..] {
            [id] => s.watch(|st| match (st.doc.node(id), st.eval.get(id)) {
                (Some(n), Some(ev)) if !ev.exact => Some(format!("{} is a mesh: fillets, chamfers and shells need a CAD body.", n.name)),
                (Some(_), Some(_)) => None,
                _ => Some("Select one object.".to_owned()),
            })
            .flatten(),
            _ => Some("Select one object, then click its edges or faces.".to_owned()),
        }
    });
    let count = move || s.picks.with(|p| if what.get() == What::Shell { p.faces.len() } else { p.edges.len() });
    let options = Signal::derive(move || {
        let (noun, names): (&str, &[(&str, &str)]) = if what.get() == What::Shell {
            ("faces", &[("top", "Top open"), ("bottom", "Bottom open"), ("none", "Closed")])
        } else {
            ("edges", &[("all", "All edges"), ("vertical", "Vertical edges"), ("top", "Top edges"), ("bottom", "Bottom edges")])
        };
        let mut all = vec![("picked".to_owned(), format!("Picked {noun}: {}", count()))];
        all.extend(names.iter().map(|(v, n)| ((*v).to_owned(), (*n).to_owned())));
        all
    });
    Effect::new(move |_| {
        what.track();
        named.set("picked".into());
    });
    let apply = move |_| {
        let Some(id) = s.sel.with_untracked(|ids| ids.first().cloned()) else { return };
        let picks = s.picks.get_untracked();
        let shell = what.get_untracked() == What::Shell;
        let target: Value = match named.get_untracked().as_str() {
            "picked" => {
                let points: Vec<[f64; 3]> = if shell { &picks.faces } else { &picks.edges }.iter().map(|p| p.1).collect();
                if points.is_empty() {
                    return s.info(if shell { "Click the faces to open, or choose which side" } else { "Click the edges in the view, or choose which edges" });
                }
                json!({ "near": points })
            }
            name => json!(name),
        };
        let n = json!(size.get_untracked());
        let (label, new) = match what.get_untracked() {
            What::Fillet => ("Fillet", json!({"type": "fillet", "r": n, "edges": target})),
            What::Chamfer => ("Chamfer", json!({"type": "chamfer", "d": n, "edges": target})),
            What::Shell => ("Shell", json!({"type": "shell", "t": n, "open": target})),
        };
        let mut mods = s.peek(|st| st.doc.node(&id).map(|node| serde_json::to_value(&node.mods).unwrap_or_default())).flatten().unwrap_or_else(|| json!([]));
        if let Some(list) = mods.as_array_mut() {
            list.push(new);
        }
        s.ops_then(format!("{label} {}", s.names(std::slice::from_ref(&id))), vec![Op::Set { id, patch: json!({ "mods": mods }) }], |s, _| s.picks.set(Default::default()));
    };
    view! {
        <div class="card glass" role="group" aria-label="Edges and faces">
            {move || match blocked.get() {
                Some(why) => view! { <p class="card-note">{why}</p> }.into_any(),
                None => view! {
                    <Segmented label="Change" options=vec![(What::Fillet, "Fillet"), (What::Chamfer, "Chamfer"), (What::Shell, "Shell")] value=what on_change=move |w| what.set(w) />
                    <div class="card-row">
                        <NumField
                            label="Size"
                            title="Size"
                            value=Signal::derive(move || Some(size.get()))
                            unit="mm"
                            step=0.5
                            on_commit=move |(n, _): (Num, bool)| size.set(n)
                        />
                        <Choice title="Where" options value=named on_change=move |v: String| named.set(v) />
                        <button type="button" class="btn primary small" on:click=apply>"Apply"</button>
                    </div>
                    <p class="card-note">{move || if what.get() == What::Shell { "Click the faces to leave open." } else { "Click edges in the view. Click again to take one out." }}</p>
                }
                .into_any(),
            }}
        </div>
    }
}

#[component]
fn MeasureCard() -> impl IntoView {
    let s = store();
    view! {
        <div class="card glass" role="group" aria-label="Measure">
            {move || match s.measure.get() {
                Some(Measured { a, b: Some(b) }) => {
                    let d: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
                    let length = d.iter().map(|v| v * v).sum::<f64>().sqrt();
                    let m = Measured { a, b: Some(b) };
                    view! {
                        <div class="measure">
                            <span class="measure-main"><b>{fmt(length)}</b>" mm"</span>
                            <span class="ax x">"X "<b>{fmt(d[0].abs())}</b></span>
                            <span class="ax y">"Y "<b>{fmt(d[1].abs())}</b></span>
                            <span class="ax z">"Z "<b>{fmt(d[2].abs())}</b></span>
                        </div>
                        <div class="card-row">
                            <button type="button" class="btn small" on:click=move |_| actions::dimension(m)>{icon(icons::FILE_TEXT)}"Add to drawing"</button>
                            <button type="button" class="btn ghost small" on:click=move |_| s.measure.set(None)>"Clear"</button>
                        </div>
                    }
                    .into_any()
                }
                Some(_) => view! { <p class="card-note">"Click the second point."</p> }.into_any(),
                None => view! { <p class="card-note">"Click two points. Corners and edges catch the pointer."</p> }.into_any(),
            }}
        </div>
    }
}

/// The fields of the outline or point picked in the sketch.
#[component]
fn SketchCard() -> impl IntoView {
    let s = store();
    let kind = Memo::new(move |_| s.sketch.with(|k| k.as_ref().and_then(|k| k.picked.as_ref()).map(|(_, point, json)| (point.is_some(), json["type"].as_str().unwrap_or("point").to_owned()))));
    view! {
        {move || {
            kind.get()
                .filter(|(point, kind)| *point || kind != "path")
                .map(|(point, kind)| {
                    let title = match (point, kind.as_str()) {
                        (true, _) => "Point",
                        (_, "rect") => "Rectangle",
                        (_, "circle") => "Circle",
                        (_, "polygon") => "Polygon",
                        _ => "Slot",
                    };
                    let json = Signal::derive(move || s.sketch.with(|k| k.as_ref().and_then(|k| k.picked.as_ref()).map(|p| p.2.clone()).unwrap_or_default()));
                    let set = move |(field, value, _): (crate::fields::Field, Value, bool)| {
                        engine::with(|e| e.sketch_field(field.key, field.index, value));
                    };
                    view! {
                        <div class="card glass sketch-card" role="group" aria-label=title>
                            <div class="card-head">
                                <strong>{title}</strong>
                                <Key icon=icons::TRASH_2 label="Delete" shortcut="⌫" on_click=move |_| { engine::with(|e| e.sketch_delete()); } />
                            </div>
                            <Fields fields=loop_fields(&kind) json on_set=set />
                        </div>
                    }
                })
        }}
    }
}

/// The toolbar while sketching: drawing tools, what the sketch becomes, and the way out.
#[component]
fn SketchBar() -> impl IntoView {
    let s = store();
    let ui = move || s.sketch.get();
    let tool = move |tool: SketchTool, d: &'static str, label: &'static str, shortcut: &'static str| {
        view! { <Key icon=d label=label shortcut=shortcut class="tool" on=Signal::derive(move || ui().is_some_and(|k| k.tool == tool)) on_click=move |_| { engine::with(|e| e.sketch_tool(tool)); } /> }
    };
    let revolve = Signal::derive(move || ui().is_some_and(|k| k.revolve));
    let done = move |ev: KeyboardEvent| {
        if ev.key() == "Enter" {
            ev.stop_propagation();
        }
    };
    view! {
        <div class="bar glass sketch-bar" role="toolbar" aria-label="Sketch">
            {tool(SketchTool::Edit, icons::MOUSE_POINTER_2, "Edit points", "V")}
            {tool(SketchTool::Rect, icons::SQUARE, "Rectangle", "R")}
            {tool(SketchTool::Circle, icons::CIRCLE, "Circle", "C")}
            {tool(SketchTool::Polygon, icons::HEXAGON, "Polygon", "P")}
            {tool(SketchTool::Slot, icons::SHAPE_SLOT, "Slot", "O")}
            {tool(SketchTool::Line, icons::SHAPE_LINE, "Lines: click points, Enter closes", "L")}
            <Key icon=icons::SPLINE label="Arc through 3 points: click its end, then a point on it" shortcut="U" on=Signal::derive(move || ui().is_some_and(|k| k.arc)) on_click=move |_| { engine::with(|e| { e.sketch_tool(SketchTool::Line); e.sketch_set(|k| k.arc = !k.arc) }); } />
            <Show when=move || ui().is_some_and(|k| k.tool == SketchTool::Polygon)>
                <span class="bar-field">
                    <NumField label="N" title="Sides" value=Signal::derive(move || ui().map(|k| Num::Val(k.sides as f64))) whole=true on_commit=move |(n, _): (Num, bool)| {
                        if let Num::Val(v) = n {
                            engine::with(|e| e.sketch_set(|k| k.sides = v as u32));
                        }
                    } />
                </span>
            </Show>
            <span class="bar-sep" aria-hidden="true"></span>
            <Segmented label="Make" options=vec![(false, "Extrude"), (true, "Revolve")] value=revolve on_change=move |on: bool| { engine::with(|e| e.sketch_set(|k| k.revolve = on)); } />
            <span class="bar-field" on:keydown=done>
                <NumField
                    label=""
                    title="Height of the extrusion, or angle of the revolution"
                    value=Signal::derive(move || ui().map(|k| k.amount))
                    on_commit=move |(n, _): (Num, bool)| { engine::with(|e| e.sketch_set(|k| k.amount = n)); }
                />
                <i class="bar-unit">{move || if revolve.get() { "°" } else { "mm" }}</i>
            </span>
            <span class="bar-sep" aria-hidden="true"></span>
            <button type="button" class="btn ghost small" on:click=move |_| { engine::with(|e| e.sketch_leave()); }>"Cancel"</button>
            <button type="button" class="btn primary small" data-tip="Finish the sketch" data-key="↵" on:click=move |_| { engine::with(|e| e.sketch_done()); }>
                {move || if ui().is_some_and(|k| k.editing) { "Update" } else { "Done" }}
            </button>
        </div>
    }
}

/// Puts keyboard focus back on the 3D view, so shortcuts work after a click in a panel.
pub fn focus_view() {
    if let Some(el) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.query_selector(".stage canvas").ok().flatten()).and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
        let _ = el.focus();
    }
}
