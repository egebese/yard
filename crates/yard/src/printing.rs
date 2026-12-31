//! From a slice to a finished print. Yard reads status; the user starts the job in Bambu's app.

use std::collections::HashMap;
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use axum::extract::{Path as UrlPath, Query, State as Shared};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};
use yard_model::*;
use yard_printer::{Event, model, valid_serial};

use crate::server::{Answer, App, Ctx, blocking};
use crate::slicer::Ticket;
use crate::{history, project, slicer};

const CONNECT: &str = "Install Bambu Connect: https://wiki.bambulab.com/en/software/bambu-connect";
const PRINTERS: &str = ".printers.json";
const PRINTS: &str = "prints.json";

#[cfg(target_os = "macos")]
mod system {
    use anyhow::{Context, Result};
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};
    use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

    const SERVICE: &str = "Yard printer";

    pub fn connect() -> bool {
        let url = NSURL::URLWithString(&NSString::from_str("bambu-connect://import-file")).expect("Connect URL");
        NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&url).is_some()
    }

    pub fn code(serial: &str) -> Result<String> {
        let bytes = get_generic_password(SERVICE, serial).context("Can't read the LAN access code from Keychain. Enter the code again.")?;
        String::from_utf8(bytes).context("Invalid access code in Keychain")
    }

    pub fn save(serial: &str, code: Option<&str>) -> Result<()> {
        if let Some(code) = code {
            set_generic_password(SERVICE, serial, code.as_bytes()).context("Can't store the LAN access code in Keychain")?;
        } else if let Err(e) = delete_generic_password(SERVICE, serial) && e.code() != -25300 { // errSecItemNotFound
            return Err(e).context("Can't remove the LAN access code from Keychain");
        }
        Ok(())
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    use anyhow::{Result, bail};
    pub fn connect() -> bool { false }
    pub fn code(_: &str) -> Result<String> { bail!("Printer connections need the macOS Keychain") }
    pub fn save(_: &str, _: Option<&str>) -> Result<()> { bail!("Printer connections need the macOS Keychain") }
}

struct Connection {
    printer: LinkedPrinter,
    grams: HashMap<String, f64>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) { self.task.abort() }
}

#[derive(Default)]
struct State {
    added: Vec<Connection>,
    found: Vec<PrinterLink>,
    connect: bool,
}

impl State {
    fn snapshot(&self) -> Printers {
        Printers { printers: self.added.iter().map(|c| c.printer.clone()).collect(), found: self.found.clone(), connect: self.connect }
    }
}

type Search = watch::Receiver<Option<std::result::Result<(), String>>>;

#[derive(Default)]
pub struct Desk {
    state: Mutex<State>,
    edits: Mutex<()>,
    records: Mutex<Ledger>,
    changed: Arc<Notify>,
    search: Mutex<Option<Search>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> { mutex.lock().unwrap_or_else(|e| e.into_inner()) }

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Vec<T>> {
    match fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data).with_context(|| format!("Can't read {}", path.display()))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.into()),
    }
}

pub fn start(app: &Arc<App>) {
    let path = project::home().join(PRINTERS);
    let links = read::<PrinterLink>(&path).unwrap_or_else(|e| { eprintln!("{e:#}"); vec![] });
    let mut state = lock(&app.desk.state);
    state.connect = system::connect();
    // Even a handoff without a selected printer can be recognised when the user adds one later.
    let mut ledger = lock(&app.desk.records);
    for p in project::list() {
        if let Err(e) = ledger.resume(Path::new(&p.path)) { eprintln!("{e:#}") }
    }
    drop(ledger);
    state.added = links.into_iter().map(|link| connection(app, link)).collect();
    let mut last = state.snapshot();
    let changed = app.desk.changed.clone();
    let weak = Arc::downgrade(app);
    tokio::spawn(async move {
        loop {
            changed.notified().await;
            let Some(app) = weak.upgrade() else { break };
            let snapshot = lock(&app.desk.state).snapshot();
            if snapshot != last {
                let message = PrintersMessage { printers: snapshot };
                let _ = app.view.send(serde_json::to_string(&message).expect("printers serialise").into());
                last = message.printers;
                drop(app);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    });
}

fn connection(app: &Arc<App>, link: PrinterLink) -> Connection {
    let weak = Arc::downgrade(app);
    let serial = link.serial.clone();
    let ip = link.ip.parse::<IpAddr>();
    let task = tokio::spawn(async move {
        let report = |event| {
            let Some(app) = weak.upgrade() else { return };
            let mut state = lock(&app.desk.state);
            // A previous connection can be finishing a callback as the user changes the address.
            let Some(current) = state.added.iter_mut().find(|c| c.task.id() == tokio::task::id()) else { return };
            match event {
                Event::Model(name) => current.printer.link.model = name,
                Event::Status(status, grams) => {
                    current.grams = grams;
                    // Keep the actual heartbeat time for GET without waking every editor for it.
                    if let (PrinterStatus::Online(old), PrinterStatus::Online(new)) = (&mut current.printer.status, &status) {
                        old.updated = new.updated;
                    }
                    if current.printer.status == status { return }
                    let old = std::mem::replace(&mut current.printer.status, status);
                    if let PrinterStatus::Online(live) = &current.printer.status && !live.job.is_empty()
                        && !matches!(old, PrinterStatus::Online(previous) if previous.job == live.job && previous.phase == live.phase) {
                        let (job, phase) = (live.job.clone(), live.phase);
                        drop(state);
                        tokio::task::block_in_place(|| {
                            if let Err(e) = lock(&app.desk.records).follow(&serial, &job, phase) { eprintln!("Can't update the print: {e:#}") }
                        });
                    }
                }
            }
            app.desk.changed.notify_one();
        };
        let code = tokio::task::block_in_place(|| system::code(&serial));
        match (ip, code) {
            (Ok(ip), Ok(code)) if valid_serial(&serial) => yard_printer::monitor(ip, &serial, &code, report).await,
            (_, Err(e)) => report(Event::Status(PrinterStatus::Offline { why: e.to_string() }, HashMap::new())),
            _ => report(Event::Status(PrinterStatus::Offline { why: "Check the IP address and serial number.".into() }, HashMap::new())),
        }
    });
    Connection { printer: LinkedPrinter { link, status: PrinterStatus::Connecting }, grams: HashMap::new(), task }
}

pub fn printers(app: &App) -> Printers {
    let connect = system::connect();
    let mut state = lock(&app.desk.state);
    if state.connect != connect { state.connect = connect; app.desk.changed.notify_one() }
    state.snapshot()
}

fn change(app: &Arc<App>, serial: &str, add: Option<AddPrinter>) -> Result<Printers> {
    let serial = serial.trim().to_ascii_uppercase();
    if !valid_serial(&serial) { bail!("Enter the serial number from the printer's LAN page") }
    let _guard = lock(&app.desk.edits);
    let path = project::home().join(PRINTERS);
    let mut links = read::<PrinterLink>(&path)?;
    let old = links.iter().position(|l| l.serial == serial);
    let mut reconnect = false;
    let new = if let Some(add) = &add {
        let ip: IpAddr = add.ip.trim().parse().context("Enter the printer's IP address")?;
        let previous = old.map(|i| &links[i]);
        let model = if add.model.trim().is_empty() { previous.map(|l| l.model.clone()).unwrap_or_default() } else { model(add.model.trim()) };
        let name = if add.name.trim().is_empty() { previous.map(|l| l.name.clone()).unwrap_or_else(|| if model.is_empty() { serial.clone() } else { model.clone() }) } else { add.name.trim().to_owned() };
        let link = PrinterLink { serial: serial.clone(), name, model, ip: ip.to_string() };
        reconnect = add.code.is_some() || previous.is_none_or(|l| l.ip != link.ip);
        if let Some(code) = add.code.as_deref() {
            if code.len() != 8 || !code.bytes().all(|c| c.is_ascii_graphic()) { bail!("Enter the 8-character LAN access code") }
        } else if old.is_none() { bail!("Enter the printer's LAN access code") }
        if let Some(i) = old { links[i] = link.clone() } else { links.push(link.clone()) }
        Some(link)
    } else {
        links.remove(old.context("No such printer")?);
        None
    };
    history::write(&path, &serde_json::to_vec_pretty(&links)?)?;
    let credentials = match &add {
        Some(a) if a.code.is_none() => Ok(()),
        Some(a) => system::save(&serial, a.code.as_deref()),
        None => system::save(&serial, None),
    };
    if let Err(error) = credentials {
        let state = lock(&app.desk.state);
        let before: Vec<_> = state.added.iter().map(|c| &c.printer.link).collect();
        history::write(&path, &serde_json::to_vec_pretty(&before)?)?;
        return Err(error);
    }
    let mut state = lock(&app.desk.state);
    state.found.retain(|l| l.serial != serial);
    let index = state.added.iter().position(|c| c.printer.link.serial == serial);
    match (index, new) {
        (Some(i), Some(link)) if !reconnect => state.added[i].printer.link = link,
        (Some(i), Some(link)) => state.added[i] = connection(app, link),
        (None, Some(link)) => state.added.push(connection(app, link)),
        (Some(i), None) => { state.added.remove(i); }
        (None, None) => (),
    }
    app.desk.changed.notify_one();
    Ok(state.snapshot())
}

fn search(app: &Arc<App>) -> Search {
    let mut running = lock(&app.desk.search);
    if let Some(rx) = &*running && rx.borrow().is_none() { return rx.clone() }
    let (tx, rx) = watch::channel(None);
    *running = Some(rx.clone());
    let app = app.clone();
    tokio::spawn(async move {
        lock(&app.desk.state).found.clear();
        app.desk.changed.notify_one();
        let result = yard_printer::discover(|link| {
            let mut state = lock(&app.desk.state);
            if state.added.iter().any(|c| c.printer.link.serial == link.serial) { return }
            if let Some(old) = state.found.iter_mut().find(|l| l.serial == link.serial) { *old = link } else { state.found.push(link) }
            app.desk.changed.notify_one();
        }).await;
        let _ = tx.send(Some(result.map_err(|e| e.to_string())));
    });
    rx
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/printers", get(list).post(add))
        .route("/api/printers/{serial}", delete(remove))
        .route("/api/printers/discover", post(discover))
        .route("/api/slices/{id}/preflight", get(check))
        .route("/api/slices/{id}/send", post(handoff))
        .route("/api/prints", get(records))
        .route("/api/prints/{id}", post(edit))
}

async fn list(Shared(app): Ctx) -> Answer<Json<Printers>> {
    if lock(&app.desk.state).added.is_empty() { search(&app); }
    blocking(move || Ok(Json(printers(&app)))).await
}

async fn discover(Shared(app): Ctx) -> Answer<Json<Printers>> {
    let mut search = search(&app);
    search.changed().await?;
    if let Some(Err(error)) = &*search.borrow() { return Err(anyhow::anyhow!("Can't listen for printers: {error}").into()) }
    Ok(Json(lock(&app.desk.state).snapshot()))
}

async fn add(Shared(app): Ctx, Json(body): Json<AddPrinter>) -> Answer<Json<Printers>> {
    blocking(move || Ok(Json(change(&app, &body.serial.clone(), Some(body))?))).await
}

async fn remove(Shared(app): Ctx, UrlPath(serial): UrlPath<String>) -> Answer<Json<Printers>> {
    blocking(move || Ok(Json(change(&app, &serial, None)?))).await
}

#[derive(Deserialize)]
struct Target { serial: Option<String> }

async fn check(Shared(app): Ctx, UrlPath(id): UrlPath<String>, Query(q): Query<Target>) -> Answer<Json<Preflight>> {
    blocking(move || Ok(Json(preflight(&app, &id, q.serial.as_deref())?))).await
}

async fn handoff(Shared(app): Ctx, UrlPath(id): UrlPath<String>, Json(body): Json<SendPrint>) -> Answer<Json<PrintRecord>> {
    blocking(move || Ok(Json(send(&app, &id, &body)?))).await
}

async fn records(Shared(app): Ctx) -> Answer<Json<Vec<PrintRecord>>> {
    blocking(move || Ok(Json(prints(&app)?))).await
}

async fn edit(Shared(app): Ctx, UrlPath(id): UrlPath<String>, Json(body): Json<PrintUpdate>) -> Answer<Json<PrintRecord>> {
    blocking(move || Ok(Json(update(&app, &id, body)?))).await
}

fn ticket(dir: &Path, slice: &str) -> Result<Ticket> {
    let path = slicer::folder(slice)?;
    let ticket: Ticket = serde_json::from_slice(&fs::read(path.join("ticket.json")).context("No such slice. Slice again.")?)?;
    if Path::new(&ticket.sliced.path).parent() != Some(dir.join("exports").as_path()) { bail!("That slice belongs to a different project") }
    Ok(ticket)
}

pub fn preflight(app: &App, slice: &str, serial: Option<&str>) -> Result<Preflight> {
    let dir = app.project().dir.clone();
    inspect(app, &ticket(&dir, slice)?, serial)
}

fn inspect(app: &App, ticket: &Ticket, serial: Option<&str>) -> Result<Preflight> {
    let installed = system::connect() || slicer::app().is_some();
    let state = lock(&app.desk.state);
    let printer = serial.filter(|s| !s.is_empty()).map(|s| state.added.iter().find(|c| c.printer.link.serial == s).context("No such printer")).transpose()?;
    Ok(checklist(ticket, printer.map(|c| (&c.printer, &c.grams)), installed))
}

fn checklist(t: &Ticket, printer: Option<(&LinkedPrinter, &HashMap<String, f64>)>, installed: bool) -> Preflight {
    use PreflightLevel::{Look, Ok, Stop, Warn};
    let mut items = vec![];
    let mut add = |level, what: &str, text: String| items.push(PreflightItem { level, what: what.into(), text });
    let mut live = None;
    if let Some((linked, grams)) = printer {
        match &linked.status {
            PrinterStatus::Connecting => add(Stop, "printer", "Waiting for the printer".into()),
            PrinterStatus::Offline { why } => add(Stop, "printer", why.clone()),
            PrinterStatus::Online(data) => {
                live = Some((data.as_ref(), grams));
                match data.phase {
                    PrintPhase::Idle | PrintPhase::Finished | PrintPhase::Failed => add(Ok, "printer", "The printer is idle".into()),
                    PrintPhase::Unknown => add(Stop, "printer", "Waiting for the printer's status".into()),
                    _ => add(Stop, "printer", "The printer is busy".into()),
                }
                for error in &data.errors { add(if error.serious { Stop } else { Warn }, "printer", format!("{} ({})", error.text, error.code)) }
            }
        }
    } else { add(Look, "printer", "Check the printer is idle and has no errors".into()) }
    match printer.map(|(c, _)| c.link.model.as_str()).filter(|s| !s.is_empty()) {
        Some(m) if m != t.model => add(Stop, "model", format!("The printer is {m}; this was sliced for {}", t.model)),
        Some(m) => add(Ok, "model", format!("Sliced for {m}")),
        None => add(Look, "model", format!("Use a {}", t.model)),
    }
    match live.and_then(|(l, _)| l.nozzle_size) {
        Some(d) if (d - t.nozzle).abs() > 0.001 => add(Stop, "nozzle", format!("The printer has a {d} mm nozzle; this was sliced for {} mm", t.nozzle)),
        Some(d) => add(Ok, "nozzle", format!("{d} mm nozzle")),
        None => add(Look, "nozzle", format!("Check the nozzle is {} mm", t.nozzle)),
    }
    let needed: f64 = t.sliced.plates.iter().map(|p| p.grams).sum();
    let material = &t.material;
    let spool = live.and_then(|(l, grams)| l.trays.iter().filter(|tray| tray.material.eq_ignore_ascii_case(material))
        .map(|tray| (tray, grams.get(&tray.slot).copied()))
        .max_by_key(|(tray, left)| (left.is_some_and(|g| g >= needed), left.is_none(), tray.active, tray.remain)));
    match spool {
        Some((tray, _)) => add(Ok, "filament", format!("{material} is in slot {}", tray.slot)),
        None if live.is_some_and(|(l, _)| l.trays.iter().any(|t| !t.material.is_empty())) => add(Stop, "filament", format!("Load {material}. None of the reported spools match.")),
        None => add(Look, "filament", format!("Check that {material} is loaded")),
    }
    match spool.and_then(|(_, left)| left) {
        Some(left) if needed > 0.0 => add(if left < needed { Stop } else { Ok }, "amount", format!("About {left:.0} g left; {needed:.1} g needed")),
        _ if needed > 0.0 => add(Look, "amount", format!("Check there's at least {needed:.1} g left")),
        _ => add(Look, "amount", "Check how much filament is left".into()),
    }
    if t.sliced.plates.is_empty() { add(Stop, "parts", "No plates were sliced".into()) }
    else if !t.missing { add(Ok, "parts", "All parts are in the G-code".into()) }
    for (i, warning) in t.sliced.warnings.iter().enumerate() {
        add(if t.missing && i + 1 == t.sliced.warnings.len() { Stop } else { Warn }, "parts", warning.clone());
    }
    add(Look, "plate", format!("Use the {}", t.plate));
    add(Look, "bed", "Check the plate is empty and clean".into());
    if installed { add(Ok, "sender", "A printing app is installed".into()) } else { add(Stop, "sender", CONNECT.into()) }
    Preflight { ready: !items.iter().any(|i| i.level == Stop), items }
}

fn connect_url(file: &Path, job: &str) -> Result<String> {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'!').remove(b'~').remove(b'*').remove(b'\'').remove(b'(').remove(b')');
    let encode = |s: &str| utf8_percent_encode(s, COMPONENT).to_string();
    Ok(format!("bambu-connect://import-file?path={}&name={}&version=1.0.0", encode(file.to_str().context("Invalid file name")?), encode(job)))
}

fn open(file: &Path, job: &str, sender: Sender) -> Result<()> {
    match sender {
        Sender::Studio => slicer::open_file(file),
        Sender::Connect => {
            if !system::connect() { bail!(CONNECT) }
            if !std::process::Command::new("open").arg(connect_url(file, job)?).status()?.success() { bail!("Can't open Bambu Connect. {CONNECT}") }
            Ok(())
        }
    }
}

pub fn send(app: &App, slice: &str, to: &SendPrint) -> Result<PrintRecord> {
    let dir = app.project().dir.clone();
    let ticket = ticket(&dir, slice)?;
    let serial = to.serial.clone().filter(|s| !s.is_empty());
    if let Some(stop) = inspect(app, &ticket, serial.as_deref())?.items.into_iter().find(|i| i.level == PreflightLevel::Stop) { bail!("{}", stop.text) }
    let mut ledger = lock(&app.desk.records);
    let mut records = read(&dir.join(PRINTS))?;
    let id = format!("{:x}", SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros());
    let base = Path::new(&ticket.sliced.path).file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".gcode.3mf")).context("Invalid slice name")?;
    let job = format!("{}-{id}", base.chars().take(32).collect::<String>());
    let file = dir.join("exports").join(format!("{job}.gcode.3mf"));
    let plates = &ticket.sliced.plates;
    let record = PrintRecord {
        id, sent: project::now(), job, parts: plates.iter().flat_map(|p| p.objects.iter().cloned()).collect(), plates: plates.len(), material: ticket.material,
        seconds: plates.iter().map(|p| p.seconds).sum(), grams: plates.iter().map(|p| p.grams).sum(), sender: to.to, serial,
        outcome: Outcome::Sent, finished: None, note: String::new(),
    };
    // The ordinary export is overwritten at the next slice. Use this slice's actual bytes instead.
    fs::copy(slicer::folder(slice)?.join("sliced.gcode.3mf"), &file)?;
    records.insert(0, Entry { record: record.clone(), manual: false });
    if let Err(e) = ledger.save(&dir, &records) { let _ = fs::remove_file(&file); return Err(e) }
    if let Err(e) = open(&file, &record.job, to.to) {
        ledger.save(&dir, &records[1..])?;
        ledger.pending.remove(&record.job);
        let _ = fs::remove_file(file);
        return Err(e);
    }
    Ok(record)
}

// The private flag survives restarts, including when the user explicitly sets a job back to Sent.
#[derive(Serialize, Deserialize)]
struct Entry {
    #[serde(flatten)]
    record: PrintRecord,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    manual: bool,
}

#[derive(Default)]
struct Ledger {
    pending: HashMap<String, PathBuf>,
}

impl Ledger {
    fn resume(&mut self, dir: &Path) -> Result<()> {
        for entry in read::<Entry>(&dir.join(PRINTS))? { self.index(dir, &entry) }
        Ok(())
    }

    fn index(&mut self, dir: &Path, entry: &Entry) {
        let r = &entry.record;
        if !entry.manual && matches!(r.outcome, Outcome::Sent | Outcome::Printing) {
            self.pending.insert(r.job.clone(), dir.to_owned());
        } else { self.pending.remove(&r.job); }
    }

    fn save(&mut self, dir: &Path, records: &[Entry]) -> Result<()> {
        history::write(&dir.join(PRINTS), &serde_json::to_vec_pretty(records)?)?;
        for entry in records { self.index(dir, entry) }
        Ok(())
    }

    fn follow(&mut self, serial: &str, job: &str, phase: PrintPhase) -> Result<()> {
        let name = job.strip_suffix(".gcode.3mf").or_else(|| job.strip_suffix(".gcode")).unwrap_or(job);
        let Some(dir) = self.pending.get(name).cloned() else { return Ok(()) };
        let outcome = match phase {
            PrintPhase::Preparing | PrintPhase::Printing | PrintPhase::Paused => Outcome::Printing,
            PrintPhase::Finished => Outcome::Done,
            PrintPhase::Failed => Outcome::Failed,
            _ => return Ok(()),
        };
        let mut records = read::<Entry>(&dir.join(PRINTS))?;
        let Some(entry) = records.iter_mut().find(|e| e.record.job == name) else { return Ok(()) };
        let r = &mut entry.record;
        if entry.manual || r.serial.as_deref().is_some_and(|s| s != serial) || !matches!(r.outcome, Outcome::Sent | Outcome::Printing) || r.outcome == outcome { return Ok(()) }
        r.serial = Some(serial.into());
        r.outcome = outcome;
        if matches!(outcome, Outcome::Done | Outcome::Failed) { r.finished = Some(project::now()) }
        self.save(&dir, &records)
    }

    fn update(&mut self, dir: &Path, id: &str, change: PrintUpdate) -> Result<PrintRecord> {
        let mut records = read::<Entry>(&dir.join(PRINTS))?;
        let entry = records.iter_mut().find(|e| e.record.id == id).context("No such print")?;
        if let Some(note) = change.note { entry.record.note = note }
        if let Some(outcome) = change.outcome {
            entry.manual = true;
            if entry.record.outcome != outcome {
                entry.record.outcome = outcome;
                entry.record.finished = matches!(outcome, Outcome::Done | Outcome::Failed).then(project::now);
            }
        }
        let record = entry.record.clone();
        self.save(dir, &records)?;
        Ok(record)
    }
}

pub fn prints(app: &App) -> Result<Vec<PrintRecord>> {
    let dir = app.project().dir.clone();
    let _guard = lock(&app.desk.records);
    read(&dir.join(PRINTS))
}

pub fn update(app: &App, print: &str, change: PrintUpdate) -> Result<PrintRecord> {
    let dir = app.project().dir.clone();
    lock(&app.desk.records).update(&dir, print, change)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice() -> Ticket {
        let plate = SlicedPlate { seconds: 2400, grams: 80.0, meters: 25.0, layers: 80, objects: vec!["Mount".into()] };
        let plan = SlicePlan { settings: SliceSettings::default(), advice: vec![] };
        let sliced = Sliced { id: "1".into(), path: "mount.gcode.3mf".into(), plates: vec![plate], warnings: vec![], plan };
        Ticket { sliced, model: "Bambu Lab P2S".into(), material: "PETG".into(), nozzle: 0.4, plate: "Textured PEI Plate".into(), missing: false }
    }

    fn idle() -> Live {
        let loaded = |slot: &str| Tray { slot: slot.into(), material: "PETG".into(), name: "PETG HF".into(), ..Default::default() };
        Live { phase: PrintPhase::Idle, nozzle_size: Some(0.4), trays: vec![loaded("A2"), loaded("HT1")], ..Default::default() }
    }

    fn linked(status: PrinterStatus) -> LinkedPrinter {
        LinkedPrinter { link: PrinterLink { model: "Bambu Lab P2S".into(), ..Default::default() }, status }
    }

    fn stops(result: &Preflight) -> Vec<&str> {
        result.items.iter().filter(|i| i.level == PreflightLevel::Stop).map(|i| i.what.as_str()).collect()
    }

    #[test]
    fn suggests_a_matching_spool_with_enough_filament() {
        let t = slice();
        let printer = linked(PrinterStatus::Online(Box::new(idle())));
        let mut grams = HashMap::from([("A2".into(), 30.0), ("HT1".into(), 100.0)]);
        let check = checklist(&t, Some((&printer, &grams)), true);
        assert!(check.ready);
        assert!(check.items.iter().any(|i| i.what == "filament" && i.text.contains("HT1")));
        grams.insert("HT1".into(), 25.0);
        assert_eq!(stops(&checklist(&t, Some((&printer, &grams)), true)), ["amount"]);
        grams.remove("A2");
        let check = checklist(&t, Some((&printer, &grams)), true);
        assert!(check.ready && check.items.iter().any(|i| i.what == "amount" && i.level == PreflightLevel::Look));
    }

    #[test]
    fn mismatches_busy_machine_and_errors_stop_handoff() {
        let mut live = idle();
        live.phase = PrintPhase::Paused;
        live.nozzle_size = Some(0.6);
        live.errors.push(PrinterError { code: "1234".into(), text: "Nozzle blocked".into(), serious: true });
        for spool in &mut live.trays { spool.material = "PLA".into() }
        let mut printer = linked(PrinterStatus::Online(Box::new(live)));
        printer.link.model = "Bambu Lab X1".into();
        let check = checklist(&slice(), Some((&printer, &HashMap::new())), true);
        assert!(!check.ready);
        assert_eq!(stops(&check), ["printer", "printer", "model", "nozzle", "filament"]);
        let offline = linked(PrinterStatus::Offline { why: "Wrong code".into() });
        assert_eq!(stops(&checklist(&slice(), Some((&offline, &HashMap::new())), true)), ["printer"]);
    }

    #[test]
    fn checks_the_slice_even_without_a_printer() {
        let mut t = slice();
        let check = checklist(&t, None, true);
        assert!(check.ready);
        for what in ["model", "nozzle", "plate", "bed", "amount", "filament"] {
            assert!(check.items.iter().any(|i| i.what == what && i.level == PreflightLevel::Look));
        }
        t.missing = true;
        t.sliced.warnings.push("Missing mount".into());
        assert_eq!(stops(&checklist(&t, None, false)), ["parts", "sender"]);
    }

    #[test]
    fn escapes_connect_parameters() {
        let url = connect_url(Path::new("/A & B/rail#1.gcode.3mf"), "rail#1").unwrap();
        assert_eq!(url, "bambu-connect://import-file?path=%2FA%20%26%20B%2Frail%231.gcode.3mf&name=rail%231&version=1.0.0");
    }

    fn sent() -> Entry {
        let record = PrintRecord {
            id: "012".into(), sent: 10, job: "rail-012".into(), parts: vec!["Rail".into()], plates: 1, material: "PETG".into(), seconds: 60, grams: 4.0,
            sender: Sender::Studio, serial: Some("123".into()), outcome: Outcome::Sent, finished: None, note: String::new(),
        };
        Entry { record, manual: false }
    }

    #[test]
    fn resumes_matching_jobs_and_preserves_notes_and_user_decisions() -> Result<()> {
        let temp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let dir = temp.path();
        let record = || read::<PrintRecord>(&dir.join(PRINTS)).unwrap().remove(0);
        let mut ledger = Ledger::default();
        ledger.save(dir, &[sent()])?;
        ledger.follow("456", "rail-012", PrintPhase::Finished)?;
        ledger.follow("123", "rail-0123", PrintPhase::Printing)?;
        assert_eq!(record().outcome, Outcome::Sent);
        ledger.follow("123", "rail-012.gcode.3mf", PrintPhase::Printing)?;
        assert_eq!(record().outcome, Outcome::Printing);
        ledger.update(dir, "012", PrintUpdate { note: Some("First try".into()), outcome: None })?;
        let mut after = Ledger::default();
        after.resume(dir)?;
        after.follow("123", "rail-012", PrintPhase::Finished)?;
        assert_eq!(record().outcome, Outcome::Done);
        assert!(record().finished.is_some());
        assert_eq!(record().note, "First try");
        after.update(dir, "012", PrintUpdate { outcome: Some(Outcome::Sent), note: None })?;
        let mut again = Ledger::default();
        again.resume(dir)?;
        again.follow("123", "rail-012", PrintPhase::Failed)?;
        assert_eq!(record().outcome, Outcome::Sent);
        assert!(record().finished.is_none());
        again.save(dir, &[sent()])?;
        again.follow("123", "rail-012", PrintPhase::Failed)?;
        assert_eq!(record().outcome, Outcome::Failed);
        assert!(record().finished.is_some());
        Ok(())
    }
}
