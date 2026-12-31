//! The controls every panel is made of: icon keys, menus, tooltips, and fields that take numbers or formulas.

use leptos::{ev, html, portal::Portal, prelude::*};
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::{Element, HtmlElement, KeyboardEvent, Node, PointerEvent};
use yard_model::Num;

use crate::{icons, store::store};

pub fn icon(d: &'static str) -> impl IntoView {
    view! { <svg class="ic" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" inner_html=d></svg> }
}

fn no() -> Signal<bool> {
    Signal::stored(false)
}

/// A square icon button. `on` sinks it; the tooltip shows `label` and `shortcut`.
#[component]
pub fn Key(
    icon: &'static str,
    #[prop(into)] label: Signal<String>,
    #[prop(optional)] shortcut: &'static str,
    #[prop(into, default = no())] on: Signal<bool>,
    #[prop(into, default = no())] disabled: Signal<bool>,
    #[prop(optional)] class: &'static str,
    #[prop(into)] on_click: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class=format!("key {class}")
            aria-label=move || label.get()
            aria-pressed=move || on.get().to_string()
            data-tip=move || label.get()
            data-key=shortcut
            disabled=move || disabled.get()
            on:click=move |_| on_click.run(())
        >
            {self::icon(icon)}
        </button>
    }
}

/// A floating surface by `anchor`, outside any clipping parent. Closes on Escape, on a click elsewhere and when a menu item is chosen.
#[component]
pub fn Popover(open: RwSignal<bool>, anchor: NodeRef<html::Button>, #[prop(optional)] above: bool, #[prop(optional)] class: &'static str, children: ChildrenFn) -> impl IntoView {
    let pop = NodeRef::<html::Div>::new();
    let children = StoredValue::new(children);
    let place = move || {
        let (Some(a), Some(p)) = (anchor.get_untracked(), pop.get_untracked()) else { return };
        let window = web_sys::window().expect("a window");
        let (vw, vh) = (window.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(800.0), window.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(600.0));
        let (r, w, h) = (a.get_bounding_client_rect(), p.offset_width() as f64, p.offset_height() as f64);
        let x = (r.left() + r.width() / 2.0 - w / 2.0).min(vw - w - 8.0).max(8.0);
        let (up, down) = (r.top() - h - 10.0, r.bottom() + 8.0);
        let y = if (above && up >= 8.0) || down + h > vh - 8.0 { up.max(8.0) } else { down };
        let style = HtmlElement::style(&p);
        let _ = style.set_property("left", &format!("{}px", x.round()));
        let _ = style.set_property("top", &format!("{}px", y.round()));
        let _ = style.set_property("visibility", "visible");
    };
    Effect::new(move |_| {
        if open.get() && pop.get().is_some() {
            place();
            if let Some(p) = pop.get_untracked() {
                let first = p.query_selector("[autofocus], [role^=menuitem]:not(:disabled)").ok().flatten().and_then(|e| e.dyn_into::<HtmlElement>().ok());
                let _ = first.unwrap_or_else(|| p.into()).focus();
            }
        }
    });
    let outside = window_event_listener(ev::pointerdown, move |ev| {
        if !open.get_untracked() {
            return;
        }
        let target = ev.target().and_then(|t| t.dyn_into::<Node>().ok());
        let within = |el: Option<Element>| el.is_some_and(|el| el.contains(target.as_ref()));
        if !within(pop.get_untracked().map(Into::into)) && !within(anchor.get_untracked().map(Into::into)) {
            open.set(false);
        }
    });
    on_cleanup(move || outside.remove());
    let keys = move |ev: KeyboardEvent| {
        let Some(p) = pop.get_untracked() else { return };
        match ev.key().as_str() {
            "Escape" => {
                ev.stop_propagation();
                open.set(false);
                if let Some(a) = anchor.get_untracked() {
                    let _ = a.focus();
                }
            }
            key @ ("ArrowDown" | "ArrowUp") => {
                let Ok(items) = p.query_selector_all("[role^=menuitem]:not(:disabled)") else { return };
                if items.length() == 0 {
                    return;
                }
                ev.prevent_default();
                let active = web_sys::window().and_then(|w| w.document()).and_then(|d| d.active_element());
                let at = (0..items.length()).find(|i| items.item(*i).map(|n| n.unchecked_into::<Element>()) == active);
                let next = match (at, key) {
                    (Some(i), "ArrowDown") => (i + 1) % items.length(),
                    (Some(i), _) => (i + items.length() - 1) % items.length(),
                    (None, "ArrowDown") => 0,
                    (None, _) => items.length() - 1,
                };
                if let Some(item) = items.item(next) {
                    let _ = item.unchecked_into::<HtmlElement>().focus();
                }
            }
            _ => {}
        }
    };
    let chosen = move |ev: ev::MouseEvent| {
        let item = ev.target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|e| e.closest("[role^=menuitem]").ok().flatten());
        if item.is_some_and(|i| !i.has_attribute("data-keep")) {
            open.set(false);
        }
    };
    view! {
        <Show when=move || open.get()>
            <Portal>
                <div node_ref=pop class=format!("pop {class}") tabindex="-1" style="visibility:hidden" on:keydown=keys on:click=chosen>
                    {children.read_value()()}
                </div>
            </Portal>
        </Show>
    }
}

/// A button that opens a menu or a small panel.
#[component]
pub fn Menu(
    #[prop(into)] label: Signal<String>,
    #[prop(optional)] class: &'static str,
    #[prop(optional)] pop_class: &'static str,
    #[prop(optional)] above: bool,
    #[prop(optional)] shortcut: &'static str,
    #[prop(into, default = no())] disabled: Signal<bool>,
    #[prop(optional, into)] open: Option<RwSignal<bool>>,
    #[prop(into)] trigger: ViewFn,
    children: ChildrenFn,
) -> impl IntoView {
    let open = open.unwrap_or_else(|| RwSignal::new(false));
    let anchor = NodeRef::<html::Button>::new();
    view! {
        <button
            type="button"
            node_ref=anchor
            class=format!("key {class}")
            aria-haspopup="true"
            aria-expanded=move || open.get().to_string()
            aria-label=move || label.get()
            data-tip=move || (!open.get()).then(|| label.get())
            data-key=shortcut
            disabled=move || disabled.get()
            on:click=move |_| open.update(|o| *o = !*o)
        >
            {trigger.run()}
        </button>
        <Popover open anchor above class=pop_class>
            {children()}
        </Popover>
    }
}

/// A row of a menu.
#[component]
pub fn Item(
    #[prop(into)] label: Signal<String>,
    #[prop(optional)] icon: Option<&'static str>,
    #[prop(optional)] shortcut: &'static str,
    #[prop(optional, into)] hint: Option<Signal<String>>,
    #[prop(optional, into)] tip: String,
    /// Shows a tick when true; leaves room for one when given at all.
    #[prop(optional, into)]
    checked: Option<Signal<bool>>,
    #[prop(into, default = no())] disabled: Signal<bool>,
    #[prop(optional)] danger: bool,
    #[prop(optional)] keep: bool,
    #[prop(into)] on_click: Callback<()>,
) -> impl IntoView {
    let role = if checked.is_some() { "menuitemcheckbox" } else { "menuitem" };
    view! {
        <button type="button" role=role class="mi" class:danger=danger data-keep=keep.then_some("") data-tip=(!tip.is_empty()).then_some(tip) aria-checked=move || checked.map(|c| c.get().to_string()) disabled=move || disabled.get() on:click=move |_| on_click.run(())>
            <span class="mi-ic">
                {move || match (checked, icon) {
                    (Some(c), _) => c.get().then(|| self::icon(icons::CHECK)).into_any(),
                    (None, Some(d)) => self::icon(d).into_any(),
                    _ => ().into_any(),
                }}
            </span>
            <span class="mi-label">{move || label.get()}</span>
            {hint.map(|h| view! { <span class="mi-hint">{move || h.get()}</span> })}
            {(!shortcut.is_empty()).then(|| view! { <kbd>{shortcut}</kbd> })}
        </button>
    }
}

/// One tooltip for the whole app: any element with `data-tip` (and `data-key` for its shortcut) gets it on hover and on keyboard focus.
pub fn install_tooltips() {
    let document = web_sys::window().and_then(|w| w.document()).expect("a document");
    let tip: HtmlElement = document.create_element("div").expect("a div").unchecked_into();
    tip.set_class_name("tip");
    let _ = tip.set_attribute("role", "tooltip");
    let _ = document.body().expect("a body").append_child(&tip);
    let show = {
        let tip = tip.clone();
        move |target: Option<web_sys::EventTarget>| {
            let owner = target.and_then(|t| t.dyn_into::<Element>().ok()).and_then(|e| e.closest("[data-tip]").ok().flatten());
            let Some((owner, text)) = owner.and_then(|o| o.get_attribute("data-tip").filter(|t| !t.is_empty()).map(|t| (o, t))) else {
                tip.class_list().remove_1("on").ok();
                return;
            };
            tip.set_text_content(Some(&text));
            if let Some(key) = owner.get_attribute("data-key").filter(|k| !k.is_empty()) {
                let kbd = web_sys::window().and_then(|w| w.document()).and_then(|d| d.create_element("kbd").ok()).expect("a kbd");
                kbd.set_text_content(Some(&key));
                let _ = tip.append_child(&kbd);
            }
            let window = web_sys::window().expect("a window");
            let (vw, vh) = (window.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(800.0), window.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(600.0));
            let (r, w, h) = (owner.get_bounding_client_rect(), tip.offset_width() as f64, tip.offset_height() as f64);
            let x = (r.left() + r.width() / 2.0 - w / 2.0).min(vw - w - 6.0).max(6.0);
            // Above things in the lower half, below those in the upper.
            let y = if r.top() > vh / 2.0 { r.top() - h - 8.0 } else { r.bottom() + 8.0 };
            let _ = tip.style().set_property("left", &format!("{}px", x.round()));
            let _ = tip.style().set_property("top", &format!("{}px", y.round()));
            tip.class_list().add_1("on").ok();
        }
    };
    let listen = |name: &str, f: Box<dyn FnMut(web_sys::Event)>| {
        let closure = Closure::wrap(f);
        let _ = document.add_event_listener_with_callback_and_bool(name, closure.as_ref().unchecked_ref(), true);
        closure.forget();
    };
    let over = show.clone();
    listen("pointerover", Box::new(move |ev| over(ev.target())));
    let focus = show.clone();
    listen(
        "focusin",
        Box::new(move |ev| {
            let keyboard = ev.target().and_then(|t| t.dyn_into::<Element>().ok()).is_some_and(|e| e.matches(":focus-visible").unwrap_or(false));
            focus(if keyboard { ev.target() } else { None });
        }),
    );
    for name in ["pointerdown", "focusout", "keydown", "wheel"] {
        let hide = show.clone();
        listen(name, Box::new(move |_| hide(None)));
    }
}

/// A field for a dimension: takes a number or a formula over the parameters, shows what a formula works out to,
/// steps with the arrow keys and scrubs when its label is dragged. `on_commit` gets the value and whether more of the same gesture follow.
#[component]
pub fn NumField(
    #[prop(into)] label: String,
    #[prop(into)] title: String,
    #[prop(into)] value: Signal<Option<Num>>,
    #[prop(optional)] unit: &'static str,
    #[prop(default = 1.0)] step: f64,
    #[prop(optional)] whole: bool,
    #[prop(into)] on_commit: Callback<(Num, bool)>,
) -> impl IntoView {
    let s = store();
    let draft = RwSignal::new(None::<String>);
    let problem = RwSignal::new(None::<String>);
    let scrub = StoredValue::new(None::<(f64, Num)>);
    // Numbers show to three decimals; the stored value keeps all of them unless the field is edited.
    let shown = move |n: Option<Num>| match n {
        Some(Num::Val(v)) => crate::store::fmt(v),
        Some(n) => n.to_string(),
        None => String::new(),
    };
    let text = move || draft.get().unwrap_or_else(|| shown(value.get()));
    let worked = move || match value.get() {
        Some(n @ Num::Expr(_)) if draft.with(Option::is_none) => Some(s.env.with(|env| env.get(&n)).map_or_else(|_| "= ?".to_owned(), |v| format!("= {}", crate::store::fmt(v)))),
        _ => None,
    };
    let commit = move |text: String, live: bool| {
        let text = text.trim().to_owned();
        if text.is_empty() || (!live && text == shown(value.get_untracked())) {
            draft.set(None);
            return problem.set(None);
        }
        let mut num = Num::parse(&text);
        match s.env.with_untracked(|env| env.get(&num)) {
            Err(e) => return problem.set(Some(e.to_string())),
            Ok(v) if whole && matches!(num, Num::Val(_)) => num = Num::Val(v.round()),
            Ok(_) => {}
        }
        problem.set(None);
        if !live {
            draft.set(None);
        }
        if value.with_untracked(|old| old.as_ref() != Some(&num)) {
            on_commit.run((num, live));
        }
    };
    let nudge = move |by: f64| {
        let from = draft.get_untracked().map(|t| Num::parse(&t)).or_else(|| value.get_untracked()).unwrap_or(Num::ZERO);
        let next = from.plus(by);
        draft.set(Some(next.to_string()));
        commit(next.to_string(), true);
    };
    let keys = move |ev: KeyboardEvent| {
        let factor = if ev.shift_key() { 10.0 } else if ev.alt_key() && !whole { 0.1 } else { 1.0 };
        match ev.key().as_str() {
            // What can't be worked out stays in the field, marked, to be corrected.
            "Enter" => commit(event_target_value(&ev), false),
            "Escape" => {
                ev.stop_propagation();
                draft.set(None);
                problem.set(None);
                if let Some(el) = ev.target().and_then(|t| t.dyn_into::<HtmlElement>().ok()) {
                    let _ = el.blur();
                }
            }
            "ArrowUp" => {
                ev.prevent_default();
                nudge(step * factor);
            }
            "ArrowDown" => {
                ev.prevent_default();
                nudge(-step * factor);
            }
            _ => {}
        }
    };
    let scrub_start = move |ev: PointerEvent| {
        let Some(from) = value.get_untracked() else { return };
        if let Some(el) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) {
            let _ = el.set_pointer_capture(ev.pointer_id());
        }
        ev.prevent_default();
        scrub.set_value(Some((ev.client_x() as f64, from)));
    };
    let scrub_move = move |ev: PointerEvent| {
        let Some((x, from)) = scrub.get_value() else { return };
        let steps = ((ev.client_x() as f64 - x) / 4.0).round() * if ev.shift_key() { 10.0 } else { 1.0 };
        let next = from.plus(steps * step);
        if draft.with_untracked(|d| d.as_deref() != Some(&next.to_string())) {
            draft.set(Some(next.to_string()));
            commit(next.to_string(), true);
        }
    };
    let scrub_end = move |_: PointerEvent| {
        if scrub.get_value().is_some() {
            scrub.set_value(None);
            draft.set(None);
        }
    };
    let label_title = title.clone();
    view! {
        <label class="num" class:bad=move || problem.with(Option::is_some) class:formula=move || worked().is_some() data-tip=move || problem.get()>
            <span class="num-l" data-tip=format!("{label_title}: drag to change") on:pointerdown=scrub_start on:pointermove=scrub_move on:pointerup=scrub_end on:pointercancel=scrub_end>
                {label}
            </span>
            <input
                type="text"
                inputmode="decimal"
                spellcheck="false"
                autocomplete="off"
                aria-label=title
                aria-invalid=move || problem.with(Option::is_some).to_string()
                disabled=move || value.with(Option::is_none)
                prop:value=text
                on:input=move |ev| draft.set(Some(event_target_value(&ev)))
                on:focus=move |ev| {
                    if let Some(el) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                        el.select();
                    }
                }
                on:blur=move |ev| {
                    if draft.with_untracked(Option::is_some) {
                        commit(event_target_value(&ev), false);
                        draft.set(None);
                        problem.set(None);
                    }
                }
                on:keydown=keys
            />
            <span class="num-u">{move || worked().unwrap_or_else(|| unit.to_owned())}</span>
        </label>
    }
}

/// A one-line text field that commits on Enter or when it loses focus.
#[component]
pub fn TextField(#[prop(into)] title: String, #[prop(into)] value: Signal<String>, #[prop(optional)] placeholder: &'static str, #[prop(optional)] class: &'static str, #[prop(into)] on_commit: Callback<String>) -> impl IntoView {
    let commit = move |text: String| {
        if value.with_untracked(|old| *old != text) {
            on_commit.run(text);
        }
    };
    view! {
        <input
            type="text"
            class=format!("text {class}")
            spellcheck="false"
            autocomplete="off"
            aria-label=title
            placeholder=placeholder
            prop:value=move || value.get()
            on:blur=move |ev| commit(event_target_value(&ev))
            on:keydown=move |ev: KeyboardEvent| match ev.key().as_str() {
                "Enter" => {
                    if let Some(el) = ev.target().and_then(|t| t.dyn_into::<HtmlElement>().ok()) {
                        let _ = el.blur();
                    }
                }
                "Escape" => {
                    ev.stop_propagation();
                    if let Some(el) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                        el.set_value(&value.get_untracked());
                        let _ = el.blur();
                    }
                }
                _ => {}
            }
        />
    }
}

/// An on/off switch with its label; `tip` says more in the tooltip, with `shortcut`.
#[component]
pub fn Switch(#[prop(into)] label: String, #[prop(optional)] tip: &'static str, #[prop(optional)] shortcut: &'static str, #[prop(into)] on: Signal<bool>, #[prop(into)] on_change: Callback<bool>) -> impl IntoView {
    view! {
        <button type="button" role="switch" class="switch" aria-checked=move || on.get().to_string() data-tip=(!tip.is_empty()).then_some(tip) data-key=shortcut on:click=move |_| on_change.run(!on.get_untracked())>
            <span class="switch-label">{label}</span>
            <span class="switch-track" aria-hidden="true"><i></i></span>
        </button>
    }
}

/// A choice among a few, as one sunk row of buttons.
#[component]
pub fn Segmented<T: Copy + PartialEq + Send + Sync + 'static>(#[prop(into)] label: String, options: Vec<(T, &'static str)>, #[prop(into)] value: Signal<T>, #[prop(into)] on_change: Callback<T>) -> impl IntoView {
    view! {
        <div class="seg" role="radiogroup" aria-label=label>
            {options
                .into_iter()
                .map(|(option, name)| {
                    view! {
                        <button type="button" role="radio" aria-checked=move || (value.get() == option).to_string() on:click=move |_| on_change.run(option)>
                            {name}
                        </button>
                    }
                })
                .collect_view()}
        </div>
    }
}

/// A native select, styled: `options` are (value, label).
#[component]
pub fn Choice(#[prop(into)] title: String, #[prop(into)] options: Signal<Vec<(String, String)>>, #[prop(into)] value: Signal<String>, #[prop(into)] on_change: Callback<String>) -> impl IntoView {
    view! {
        <span class="choice">
            <select aria-label=title prop:value=move || value.get() on:change=move |ev| on_change.run(event_target_value(&ev))>
                {move || {
                    let now = value.get();
                    options.get().into_iter().map(|(v, name)| view! { <option value=v.clone() selected=v == now>{name}</option> }).collect_view()
                }}
            </select>
            {icon(icons::CHEVRON_DOWN)}
        </span>
    }
}

/// Listens on `target` with the right to stop what the browser would do itself, which wheel and gesture listeners on a window lack by default.
pub fn listen<E: wasm_bindgen::convert::FromWasmAbi + 'static>(target: &web_sys::EventTarget, name: &str, f: impl Fn(E) + 'static) {
    let f = Closure::<dyn FnMut(E)>::new(f);
    let options = web_sys::AddEventListenerOptions::new();
    options.set_passive(false);
    let _ = target.add_event_listener_with_callback_and_add_event_listener_options(name, f.as_ref().unchecked_ref(), &options);
    f.forget();
}

/// WebKit reports a trackpad pinch as gesture events, and magnifies the page unless they are taken.
/// `f` gets the change of the fingers' distance since the last event, and where; the innermost target that listens takes the pinch.
pub fn on_pinch(target: &web_sys::EventTarget, f: impl Fn(f64, f64, f64) + 'static) {
    let last = std::rc::Rc::new(std::cell::Cell::new(1.0_f64));
    let f = std::rc::Rc::new(f);
    for name in ["gesturestart", "gesturechange", "gestureend"] {
        let (last, f) = (last.clone(), f.clone());
        listen(target, name, move |ev: web_sys::Event| {
            if ev.default_prevented() {
                return;
            }
            ev.prevent_default();
            let read = |key: &str| js_sys::Reflect::get(&ev, &key.into()).ok().and_then(|v| v.as_f64());
            let scale = read("scale").filter(|s| *s > 0.0).unwrap_or(1.0);
            if name == "gesturechange" {
                f(scale / last.get(), read("clientX").unwrap_or(0.0), read("clientY").unwrap_or(0.0));
            }
            last.set(if name == "gesturechange" { scale } else { 1.0 });
        });
    }
}
