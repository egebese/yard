//! What a project was before: the steps of undo and redo, and versions kept now and then. All in its `.history` folder, one packed file each.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};
use yard_model::{Doc, Version};

const STEPS: usize = 200;
/// Seconds of work between two versions, and how many are kept.
const EVERY: u64 = 20 * 60;
const VERSIONS: usize = 100;

/// Replaces a file as a whole: whatever happens meanwhile, either the old or the new one is there.
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| anyhow!("{} is no file", path.display()))?;
    let temp = path.with_file_name(format!(".{name}.new"));
    let mut file = fs::File::create(&temp)?;
    file.write_all(bytes)?;
    // Without this a power cut can leave the new name on an empty file.
    file.sync_all()?;
    Ok(fs::rename(&temp, path)?)
}

fn pack(what: &impl Serialize) -> Result<Vec<u8>> {
    let mut out = GzEncoder::new(Vec::new(), Compression::default());
    serde_json::to_writer(&mut out, what)?;
    Ok(out.finish()?)
}

fn unpack<T: for<'a> Deserialize<'a>>(path: &Path) -> Result<T> {
    let mut text = Vec::new();
    GzDecoder::new(fs::File::open(path)?).read_to_end(&mut text)?;
    Ok(serde_json::from_slice(&text)?)
}

/// The files of `dir` named `{prefix}{number}…`, by number.
fn numbered(dir: &Path, prefix: &str) -> Vec<(u64, PathBuf)> {
    let mut out: Vec<(u64, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let rest = name.strip_prefix(prefix)?.strip_suffix(".json.gz")?;
            Some((rest.split('-').next()?.parse().ok()?, e.path()))
        })
        .collect();
    out.sort();
    out
}

/// A document to go back (or forward) to, and what the step between is called.
#[derive(Serialize, Deserialize)]
pub struct Step {
    pub label: String,
    pub doc: Doc,
}

/// The steps one way, the next one last. In memory as on disk.
pub struct Steps {
    dir: PathBuf,
    /// `undo-` or `redo-`
    prefix: &'static str,
    steps: Vec<(u64, Step)>,
}

/// A step that is on disk but not in the list yet.
pub struct Stored(u64, Step);

impl Steps {
    /// `now` is the document as it is. A step to that very document was left by a crash halfway through a change.
    pub fn load(dir: &Path, prefix: &'static str, now: &Doc) -> Steps {
        // One that can't be read, from an older Yard perhaps, ends the way back: what is beyond it would skip a step.
        let mut steps: Vec<(u64, Step)> = numbered(dir, prefix).into_iter().rev().map_while(|(n, path)| Some((n, unpack(&path).ok()?))).skip_while(|(_, s): &(u64, Step)| s.doc == *now).collect();
        steps.reverse();
        for (_, path) in numbered(dir, prefix).into_iter().filter(|(n, _)| steps.iter().all(|s| s.0 != *n)) {
            let _ = fs::remove_file(path);
        }
        Steps { dir: dir.to_owned(), prefix, steps }
    }

    fn file(&self, number: u64) -> PathBuf {
        self.dir.join(format!("{}{number:08}.json.gz", self.prefix))
    }

    pub fn last(&self) -> Option<&Step> {
        self.steps.last().map(|s| &s.1)
    }

    /// Writes a step down, before the change it belongs to is made.
    pub fn store(&self, step: Step) -> Result<Stored> {
        let number = self.steps.last().map_or(1, |s| s.0 + 1);
        fs::create_dir_all(&self.dir)?;
        write(&self.file(number), &pack(&step)?)?;
        Ok(Stored(number, step))
    }

    /// The change did not happen.
    pub fn forget(&self, Stored(number, _): Stored) {
        let _ = fs::remove_file(self.file(number));
    }

    pub fn push(&mut self, Stored(number, step): Stored) {
        self.steps.push((number, step));
        if self.steps.len() > STEPS {
            let (old, _) = self.steps.remove(0);
            let _ = fs::remove_file(self.file(old));
        }
    }

    pub fn pop(&mut self) {
        if let Some((number, _)) = self.steps.pop() {
            let _ = fs::remove_file(self.file(number));
        }
    }

    pub fn clear(&mut self) {
        while !self.steps.is_empty() {
            self.pop();
        }
    }
}

const VERSION: &str = "version-";

/// Keeps `doc` as a version unless the latest one is recent.
pub fn keep(dir: &Path, doc: &Doc, now: u64) -> Result<()> {
    let kept = numbered(dir, VERSION);
    if doc.nodes.is_empty() || kept.last().is_some_and(|(at, _)| now < at + EVERY) {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    write(&dir.join(format!("{VERSION}{now}-{}.json.gz", doc.nodes.len())), &pack(doc)?)?;
    for (_, old) in kept.iter().take((kept.len() + 1).saturating_sub(VERSIONS)) {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

pub fn versions(dir: &Path) -> Vec<Version> {
    let objects = |path: &Path| path.file_name()?.to_str()?.strip_suffix(".json.gz")?.rsplit('-').next()?.parse().ok();
    numbered(dir, VERSION).into_iter().rev().filter_map(|(at, path)| Some(Version { at, objects: objects(&path)? })).collect()
}

pub fn version(dir: &Path, at: u64) -> Result<Doc> {
    let (_, path) = numbered(dir, VERSION).into_iter().find(|(t, _)| *t == at).ok_or_else(|| anyhow!("no version {at}"))?;
    unpack(&path).with_context(|| format!("version {at} can't be read"))
}

/// The latest readable document a project had, for when its own file is damaged.
pub fn latest(dir: &Path) -> Option<Doc> {
    let mut all = numbered(dir, VERSION);
    all.extend(numbered(dir, "undo-"));
    let written = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
    all.sort_by_key(|(_, path)| std::cmp::Reverse(written(path)));
    all.iter().find_map(|(_, path)| unpack::<Step>(path).map(|s| s.doc).or_else(|_| unpack::<Doc>(path)).ok())
}
