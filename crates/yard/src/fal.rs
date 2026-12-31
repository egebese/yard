//! Pictures and models from fal, through the genmedia CLI, which holds the user's account.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use tokio::process::Command;
use yard_model::*;

use crate::project::now;
use crate::server::App;

const PRINTABLE: &str = "One single object, whole and centred, three-quarter view from slightly above, on a plain light grey background, soft even light. \
It must work as a one-piece 3D print: solid and chunky with a stable flat base, no thin or floating parts, no loose strands, no transparent parts, no text, no other objects, no shadow on the background.";

/// Long enough for the slowest model engine.
const LIMIT: std::time::Duration = std::time::Duration::from_secs(20 * 60);

fn endpoint(g: &Generate) -> &'static str {
    match g {
        Generate::Image { from, .. } if from.is_empty() => "fal-ai/nano-banana-2",
        Generate::Image { .. } => "fal-ai/nano-banana-2/edit",
        Generate::Model { engine: Engine::Tripo, .. } => "tripo3d/h3.5/image-to-3d",
        Generate::Model { engine: Engine::Hunyuan, .. } => "hunyuan-3d/v3.6/image-to-3d",
        Generate::Model { engine: Engine::Trellis, .. } => "fal-ai/trellis-2",
    }
}

/// Starts a generation and answers its job; the result arrives in the project it was started in, if that is still open.
pub fn start(app: Arc<App>, request: Generate) -> Result<Job> {
    let mut project = app.project();
    match &request {
        Generate::Image { prompt, .. } if prompt.trim().is_empty() => bail!("describe the picture first"),
        Generate::Model { height, .. } if height.is_nan() || *height <= 0.0 => bail!("the height must be above 0"),
        _ => {}
    }
    let pictures = match &request {
        Generate::Image { from, .. } => from.clone(),
        Generate::Model { image, .. } => vec![image.clone()],
    };
    let mut files = Vec::new();
    for name in &pictures {
        let path = project.asset_path(name)?;
        if AssetKind::of(name) != Some(AssetKind::Image) || !path.exists() {
            bail!("no picture {name} in the project");
        }
        files.push(path);
    }
    let started = now();
    let id = format!("{started:x}-{}", project.jobs.len());
    let job = Job { id: id.clone(), endpoint: endpoint(&request).into(), request: request.clone(), status: JobStatus::Running, started, seconds: None, asset: None, node: None, error: None };
    project.jobs.insert(0, job.clone());
    let dir = project.dir.clone();
    drop(project);
    app.publish();

    tokio::spawn(async move {
        let made = tokio::time::timeout(LIMIT, run(&request, &files)).await.unwrap_or_else(|_| Err(anyhow!("fal didn't answer within 20 minutes")));
        let app2 = app.clone();
        // Placing a model runs the geometry kernel.
        let _ = tokio::task::spawn_blocking(move || {
            let mut project = app2.project();
            if project.dir != dir {
                // Another project is open: what was paid for, or what went wrong, waits in the one that asked.
                let result = made.and_then(|(name, bytes)| Ok((crate::project::store_asset(&dir, &name, &bytes)?.name, None)));
                if let Some(jobs) = app2.away.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&dir) {
                    finish(jobs, &id, result);
                }
                return;
            }
            let result = made.and_then(|(name, bytes)| {
                let asset = project.add_asset(&name, &bytes)?;
                let node = match &request {
                    Generate::Model { height, image, .. } => {
                        let title = image.rsplit_once('-').map_or("model", |a| a.0).replace('-', " ");
                        let title = title.chars().take(1).flat_map(char::to_uppercase).chain(title.chars().skip(1)).collect();
                        let spot = project.free_spot();
                        // Without a place in the scene the paid file is still an asset.
                        match project.place(&asset.name, Some(title), spot, Some(*height), "fal") {
                            Ok(r) => r.ids.first().cloned(),
                            Err(e) => bail!("the model is in the assets as {}, but can't be placed: {e:#}", asset.name),
                        }
                    }
                    Generate::Image { .. } => None,
                };
                Ok((asset.name, node))
            });
            finish(&mut project.jobs, &id, result);
        })
        .await;
        app.publish();
    });
    Ok(job)
}

fn finish(jobs: &mut [Job], id: &str, result: Result<(String, Option<String>)>) {
    let Some(job) = jobs.iter_mut().find(|j| j.id == id) else { return };
    job.seconds = Some(now().saturating_sub(job.started));
    match result {
        Ok((asset, node)) => (job.status, job.asset, job.node) = (JobStatus::Done, Some(asset), node),
        Err(e) => (job.status, job.error) = (JobStatus::Failed, Some(format!("{e:#}"))),
    }
}

/// Runs a generation to its end and answers the file it made.
async fn run(request: &Generate, files: &[PathBuf]) -> Result<(String, Vec<u8>)> {
    let mut urls = Vec::new();
    for f in files {
        let answer = genmedia(&["upload", &f.display().to_string(), "--json"]).await?;
        urls.push(find_url(&answer, &[]).ok_or_else(|| anyhow!("fal didn't take the picture"))?);
    }
    let mut args = vec!["run".to_owned(), endpoint(request).to_owned()];
    let mut set = |k: &str, v: String| args.extend([format!("--{k}"), v]);
    let stem = match request {
        Generate::Image { prompt, printable, .. } => {
            let prompt = prompt.trim();
            set("prompt", if *printable { format!("{prompt}\n\n{PRINTABLE}") } else { prompt.to_owned() });
            set("aspect_ratio", "1:1".into());
            if !urls.is_empty() {
                set("image_urls", serde_json::to_string(&urls)?);
            }
            crate::project::slug(&prompt.split_whitespace().take(5).collect::<Vec<_>>().join(" "))
        }
        Generate::Model { image, engine, .. } => {
            set("image_url", urls.remove(0));
            match engine {
                // More triangles than a nozzle can show only slow everything down.
                Engine::Tripo => set("face_limit", "150000".into()),
                Engine::Hunyuan => set("face_count", "200000".into()),
                Engine::Trellis => set("decimation_target", "150000".into()),
            }
            image.rsplit_once('-').map_or("model", |a| a.0).to_owned()
        }
    };
    args.push("--json".into());
    let answer = genmedia(&args.iter().map(String::as_str).collect::<Vec<_>>()).await?;
    let wanted: &[&str] = if matches!(request, Generate::Model { .. }) { &["glb"] } else { &["png", "jpg", "jpeg", "webp"] };
    let url = find_url(&answer, wanted).ok_or_else(|| anyhow!("fal answered without a file: {}", answer.to_string().chars().take(300).collect::<String>()))?;
    let ext = url.split(['?', '#']).next().and_then(|u| u.rsplit_once('.')).map_or("bin", |e| e.1).to_ascii_lowercase();
    // It is paid for: if the download fails, the user can still fetch it.
    let link = url.clone();
    let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> { Ok(ureq::get(&url).call()?.body_mut().with_config().limit(500 << 20).read_to_vec()?) }).await?.with_context(|| format!("can't download the result; it is still at {link}"))?;
    Ok((format!("{stem}.{ext}"), bytes))
}

/// The first web address in an answer, with one of `ext` as its ending unless that is empty.
fn find_url(v: &Value, ext: &[&str]) -> Option<String> {
    match v {
        Value::String(s) if s.starts_with("https://") => {
            let path = s.split(['?', '#']).next().unwrap_or(s).to_ascii_lowercase();
            (ext.is_empty() || ext.iter().any(|e| Path::new(&path).extension().is_some_and(|x| x == *e))).then(|| s.clone())
        }
        Value::Array(a) => a.iter().find_map(|v| find_url(v, ext)),
        Value::Object(o) => o.values().find_map(|v| find_url(v, ext)),
        _ => None,
    }
}

async fn genmedia(args: &[&str]) -> Result<Value> {
    let out = Command::new("genmedia").args(args).stdin(Stdio::null()).kill_on_drop(true).output().await.context("Yard needs the genmedia CLI to use fal: https://genmedia.sh")?;
    let text = String::from_utf8_lossy(&out.stdout);
    let answer: Option<Value> = serde_json::from_str(text.trim()).ok();
    if !out.status.success() {
        let said = answer.as_ref().and_then(|v| v.get("error")).map(|e| e.as_str().map_or_else(|| e.to_string(), str::to_owned));
        bail!("{}", said.unwrap_or_else(|| { let e = String::from_utf8_lossy(&out.stderr); if e.trim().is_empty() { text.trim().to_owned() } else { e.trim().to_owned() } }));
    }
    answer.ok_or_else(|| anyhow!("genmedia answered with something other than JSON"))
}
