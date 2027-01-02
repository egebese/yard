//! The HTTP server behind the editor and the CLI. See API.md.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use axum::body::Bytes;
use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, Request, State as Shared};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{broadcast, mpsc, watch};
use yard_kernel::{Kernel, Piece};
use yard_model::*;
use yard_render::Renderer;

use crate::project::{self, Project};
use crate::render::{self, RenderOptions};
use crate::{fal, mcp, printing, slicer};

pub struct App {
    project: Mutex<Project>,
    /// The latest `State` as JSON, for every open editor.
    state: watch::Sender<Utf8Bytes>,
    pub(crate) view: broadcast::Sender<Utf8Bytes>,
    renderer: Mutex<Option<Renderer>>,
    hosts: Mutex<Vec<mpsc::Sender<Utf8Bytes>>>,
    recordings: Mutex<Recordings>,
    lightenings: Mutex<Lightenings>,
    pub desk: printing::Desk,
    /// What fal is doing, or has done, for projects that were open before.
    pub away: Mutex<HashMap<PathBuf, Vec<Job>>>,
}

/// A search for a lighter part, that runs beside everything else.
struct Lightening {
    id: String,
    state: Mutex<LightenState>,
    stop: AtomicBool,
    /// When someone last asked how far it is.
    asked: Mutex<Instant>,
}

/// The last searches, by id. Only one goes on at a time: each takes all of the machine.
#[derive(Default)]
struct Lightenings {
    made: u64,
    kept: VecDeque<Arc<Lightening>>,
}

impl Lightenings {
    fn start(&mut self, path: String, rev: u64) -> Arc<Lightening> {
        self.kept.iter().for_each(|l| l.stop.store(true, Ordering::Relaxed));
        self.made += 1;
        let id = self.made.to_string();
        let state = LightenState { id: id.clone(), path, rev, running: true, ..LightenState::default() };
        let run = Arc::new(Lightening { id, state: Mutex::new(state), stop: AtomicBool::new(false), asked: Mutex::new(Instant::now()) });
        self.kept.push_back(run.clone());
        if self.kept.len() > 4 {
            self.kept.pop_front();
        }
        run
    }

    fn find(&self, id: &str) -> Option<Arc<Lightening>> {
        self.kept.iter().find(|l| l.id == id).cloned()
    }
}

impl Lightening {
    fn state(&self) -> MutexGuard<'_, LightenState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The last results of the tests that are too big for JSON, encoded, by id. Clients fetch theirs right away.
#[derive(Default)]
struct Recordings {
    made: u64,
    kept: VecDeque<(String, Vec<u8>)>,
}

impl App {
    fn new(project: Project) -> Arc<Self> {
        Arc::new(Self {
            project: Mutex::new(project),
            state: watch::channel(Utf8Bytes::default()).0,
            view: broadcast::channel(16).0,
            renderer: Mutex::new(None),
            hosts: Mutex::default(),
            recordings: Mutex::default(),
            lightenings: Mutex::default(),
            away: Mutex::default(),
            desk: Default::default(),
        })
    }
    fn record(&self, bytes: Vec<u8>) -> String {
        let mut r = self.recordings.lock().unwrap_or_else(|e| e.into_inner());
        r.made += 1;
        let id = r.made.to_string();
        r.kept.push_back((id.clone(), bytes));
        if r.kept.len() > 12 {
            r.kept.pop_front();
        }
        id
    }
    fn recording(&self, id: &str) -> Option<Vec<u8>> {
        self.recordings.lock().unwrap_or_else(|e| e.into_inner()).kept.iter().find(|(i, _)| i == id).map(|(_, b)| b.clone())
    }
    fn lightenings(&self) -> MutexGuard<'_, Lightenings> {
        self.lightenings.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// What a test needs of the project, which stays free for edits while the test runs.
    fn stage(&self) -> anyhow::Result<(u64, Doc, Vec<Piece>)> {
        let p = &mut *self.project();
        Ok((p.rev(), p.doc.clone(), p.kernel.pieces(&p.doc)?))
    }
    pub fn project(&self) -> MutexGuard<'_, Project> {
        // A panic in a request leaves the project as it was before it: changes are swapped in whole.
        self.project.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn hosts(&self) -> MutexGuard<'_, Vec<mpsc::Sender<Utf8Bytes>>> {
        self.hosts.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn has_agent(&self) -> bool {
        !self.hosts().is_empty()
    }
    fn has_clients(&self) -> bool {
        self.view.receiver_count() > 0 || self.has_agent()
    }
    pub fn publish(&self) {
        let project = self.project();
        self.publish_locked(&project);
    }
    /// Lets open editors see what an agent does.
    fn live(&self, live: Watch) {
        let _ = self.view.send(serde_json::to_string(&WatchMessage { live }).expect("a message serialises").into());
    }
    fn publish_locked(&self, project: &Project) {
        let state = project.state(self.has_agent());
        self.state.send_replace(serde_json::to_string(&state).expect("a state serialises").into());
    }
}

pub(crate) struct Fail(pub(crate) StatusCode, pub(crate) String);

impl<E: Into<anyhow::Error>> From<E> for Fail {
    fn from(e: E) -> Self {
        Fail(StatusCode::BAD_REQUEST, format!("{:#}", e.into()))
    }
}

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        (self.0, Json(Failure { error: self.1 })).into_response()
    }
}

pub(crate) type Answer<T> = Result<T, Fail>;
pub(crate) type Ctx = Shared<Arc<App>>;

/// Runs work that takes the project or the kernel off the async threads.
pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Answer<T> {
    match tokio::task::spawn_blocking(f).await {
        Ok(r) => Ok(r?),
        Err(_) => Err(Fail(StatusCode::INTERNAL_SERVER_ERROR, "Yard failed inside; the project is unchanged".into())),
    }
}

pub async fn serve(port: u16) -> anyhow::Result<()> {
    // The port decides which of two servers started at once goes on, before either touches a project. Clients wait in line until it answers.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.with_context(|| format!("can't listen on port {port}"))?;
    slicer::clear();
    // One that can't be opened must not keep the others from the user.
    let latest = project::list().iter().find_map(|p| Project::open(p.path.as_ref()).inspect_err(|e| eprintln!("{e:#}")).ok());
    let project = latest.map_or_else(|| Project::create("First project"), Ok)?;
    let app = App::new(project);
    printing::start(&app);
    app.publish();
    let router = router(app, port, version()?);
    eprintln!("Yard on http://127.0.0.1:{port}");
    axum::serve(listener, router).await?;
    Ok(())
}

// Hash once, before an installer can replace the running binary on disk.
fn version() -> anyhow::Result<ServerVersion> {
    let mut file = std::fs::File::open(std::env::current_exe()?)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    Ok(ServerVersion { build: format!("{:x}", hash.finalize()), home: std::path::absolute(project::home())?.display().to_string() })
}

fn router(app: Arc<App>, port: u16, version: ServerVersion) -> Router {
    Router::new()
        .merge(mcp::routes(port))
        .route("/ws", get(socket))
        .route("/ws/host", get(host))
        .route("/api/version", get(move || async move { Json(version) }))
        .route("/api/state", get(state))
        .route("/api/mesh/{hash}", get(mesh))
        .route("/api/ops", post(ops))
        .route("/api/undo", post(undo))
        .route("/api/redo", post(redo))
        .route("/api/versions", get(versions))
        .route("/api/restore", post(restore))
        .route("/api/stop", post(stop))
        .route("/api/selection", post(selection))
        .route("/api/show", post(show))
        .route("/api/assets", post(upload))
        .route("/api/assets/{name}", get(asset))
        .route("/api/import", post(import))
        .route("/api/generate", post(generate))
        .route("/api/agent", post(ask_agent))
        .route("/api/geometry/{id}", get(geometry))
        .route("/api/check", get(check))
        .route("/api/simulate", post(simulate))
        .route("/api/test/load", post(test_load))
        .route("/api/test/load/{id}", get(recording))
        .route("/api/lighten", post(lighten))
        .route("/api/lighten/{id}", get(lightening).delete(stop_lightening))
        .route("/api/test/shake", post(test_shake))
        .route("/api/test/shake/{id}", get(recording))
        .route("/api/test/tip", post(test_tip))
        .route("/api/test/fall", post(test_fall))
        .route("/api/test/fall/{id}", get(recording))
        .route("/api/drawing.svg", get(drawing))
        .route("/api/render.png", get(picture))
        .route("/api/export", post(export))
        // A picture of a large window at twice its size.
        .route("/api/picture", post(keep_picture).layer(DefaultBodyLimit::max(128 << 20)))
        .route("/api/reveal", post(reveal))
        .route("/api/slicer", get(slicer_info))
        .route("/api/slice", post(slice))
        .route("/api/slice/plan", post(slice_plan))
        .route("/api/slices/{id}/{plate}", get(toolpaths))
        .route("/api/slices/{id}/open", post(open_slice))
        .route("/api/projects", get(projects).post(open_project))
        .merge(printing::routes())
        .fallback(get(page))
        .layer(axum::middleware::from_fn_with_state(app.clone(), doing))
        .layer(axum::middleware::from_fn_with_state(port, local_only))
        .layer(DefaultBodyLimit::max(300 << 20))
        .with_state(app)
}

/// Web pages can reach local servers. Only the editor itself and programs without an origin may use this one: it edits files and talks to the agent.
async fn local_only(Shared(port): Shared<u16>, req: Request, next: Next) -> Response {
    if !from_here(port, req.headers()) {
        return Fail(StatusCode::FORBIDDEN, "only the Yard editor may do this".into()).into_response();
    }
    next.run(req).await
}

fn from_here(port: u16, headers: &HeaderMap) -> bool {
    let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let value = |name| headers.get(name).map(|v| v.to_str().unwrap_or("?"));
    let host = value(header::HOST).is_some_and(|h| hosts.iter().any(|x| x == h));
    let origin = value(header::ORIGIN).is_none_or(|o| hosts.iter().any(|x| o.strip_prefix("http://") == Some(x)));
    host && origin
}

#[derive(rust_embed::Embed)]
#[folder = "../../ui/dist"]
#[allow_missing = true]
struct Page;

async fn page(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    match Page::get(path) {
        Some(f) => {
            // Built files carry their hash in the name; the page that names them must always be fresh.
            let cache = if path == "index.html" { "no-store" } else { "max-age=31536000, immutable" };
            ([(header::CONTENT_TYPE, mime_guess::from_path(path).first_or_octet_stream().to_string()), (header::CACHE_CONTROL, cache.into())], f.data).into_response()
        }
        None if path == "index.html" => (StatusCode::NOT_FOUND, "The editor is not built: run `trunk build` in ui/").into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn host(ws: WebSocketUpgrade, Shared(app): Ctx) -> Response {
    ws.on_upgrade(move |mut ws| async move {
        let (tx, mut rx) = mpsc::channel(16);
        app.hosts().push(tx.clone());
        let publish = app.clone();
        let _ = tokio::task::spawn_blocking(move || publish.publish()).await;
        loop {
            tokio::select! {
                Some(text) = rx.recv() => if ws.send(Message::Text(text)).await.is_err() { break },
                got = ws.recv() => match got {
                    None | Some(Err(_) | Ok(Message::Close(_))) => break,
                    _ => {}
                },
            }
        }
        app.hosts().retain(|h| !h.same_channel(&tx));
        let _ = tokio::task::spawn_blocking(move || app.publish()).await;
    })
}

async fn socket(ws: WebSocketUpgrade, Shared(app): Ctx) -> Response {
    ws.on_upgrade(move |mut ws: WebSocket| async move {
        let mut states = app.state.subscribe();
        states.mark_changed();
        let mut views = app.view.subscribe();
        loop {
            tokio::select! {
                // How an agent built something is sent before the state that has it, and has to arrive so.
                biased;
                // Transient commands are not replayed for a lagging editor.
                Ok(text) = views.recv() => if ws.send(Message::Text(text)).await.is_err() { return },
                changed = states.changed() => {
                    let text = states.borrow_and_update().clone();
                    if changed.is_err() || ws.send(Message::Text(text)).await.is_err() {
                        return;
                    }
                }
                got = ws.recv() => match got {
                    None | Some(Err(_) | Ok(Message::Close(_))) => return,
                    _ => {}
                },
            }
        }
    })
}

async fn state(Shared(app): Ctx) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], app.state.borrow().to_string()).into_response()
}

async fn mesh(Shared(app): Ctx, UrlPath(hash): UrlPath<String>) -> Answer<Vec<u8>> {
    let mesh = blocking(move || Ok(app.project().mesh(&hash))).await?;
    mesh.map(|m| m.encode()).ok_or_else(|| Fail(StatusCode::NOT_FOUND, "no such mesh any more".into()))
}

async fn ops(Shared(app): Ctx, Json(req): Json<OpsRequest>) -> Answer<Json<OpResult>> {
    blocking(move || {
        let mut p = app.project();
        let watched = (req.author == "agent" && app.view.receiver_count() > 0).then(|| (p.doc.clone(), req.ops.clone()));
        let r = p.apply(req)?;
        if let Some((before, ops)) = watched {
            let steps = p.story(&before, &ops, app.has_agent());
            if !steps.is_empty() {
                app.live(Watch::Build(steps));
            }
        }
        app.publish_locked(&p);
        Ok(Json(r))
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Author {
    author: Option<String>,
}

async fn travel(app: Arc<App>, body: Bytes, back: bool) -> Answer<StatusCode> {
    let who = serde_json::from_slice::<Author>(&body).unwrap_or_default().author.unwrap_or_else(|| "you".into());
    blocking(move || {
        let mut p = app.project();
        p.travel(back, who)?;
        app.publish_locked(&p);
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn undo(Shared(app): Ctx, body: Bytes) -> Answer<StatusCode> {
    travel(app, body, true).await
}

async fn redo(Shared(app): Ctx, body: Bytes) -> Answer<StatusCode> {
    travel(app, body, false).await
}

async fn versions(Shared(app): Ctx) -> Answer<Json<Vec<Version>>> {
    blocking(move || Ok(Json(app.project().versions()))).await
}

async fn restore(Shared(app): Ctx, Json(req): Json<Restore>) -> Answer<StatusCode> {
    blocking(move || {
        let mut p = app.project();
        p.restore(req.at, req.author)?;
        app.publish_locked(&p);
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[derive(Deserialize)]
struct Stop {
    #[serde(default)]
    if_idle: bool,
}

async fn stop(Shared(app): Ctx, Query(stop): Query<Stop>) -> Answer<StatusCode> {
    if stop.if_idle && app.has_clients() {
        return Err(Fail(StatusCode::CONFLICT, "other editors or agent hosts are connected".into()));
    }
    std::thread::spawn(move || {
        // Long enough for the answer to go out.
        std::thread::sleep(std::time::Duration::from_millis(100));
        // No change is halfway through while this holds the project.
        let _project = app.project();
        if !stop.if_idle || !app.has_clients() {
            std::process::exit(0);
        }
    });
    Ok(StatusCode::NO_CONTENT)
}

async fn selection(Shared(app): Ctx, Json(sel): Json<Selection>) -> Answer<StatusCode> {
    blocking(move || {
        let mut p = app.project();
        if p.selection != sel {
            p.selection = sel;
            app.publish_locked(&p);
        }
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn show(Shared(app): Ctx, Json(show): Json<Show>) -> Answer<StatusCode> {
    blocking(move || {
        if let Some(place) = &show.place {
            if place != "auto" && yard_render::Place::parse(place).is_none() {
                bail!("a place is desk, wall, warehouse or auto");
            }
            if show.drawing == Some(true) {
                bail!("show the drawing or a place, not both");
            }
        }
        let p = app.project();
        for id in show.select.iter().chain(&show.frame).flatten() {
            if p.doc.node(id).is_none() {
                bail!("no object `{id}`");
            }
        }
        if let Some(values) = &show.values {
            for id in values.keys() {
                if p.doc.motion(id).is_none() {
                    bail!("no motion `{id}`");
                }
            }
        }
        let _ = app.view.send(serde_json::to_string(&ShowMessage { show })?.into());
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

async fn upload(Shared(app): Ctx, Query(q): Query<Named>, body: Bytes) -> Answer<Json<Asset>> {
    blocking(move || {
        let p = app.project();
        let asset = p.add_asset(&q.name, &body)?;
        app.publish_locked(&p);
        Ok(Json(asset))
    })
    .await
}

async fn asset(Shared(app): Ctx, UrlPath(name): UrlPath<String>) -> Answer<Response> {
    let bytes = blocking(move || {
        let path = app.project().asset_path(&name)?;
        let mime = mime_guess::from_path(&path).first_or_octet_stream().to_string();
        Ok((mime, std::fs::read(path).with_context(|| format!("no asset {name}"))?))
    })
    .await?;
    // An SVG opened on its own could run scripts with this server's origin.
    Ok(([(header::CONTENT_TYPE, bytes.0), (header::CONTENT_SECURITY_POLICY, "sandbox".into())], bytes.1).into_response())
}

#[derive(Deserialize)]
struct Import {
    asset: String,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    #[serde(default)]
    height: Option<f64>,
    #[serde(default)]
    author: Option<String>,
}

async fn import(Shared(app): Ctx, Query(q): Query<Import>) -> Answer<Json<OpResult>> {
    blocking(move || {
        let mut p = app.project();
        let r = p.place(&q.asset, None, [q.x, q.y], q.height, q.author.as_deref().unwrap_or("you"))?;
        app.publish_locked(&p);
        Ok(Json(r))
    })
    .await
}

async fn generate(Shared(app): Ctx, Json(req): Json<Generate>) -> Answer<Json<Job>> {
    Ok(Json(fal::start(app, req)?))
}

#[derive(Deserialize)]
struct Ask {
    text: String,
}

async fn ask_agent(Shared(app): Ctx, Json(ask): Json<Ask>) -> Answer<StatusCode> {
    blocking(move || {
        let text = ask.text.trim();
        if text.is_empty() {
            bail!("the request is empty");
        }
        let context = {
            let p = app.project();
            let s = &p.selection;
            let mut c = format!("[Yard: {}", p.doc.name);
            if !s.ids.is_empty() {
                c += &format!("; selected: {}", s.ids.join(", "));
            }
            if !s.edges.is_empty() {
                c += &format!("; picked edges near {}", serde_json::to_string(&s.edges)?);
            }
            if !s.faces.is_empty() {
                c += &format!("; picked faces near {}", serde_json::to_string(&s.faces)?);
            }
            c
        };
        let host = app.hosts().last().cloned().ok_or_else(|| anyhow!("no agent is connected: open the Yard app"))?;
        let message = AskMessage { ask: format!("{text} {context}; use Yard's MCP tools]") };
        host.try_send(serde_json::to_string(&message)?.into()).map_err(|_| anyhow!("the agent host is busy or disconnected; try again"))?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn geometry(Shared(app): Ctx, UrlPath(id): UrlPath<String>) -> Answer<Json<Geometry>> {
    blocking(move || {
        let p = &mut *app.project();
        Ok(Json(p.kernel.geometry(&p.doc, &id)?))
    })
    .await
}

async fn check(Shared(app): Ctx) -> Answer<Json<Report>> {
    blocking(move || {
        let p = &mut *app.project();
        Ok(Json(p.kernel.check(&p.doc)?))
    })
    .await
}

async fn simulate(Shared(app): Ctx, Json(req): Json<SimulateRequest>) -> Answer<Json<Simulation>> {
    blocking(move || {
        let (rev, doc, pieces) = app.stage()?;
        Ok(Json(Simulation { rev, ..yard_physics::simulate(&doc, &pieces, &req.values)? }))
    })
    .await
}

/// How `choices` print what is in the scene; `pieces` become what they will be of.
fn printed(doc: &Doc, pieces: &mut [Piece], choices: &SliceChoices) -> Printing {
    let settings = slicer::settle(&doc.printer, None, choices, &[]);
    // A filament chosen for the slice is what the parts will be of.
    if let Some(m) = choices.material.as_deref().and_then(Material::named) {
        pieces.iter_mut().filter(|p| p.bed.is_some() && p.material.layers.is_some()).for_each(|p| p.material = *m);
    }
    slicer::printing(&doc.printer, &settings)
}

/// Whether an agent asks, or someone at the command line: not the editor.
fn from_tools(headers: &HeaderMap) -> bool {
    headers.get(header::USER_AGENT).is_some_and(|name| name == crate::client::NAME)
}

/// Tells open editors what an agent is at while they wait for it as well.
async fn doing(Shared(app): Ctx, req: Request, next: Next) -> Response {
    let what = match req.uri().path() {
        "/api/check" => "Checking that it prints",
        "/api/simulate" => "Trying how it moves",
        "/api/test/load" => "Testing what it carries",
        "/api/test/shake" => "Testing how it swings",
        "/api/test/tip" => "Testing whether it stands",
        "/api/test/fall" => "Letting it fall",
        "/api/render.png" => "Looking at it",
        "/api/slice" => "Slicing it",
        "/api/drawing.svg" => "Drawing it",
        "/api/export" => "Exporting it",
        _ => return next.run(req).await,
    };
    if !from_tools(req.headers()) {
        return next.run(req).await;
    }
    /// Over also when whoever asked went away meanwhile.
    struct Busy(Arc<App>);
    impl Drop for Busy {
        fn drop(&mut self) {
            self.0.live(Watch::Done);
        }
    }
    app.live(Watch::Doing(what.into()));
    let _busy = Busy(app);
    next.run(req).await
}

/// Starts looking, instead of what was looked for before.
async fn lighten(Shared(app): Ctx, headers: HeaderMap, Json(req): Json<LightenRequest>) -> Answer<Json<LightenState>> {
    let (run, doc, mut pieces, assets) = {
        let app = app.clone();
        blocking(move || {
            let p = &mut *app.project();
            let pieces = p.kernel.pieces(&p.doc)?;
            Ok((app.lightenings().start(p.dir.display().to_string(), p.rev()), p.doc.clone(), pieces, p.dir.join("assets")))
        })
        .await?
    };
    let state = run.state().clone();
    if from_tools(&headers) {
        app.live(Watch::Lightening(Box::new(req.clone()), state.id.clone()));
    }
    tokio::task::spawn_blocking(move || {
        let look = std::panic::AssertUnwindSafe(|| {
            let printing = printed(&doc, &mut pieces, &req.load.print);
            yard_physics::lighten(&mut Kernel::new(assets), &doc, &pieces, &req, &printing, &mut |tried| {
                let shape = app.record(tried.field.encode());
                let mut state = run.state();
                (state.before, state.grams, state.shape) = (tried.before, tried.grams, Some(shape));
                state.step += 1;
                // Nobody waits for it any more: a closed editor, a command that was ended.
                let left = run.asked.lock().unwrap_or_else(|e| e.into_inner()).elapsed() > Duration::from_secs(30);
                !left && !run.stop.load(Ordering::Relaxed)
            })
        });
        let found = std::panic::catch_unwind(look).unwrap_or_else(|_| Err(yard_kernel::Error("Yard failed inside; the project is unchanged".into())));
        let mut state = run.state();
        state.running = false;
        match found {
            Ok(mut found) => {
                (found.load.rev, found.load.id) = (state.rev, state.shape.clone().unwrap_or_default());
                state.found = Some(found);
            }
            Err(e) => state.error = Some(e.0),
        }
    });
    Ok(Json(state))
}

fn search(app: &App, id: &str) -> Answer<Arc<Lightening>> {
    app.lightenings().find(id).ok_or_else(|| Fail(StatusCode::NOT_FOUND, "that search is gone; start it again".into()))
}

async fn lightening(Shared(app): Ctx, UrlPath(id): UrlPath<String>) -> Answer<Json<LightenState>> {
    let run = search(&app, &id)?;
    *run.asked.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    Ok(Json(run.state().clone()))
}

async fn stop_lightening(Shared(app): Ctx, UrlPath(id): UrlPath<String>) -> Answer<StatusCode> {
    search(&app, &id)?.stop.store(true, Ordering::Relaxed);
    Ok(StatusCode::NO_CONTENT)
}

async fn test_load(Shared(app): Ctx, headers: HeaderMap, Json(req): Json<LoadRequest>) -> Answer<Json<LoadResult>> {
    let watched = from_tools(&headers);
    blocking(move || {
        let (rev, doc, mut pieces) = app.stage()?;
        let printing = printed(&doc, &mut pieces, &req.print);
        let (result, field) = yard_physics::load(&doc, &pieces, &req, &printing)?;
        let result = LoadResult { rev, id: app.record(field.encode()), ..result };
        if watched {
            app.live(Watch::Tested(Box::new((req, result.clone()))));
        }
        Ok(Json(result))
    })
    .await
}

async fn test_shake(Shared(app): Ctx, headers: HeaderMap, Json(req): Json<ShakeRequest>) -> Answer<Json<ShakeResult>> {
    let watched = from_tools(&headers);
    blocking(move || {
        let (rev, doc, mut pieces) = app.stage()?;
        let printing = printed(&doc, &mut pieces, &req.print);
        let (mut result, shapes) = yard_physics::shake(&doc, &pieces, &req, &printing)?;
        result.rev = rev;
        for (swing, shape) in result.swings.iter_mut().zip(shapes) {
            swing.id = app.record(shape.encode());
        }
        if watched {
            app.live(Watch::Shaken(Box::new((req, result.clone()))));
        }
        Ok(Json(result))
    })
    .await
}

async fn test_tip(Shared(app): Ctx, Json(req): Json<TipRequest>) -> Answer<Json<TipResult>> {
    blocking(move || {
        let (rev, doc, pieces) = app.stage()?;
        Ok(Json(TipResult { rev, ..yard_physics::tip(&doc, &pieces, &req)? }))
    })
    .await
}

async fn test_fall(Shared(app): Ctx, Json(req): Json<FallRequest>) -> Answer<Json<FallResult>> {
    blocking(move || {
        let (rev, doc, pieces) = app.stage()?;
        let (result, frames) = yard_physics::fall(&doc, &pieces, &req)?;
        Ok(Json(FallResult { rev, id: app.record(frames.encode()), ..result }))
    })
    .await
}

async fn recording(Shared(app): Ctx, UrlPath(id): UrlPath<String>) -> Answer<Vec<u8>> {
    app.recording(&id).ok_or_else(|| Fail(StatusCode::NOT_FOUND, "that result is gone; run the test again".into()))
}

fn split(ids: &str) -> Vec<String> {
    ids.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

async fn drawing(Shared(app): Ctx, Query(o): Query<DrawingOptions>) -> Answer<Response> {
    let svg = blocking(move || {
        let p = &mut *app.project();
        Ok(p.kernel.export(&p.doc, &split(&o.ids), Format::Svg, &o)?)
    })
    .await?;
    Ok(([(header::CONTENT_TYPE, "image/svg+xml"), (header::CACHE_CONTROL, "no-store")], svg).into_response())
}

async fn picture(Shared(app): Ctx, Query(o): Query<RenderOptions>) -> Answer<Response> {
    let png = blocking(move || {
        let mut renderer = app.renderer.lock().unwrap_or_else(|e| e.into_inner());
        let made = render::png(&mut renderer, app.project(), &o);
        if made.is_err() {
            *renderer = None;
        }
        made
    })
    .await?;
    Ok(([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "no-store")], png).into_response())
}

/// What the file of `ids` is called, without its ending: the same objects replace their own file, never that of others.
fn export_name(project: &str, ids: &[String]) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let name = project::slug(project);
    if ids.is_empty() {
        return name;
    }
    let mut ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    ids.sort_unstable();
    ids.dedup();
    let list = ids.join("+");
    if list.chars().count() <= 60 {
        return format!("{name}-{list}");
    }
    let mut h = DefaultHasher::new();
    ids.hash(&mut h);
    format!("{name}-{}-{:08x}", list.chars().take(48).collect::<String>(), h.finish() as u32)
}

async fn export(Shared(app): Ctx, Json(req): Json<ExportRequest>) -> Answer<Json<Exported>> {
    blocking(move || {
        let (bytes, dir, name) = {
            let p = &mut *app.project();
            let bytes = p.kernel.export(&p.doc, &req.ids, req.format, &req.drawing)?;
            (bytes, p.dir.join("exports"), export_name(&p.doc.name, &req.ids))
        };
        std::fs::create_dir_all(&dir)?;
        let ext = serde_json::to_value(req.format)?;
        let path = dir.join(format!("{name}.{}", ext.as_str().unwrap_or("bin")));
        std::fs::write(&path, &bytes)?;
        Ok(Json(Exported { path: path.display().to_string(), bytes: bytes.len() as u64 }))
    })
    .await
}

#[derive(Deserialize)]
struct Pictured {
    place: String,
}

/// Keeps a picture the editor took of the design in a place among the project's exports, in place of the one before.
async fn keep_picture(Shared(app): Ctx, Query(q): Query<Pictured>, body: Bytes) -> Answer<Json<Exported>> {
    blocking(move || {
        let place = yard_render::Place::parse(&q.place).ok_or_else(|| anyhow!("a place is desk, wall or warehouse"))?;
        if !body.starts_with(b"\x89PNG\r\n\x1a\n") {
            bail!("a picture is a PNG");
        }
        let (dir, name) = {
            let p = app.project();
            (p.dir.join("exports"), export_name(&p.doc.name, &[]))
        };
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{name}-{}.png", place.name()));
        std::fs::write(&path, &body)?;
        Ok(Json(Exported { path: path.display().to_string(), bytes: body.len() as u64 }))
    })
    .await
}

async fn slicer_info(Shared(app): Ctx) -> Answer<Json<Slicer>> {
    blocking(move || {
        let printer = app.project().doc.printer.clone();
        Ok(Json(slicer::info(&printer)))
    }).await
}

/// What a slice needs to know of the project, so that it stays free for edits while the slicer works.
struct Order {
    printer: Printer,
    ids: Vec<String>,
    /// What all the parts are of, unless that is the project's material.
    material: Option<&'static str>,
    advice: Vec<Advice>,
}

impl Order {
    fn new(p: &mut Project, ids: &[String]) -> anyhow::Result<Order> {
        let ids: Vec<String> = if ids.is_empty() { p.doc.nodes.iter().filter(|n| n.parent.is_none() && !n.hidden && !n.hole && n.print != Print::Never).map(|n| n.id.clone()).collect() } else { ids.to_vec() };
        let mut materials: Vec<Material> = Vec::new();
        for id in &ids {
            let node = p.doc.node(id).ok_or_else(|| anyhow!("no object `{id}`"))?;
            if node.print == Print::Never {
                bail!("{} is marked as not printed", node.name);
            }
            let material = p.doc.material_of(id);
            if materials.iter().all(|m| m.id != material.id) {
                materials.push(material);
            }
        }
        let mut advice = if ids.is_empty() { vec![] } else { p.kernel.advise(&p.doc, &ids)? };
        if materials.len() > 1 {
            let names = materials.iter().map(|m| m.name).collect::<Vec<_>>().join(", ");
            advice.push(Advice { about: AdviceKind::Material, node: None, message: format!("These parts are of {names}, and a slice has one material. Slice them apart."), fix: vec![] });
        }
        let project = p.doc.material_of("").id;
        let material = match materials[..] {
            [m] if m.id != project => Some(m.id),
            _ => None,
        };
        Ok(Order { printer: p.doc.printer.clone(), ids, material, advice })
    }

    fn plan(self, choices: &SliceChoices) -> SlicePlan {
        SlicePlan { settings: slicer::settle(&self.printer, self.material, choices, &self.advice), advice: self.advice }
    }
}

async fn slice_plan(Shared(app): Ctx, Json(req): Json<SliceRequest>) -> Answer<Json<SlicePlan>> {
    blocking(move || {
        let order = Order::new(&mut app.project(), &req.ids)?;
        Ok(Json(order.plan(&req.choices)))
    })
    .await
}

async fn slice(Shared(app): Ctx, Json(req): Json<SliceRequest>) -> Answer<Json<Sliced>> {
    blocking(move || {
        let (order, parts, out) = {
            let p = &mut *app.project();
            let order = Order::new(p, &req.ids)?;
            let mut parts = Vec::with_capacity(order.ids.len());
            for id in &order.ids {
                let name = p.doc.node(id).map(|n| n.name.clone()).unwrap_or_default();
                parts.push((name, p.kernel.export(&p.doc, std::slice::from_ref(id), Format::Stl, &Default::default())?));
            }
            let dir = p.dir.join("exports");
            std::fs::create_dir_all(&dir)?;
            (order, slicer::parts(parts), dir.join(format!("{}.gcode.3mf", export_name(&p.doc.name, &req.ids))))
        };
        let printer = order.printer.clone();
        Ok(Json(slicer::slice(&printer, &parts, order.plan(&req.choices), &out)?))
    })
    .await
}

async fn toolpaths(UrlPath((id, plate)): UrlPath<(String, u32)>) -> Answer<Vec<u8>> {
    blocking(move || slicer::toolpaths(&id, plate)).await
}

async fn open_slice(UrlPath(id): UrlPath<String>) -> Answer<StatusCode> {
    blocking(move || slicer::open(&id).map(|()| StatusCode::NO_CONTENT)).await
}

#[derive(Serialize, Deserialize)]
struct At {
    path: String,
}

async fn reveal(Shared(app): Ctx, Json(at): Json<At>) -> Answer<StatusCode> {
    blocking(move || {
        let path = Path::new(&at.path).canonicalize()?;
        if !path.starts_with(&app.project().dir) {
            bail!("only files of the open project can be shown");
        }
        std::process::Command::new("open").arg("-R").arg(path).status()?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

async fn projects() -> Json<Vec<yard_model::Project>> {
    Json(project::list())
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct OpenProject {
    name: Option<String>,
    path: Option<String>,
}

async fn open_project(Shared(app): Ctx, Json(req): Json<OpenProject>) -> Answer<Json<State>> {
    blocking(move || {
        let opened = match req {
            OpenProject { path: Some(path), .. } => {
                let path = Path::new(&path).canonicalize().with_context(|| format!("no project at {path}"))?;
                // Reopening the open project would only lose its history.
                if app.project().dir == path { None } else { Some(Project::open(&path)?) }
            }
            OpenProject { name: Some(name), .. } if !name.trim().is_empty() => Some(Project::create(name.trim())?),
            _ => bail!("give a name or a path"),
        };
        let mut p = app.project();
        if let Some(mut new) = opened {
            let mut away = app.away.lock().unwrap_or_else(|e| e.into_inner());
            new.jobs = away.remove(&new.dir).unwrap_or_default();
            let old = std::mem::replace(&mut *p, new);
            if !old.jobs.is_empty() {
                away.insert(old.dir, old.jobs);
            }
            drop(away);
            app.publish_locked(&p);
        }
        Ok(Json(p.state(app.has_agent())))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::{Value, json};

    #[test]
    fn different_parts_never_share_a_file() {
        let name = |ids: &[&str]| export_name("My Box", &ids.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!([name(&[]), name(&["lid"]), name(&["lid", "box"])], ["my-box", "my-box-lid", "my-box-box+lid"]);
        assert_eq!(name(&["box", "lid"]), name(&["lid", "box"]));
        let many: Vec<String> = (0..40).map(|i| format!("shelf-{i:02}")).collect();
        let (all, fewer) = (export_name("My Box", &many), export_name("My Box", &many[..39]));
        assert!(all != fewer && all.len() < 80, "{all} {fewer}");
    }

    /// Two searches at the same revision: each answers and stops only for its own id, and the later one ends the earlier.
    #[test]
    fn searches_do_not_get_mixed_up() {
        let mut l = Lightenings::default();
        let (a, b) = (l.start("/p".into(), 7), l.start("/p".into(), 7));
        let (ia, ib) = (a.id.clone(), b.id.clone());
        assert_eq!(b.state().id, ib);
        assert_ne!(ia, ib);
        assert!(a.stop.load(Ordering::Relaxed) && !b.stop.load(Ordering::Relaxed));
        a.state().error = Some("stopped".into());
        b.state().grams = 5.0;
        assert_eq!((l.find(&ia).unwrap().state().error.clone(), l.find(&ib).unwrap().state().error.clone()), (Some("stopped".into()), None));
        l.find(&ia).unwrap().stop.store(true, Ordering::Relaxed);
        assert!(!b.stop.load(Ordering::Relaxed) && l.find("9").is_none());
        (0..4).for_each(|_| drop(l.start("/p".into(), 8)));
        assert!(l.find(&ib).is_none());
    }

    #[tokio::test]
    async fn mcp_edits_and_renders_the_open_project() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("scene.json"), serde_json::to_vec(&Doc::new("MCP"))?)?;
        let app = App::new(Project::open(dir.path())?);
        app.publish();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let version = ServerVersion { build: "test".into(), home: dir.path().display().to_string() };
        let router = router(app, port, version);
        let server = tokio::spawn(async move { axum::serve(listener, router).await });

        let result = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let url = format!("http://127.0.0.1:{port}/mcp");
            let http: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
            let post = || http.post(&url).header("Accept", "application/json, text/event-stream");
            assert!(matches!(post().header("Origin", "https://untrusted.example").send_empty(), Err(ureq::Error::StatusCode(403))));
            let request = |method: &str, params: Value| -> anyhow::Result<Value> {
                let body = json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params});
                let mut response = post().send_json(&body)?;
                let mut answer: Value = response.body_mut().read_json()?;
                assert!(answer.get("error").is_none(), "{answer}");
                Ok(answer["result"].take())
            };
            let init = request("initialize", json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"yard-test","version":"1"}}))?;
            assert_eq!(init["protocolVersion"], "2025-11-25");
            assert_eq!(init["serverInfo"]["name"], "yard");
            assert!(init["capabilities"]["tools"].is_object());
            post().send_json(json!({"jsonrpc":"2.0", "method":"notifications/initialized"}))?;
            let tools = request("tools/list", json!({}))?;
            let edit = tools["tools"].as_array().unwrap().iter().find(|t| t["name"] == "edit").unwrap();
            assert_eq!(edit["annotations"]["readOnlyHint"], false);
            let call = |name, args| request("tools/call", json!({"name":name,"arguments":args}));
            let add = json!({"op":"add","node":{"id":"base","shape":{"kind":"box","size":[25,10,5]}}});
            let changed = call("edit", json!({"ops":[add],"label":"Make base"}))?;
            assert!(changed["content"][0]["text"].as_str().unwrap().contains("base"));
            let state = crate::Client::local(port).state()?;
            assert_eq!(state.doc.node("base").unwrap().id, "base");
            assert_eq!(state.last.unwrap().author, "agent");
            assert_eq!(state.undo.as_deref(), Some("Make base"));

            let render = call("render", json!({"ids":"base","w":96,"h":64}))?;
            let image = &render["content"][0];
            assert_eq!(image["type"], "image");
            assert_eq!(image["mimeType"], "image/png");
            let png = STANDARD.decode(image["data"].as_str().unwrap())?;
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
            assert_eq!(&png[16..24], &[0, 0, 0, 96, 0, 0, 0, 64]);
            let error = call("show", json!({"frame":["nonexistent"]}))?;
            assert_eq!(error["isError"], true);
            assert!(error["content"][0]["text"].as_str().unwrap().contains("nonexistent"));

            // A current client skips initialize and supplies its metadata on each request.
            let body = json!({"jsonrpc":"2.0", "id":2, "method":"tools/call", "params":{
                "name":"object", "arguments":{"id":"base"}, "_meta":{
                    "io.modelcontextprotocol/protocolVersion":"2026-07-28",
                    "io.modelcontextprotocol/clientInfo":{"name":"yard-test","version":"1"},
                    "io.modelcontextprotocol/clientCapabilities":{}
                }
            }});
            let mut response = post().header("MCP-Protocol-Version", "2026-07-28").header("Mcp-Method", "tools/call").header("Mcp-Name", "object").send_json(body)?;
            let answer: Value = response.body_mut().read_json()?;
            assert_eq!(answer["result"]["resultType"], "complete", "{answer}");
            assert!(answer["result"]["content"][0]["text"].as_str().unwrap().contains("base"));
            Ok(())
        }).await?;
        server.abort();
        result
    }
}
