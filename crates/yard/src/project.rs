//! An open project: its document with history, its files, and what the kernel made of it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use yard_kernel::Kernel;
use yard_model::*;

use crate::history::{self, Step, Steps};

const SCENE: &str = "scene.json";
const HISTORY: &str = ".history";
const UNSAVED: &str = "can't save the project";

pub struct Project {
    pub dir: PathBuf,
    pub doc: Doc,
    pub kernel: Kernel,
    pub selection: Selection,
    pub jobs: Vec<Job>,
    rev: u64,
    undo: Steps,
    redo: Steps,
    /// Key of the last step while it still takes more edits.
    open_step: Option<String>,
    last: Option<Change>,
    eval: BTreeMap<String, NodeEval>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Where projects live: `$YARD_HOME`, else `~/Yard`.
pub fn home() -> PathBuf {
    std::env::var_os("YARD_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Yard"))
}

pub fn list() -> Vec<yard_model::Project> {
    // An open project knows its folder without symlinks; list them the same way.
    let home = home();
    let mut out: Vec<_> = std::fs::read_dir(home.canonicalize().unwrap_or(home))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let scene = e.path().join(SCENE);
            let modified = scene.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
            // One that can't be read is listed too: opening it repairs it or says what is wrong.
            let name = serde_json::from_slice::<serde_json::Value>(&std::fs::read(scene).ok()?).ok().and_then(|d| Some(d["name"].as_str()?.to_owned()));
            Some(yard_model::Project { name: name.unwrap_or_else(|| e.file_name().to_string_lossy().into_owned()), path: e.path().display().to_string(), modified })
        })
        .collect();
    out.sort_by_key(|p| std::cmp::Reverse(p.modified));
    out
}

/// Letters and digits of a name, for a file.
pub fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    let s: String = s.chars().take(60).collect();
    if s.is_empty() { "untitled".into() } else { s }
}

/// `Project::add_asset` for one that may not be open.
pub fn store_asset(dir: &Path, name: &str, bytes: &[u8]) -> Result<Asset> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let kind = AssetKind::of(name).ok_or_else(|| anyhow!("Yard can't open {name}. It takes STL, OBJ, 3MF, GLB, STEP, DXF, SVG, PNG, JPEG and WebP."))?;
    let (stem, ext) = name.rsplit_once('.').expect("a kind comes from an extension");
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    let name = format!("{}-{:06x}.{}", slug(stem), h.finish() & 0xffffff, ext.to_ascii_lowercase());
    std::fs::write(dir.join("assets").join(&name), bytes).context("can't store the file")?;
    Ok(Asset { name, kind, bytes: bytes.len() as u64 })
}

impl Project {
    pub fn create(name: &str) -> Result<Project> {
        let base = slug(name);
        let dir = (1..).map(|i| home().join(if i == 1 { base.clone() } else { format!("{base}-{i}") })).find(|d| !d.exists()).expect("names never run out");
        std::fs::create_dir_all(dir.join("assets")).with_context(|| format!("can't create {}", dir.display()))?;
        let doc = Doc::new(name);
        std::fs::write(dir.join(SCENE), serde_json::to_vec_pretty(&doc)?)?;
        Project::open(&dir)
    }

    pub fn open(dir: &Path) -> Result<Project> {
        let dir = dir.canonicalize().with_context(|| format!("no project at {}", dir.display()))?;
        let scene = dir.join(SCENE);
        let text = std::fs::read(&scene).with_context(|| format!("{} is not a Yard project", dir.display()))?;
        let past = dir.join(HISTORY);
        let mut last = None;
        let doc: Doc = match serde_json::from_slice::<serde_json::Value>(&text) {
            Ok(json) => {
                if json["schema"] != SCHEMA {
                    bail!("the project is from another version of Yard (schema {})", json["schema"]);
                }
                serde_json::from_value(json).with_context(|| format!("{} has something in it this Yard does not know; a newer one may have made it", scene.display()))?
            }
            // Cut short or overwritten: goes on from what was kept, and leaves the damaged file for a closer look.
            Err(e) => {
                let doc = history::latest(&past).ok_or_else(|| anyhow!("{} is damaged ({e}), and there is no earlier version of it", scene.display()))?;
                // A copy: the project needs its scene file to be found again, should the repair fail.
                let copy = dir.join(format!("scene-damaged-{}.json", now()));
                std::fs::copy(&scene, &copy).context("can't keep a copy of the damaged project file")?;
                if let Err(e) = history::write(&scene, &serde_json::to_vec_pretty(&doc)?) {
                    let _ = std::fs::remove_file(copy);
                    return Err(e.context("the project file is damaged, and the repaired one can't be saved"));
                }
                last = Some(Change { author: "yard".into(), label: "The project file was damaged. This is the latest version of it.".into(), ids: vec![] });
                doc
            }
        };
        std::fs::create_dir_all(dir.join("assets"))?;
        let mut kernel = Kernel::new(dir.join("assets"));
        let eval = kernel.evaluate(&doc)?;
        // Marks it as the latest one used.
        std::fs::File::options().append(true).open(&scene)?.set_modified(SystemTime::now())?;
        let (undo, redo) = (Steps::load(&past, "undo-", &doc), Steps::load(&past, "redo-", &doc));
        Ok(Project { dir, doc, kernel, selection: Selection::default(), jobs: vec![], rev: 1, undo, redo, open_step: None, last, eval })
    }

    pub fn state(&self, agent: bool) -> State {
        State {
            rev: self.rev,
            path: self.dir.display().to_string(),
            doc: self.doc.clone(),
            params: Env::new(&self.doc.params).map(|e| e.values().clone()).unwrap_or_default(),
            eval: self.eval.clone(),
            undo: self.undo.last().map(|s| s.label.clone()),
            redo: self.redo.last().map(|s| s.label.clone()),
            last: self.last.clone(),
            selection: self.selection.clone(),
            assets: self.assets(),
            jobs: self.jobs.clone(),
            agent,
        }
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn mesh(&self, hash: &str) -> Option<Arc<MeshData>> {
        self.kernel.mesh(hash)
    }

    pub fn apply(&mut self, req: OpsRequest) -> Result<OpResult> {
        if let Some(at) = &req.only_at
            && (at.rev != self.rev() || Path::new(&at.path) != self.dir)
        {
            bail!("the project changed since these edits were worked out for it: work them out again");
        }
        let mut doc = self.doc.clone();
        let kernel = &mut self.kernel;
        let result = apply(&mut doc, &req.ops, &mut |d, id| kernel.bounds(d, id).map_err(|e| Error::Invalid(e.0)))?;
        if doc == self.doc {
            return Ok(result);
        }
        let continues = req.coalesce.is_some() && self.open_step == req.coalesce;
        self.step(doc, Change { author: req.author, label: req.label, ids: result.ids.clone() }, continues)?;
        self.open_step = req.coalesce;
        Ok(result)
    }

    /// How `ops` led from `before` to the present scene, for an editor to show one after the other; empty when there is only one thing to see. The last step has the present state.
    pub fn story(&mut self, before: &Doc, ops: &[Op], agent: bool) -> Vec<BuildStep> {
        /// More steps than this are shown several at a time.
        const MOST: usize = 16;
        /// Working out how it looked in between must not keep the agent waiting.
        const PATIENCE: Duration = Duration::from_millis(1500);
        let kernel = &mut self.kernel;
        let mut doc = before.clone();
        let mut seen: Vec<(String, Vec<String>, Doc)> = Vec::new();
        for op in ops {
            let was = doc.clone();
            let Ok(done) = apply(&mut doc, std::slice::from_ref(op), &mut |d, id| kernel.bounds(d, id).map_err(|e| Error::Invalid(e.0))) else { return Vec::new() };
            if let Some(label) = told(op, &done.ids, &was, &doc) {
                seen.push((label, done.ids, doc.clone()));
            }
        }
        if seen.len() < 2 {
            return Vec::new();
        }
        let present = self.state(agent);
        let start = Instant::now();
        let mut steps: Vec<BuildStep> = Vec::new();
        let many = seen.len().div_ceil(MOST);
        let last = (seen.len() - 1) / many;
        for (i, of) in seen.chunks(many).enumerate() {
            let label = if let [(one, ..)] = of { one.clone() } else { format!("{} and {} more", of[0].0, of.len() - 1) };
            let ids = of.iter().flat_map(|(_, ids, _)| ids.iter().cloned()).collect();
            let state = if i == last {
                present.clone()
            } else if start.elapsed() > PATIENCE {
                continue;
            } else {
                let doc = &of[of.len() - 1].2;
                let Ok(eval) = self.kernel.preview(doc) else { continue };
                State { doc: doc.clone(), eval, params: Env::new(&doc.params).map(|e| e.values().clone()).unwrap_or_default(), ..present.clone() }
            };
            steps.push(BuildStep { label, ids, state });
        }
        steps
    }

    /// Makes `doc` current as a new step, or as more of the last one.
    fn step(&mut self, doc: Doc, change: Change, continues: bool) -> Result<()> {
        // A version is a convenience: without it the change is still good.
        let _ = history::keep(&self.dir.join(HISTORY), &self.doc, now());
        let step = if continues { None } else { Some(self.undo.store(Step { label: change.label.clone(), doc: self.doc.clone() }).context(UNSAVED)?) };
        if let Err(e) = self.commit(doc, change) {
            step.into_iter().for_each(|s| self.undo.forget(s));
            return Err(e);
        }
        step.into_iter().for_each(|s| self.undo.push(s));
        self.redo.clear();
        Ok(())
    }

    pub fn versions(&self) -> Vec<Version> {
        history::versions(&self.dir.join(HISTORY))
    }

    /// Goes back to an earlier version, as a step of its own.
    pub fn restore(&mut self, at: u64, author: String) -> Result<()> {
        let doc = history::version(&self.dir.join(HISTORY), at)?;
        if doc == self.doc {
            bail!("the scene is just like that version");
        }
        let ids = self.differs(&doc);
        self.step(doc, Change { author, label: "Go back to an earlier version".into(), ids }, false)?;
        self.open_step = None;
        Ok(())
    }

    /// The objects of `doc` that are not like this in the present one.
    fn differs(&self, doc: &Doc) -> Vec<String> {
        doc.nodes.iter().filter(|n| self.doc.node(&n.id) != Some(n)).map(|n| n.id.clone()).collect()
    }

    /// Takes the last step back, or repeats the one last taken back.
    pub fn travel(&mut self, back: bool, author: String) -> Result<()> {
        let (from, to) = if back { (&self.undo, &self.redo) } else { (&self.redo, &self.undo) };
        let step = from.last().ok_or_else(|| anyhow!("nothing to {}", if back { "undo" } else { "redo" }))?;
        let (doc, label) = (step.doc.clone(), format!("{} {}", if back { "Undo" } else { "Redo" }, step.label));
        let opposite = to.store(Step { label: step.label.clone(), doc: self.doc.clone() }).context(UNSAVED)?;
        let ids = self.differs(&doc);
        // The step stays in its list until the change is saved.
        let saved = self.commit(doc, Change { author, label, ids });
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Err(e) = saved {
            to.forget(opposite);
            return Err(e);
        }
        from.pop();
        to.push(opposite);
        self.open_step = None;
        Ok(())
    }

    /// Makes `doc` current, on disk first.
    fn commit(&mut self, doc: Doc, change: Change) -> Result<()> {
        let eval = self.kernel.evaluate(&doc)?;
        history::write(&self.dir.join(SCENE), &serde_json::to_vec_pretty(&doc)?).context(UNSAVED)?;
        self.eval = eval;
        self.rev += 1;
        self.last = Some(change);
        let gone = |id: &String| doc.node(id).is_none();
        if self.selection.ids.iter().any(gone) {
            self.selection.ids.retain(|id| doc.node(id).is_some());
            self.selection.edges.clear();
            self.selection.faces.clear();
        }
        self.doc = doc;
        Ok(())
    }

    pub fn assets(&self) -> Vec<Asset> {
        let mut out: Vec<(SystemTime, Asset)> = std::fs::read_dir(self.dir.join("assets"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let (name, meta) = (e.file_name().into_string().ok()?, e.metadata().ok()?);
                Some((meta.modified().ok()?, Asset { kind: AssetKind::of(&name)?, bytes: meta.len(), name }))
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.0));
        out.into_iter().map(|a| a.1).collect()
    }

    pub fn asset_path(&self, name: &str) -> Result<PathBuf> {
        if name.contains(['/', '\\']) || name.starts_with('.') || name.is_empty() {
            bail!("`{name}` is not an asset name");
        }
        Ok(self.dir.join("assets").join(name))
    }

    /// Stores a file under a name made of its own and its content's hash, so equal files are stored once and assets never change.
    pub fn add_asset(&self, name: &str, bytes: &[u8]) -> Result<Asset> {
        store_asset(&self.dir, name, bytes)
    }

    /// Places an asset on the bed with its middle at `at`; `height` scales a model to that many millimetres.
    pub fn place(&mut self, asset: &str, title: Option<String>, at: [f64; 2], height: Option<f64>, author: &str) -> Result<OpResult> {
        let bytes = std::fs::read(self.asset_path(asset)?).with_context(|| format!("no asset {asset}"))?;
        let title = title.unwrap_or_else(|| {
            let stem = asset.rsplit_once('.').map_or(asset, |a| a.0);
            let words = stem.rsplit_once('-').map_or(stem, |a| a.0).replace('-', " ");
            words.chars().take(1).flat_map(char::to_uppercase).chain(words.chars().skip(1)).collect()
        });
        let asset_name = asset.to_owned();
        let shape = match AssetKind::of(asset) {
            Some(AssetKind::Mesh) => Shape::Mesh { asset: asset_name, stretch: [1.0.into(), 1.0.into(), 1.0.into()] },
            Some(AssetKind::Step) => Shape::Step { asset: asset_name },
            Some(AssetKind::Drawing) => Shape::Extrude { sketch: Kernel::read_sketch(asset, &bytes)?, h: 5.0.into() },
            _ => bail!("{asset} is a picture: make a model from it with generate"),
        };
        // Measured in a scratch document, so the real one gets one finished step.
        let mut init = NodeInit::from(shape);
        init.id = Some("probe".into());
        let mut probe = Doc::new("probe");
        apply(&mut probe, &[Op::Add { node: init.clone() }], &mut |_, _| unreachable!("adding measures nothing"))?;
        let eval = self.kernel.evaluate(&probe)?.remove("probe").expect("the probe was evaluated");
        if eval.mesh.is_none() {
            bail!(eval.error.unwrap_or_else(|| format!("{asset} is empty")));
        }
        let size: [f64; 3] = std::array::from_fn(|i| eval.max[i] - eval.min[i]);
        let mut pos = [at[0] - (eval.min[0] + eval.max[0]) / 2.0, at[1] - (eval.min[1] + eval.max[1]) / 2.0, -eval.min[2]];
        if let Shape::Mesh { stretch, .. } = &mut init.shape {
            let bed = self.doc.printer.bed;
            let largest = size.iter().copied().fold(0.0, f64::max);
            let k = match height {
                Some(h) if h > 0.0 => h / size[2],
                // glTF says metres but rarely means it, and some files have no unit at all: bring what can't be meant to a size one can work with.
                _ if largest < 1.0 || (0..3).any(|i| size[i] > bed[i]) && asset.ends_with(".glb") => 100.0 / largest,
                _ => 1.0,
            };
            let k = (k * 1e5).round() / 1e5;
            *stretch = [k.into(), k.into(), k.into()];
            pos = [at[0], at[1], 0.0];
        }
        init.id = None;
        init.name = Some(title.clone());
        init.pos = Some(pos.map(|v| tidy(v).into()));
        self.apply(OpsRequest { ops: vec![Op::Add { node: init }], author: author.into(), label: format!("Add {title}"), coalesce: None, only_at: None })
    }

    /// A free place on the bed for something new, right of everything else.
    pub fn free_spot(&self) -> [f64; 2] {
        let right = self.doc.nodes.iter().filter(|n| n.parent.is_none()).filter_map(|n| self.eval.get(&n.id)).filter(|e| e.mesh.is_some()).map(|e| e.max[0]).fold(f64::NEG_INFINITY, f64::max);
        if right.is_finite() { [right + 40.0, 0.0] } else { [0.0, 0.0] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project in a folder of its own, gone when the test ends.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> (Temp, Project) {
            let dir = std::env::temp_dir().join(format!("yard-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(SCENE), serde_json::to_vec(&Doc::new("t")).unwrap()).unwrap();
            let p = Project::open(&dir).unwrap();
            (Temp(dir), p)
        }
        fn open(&self) -> Project {
            Project::open(&self.0).unwrap()
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn add(p: &mut Project, id: &str) -> Result<OpResult> {
        let ops = serde_json::from_value(serde_json::json!([{"op": "add", "node": {"id": id, "shape": {"kind": "box", "size": [10, 10, 10]}}}])).unwrap();
        p.apply(OpsRequest { ops, author: "you".into(), label: format!("Add {id}"), coalesce: None, only_at: None })
    }

    #[test]
    fn an_agents_edits_are_told_step_by_step() {
        let (_temp, mut p) = Temp::new("story");
        let ops: Vec<Op> = serde_json::from_value(serde_json::json!([
            {"op": "param", "name": "w", "value": 20},
            {"op": "add", "node": {"id": "plate", "name": "Plate", "shape": {"kind": "box", "size": ["w", 20, 5]}}},
            {"op": "add", "node": {"id": "bore", "name": "Bore", "hole": true, "pos": [0, 0, -1], "shape": {"kind": "cylinder", "d": 5, "h": 9}}},
            {"op": "group", "ids": ["plate", "bore"], "id": "lid", "name": "Lid"},
            {"op": "set", "id": "lid", "patch": {"name": "Lid", "locked": false}},
        ]))
        .unwrap();
        let before = p.doc.clone();
        p.apply(OpsRequest { ops: ops.clone(), author: "agent".into(), label: "Lid".into(), coalesce: None, only_at: None }).unwrap();
        let steps = p.story(&before, &ops, false);
        assert_eq!(steps.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["Adding Plate", "Marking the hole Bore", "Cutting the holes into Lid"]);
        // Each shows what there was by then, and its meshes can be had.
        assert_eq!(steps.iter().map(|s| s.state.eval.len()).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(steps.iter().flat_map(|s| s.state.eval.values()).filter_map(|e| e.mesh.as_deref()).all(|hash| p.mesh(hash).is_some()));
        assert_eq!(steps[2].state, p.state(false));
        // One thing alone needs no telling, and many come several at a time.
        assert!(p.story(&before, &ops[..2], false).is_empty());
        let many: Vec<Op> = (0..40).map(|i| serde_json::from_value(serde_json::json!({"op": "add", "node": {"id": format!("b{i}"), "shape": {"kind": "box", "size": [1, 1, 1]}}})).unwrap()).collect();
        let before = p.doc.clone();
        p.apply(OpsRequest { ops: many.clone(), author: "agent".into(), label: "Many".into(), coalesce: None, only_at: None }).unwrap();
        let steps = p.story(&before, &many, false);
        assert!((10..=16).contains(&steps.len()) && steps.iter().map(|s| s.ids.len()).sum::<usize>() == 40);
        assert_eq!(steps.last().unwrap().state, p.state(false));
    }

    #[test]
    fn edits_for_another_scene_are_not_made() {
        let ((_one, mut p), (_two, mut other)) = (Temp::new("only-one"), Temp::new("only-two"));
        let at = OnlyAt { path: p.dir.display().to_string(), rev: p.rev() };
        let ask = |id: &str| OpsRequest { ops: serde_json::from_value(serde_json::json!([{"op": "add", "node": {"id": id, "shape": {"kind": "box", "size": [10, 10, 10]}}}])).unwrap(), author: "you".into(), label: id.into(), coalesce: None, only_at: Some(at.clone()) };
        assert_eq!(other.rev(), at.rev);
        assert!(other.apply(ask("a")).is_err() && has(&other).is_empty());
        p.apply(ask("a")).unwrap();
        // It is another scene now.
        assert!(p.apply(ask("b")).unwrap_err().to_string().contains("changed"));
        assert_eq!(has(&p), ["a"]);
    }

    fn has(p: &Project) -> Vec<&str> {
        p.doc.nodes.iter().map(|n| n.id.as_str()).collect()
    }

    #[test]
    fn a_step_survives_a_failed_save() {
        let (t, mut p) = Temp::new("unsaved");
        add(&mut p, "a").unwrap();
        add(&mut p, "b").unwrap();
        let block = t.0.join(".scene.json.new");
        let blocked = |p: &mut Project, f: &dyn Fn(&mut Project) -> bool| {
            std::fs::create_dir(&block).unwrap();
            assert!(!f(p), "the save was to fail");
            std::fs::remove_dir(&block).unwrap();
        };
        blocked(&mut p, &|p| p.travel(true, "you".into()).is_ok());
        assert_eq!(has(&p), ["a", "b"]);
        p.travel(true, "you".into()).unwrap();
        assert_eq!(has(&p), ["a"]);
        blocked(&mut p, &|p| p.travel(false, "you".into()).is_ok());
        blocked(&mut p, &|p| add(p, "c").is_ok());
        p.travel(false, "you".into()).unwrap();
        assert_eq!(has(&p), ["a", "b"]);
        // Nothing of the failures is left on disk either.
        let mut p = t.open();
        p.travel(true, "you".into()).unwrap();
        assert_eq!(has(&p), ["a"]);
    }

    #[test]
    fn steps_outlive_the_server() {
        let (t, mut p) = Temp::new("steps");
        for id in ["a", "b", "c"] {
            add(&mut p, id).unwrap();
        }
        p.travel(true, "you".into()).unwrap();
        let mut p = t.open();
        assert_eq!((p.state(false).undo.as_deref(), p.state(false).redo.as_deref()), (Some("Add b"), Some("Add c")));
        p.travel(false, "you".into()).unwrap();
        assert_eq!(has(&p), ["a", "b", "c"]);
        let mut p = t.open();
        p.travel(true, "you".into()).unwrap();
        p.travel(true, "you".into()).unwrap();
        // A new edit ends the way forward, also on disk.
        add(&mut p, "d").unwrap();
        let p = t.open();
        assert_eq!((has(&p), p.state(false).redo), (vec!["a", "d"], None));
    }

    #[test]
    fn a_crash_between_step_and_scene_leaves_no_empty_step() {
        let (t, mut p) = Temp::new("crash");
        add(&mut p, "a").unwrap();
        // The step to come was written, the scene was not.
        p.undo.store(Step { label: "Lost".into(), doc: p.doc.clone() }).unwrap();
        assert_eq!(t.open().state(false).undo.as_deref(), Some("Add a"));
    }

    #[test]
    fn a_damaged_scene_goes_on_from_the_latest_version() {
        let (t, mut p) = Temp::new("damaged");
        add(&mut p, "a").unwrap();
        add(&mut p, "b").unwrap();
        let scene = t.0.join(SCENE);
        let text = std::fs::read(&scene).unwrap();
        std::fs::write(&scene, &text[..text.len() / 2]).unwrap();
        // While the repair can't be saved everything stays as it is, for the next try.
        let copies = || std::fs::read_dir(&t.0).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("scene-damaged-")).count();
        let block = t.0.join(".scene.json.new");
        std::fs::create_dir(&block).unwrap();
        assert!(Project::open(&t.0).is_err());
        std::fs::remove_dir(&block).unwrap();
        assert_eq!((std::fs::read(&scene).ok().as_deref(), copies()), (Some(&text[..text.len() / 2]), 0));
        assert_eq!(has(&t.open()), ["a"]);
        assert_eq!(copies(), 1);
        // A scene of a newer Yard is not damaged: it stays as it is.
        let newer = r#"{"schema":1,"name":"t","something":"new"}"#;
        std::fs::write(&scene, newer).unwrap();
        assert!(Project::open(&t.0).is_err());
        assert_eq!(std::fs::read_to_string(&scene).unwrap(), newer);
    }

    #[test]
    fn an_earlier_version_comes_back_and_goes_again() {
        let (_t, mut p) = Temp::new("version");
        for id in ["a", "b"] {
            add(&mut p, id).unwrap();
        }
        // Kept before the second edit; the next is due only after a while.
        add(&mut p, "c").unwrap();
        let [v] = &p.versions()[..] else { panic!("{:?}", p.versions()) };
        assert_eq!(v.objects, 1);
        p.restore(v.at, "you".into()).unwrap();
        assert_eq!(has(&p), ["a"]);
        p.travel(true, "you".into()).unwrap();
        assert_eq!(has(&p), ["a", "b", "c"]);
    }
}
