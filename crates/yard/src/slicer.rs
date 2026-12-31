//! Slicing with Bambu Studio's command line, and reading back the G-code for the layer preview.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};
use yard_model::*;

use crate::project;

type Profile = Map<String, Value>;

/// Where Bambu Studio is, `BAMBU_STUDIO` first.
pub(crate) fn app() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut places: Vec<PathBuf> = std::env::var_os("BAMBU_STUDIO").map(PathBuf::from).into_iter().collect();
    places.extend(["/Applications".into(), home.join("Applications")].map(|d: PathBuf| d.join("BambuStudio.app")));
    // brew's --appdir can be on another disk.
    places.extend(std::fs::read_dir("/Volumes").into_iter().flatten().flatten().map(|d| d.path().join("Applications/BambuStudio.app")));
    places.into_iter().find(|p| p.join("Contents/MacOS/BambuStudio").is_file())
}

fn profiles(app: &Path, kind: &str) -> PathBuf {
    app.join("Contents/Resources/profiles/BBL").join(kind)
}

/// A profile with everything it inherits filled in: the command line does not look parents up.
fn flat(app: &Path, kind: &str, name: &str) -> Result<Profile> {
    let path = profiles(app, kind).join(format!("{name}.json"));
    let own: Profile = serde_json::from_slice(&std::fs::read(&path).with_context(|| format!("no profile {}", path.display()))?)?;
    let mut out = Profile::new();
    let parents = own.get("inherits").into_iter().chain(own.get("include").and_then(Value::as_array).into_iter().flatten());
    for parent in parents.filter_map(Value::as_str).filter(|p| !p.is_empty()) {
        out.extend(flat(app, kind, parent)?);
    }
    out.extend(own);
    Ok(out)
}

fn text<'a>(p: &'a Profile, key: &str) -> Option<&'a str> {
    p.get(key)?.as_str()
}

/// The names of the profiles of `kind` that people may choose.
fn names(app: &Path, kind: &str) -> Vec<String> {
    let files = std::fs::read_dir(profiles(app, kind)).into_iter().flatten().flatten();
    files.filter_map(|f| f.file_name().to_str()?.strip_suffix(".json").map(str::to_owned)).collect()
}

/// What a printer can use: display name → profile name.
#[derive(Clone, Default)]
struct Choices {
    materials: Vec<(String, String)>,
    qualities: Vec<(String, String)>,
    /// The quality its maker starts with.
    quality: String,
}

fn machine_name(printer: &Printer) -> String {
    format!("{} {} nozzle", printer.name.trim(), printer.nozzle)
}

fn choices_of(app: &Path, printer: &Printer) -> Option<Choices> {
    choices(app, &machine_name(printer))
}

/// Reading a few hundred profiles takes a moment, so each printer's are kept.
fn choices(app: &Path, machine: &str) -> Option<Choices> {
    static KNOWN: Mutex<Option<HashMap<String, Choices>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_default();
    if let Some(c) = known.get(machine) {
        return Some(c.clone());
    }
    let printer = flat(app, "machine", machine).ok()?;
    let of = |kind: &str| -> Vec<(String, String)> {
        let fits = |name: &String| {
            flat(app, kind, name).is_ok_and(|p| text(&p, "instantiation") == Some("true") && p.get("compatible_printers").and_then(Value::as_array).is_some_and(|l| l.iter().any(|m| m == machine)))
        };
        names(app, kind).into_iter().filter(fits).map(|n| (n.split(" @").next().unwrap_or(&n).to_owned(), n)).collect()
    };
    let short = |n: &str| n.split(" @").next().unwrap_or(n).to_owned();
    let (mut materials, mut qualities) = (of("filament"), of("process"));
    // The everyday ones first, then by name.
    const USUAL: [&str; 10] = ["Bambu PLA Basic", "Bambu PLA Matte", "Bambu PETG HF", "Bambu PETG Basic", "Bambu ABS", "Bambu ASA", "Bambu TPU 95A HF", "Generic PLA", "Generic PETG", "Generic ABS"];
    let rank = |n: &str| USUAL.iter().position(|u| *u == n).unwrap_or(USUAL.len());
    materials.sort_by(|a, b| (rank(&a.0), &a.0).cmp(&(rank(&b.0), &b.0)));
    qualities.sort();
    let c = Choices { materials, qualities, quality: text(&printer, "default_print_profile").map(short).unwrap_or_default() };
    known.insert(machine.to_owned(), c.clone());
    Some(c)
}

fn bed_of(p: &Profile) -> Option<[f64; 3]> {
    let corners = p.get("printable_area")?.as_array()?;
    let far = |axis: usize| corners.iter().filter_map(|c| c.as_str()?.split('x').nth(axis)?.parse::<f64>().ok()).fold(0.0, f64::max);
    Some([far(0), far(1), text(p, "printable_height")?.parse().ok()?])
}

fn printers(app: &Path) -> &'static [SlicerPrinter] {
    static ALL: OnceLock<Vec<SlicerPrinter>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Vec<_> = names(app, "machine")
            .iter()
            .filter_map(|n| {
                let name = n.strip_suffix(" 0.4 nozzle")?;
                Some(SlicerPrinter { name: name.to_owned(), bed: bed_of(&flat(app, "machine", n).ok()?)? })
            })
            .collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    })
}

/// The first on the list called `wanted`, or having it as a word: "PETG" in the project means the first PETG.
fn material_named<'a>(materials: &'a [(String, String)], wanted: &str) -> Option<&'a str> {
    let word = wanted.to_ascii_lowercase();
    let exact = materials.iter().find(|(n, _)| n == wanted);
    exact.or_else(|| materials.iter().find(|(n, _)| n.to_ascii_lowercase().split(' ').any(|w| w == word))).map(|(n, _)| n.as_str())
}

pub fn info(printer: &Printer) -> Slicer {
    let app = app();
    let found = app.as_deref().and_then(|a| choices_of(a, printer));
    let known = found.is_some();
    let c = found.unwrap_or_default();
    let material = material_named(&c.materials, &printer.material);
    let of_layer = c.qualities.iter().find(|(n, _)| n == &c.quality && layer_of(n) == Some(printer.layer)).or_else(|| c.qualities.iter().find(|(n, _)| layer_of(n) == Some(printer.layer)));
    let defaults = SliceSettings {
        material: material.or(c.materials.first().map(|m| m.0.as_str())).unwrap_or_default().to_owned(),
        quality: of_layer.map_or(c.quality.clone(), |q| q.0.clone()),
        ..Default::default()
    };
    Slicer {
        version: app.as_deref().map(version),
        printers: app.as_deref().map(|a| printers(a).to_vec()).unwrap_or_default(),
        known,
        materials: c.materials.into_iter().map(|m| m.0).collect(),
        qualities: c.qualities.into_iter().map(|q| q.0).collect(),
        defaults,
    }
}

/// Fills in what the user left open. `material` is what the parts are of, where that differs from the project's.
pub fn settle(printer: &Printer, material: Option<&str>, choices: &SliceChoices, advice: &[Advice]) -> SliceSettings {
    let found = app().and_then(|a| choices_of(&a, printer)).unwrap_or_default();
    let base = info(printer).defaults;
    let (infill, walls) = choices.purpose.fill();
    let needs = |about: AdviceKind| advice.iter().any(|a| a.about == about);
    let own = material.and_then(|m| material_named(&found.materials, m)).map(str::to_owned);
    let qualities: Vec<&str> = found.qualities.iter().map(|q| q.0.as_str()).collect();
    SliceSettings {
        material: choices.material.clone().or(own).unwrap_or(base.material),
        quality: choices.quality.clone().unwrap_or_else(|| quality_for(choices.purpose, &qualities, printer, &base.quality)),
        infill: choices.infill.unwrap_or(infill),
        walls: choices.walls.unwrap_or(walls),
        supports: choices.supports.unwrap_or_else(|| needs(AdviceKind::Supports)),
        brim: choices.brim.unwrap_or_else(|| needs(AdviceKind::Brim)),
        orient: choices.orient,
        copies: choices.copies,
    }
}

/// What parts sliced with these settings are like inside, as far as their profile tells.
pub fn printing(printer: &Printer, settings: &SliceSettings) -> Printing {
    let plain = Printing::new(settings.walls, settings.infill, printer.nozzle);
    let profile = app().and_then(|app| {
        let name = choices_of(&app, printer)?.qualities.into_iter().find(|q| q.0 == settings.quality)?.1;
        flat(&app, "process", &name).ok()
    });
    let Some(p) = profile else { return plain };
    let number = |key: &str| text(&p, key).and_then(|v| v.parse::<f64>().ok());
    let shell = |side: &str| Some((number(&format!("{side}_shell_layers"))? * number("layer_height")?).max(number(&format!("{side}_shell_thickness")).unwrap_or(0.0)));
    let side = number("outer_wall_line_width").zip(number("inner_wall_line_width")).map(|(outer, inner)| outer + inner * settings.walls.saturating_sub(1) as f64);
    let pattern = match text(&p, "sparse_infill_pattern") {
        Some("gyroid" | "cubic" | "adaptivecubic" | "quartercubic" | "3dhoneycomb") => Infill::Even,
        Some("triangles" | "tri-hexagon" | "honeycomb") => Infill::Triangles,
        _ => Infill::Grid,
    };
    Printing { pattern, side: side.unwrap_or(plain.side), top: shell("top").unwrap_or(plain.top), bottom: shell("bottom").unwrap_or(plain.bottom), ..plain }
}

/// The quality for a purpose; `base` is the everyday one. A printer without a better one keeps that.
fn quality_for(purpose: Purpose, qualities: &[&str], printer: &Printer, base: &str) -> String {
    let (target, words): (f64, &[&str]) = match purpose {
        Purpose::Everyday => return base.to_owned(),
        Purpose::Draft => ((printer.nozzle * 0.6).max(printer.layer), &["Draft", "Standard"]),
        Purpose::Strong => (layer_of(base).unwrap_or(printer.layer), &["Strength"]),
        Purpose::Fine => ((printer.nozzle * 0.3).min(printer.layer), &["High Quality", "Fine"]),
    };
    let off = |q: &str| layer_of(q).map_or(f64::INFINITY, |l| (l - target).abs());
    let rank = |q: &str| words.iter().position(|w| q.ends_with(w)).unwrap_or(words.len());
    let best = qualities.iter().copied().min_by(|a, b| off(a).total_cmp(&off(b)).then(rank(a).cmp(&rank(b))));
    best.filter(|q| purpose != Purpose::Strong || rank(q) == 0).unwrap_or(base).to_owned()
}

/// "0.20mm Standard" → 0.2
fn layer_of(quality: &str) -> Option<f64> {
    quality.split("mm").next()?.parse().ok()
}

fn version(app: &Path) -> String {
    let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap_or_default();
    let after = plist.split("<key>CFBundleShortVersionString</key>").nth(1).unwrap_or_default();
    after.split("<string>").nth(1).and_then(|s| s.split('<').next()).unwrap_or("unknown").to_owned()
}

/// One part to slice: the name of its file, which is what Bambu Studio calls it, and its STL.
pub struct Part {
    file: String,
    stl: Vec<u8>,
}

/// `named` gives each part's name and STL.
pub fn parts(named: Vec<(String, Vec<u8>)>) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::with_capacity(named.len());
    for (name, stl) in named {
        let name: String = name.chars().map(|c| if c == '/' || c == ':' || c.is_control() { '-' } else { c }).collect();
        let file = if out.iter().any(|p| p.file == name) { format!("{name} {}", out.len() + 1) } else { name };
        out.push(Part { file, stl });
    }
    out
}

pub(crate) fn folder(id: &str) -> Result<PathBuf> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        bail!("no such slice");
    }
    Ok(project::home().join(".slices").join(id))
}

/// Slices are kept while the server runs.
pub fn clear() {
    let _ = std::fs::remove_dir_all(project::home().join(".slices"));
}

/// The project settings and even its last export may change before the user sends this slice.
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Ticket {
    pub sliced: Sliced,
    pub model: String,
    pub nozzle: f64,
    pub material: String,
    pub plate: String,
    pub missing: bool,
}

/// Writes the G-code of `parts` for `printer` to `out`.
pub fn slice(printer: &Printer, parts: &[Part], plan: SlicePlan, out: &Path) -> Result<Sliced> {
    let settings = &plan.settings;
    let app = app().ok_or_else(|| anyhow!("Bambu Studio does the slicing and is not installed: brew install --cask bambu-studio"))?;
    let machine = machine_name(printer);
    let c = choices_of(&app, printer).ok_or_else(|| anyhow!("Bambu Studio has no printer `{machine}`: choose one of its printers"))?;
    let pick = |list: &[(String, String)], wanted: &str, what: &str| {
        list.iter().find(|(n, _)| n == wanted).map(|(_, p)| p.clone()).ok_or_else(|| anyhow!("{machine} has no {what} `{wanted}`; it has: {}", list.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join(", ")))
    };
    let material = pick(&c.materials, &settings.material, "material")?;
    let quality = pick(&c.qualities, &settings.quality, "quality")?;
    if settings.infill > 100 || !(1..=20).contains(&settings.walls) || !(1..=100).contains(&settings.copies) {
        bail!("infill goes from 0 to 100 %, walls from 1 to 20 and copies from 1 to 100");
    }
    if parts.is_empty() {
        bail!("there is nothing to slice");
    }

    let id = format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_micros());
    let dir = folder(&id)?;
    std::fs::create_dir_all(dir.join("parts"))?;
    let write = |kind: &str, name: &str, own: Value| -> Result<Profile> {
        let mut p = flat(&app, kind, name)?;
        // With its parent named, Bambu Studio would complain that it differs from it.
        p.insert("inherits".into(), "".into());
        if let Value::Object(own) = own {
            p.extend(own);
        }
        std::fs::write(dir.join(format!("{kind}.json")), serde_json::to_vec(&p)?)?;
        Ok(p)
    };
    write("machine", &machine, json!({}))?;
    let filament = write("filament", &material, json!({}))?;
    let kind = filament.get("filament_type").context("no material type in the filament profile")?;
    let material = kind.as_str().or_else(|| kind[0].as_str()).context("no material type in the filament profile")?.to_owned();
    let plate = "Textured PEI Plate";
    let mut own = json!({
        // What these printers come with, and the one plate every material here sticks to.
        "curr_bed_type": plate,
        "sparse_infill_density": format!("{}%", settings.infill),
        "wall_loops": settings.walls.to_string(),
        "enable_support": if settings.supports { "1" } else { "0" },
    });
    // Bambu Studio lays solid plastic only in lines, not as a grid.
    if settings.infill == 100 {
        own["sparse_infill_pattern"] = "zig-zag".into();
    }
    if settings.brim {
        own["brim_type"] = "outer_only".into();
    }
    write("process", &quality, own)?;

    let mut files = Vec::new();
    for part in parts {
        let path = dir.join("parts").join(format!("{}.stl", part.file));
        std::fs::write(&path, &part.stl)?;
        files.push(path);
    }
    let file = |name: &str| dir.join(name).display().to_string();
    let run = Command::new(app.join("Contents/MacOS/BambuStudio"))
        .args(["--debug", "1", "--datadir", &file("data")])
        .args(["--load-settings", &format!("{};{}", file("machine.json"), file("process.json")), "--load-filaments", &file("filament.json")])
        .args(["--arrange", "1", "--orient", if settings.orient { "1" } else { "0" }, "--ensure-on-bed"])
        .args(["--clone-objects", &vec![settings.copies.to_string(); files.len()].join(",")])
        .args(["--slice", "0", "--outputdir", &dir.display().to_string(), "--export-3mf", "sliced.gcode.3mf"])
        .args(&files)
        .output()
        .context("can't run Bambu Studio")?;
    let _ = std::fs::remove_dir_all(dir.join("data"));
    let _ = std::fs::remove_dir_all(dir.join("parts"));

    let result: Value = std::fs::read(dir.join("result.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if !run.status.success() || result["return_code"] != 0 || !dir.join("sliced.gcode.3mf").is_file() {
        let _ = std::fs::remove_dir_all(&dir);
        // The log names the cause better than the general message.
        let log = String::from_utf8_lossy(&run.stdout).into_owned() + &String::from_utf8_lossy(&run.stderr);
        let cause = log.lines().rev().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('[') && !l.starts_with("run found error"));
        let general = result["error_string"].as_str().filter(|s| *s != "Success.");
        bail!("Bambu Studio can't slice this: {}", cause.or(general).unwrap_or("it gave no reason"));
    }
    let mut plates = Vec::new();
    let mut warnings = Vec::new();
    for (i, plate) in result["sliced_plates"].as_array().into_iter().flatten().enumerate() {
        let gcode = std::fs::File::open(dir.join(format!("plate_{}.gcode", i + 1)))?;
        let mut p = header(std::io::BufReader::new(gcode))?;
        p.objects = plate["objects"].as_array().into_iter().flatten().filter_map(|o| o["name"].as_str()).map(part_name).collect();
        warnings.extend(plate["warning_message"].as_str().filter(|w| !w.is_empty()).map(str::to_owned));
        plates.push(p);
    }
    let missing = left_out(parts, settings.copies, &plates);
    let incomplete = missing.is_some();
    warnings.extend(missing);
    std::fs::copy(dir.join("sliced.gcode.3mf"), out)?;
    let sliced = Sliced { id, path: out.display().to_string(), plates, warnings, plan };
    let ticket = Ticket { sliced, model: printer.name.trim().to_owned(), nozzle: printer.nozzle, material, plate: plate.into(), missing: incomplete };
    std::fs::write(dir.join("ticket.json"), serde_json::to_vec(&ticket)?)?;
    Ok(ticket.sliced)
}

/// A sliced object is named after its file, copies with a number behind: `Rail.stl_2`.
fn part_name(object: &str) -> String {
    object.rsplit_once(".stl").map_or(object, |(name, _)| name).to_owned()
}

/// Bambu Studio says nothing about parts it finds no room for.
fn left_out(parts: &[Part], copies: u32, plates: &[SlicedPlate]) -> Option<String> {
    let sliced = |name: &str| plates.iter().flat_map(|p| &p.objects).filter(|o| o.as_str() == name).count();
    let mut names: Vec<&str> = parts.iter().map(|p| p.file.as_str()).collect();
    names.retain(|n| sliced(n) < copies as usize);
    (!names.is_empty()).then(|| format!("Not in the G-code, because the bed has no room for them: {}", names.join(", ")))
}

/// Time, weight and layers from the comments a G-code file starts with.
fn header(gcode: impl std::io::BufRead) -> Result<SlicedPlate> {
    let mut p = SlicedPlate { seconds: 0, grams: 0.0, meters: 0.0, layers: 0, objects: vec![] };
    for line in gcode.lines() {
        let line = line?;
        if line.starts_with("; HEADER_BLOCK_END") {
            break;
        }
        for (key, value) in line.trim_start_matches("; ").split(';').filter_map(|s| s.trim().split_once(": ")) {
            // Several materials are listed with commas.
            let sum = || value.split(',').filter_map(|v| v.trim().parse::<f64>().ok()).sum::<f64>();
            match key.trim_end_matches(' ') {
                "total estimated time" => p.seconds = seconds(value),
                "total layer number" => p.layers = sum() as u32,
                "total filament length [mm]" => p.meters = sum() / 1000.0,
                "total filament weight [g]" => p.grams = sum(),
                _ => {}
            }
        }
    }
    Ok(p)
}

/// "1d 2h 3m 4s"
fn seconds(text: &str) -> u64 {
    let part = |s: &str| {
        let (n, unit) = s.split_at(s.len().checked_sub(1)?);
        Some(n.parse::<u64>().ok()? * match unit { "d" => 86400, "h" => 3600, "m" => 60, "s" => 1, _ => return None })
    };
    text.split_whitespace().filter_map(part).sum()
}

/// The lines of plastic of a plate, encoded.
pub fn toolpaths(id: &str, plate: u32) -> Result<Vec<u8>> {
    let dir = folder(id)?;
    let gcode = std::fs::read_to_string(dir.join(format!("plate_{}.gcode", plate + 1))).map_err(|_| anyhow!("no such plate: slice again"))?;
    let machine: Profile = serde_json::from_slice(&std::fs::read(dir.join("machine.json"))?)?;
    let bed = bed_of(&machine).context("the printer has no bed size")?;
    Ok(parse(&gcode, [bed[0] / 2.0, bed[1] / 2.0]).encode())
}

/// Opens a slice in Bambu Studio, which sends it to the printer.
pub fn open(id: &str) -> Result<()> {
    open_file(&folder(id)?.join("sliced.gcode.3mf"))
}

pub(crate) fn open_file(file: &Path) -> Result<()> {
    let app = app().context("Bambu Studio is not installed")?;
    if !file.is_file() {
        bail!("no such slice: slice again");
    }
    if !Command::new("open").arg("-a").arg(app).arg(file).status()?.success() {
        bail!("can't open the slice in Bambu Studio");
    }
    Ok(())
}

fn feature(name: &str) -> Feature {
    match name {
        "Outer wall" => Feature::OuterWall,
        "Inner wall" | "Floating vertical shell" => Feature::InnerWall,
        "Overhang wall" => Feature::Overhang,
        "Sparse infill" => Feature::Infill,
        "Internal solid infill" | "Gap infill" => Feature::Solid,
        "Top surface" | "Ironing" => Feature::Top,
        "Bottom surface" => Feature::Bottom,
        "Bridge" | "Internal Bridge" => Feature::Bridge,
        "Support" | "Support interface" | "Support transition" => Feature::Support,
        "Skirt" | "Brim" => Feature::Skirt,
        _ => Feature::Other,
    }
}

fn parse(gcode: &str, middle: [f64; 2]) -> Toolpaths {
    let mut out = Toolpaths::default();
    let (mut at, mut e, mut relative) = ([0.0_f64; 2], 0.0_f64, false);
    let (mut z, mut height, mut width, mut kind) = (0.0_f32, 0.2_f32, 0.42_f32, Feature::Other);
    // Before the first layer the printer cleans its nozzle; after the last it parks.
    let mut printing = false;
    for line in gcode.lines() {
        if let Some(note) = line.strip_prefix("; ") {
            let value = |key| note.strip_prefix(key).map(str::trim);
            if note.starts_with("CHANGE_LAYER") {
                printing = true;
                out.layers.push(Layer { z, height, end: out.lines.len() as u32 });
            } else if let Some(v) = value("Z_HEIGHT:").and_then(|v| v.parse().ok()) {
                z = v;
            } else if let Some(v) = value("LAYER_HEIGHT:").and_then(|v| v.parse().ok()) {
                height = v;
            } else if let Some(v) = value("LINE_WIDTH:").and_then(|v| v.parse().ok()) {
                width = v;
            } else if let Some(v) = value("FEATURE:") {
                kind = feature(v);
            } else if note.starts_with("EXECUTABLE_BLOCK_END") {
                break;
            }
            if let Some(l) = out.layers.last_mut() {
                (l.z, l.height) = (z, height);
            }
            continue;
        }
        let code = line.split(';').next().unwrap_or_default();
        let mut words = code.split_ascii_whitespace();
        let command = words.next().unwrap_or_default();
        match command {
            "M82" => relative = false,
            "M83" => relative = true,
            "G0" | "G1" | "G2" | "G3" | "G92" => {
                let (mut to, mut centre, mut fed) = (at, [0.0; 2], None);
                for w in words {
                    let Some(v) = w.get(1..).and_then(|v| v.parse::<f64>().ok()) else { continue };
                    match w.as_bytes()[0] {
                        b'X' => to[0] = v,
                        b'Y' => to[1] = v,
                        b'I' => centre[0] = v,
                        b'J' => centre[1] = v,
                        b'E' => fed = Some(v),
                        _ => {}
                    }
                }
                let pushed = fed.map_or(0.0, |v| if relative { v } else { v - e });
                e = fed.unwrap_or(e);
                if command != "G92" && printing && pushed > 0.0 && to != at {
                    let mut line = |a: [f64; 2], b: [f64; 2]| out.lines.push(Toolpath { from: [0, 1].map(|i| (a[i] - middle[i]) as f32), to: [0, 1].map(|i| (b[i] - middle[i]) as f32), width, feature: kind });
                    if command.starts_with("G2") || command.starts_with("G3") {
                        let mut from = at;
                        for p in arc(at, to, [at[0] + centre[0], at[1] + centre[1]], command == "G3") {
                            line(from, p);
                            from = p;
                        }
                    } else {
                        line(at, to);
                    }
                }
                at = to;
                if let Some(l) = out.layers.last_mut() {
                    l.end = out.lines.len() as u32;
                }
            }
            _ => {}
        }
    }
    out
}

/// Points along an arc, 0.02 mm true, ending at `to`.
fn arc(from: [f64; 2], to: [f64; 2], c: [f64; 2], left: bool) -> impl Iterator<Item = [f64; 2]> {
    let r = (from[0] - c[0]).hypot(from[1] - c[1]);
    let (a, b) = ((from[1] - c[1]).atan2(from[0] - c[0]), (to[1] - c[1]).atan2(to[0] - c[0]));
    let turn = if left { (b - a).rem_euclid(std::f64::consts::TAU) } else { -(a - b).rem_euclid(std::f64::consts::TAU) };
    let step = 2.0 * (1.0 - (0.02 / r.max(0.02)).min(1.0)).acos();
    let n = (turn.abs() / step.max(0.05)).ceil().max(1.0) as u32;
    (1..=n).map(move |i| if i == n { to } else { let t = a + turn * f64::from(i) / f64::from(n); [c[0] + r * t.cos(), c[1] + r * t.sin()] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_layers_arcs_and_only_plastic() {
        let gcode = "M83\nG1 X9 Y9 E5\n; CHANGE_LAYER\n; Z_HEIGHT: 0.2\n; LAYER_HEIGHT: 0.2\nG1 X10 Y0\n; FEATURE: Outer wall\n; LINE_WIDTH: 0.5\nG3 X0 Y10 I-10 J0 E1\nG1 X5 Y10 E-.1\n; CHANGE_LAYER\n; Z_HEIGHT: 0.44\n; LAYER_HEIGHT: 0.24\n; FEATURE: Sparse infill\nG1 X5 Y0 E.3\n";
        let t = parse(gcode, [0.0, 0.0]);
        assert_eq!(t.layers.len(), 2);
        assert_eq!((t.layers[1].z, t.layers[1].height, t.layers[1].end), (0.44, 0.24, t.lines.len() as u32));
        let wall = &t.lines[..t.layers[0].end as usize];
        assert!(wall.iter().all(|l| l.feature == Feature::OuterWall && l.width == 0.5));
        // A quarter turn to the left about the origin, never the long way round.
        assert!(wall.iter().all(|l| (l.to[0].hypot(l.to[1]) - 10.0).abs() < 1e-3 && l.to[0] > -1e-3 && l.to[1] > 0.0));
        assert_eq!(wall.last().map(|l| l.to), Some([0.0, 10.0]));
        assert_eq!(t.lines[t.layers[0].end as usize..], [Toolpath { from: [5.0, 10.0], to: [5.0, 0.0], width: 0.5, feature: Feature::Infill }]);
        assert_eq!(Toolpaths::decode(&t.encode()), Some(t));
    }

    #[test]
    fn a_purpose_picks_among_the_qualities_a_printer_has() {
        let p2s = ["0.08mm High Quality", "0.12mm High Quality", "0.16mm Standard", "0.20mm High Quality", "0.20mm Standard", "0.24mm Standard"];
        let x1c = ["0.12mm Fine", "0.20mm Standard", "0.20mm Strength", "0.24mm Draft"];
        let printer = Printer::default();
        let pick = |purpose, list: &[&str]| quality_for(purpose, list, &printer, "0.20mm Standard");
        assert_eq!([Purpose::Draft, Purpose::Everyday, Purpose::Strong, Purpose::Fine].map(|p| pick(p, &p2s)), ["0.24mm Standard", "0.20mm Standard", "0.20mm Standard", "0.12mm High Quality"]);
        assert_eq!([Purpose::Draft, Purpose::Strong, Purpose::Fine].map(|p| pick(p, &x1c)), ["0.24mm Draft", "0.20mm Strength", "0.12mm Fine"]);
        // Never finer than asked for in the project when it only has to be quick.
        let coarse = Printer { layer: 0.28, ..Printer::default() };
        assert_eq!(quality_for(Purpose::Draft, &["0.24mm Draft", "0.28mm Extra Draft"], &coarse, "0.28mm Extra Draft"), "0.28mm Extra Draft");
        assert_eq!(pick(Purpose::Fine, &[]), "0.20mm Standard");
    }

    #[test]
    fn reads_the_header() {
        let text = "; model printing time: 1h 31m 11s; total estimated time: 1d 1h 38m 13s\n; total layer number: 250\n; total filament length [mm] : 26024.20\n; total filament weight [g] : 80.12,1.5\n; HEADER_BLOCK_END\n; total layer number: 9\n";
        let p = header(text.as_bytes()).unwrap();
        assert_eq!((p.seconds, p.layers), (92293, 250));
        assert!((p.grams - 81.62).abs() < 1e-9 && (p.meters - 26.0242).abs() < 1e-9);
    }
}
