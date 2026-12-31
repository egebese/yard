use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use yard_model::{Live, PrintPhase, PrinterError, PrinterStatus, Tray};

use super::{Event, model};

#[derive(Default)]
pub struct Reports(Value);

// A delta may replace one nested temperature. Arrays, in particular HMS and the AMS list,
// arrive whole: merging by index would keep removed trays or errors alive.
fn merge(state: &mut Value, change: Value) {
    match (state, change) {
        (Value::Object(old), Value::Object(new)) => {
            for (key, value) in new { merge(old.entry(key).or_insert(Value::Null), value) }
        }
        (old, new) => *old = new,
    }
}

fn list(v: &Value) -> &[Value] { v.as_array().map_or(&[], Vec::as_slice) }
fn text(v: &Value) -> &str { v.as_str().unwrap_or_default() }
fn number(v: &Value) -> Option<f64> { v.as_f64().or_else(|| text(v).parse().ok()).filter(|n| n.is_finite()) }
fn int(v: &Value) -> Option<u32> { v.as_u64().and_then(|n| n.try_into().ok()).or_else(|| text(v).parse().ok()) }
fn bits(v: &Value) -> Option<u32> { v.as_i64().map(|i| i as u32).or_else(|| int(v)).or_else(|| u32::from_str_radix(text(v).strip_prefix("0x")?, 16).ok()) }

impl Reports {
    pub fn read(&mut self, bytes: &[u8]) -> Option<Event> {
        let mut packet: Value = serde_json::from_slice(bytes).ok()?;
        if let Some(ota) = list(&packet["info"]["module"]).iter().find(|m| m["name"] == "ota") {
            let name = text(&ota["product_name"]);
            if !name.is_empty() { return Some(Event::Model(model(name))) }
        }
        let change = packet.get_mut("print")?.take();
        if !change.is_object() || !matches!(text(&change["command"]), "" | "push_status") { return None }
        if int(&change["msg"]) == Some(0) { self.0 = change } else { merge(&mut self.0, change) }
        let p = &self.0;
        let device = &p["device"];
        let phase = match text(&p["gcode_state"]) {
            "IDLE" => PrintPhase::Idle,
            "PREPARE" | "SLICING" | "INIT" => PrintPhase::Preparing,
            "RUNNING" => PrintPhase::Printing,
            "PAUSE" | "PAUSED" => PrintPhase::Paused,
            "FINISH" => PrintPhase::Finished,
            "FAILED" => PrintPhase::Failed,
            _ => PrintPhase::Unknown,
        };
        let temperatures = |now: &str, target: &str, packed: &Value| {
            let word = int(packed).unwrap_or_default();
            [number(&p[now]).unwrap_or(f64::from(word & 0xffff)), number(&p[target]).unwrap_or(f64::from(word >> 16))]
        };
        let extruder = &device["extruder"];
        let tools = list(&extruder["info"]);
        let tool = tools.iter().find(|t| int(&t["id"]) == Some((int(&extruder["state"]).unwrap_or_default() >> 4) & 0xf)).unwrap_or(&extruder["info"][0]);
        let nozzle = &device["nozzle"];
        let hotend = list(&nozzle["info"]).iter().find(|n| n["id"] == nozzle["src_id"]).unwrap_or(&nozzle["info"][0]);
        let (trays, grams) = trays(p, tools);
        let live = Live {
            phase,
            job: text(&p["subtask_name"]).trim().to_owned(),
            percent: int(&p["mc_percent"]).unwrap_or_default().min(100),
            layer: int(&p["layer_num"]).unwrap_or_default(),
            layers: int(&p["total_layer_num"]).unwrap_or_default(),
            minutes_left: int(&p["mc_remaining_time"]),
            nozzle: temperatures("nozzle_temper", "nozzle_target_temper", &tool["temp"]),
            bed: temperatures("bed_temper", "bed_target_temper", &device["bed"]["info"]["temp"]),
            chamber: number(&p["chamber_temper"]).or_else(|| int(&device["ctc"]["info"]["temp"]).map(|n| f64::from(n & 0xffff))),
            nozzle_size: number(&p["nozzle_diameter"]).or_else(|| number(&hotend["diameter"])).filter(|d| *d > 0.0),
            errors: errors(p),
            trays,
            // If signing is required the printer won't accept outside controls. On newer
            // firmware an empty fun hands that flag to flag3 (pybambu PrintFun).
            developer: u64::from_str_radix(text(&p["fun"]).trim_start_matches("0x"), 16).ok().map(|f| f & 0x20000000 == 0)
                .or_else(|| bits(&p["flag3"]).map(|f| f & 0x10 == 0)),
            updated: SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
        };
        Some(Event::Status(PrinterStatus::Online(Box::new(live)), grams))
    }
}

fn trays(p: &Value, tools: &[Value]) -> (Vec<Tray>, HashMap<String, f64>) {
    let mut slots = Vec::new();
    let mut grams = HashMap::new();
    let ams = &p["ams"];
    let now = int(&ams["tray_now"]);
    let mut add = |t: &Value, slot: String, unit: u32, index: u32, legacy: bool| {
        // The H2 and P2 report the source per extruder as two bytes. FFFF and FEFF mean unloaded.
        let external = unit >= 254;
        let active = if tools.iter().any(|e| e.get("snow").is_some()) {
            tools.iter().filter_map(|e| int(&e["snow"])).any(|s| s == (unit << 8) | index)
        } else { legacy };
        let material = text(&t["tray_type"]).to_owned();
        let remain = int(&t["remain"]).filter(|r| *r <= 100 && !external && !material.is_empty());
        if let (Some(percent), Some(full)) = (remain, number(&t["tray_weight"]).filter(|w| *w > 0.0)) {
            grams.insert(slot.clone(), full * (f64::from(percent) / 100.0));
        }
        let rgb = text(&t["tray_color"]).get(..6).filter(|s| s.bytes().all(|c| c.is_ascii_hexdigit()));
        slots.push(Tray { slot, material, name: text(&t["tray_sub_brands"]).to_owned(), color: rgb.map(|s| format!("#{s}")).unwrap_or_default(), remain, active });
    };
    for unit in list(&ams["ams"]) {
        let Some(id) = int(&unit["id"]) else { continue };
        for t in list(&unit["tray"]) {
            let Some(index @ 0..=3) = int(&t["id"]) else { continue };
            match id {
                0..=3 => add(t, format!("{}{}", char::from(b'A' + id as u8), index + 1), id, index, now == Some(id * 4 + index)),
                128..=135 => add(t, format!("HT{}", id - 127), id, 0, now == Some(id) || now == Some(16 + id - 128) || now == Some(id * 4)),
                _ => (),
            }
        }
    }
    let outside = list(&p["vir_slot"]);
    if outside.is_empty() && p["vt_tray"].is_object() {
        add(&p["vt_tray"], "Ext".into(), 254, 0, now == Some(254));
    }
    for t in outside {
        let id = int(&t["id"]).unwrap_or(255);
        let name = if outside.len() == 1 { "Ext" } else if id == 254 { "Ext 1" } else { "Ext 2" };
        add(t, name.into(), id, 0, now == Some(254) && outside.len() == 1);
    }
    (slots, grams)
}

fn errors(p: &Value) -> Vec<PrinterError> {
    // Common messages from BambuStudio resources/hms/hms_en_22E.json. The printer's own
    // code remains available for looking up the model-specific instructions.
    let mut errors = Vec::new();
    if let Some(n) = bits(&p["print_error"]).filter(|n| *n != 0) {
        let text = match n {
            0x03008014 => "Check the nozzle and build plate",
            0x03008016 => "The nozzle is clogged",
            0x03008042 => "The printer door is open",
            0x03008064 => "The chamber is too hot",
            0x05004003 => "The printer couldn't read the print file",
            0x0500400e => "The print was cancelled",
            0x05008062 => "The printer couldn't see the plate marker",
            0x05008093 => "The nozzle's silicone sleeve is missing",
            0x07ff8011 => "The external spool has run out",
            0x07004025 => "The AMS couldn't read the spool",
            _ if matches!(n >> 24, 7 | 24) && n & 0xffff == 0x8011 => "The AMS spool has run out",
            _ if matches!(n >> 24, 7 | 24) && n & 0xffff == 0x8012 => "The printer couldn't match the AMS slots to the job",
            _ if matches!(n >> 24, 7 | 24) && n & 0xffff == 0x8005 => "The AMS couldn't feed the filament",
            _ => "Check the message on the printer",
        };
        errors.push(PrinterError { code: format!("{n:08X}"), text: text.into(), serious: n != 0x0500400e });
    }
    for h in list(&p["hms"]) {
        let (Some(attr), Some(n)) = (bits(&h["attr"]), bits(&h["code"]).filter(|n| *n != 0)) else { continue };
        let text = match (attr, n) {
            (0x03000200, 0x10008) => "The nozzle can't reach its target temperature",
            (0x03000200, 0x10009) => "Check that the hot end is installed",
            (0x03000900, 0x20004 | 0x20005) => "Check for a clog or tangled filament",
            (0x0c000400, 0x20026) => "The printer camera didn't start",
            (0x0c000300, 0x3000b) => "Inspecting the first layer",
            (_, 0x20001) if matches!(attr >> 24, 7 | 24) && (0x60..=0x63).contains(&((attr >> 8) & 255)) => "AMS overload. Check the filament and buffer",
            _ => "Check the printer's health monitor",
        };
        errors.push(PrinterError { code: format!("{attr:08X}{n:08X}"), text: text.into(), serious: matches!(n >> 16, 1 | 2) });
    }
    errors
}
