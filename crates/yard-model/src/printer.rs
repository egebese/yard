//! The printer on the desk: what it is doing, whether a slice can go to it, and what was printed.

use serde::{Deserialize, Serialize};

/// A printer the user added. Its access code stays in the system's keychain and never leaves the server.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PrinterLink {
    pub serial: String,
    pub name: String,
    /// As Bambu Studio calls it: "Bambu Lab P2S".
    pub model: String,
    pub ip: String,
}

/// `GET /api/printers`, and `PrintersMessage` over the WebSocket whenever something changes, at most once a second.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Printers {
    pub printers: Vec<LinkedPrinter>,
    /// Printers seen on the network that are not added yet.
    pub found: Vec<PrinterLink>,
    /// Whether Bambu Connect is installed, which takes prints from other programs.
    pub connect: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinkedPrinter {
    #[serde(flatten)]
    pub link: PrinterLink,
    pub status: PrinterStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "link", rename_all = "snake_case")]
pub enum PrinterStatus {
    Connecting,
    /// Why there is no connection, in words for the user.
    Offline { why: String },
    Online(Box<Live>),
}

/// What the printer reports. Everything it did not tell yet is empty.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Live {
    pub phase: PrintPhase,
    /// The running or last job, as the printer calls it.
    pub job: String,
    pub percent: u32,
    pub layer: u32,
    pub layers: u32,
    pub minutes_left: Option<u32>,
    /// Now and wanted, in °C.
    pub nozzle: [f64; 2],
    pub bed: [f64; 2],
    pub chamber: Option<f64>,
    /// In mm.
    pub nozzle_size: Option<f64>,
    pub trays: Vec<Tray>,
    pub errors: Vec<PrinterError>,
    /// Whether it takes orders from other programs; `None` until it says so. Yard only reads either way.
    pub developer: Option<bool>,
    /// Seconds since the epoch of the last report.
    pub updated: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrintPhase {
    #[default]
    Unknown,
    Idle,
    Preparing,
    Printing,
    Paused,
    Finished,
    Failed,
}

/// A spool in the AMS, or on the outside holder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tray {
    /// "A1" to "D4", or "Ext".
    pub slot: String,
    /// "PETG"; empty for an empty slot.
    pub material: String,
    pub name: String,
    /// "#rrggbb"
    pub color: String,
    /// Percent, for spools that can tell.
    pub remain: Option<u32>,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrinterError {
    pub code: String,
    pub text: String,
    pub serious: bool,
}

/// `{"printers": …}` over the editors' WebSocket.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrintersMessage {
    pub printers: Printers,
}

/// `POST /api/printers`: adds a printer, or changes the one with this serial. Answers `Printers`. `DELETE /api/printers/{serial}` forgets one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddPrinter {
    pub serial: String,
    pub ip: String,
    /// The 8 characters on the printer's LAN page. Left out when only the name or address changes.
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub model: String,
}

/// `GET /api/slices/{id}/preflight?serial=`: is everything ready to print this slice? Without a printer it checks what it can.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Preflight {
    /// No item is a `Stop`.
    pub ready: bool,
    pub items: Vec<PreflightItem>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreflightItem {
    pub level: PreflightLevel,
    /// What is checked: `printer`, `model`, `nozzle`, `filament`, `amount`, `plate`, `parts`, `bed`, `sender`.
    pub what: String,
    /// "PETG is in slot A2" or "The printer has a 0.6 mm nozzle; this was sliced for 0.4 mm".
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightLevel {
    Ok,
    /// Yard can't know: the user has to look, like an empty plate.
    Look,
    Warn,
    Stop,
}

/// `POST /api/slices/{id}/send`: hands a slice to the program that prints it, where the user presses Print. Answers `PrintRecord`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendPrint {
    pub to: Sender,
    #[serde(default)]
    pub serial: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sender {
    /// Bambu Connect, Bambu Lab's own way in for other programs.
    Connect,
    Studio,
}

/// `GET /api/prints`: what the project had printed, latest first. In `prints.json` in the project's folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrintRecord {
    pub id: String,
    /// Seconds since the epoch.
    pub sent: u64,
    /// The file's name without its endings, which is what the printer calls the job.
    pub job: String,
    pub parts: Vec<String>,
    pub plates: usize,
    pub material: String,
    pub seconds: u64,
    pub grams: f64,
    pub sender: Sender,
    pub serial: Option<String>,
    pub outcome: Outcome,
    pub finished: Option<u64>,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Handed over; nobody saw it start yet.
    Sent,
    Printing,
    Done,
    Failed,
}

/// `POST /api/prints/{id}`: what became of a print, by the user or the agent. Answers `PrintRecord`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PrintUpdate {
    pub outcome: Option<Outcome>,
    pub note: Option<String>,
}
