//! The command line's side of the HTTP API. Starts the server when none runs.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use yard_model::*;

#[derive(Clone)]
pub struct Client {
    pub url: String,
    http: ureq::Agent,
}

/// What requests call themselves that come from the command line or from an agent's tools, not from the editor.
pub const NAME: &str = "yard-tools";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().user_agent(NAME).proxy(None).http_status_as_error(false).build().into()
}

fn query(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{k}={}", utf8_percent_encode(v, NON_ALPHANUMERIC))).collect::<Vec<_>>().join("&")
}

fn answer(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Vec<u8>> {
    let mut r = r.context("the Yard server doesn't answer")?;
    let ok = r.status().is_success();
    let body = r.body_mut().with_config().limit(1 << 30).read_to_vec()?;
    if ok {
        return Ok(body);
    }
    match serde_json::from_slice::<Failure>(&body) {
        Ok(f) => bail!("{}", f.error),
        Err(_) => bail!("{}", String::from_utf8_lossy(&body)),
    }
}

impl Client {
    pub fn local(port: u16) -> Client {
        Client { url: format!("http://127.0.0.1:{port}/"), http: agent() }
    }

    pub fn connect(port: u16) -> Result<Client> {
        let c = Self::local(port);
        let up = || c.http.get(format!("{}api/state", c.url)).call().is_ok_and(|r| r.status().is_success());
        if up() {
            return Ok(c);
        }
        let home = crate::project::home();
        std::fs::create_dir_all(&home).with_context(|| format!("can't create {}", home.display()))?;
        let log = std::fs::File::create(home.join(".server.log"))?;
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.args(["--port", &port.to_string(), "serve"]).current_dir(&home).stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
        // Its own session, so it outlives the terminal that happened to start it.
        // SAFETY: setsid is async-signal-safe and touches no memory.
        unsafe {
            cmd.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
        }
        let mut child = cmd.spawn().context("can't start the Yard server")?;
        for _ in 0..150 {
            std::thread::sleep(Duration::from_millis(100));
            if up() {
                return Ok(c);
            }
            if child.try_wait()?.is_some() {
                break;
            }
        }
        bail!("the Yard server didn't start: {}", std::fs::read_to_string(home.join(".server.log")).unwrap_or_default().trim())
    }

    fn api(&self, path: &str) -> String {
        format!("{}api/{path}", self.url)
    }

    pub fn state(&self) -> Result<State> {
        self.get("state")
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        Ok(serde_json::from_slice(&answer(self.http.get(self.api(path)).call())?)?)
    }

    pub fn bytes(&self, path: &str, q: &[(&str, &str)]) -> Result<Vec<u8>> {
        answer(self.http.get(format!("{}?{}", self.api(path), query(q))).call())
    }

    pub fn post(&self, path: &str, body: &impl Serialize) -> Result<()> {
        answer(self.http.post(self.api(path)).send_json(body)).map(drop)
    }

    pub fn post_for<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T> {
        Ok(serde_json::from_slice(&answer(self.http.post(self.api(path)).send_json(body))?)?)
    }

    pub fn post_query<T: DeserializeOwned>(&self, path: &str, q: &[(&str, &str)]) -> Result<T> {
        Ok(serde_json::from_slice(&answer(self.http.post(format!("{}?{}", self.api(path), query(q))).send_empty())?)?)
    }

    pub fn upload(&self, file: &Path) -> Result<Asset> {
        let bytes = std::fs::read(file).with_context(|| format!("can't read {}", file.display()))?;
        let name = file.file_name().and_then(|n| n.to_str()).ok_or_else(|| anyhow!("the file has no name"))?;
        Ok(serde_json::from_slice(&answer(self.http.post(format!("{}?{}", self.api("assets"), query(&[("name", name)]))).send(&bytes[..]))?)?)
    }

    pub fn ops(&self, ops: Vec<Op>, label: String) -> Result<OpResult> {
        self.post_for("ops", &OpsRequest { ops, author: "agent".into(), label, coalesce: None, only_at: None })
    }
}

pub fn stop(port: u16) -> Result<()> {
    let http = agent();
    let there = || http.get(format!("http://127.0.0.1:{port}/api/projects")).call().is_ok();
    if !there() {
        return crate::output("not running\n");
    }
    answer(http.post(format!("http://127.0.0.1:{port}/api/stop")).send_empty()).context("can't stop the server")?;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(100));
        if !there() {
            return crate::output("stopped\n");
        }
    }
    bail!("the server is still busy with something; try again in a moment")
}
