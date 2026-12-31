//! The technical drawing: the server's sheet on paper, with its layout options and export.

use leptos::{html, prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;
use web_sys::{PointerEvent, WheelEvent};
use yard_model::{DrawingOptions, Format, Op};

use crate::{
    icons, net,
    print::export,
    store::{fmt, store},
    widgets::{Item, Key, Menu, Segmented, icon},
};

const VIEWS: [(&str, &str); 7] = [("front", "Front"), ("top", "Top"), ("right", "Right"), ("iso", "Isometric"), ("back", "Back"), ("left", "Left"), ("bottom", "Bottom")];
const SCALES: [(f64, &str); 7] = [(0.0, "Auto"), (5.0, "5:1"), (2.0, "2:1"), (1.0, "1:1"), (0.5, "1:2"), (0.2, "1:5"), (0.1, "1:10")];

fn query(o: &DrawingOptions) -> String {
    format!("ids={}&views={}&sheet={}&scale={}&hidden={}&auto_dims={}", net::encode(&o.ids), net::encode(&o.views), o.sheet, o.scale, o.hidden, o.auto_dims)
}

#[component]
pub fn Drawing() -> impl IntoView {
    let s = store();
    let options = s.drawing;
    // The sheet as an object URL, or why there is none.
    let sheet = RwSignal::new(None::<Result<String, String>>);
    let rev = Memo::new(move |_| s.watch(|st| st.rev));
    Effect::new(move |_| {
        let (asked, q) = (rev.get(), options.with(query));
        spawn_local(async move {
            let answer = net::get_text(&format!("/api/drawing.svg?{q}")).await.and_then(|svg| {
                let bag = web_sys::BlobPropertyBag::new();
                bag.set_type("image/svg+xml");
                let blob = web_sys::Blob::new_with_str_sequence_and_options(&js_sys::Array::of1(&svg.into()), &bag).map_err(|_| "The drawing could not be shown".to_owned())?;
                web_sys::Url::create_object_url_with_blob(&blob).map_err(|_| "The drawing could not be shown".to_owned())
            });
            if rev.get_untracked() != asked || options.with_untracked(query) != q {
                return;
            }
            if let Some(Ok(old)) = sheet.get_untracked() {
                let _ = web_sys::Url::revoke_object_url(&old);
            }
            sheet.set(Some(answer));
        });
    });
    // Pan in pixels and zoom, on top of the fit that CSS does.
    let view = RwSignal::new((0.0_f64, 0.0_f64, 1.0_f64));
    let desk = NodeRef::<html::Div>::new();
    let grab = StoredValue::new(None::<(f64, f64)>);
    let zoom = move |factor: f64, cx: f64, cy: f64| {
        let Some(el) = desk.get_untracked() else { return };
        let r = el.get_bounding_client_rect();
        // Keeps the paper under the pointer where it is.
        let (px, py) = (cx - r.left() - r.width() / 2.0, cy - r.top() - r.height() / 2.0);
        view.update(|(x, y, k)| {
            let next = (*k * factor).clamp(0.3, 12.0);
            let f = next / *k;
            (*x, *y, *k) = (px - (px - *x) * f, py - (py - *y) * f, next);
        });
    };
    let listening = StoredValue::new(false);
    Effect::new(move |_| {
        if let Some(el) = desk.get()
            && !listening.get_value()
        {
            listening.set_value(true);
            crate::widgets::on_pinch(&el, zoom);
        }
    });
    let wheel = move |ev: WheelEvent| {
        ev.prevent_default();
        let notches = js_sys::Reflect::get(&ev, &"wheelDeltaY".into()).ok().and_then(|v| v.as_f64()).unwrap_or(0.0) / 120.0;
        let mouse = ev.delta_mode() != 0 || (ev.delta_x() == 0.0 && notches != 0.0 && notches.fract() == 0.0);
        if ev.ctrl_key() || ev.meta_key() {
            zoom((-ev.delta_y() * 0.01).exp(), ev.client_x() as f64, ev.client_y() as f64);
        } else if mouse {
            zoom((notches.clamp(-4.0, 4.0) * 0.14).exp(), ev.client_x() as f64, ev.client_y() as f64);
        } else {
            view.update(|(x, y, _)| (*x, *y) = (*x - ev.delta_x(), *y - ev.delta_y()));
        }
    };
    let has_view = move |name: &'static str| Signal::derive(move || options.with(|o| o.views.split(',').any(|v| v == name)));
    let flip_view = move |name: &'static str| {
        options.update(|o| {
            let mut on: Vec<&str> = o.views.split(',').filter(|v| !v.is_empty()).collect();
            match on.iter().position(|v| *v == name) {
                Some(at) if on.len() > 1 => {
                    on.remove(at);
                }
                Some(_) => {}
                None => on.push(name),
            }
            // Always in the standard order, whatever was clicked first.
            o.views = VIEWS.iter().filter(|v| on.contains(&v.0)).map(|v| v.0).collect::<Vec<_>>().join(",");
        })
    };
    let only_selected = Signal::derive(move || options.with(|o| !o.ids.is_empty()));
    let dims = Memo::new(move |_| s.watch(|st| st.doc.dims.iter().map(|d| (d.id.clone(), format!("{:?}", d.view))).collect::<Vec<_>>()).unwrap_or_default());
    let save = move |format: Format, name: &'static str| view! { <Item label=name icon=icons::DOWNLOAD on_click=move |_| export(format, vec![], options.get_untracked()) /> };
    view! {
        <div class="drawing">
            <div
                class="desk"
                node_ref=desk
                on:wheel=wheel
                on:pointerdown=move |ev: PointerEvent| {
                    if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                        let _ = el.set_pointer_capture(ev.pointer_id());
                    }
                    grab.set_value(Some((ev.client_x() as f64, ev.client_y() as f64)));
                }
                on:pointermove=move |ev: PointerEvent| {
                    if let Some((x, y)) = grab.get_value() {
                        let (cx, cy) = (ev.client_x() as f64, ev.client_y() as f64);
                        view.update(|v| (v.0, v.1) = (v.0 + cx - x, v.1 + cy - y));
                        grab.set_value(Some((cx, cy)));
                    }
                }
                on:pointerup=move |_| grab.set_value(None)
                on:pointercancel=move |_| grab.set_value(None)
                on:dblclick=move |_| view.set((0.0, 0.0, 1.0))
            >
                {move || match sheet.get() {
                    Some(Ok(url)) => view! {
                        <img
                            class="paper"
                            class:a3=move || options.with(|o| o.sheet == "a3")
                            src=url
                            alt="Technical drawing of the model"
                            draggable="false"
                            style:transform=move || {
                                let (x, y, k) = view.get();
                                format!("translate({x}px, {y}px) scale({k})")
                            }
                        />
                    }
                    .into_any(),
                    Some(Err(e)) => view! { <p class="stage-msg" role="alert"><strong>"No drawing"</strong><span>{e}</span></p> }.into_any(),
                    None => view! { <p class="stage-msg"><span>"Drawing…"</span></p> }.into_any(),
                }}
            </div>
            <div class="dock">
                <div class="bar glass" role="toolbar" aria-label="Drawing">
                    <Menu label="Views" class="wide" above=true trigger=|| view! { {icon(icons::LAYOUT_GRID)}<span class="key-text">"Views"</span> }>
                        <div class="menu-title">"Views on the sheet"</div>
                        {VIEWS.into_iter().map(|(v, name)| view! { <Item label=name checked=has_view(v) keep=true on_click=move |_| flip_view(v) /> }).collect_view()}
                    </Menu>
                    <Segmented label="Sheet" options=vec![("a4", "A4"), ("a3", "A3")] value=Signal::derive(move || if options.with(|o| o.sheet == "a3") { "a3" } else { "a4" }) on_change=move |v: &'static str| options.update(|o| o.sheet = v.into()) />
                    <Menu label="Scale" class="wide keep" above=true trigger=move || view! { <span class="key-text">{move || SCALES.iter().find(|x| x.0 == options.with(|o| o.scale)).map_or("Scale", |x| x.1)}</span>{icon(icons::CHEVRON_DOWN)} }>
                        <div class="menu-title">"Scale"</div>
                        {SCALES.into_iter().map(|(v, name)| view! { <Item label=name checked=Signal::derive(move || options.with(|o| o.scale == v)) on_click=move |_| options.update(|o| o.scale = v) /> }).collect_view()}
                    </Menu>
                    <span class="bar-sep" aria-hidden="true"></span>
                    <Key icon=icons::SQUARE_DASHED_MOUSE_POINTER label="Hidden edges as dashed lines" on=Signal::derive(move || options.with(|o| o.hidden)) on_click=move |_| options.update(|o| o.hidden = !o.hidden) />
                    <Key icon=icons::RULER label="Overall sizes and hole diameters" on=Signal::derive(move || options.with(|o| o.auto_dims)) on_click=move |_| options.update(|o| o.auto_dims = !o.auto_dims) />
                    <Key
                        icon=icons::MOUSE_POINTER_2
                        label=Signal::derive(move || if only_selected.get() { "Drawing the selection only".to_owned() } else { "Draw only the selection".to_owned() })
                        on=only_selected
                        disabled=Signal::derive(move || !only_selected.get() && s.sel.with(Vec::is_empty))
                        on_click=move |_| options.update(|o| o.ids = if o.ids.is_empty() { s.sel.get_untracked().join(",") } else { String::new() })
                    />
                    <Menu label="Dimensions you added" above=true trigger=move || view! { {icon(icons::LIST_TREE)}<span class="key-text">{move || dims.with(Vec::len)}</span> } class="wide">
                        <div class="menu-title">"Your dimensions"</div>
                        {move || {
                            dims.get()
                                .into_iter()
                                .map(|(id, view)| {
                                    let label = format!("{id} · {} view", view.to_lowercase());
                                    view! { <Item label=label icon=icons::TRASH_2 hint="Remove" keep=true on_click=move |_| s.ops("Remove dimension", vec![Op::RemoveDim { id: id.clone() }]) /> }
                                })
                                .collect_view()
                        }}
                        <Show when=move || dims.with(Vec::is_empty)>
                            <p class="menu-note">"None yet. Measure between two points in the 3D view (M) and add the result to the drawing."</p>
                        </Show>
                    </Menu>
                    <span class="bar-sep" aria-hidden="true"></span>
                    <Key icon=icons::MAXIMIZE label=Signal::derive(move || format!("Fit the sheet · {}%", fmt((view.get().2 * 100.0).round()))) on_click=move |_| view.set((0.0, 0.0, 1.0)) />
                    <Menu label="Export the drawing" class="wide primary" above=true trigger=|| view! { {icon(icons::DOWNLOAD)}<span class="key-text">"Export"</span> }>
                        {save(Format::Pdf, "PDF")}
                        {save(Format::Svg, "SVG")}
                        {save(Format::Dxf, "DXF")}
                    </Menu>
                </div>
            </div>
        </div>
    }
}
