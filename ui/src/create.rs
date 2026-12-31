//! The Create panel: a picture from words, a 3D model from a picture. Both run on fal and cost credits, so nothing here starts by itself.

use leptos::{html, prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;
use yard_model::{AssetKind, Engine, Generate, Job, JobStatus, Num};

use crate::{
    actions, icons, net,
    store::{fmt, store},
    widgets::{NumField, Segmented, Switch, icon},
};

fn picture(name: &str) -> String {
    format!("/api/assets/{}", net::encode(name))
}

fn generate(request: Generate) {
    let s = store();
    spawn_local(async move {
        if let Err(e) = net::post::<Job>("/api/generate", &request).await {
            s.error(e);
        }
    });
}

fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[component]
pub fn Create() -> impl IntoView {
    let s = store();
    let prompt = RwSignal::new(String::new());
    let printable = RwSignal::new(true);
    let engine = RwSignal::new(Engine::Tripo);
    let height = RwSignal::new(60.0);
    let pictures = Memo::new(move |_| s.watch(|st| st.assets.iter().filter(|a| a.kind == AssetKind::Image).map(|a| a.name.clone()).rev().collect::<Vec<_>>()).unwrap_or_default());
    let jobs = Memo::new(move |_| s.watch(|st| st.jobs.iter().rev().cloned().collect::<Vec<_>>()).unwrap_or_default());
    // Seconds since the epoch, ticking while a job runs, for their elapsed times.
    let now = RwSignal::new(js_sys::Date::now() / 1000.0);
    if let Ok(tick) = set_interval_with_handle(move || now.set(js_sys::Date::now() / 1000.0), std::time::Duration::from_secs(1)) {
        on_cleanup(move || tick.clear());
    }
    let file = NodeRef::<html::Input>::new();
    let upload = move |ev: leptos::ev::Event| {
        let Some(input) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) else { return };
        if let Some(list) = input.files() {
            actions::take_files((0..list.length()).filter_map(|i| list.get(i)).collect(), None);
        }
        input.set_value("");
    };
    let thumb = move |name: String| {
        let name = StoredValue::new(name);
        let chosen = move || s.picture.with(|p| p.as_ref() == Some(&name.get_value()));
        let reference = move || s.refs.with(|r| r.contains(&name.get_value()));
        view! {
            <li class="thumb" class:chosen=chosen>
                <button type="button" class="thumb-pick" aria-label=format!("Use {} for the 3D model", name.get_value()) aria-pressed=move || chosen().to_string() on:click=move |_| s.picture.set(Some(name.get_value()))>
                    <img src=picture(&name.get_value()) alt="" loading="lazy" />
                </button>
                <button
                    type="button"
                    class="thumb-ref"
                    class:on=reference
                    aria-label="Use as a reference for a new picture"
                    aria-pressed=move || reference().to_string()
                    data-tip=move || if reference() { "A reference: click to drop it" } else { "Use as a reference for a new picture" }
                    on:click=move |_| {
                        s.refs.update(|r| match r.iter().position(|n| *n == name.get_value()) {
                            Some(at) => {
                                r.remove(at);
                            }
                            None => r.push(name.get_value()),
                        })
                    }
                >
                    {move || icon(if reference() { icons::CHECK } else { icons::PLUS })}
                </button>
            </li>
        }
    };
    let job = move |job: Job| {
        let (title, detail) = match &job.request {
            Generate::Image { prompt, .. } => ("Picture", prompt.clone()),
            Generate::Model { image, engine, height } => ("3D model", format!("{image} · {engine:?} · {} mm", fmt(*height))),
        };
        let started = job.started;
        let time = move || match (job.status, job.seconds) {
            (JobStatus::Running, _) => clock((now.get() as u64).saturating_sub(started)),
            (_, Some(seconds)) => clock(seconds),
            _ => String::new(),
        };
        let (asset, node, model) = (job.asset.clone(), job.node.clone(), matches!(job.request, Generate::Model { .. }));
        let open = move |_| {
            if let Some(id) = &node {
                s.select_in_tree(id, false);
            } else if let Some(name) = asset.as_ref().filter(|_| !model) {
                s.picture.set(Some(name.clone()));
            }
        };
        let shown = job.asset.clone().filter(|_| !model);
        view! {
            <li class="job" class:failed=job.status == JobStatus::Failed class:running=job.status == JobStatus::Running>
                <button type="button" class="job-main" on:click=open disabled=job.status != JobStatus::Done>
                    <span class="job-pic">
                        {match (shown, job.status) {
                            (Some(name), _) => view! { <img src=picture(&name) alt="" /> }.into_any(),
                            (_, JobStatus::Running) => view! { <span class="spin">{icon(icons::LOADER_CIRCLE)}</span> }.into_any(),
                            (_, JobStatus::Failed) => icon(icons::TRIANGLE_ALERT).into_any(),
                            _ => icon(icons::SHAPE_BOX).into_any(),
                        }}
                    </span>
                    <span class="job-text">
                        <strong>
                            {title}
                            <em>{match job.status { JobStatus::Running => "Running", JobStatus::Done => "Done", JobStatus::Failed => "Failed" }}" · "{time}</em>
                        </strong>
                        <span>{detail}</span>
                        {job.error.clone().map(|e| view! { <span class="job-err" role="alert">{e}</span> })}
                    </span>
                </button>
                {(job.status == JobStatus::Running).then(|| view! { <i class="run"></i> })}
            </li>
        }
    };
    view! {
        <p class="credit">{icon(icons::INFO)}<span>"Generating runs on fal and uses your fal credits. Nothing is sent until you press a button."</span></p>
        <section class="group">
            <h3>"1 · Picture"</h3>
            <textarea class="text area" aria-label="Describe the object" placeholder="A small desk organiser shaped like a fox…" rows="3" prop:value=move || prompt.get() on:input=move |ev| prompt.set(event_target_value(&ev))></textarea>
            {move || {
                let refs = s.refs.get();
                (!refs.is_empty()).then(|| view! {
                    <div class="refs">
                        <span>"From"</span>
                        {refs
                            .into_iter()
                            .map(|name| {
                                let drop = name.clone();
                                view! {
                                    <button type="button" class="ref" aria-label=format!("Drop reference {name}") data-tip="Click to drop this reference" on:click=move |_| s.refs.update(|r| r.retain(|n| *n != drop))>
                                        <img src=picture(&name) alt="" />
                                    </button>
                                }
                            })
                            .collect_view()}
                    </div>
                })
            }}
            <Switch label="Make it printable: one whole object, plain background" on=printable on_change=move |on: bool| printable.set(on) />
            <button
                type="button"
                class="btn primary"
                disabled=move || prompt.with(|p| p.trim().is_empty())
                on:click=move |_| generate(Generate::Image { prompt: prompt.get_untracked().trim().to_owned(), from: s.refs.get_untracked(), printable: printable.get_untracked() })
            >
                {icon(icons::SPARKLES)}
                "Generate picture"
            </button>
        </section>
        <section class="group">
            <h3>
                "Pictures"
                <button type="button" class="key add" aria-label="Upload a picture" data-tip="Upload a picture" on:click=move |_| {
                    if let Some(input) = file.get_untracked() {
                        input.click();
                    }
                }>{icon(icons::UPLOAD)}</button>
            </h3>
            <input node_ref=file type="file" accept="image/png,image/jpeg,image/webp" multiple hidden on:change=upload />
            <ul class="thumbs"><For each=move || pictures.get() key=|n| n.clone() children=thumb /></ul>
            <Show when=move || pictures.with(Vec::is_empty)>
                <p class="pane-note">"Generate a picture, drop one anywhere, or paste one from the clipboard."</p>
            </Show>
        </section>
        <section class="group">
            <h3>"2 · 3D model"</h3>
            {move || match s.picture.get() {
                Some(name) => view! { <div class="chosen-pic"><img src=picture(&name) alt="The picture to model" /></div> }.into_any(),
                None => view! { <p class="pane-note">"Pick a picture above to turn it into a model."</p> }.into_any(),
            }}
            <div class="row">
                <span class="row-l">"Engine"</span>
                <Segmented label="Engine" options=vec![(Engine::Tripo, "Tripo"), (Engine::Hunyuan, "Hunyuan"), (Engine::Trellis, "Trellis")] value=engine on_change=move |e: Engine| engine.set(e) />
            </div>
            <div class="row">
                <span class="row-l">"Height"</span>
                <NumField label="" title="Height of the model" unit="mm" step=5.0 value=Signal::derive(move || Some(Num::Val(height.get()))) on_commit=move |(n, _): (Num, bool)| {
                    if let Some(v) = s.env.with_untracked(|env| env.get(&n).ok()).filter(|v| *v > 0.0) {
                        height.set(v);
                    }
                } />
            </div>
            <button
                type="button"
                class="btn primary"
                disabled=move || s.picture.with(Option::is_none)
                on:click=move |_| {
                    if let Some(image) = s.picture.get_untracked() {
                        generate(Generate::Model { image, engine: engine.get_untracked(), height: height.get_untracked() });
                    }
                }
            >
                {icon(icons::SHAPE_BOX)}
                "Make 3D model"
            </button>
        </section>
        <Show when=move || !jobs.with(Vec::is_empty)>
            <section class="group">
                <h3>"Generations"</h3>
                <ul class="jobs">{move || jobs.get().into_iter().map(job).collect_view()}</ul>
            </section>
        </Show>
    }
}
