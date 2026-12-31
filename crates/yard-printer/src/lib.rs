//! Local, read-only Bambu Lab printer connections. The only requests are for a snapshot and a model name.

mod discovery;
mod report;
mod tls;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use rumqttc::{Codec, Connect, ConnectReturnCode, Packet, Publish, QoS, Subscribe, SubscribeReasonCode};
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::{CertificateError, ClientConfig, Error, pki_types::ServerName};
use tokio_util::codec::Framed;
use yard_model::PrinterStatus;

pub use discovery::{discover, model, valid_serial};

pub enum Event {
    Model(String),
    /// Measured grams left by slot are kept alongside the display percentages.
    Status(PrinterStatus, HashMap<String, f64>),
}

const PUSH: &str = r#"{"pushing":{"sequence_id":"1","command":"pushall"}}"#;
const VERSION: &str = r#"{"info":{"sequence_id":"2","command":"get_version"}}"#;
const UNREACHABLE: &str = "Can't reach the printer. Check its IP address and Wi-Fi.";
const WRONG_CODE: &str = "The printer refused the connection. Check its LAN access code.";
const WAIT: Duration = Duration::from_secs(10);
const PUSH_INTERVAL: Duration = Duration::from_secs(300);
const CODEC: Codec = Codec { max_incoming_size: 1024 * 1024, max_outgoing_size: 4096 };
type Wire = Framed<TlsStream<TcpStream>, Codec>;

struct Printer<'a> {
    address: SocketAddr,
    serial: &'a str,
    code: &'a str,
    tls: Arc<ClientConfig>,
}

impl Printer<'_> {
    async fn connect(&self) -> Result<Wire> {
        let tcp = TcpStream::connect(self.address).await.context(UNREACHABLE)?;
        // All-digit serials aren't legal DNS/SNI names. The verifier always checks
        // the serial itself, even when the TLS transport has only the IP.
        let name = ServerName::try_from(self.serial.to_owned()).unwrap_or_else(|_| self.address.ip().into());
        let stream = TlsConnector::from(self.tls.clone()).connect(name, tcp).await.map_err(|e| {
            match e.get_ref().and_then(|e| e.downcast_ref::<Error>()) {
                Some(Error::InvalidCertificate(CertificateError::NotValidForName)) => anyhow::anyhow!("Wrong printer serial number for this IP address."),
                Some(_) => anyhow::anyhow!("Can't verify the printer's Bambu Lab certificate."),
                None => anyhow::anyhow!(UNREACHABLE),
            }
        })?;
        let mut wire = Framed::new(stream, CODEC);
        let mut login = Connect::new(format!("yard-{}", std::process::id()));
        login.set_login("bblp", self.code);
        login.keep_alive = 30;
        wire.send(Packet::Connect(login)).await.context(UNREACHABLE)?;
        let Some(Ok(Packet::ConnAck(ack))) = wire.next().await else { bail!(WRONG_CODE) };
        match ack.code {
            ConnectReturnCode::Success => (),
            ConnectReturnCode::BadUserNamePassword | ConnectReturnCode::NotAuthorized => bail!(WRONG_CODE),
            _ => bail!("The printer isn't accepting connections right now."),
        }
        let mut sub = Subscribe::new(format!("device/{}/report", self.serial), QoS::AtMostOnce);
        sub.pkid = 1;
        wire.send(Packet::Subscribe(sub)).await.context(UNREACHABLE)?;
        if !matches!(wire.next().await, Some(Ok(Packet::SubAck(ack))) if matches!(ack.return_codes.as_slice(), [SubscribeReasonCode::Success(_)])) {
            bail!("The printer refused status reports. Check its serial and LAN access code.");
        }
        Ok(wire)
    }

    async fn session(&self, reports: &mut report::Reports, next_push: &mut Instant, emit: &mut impl FnMut(Event)) -> Result<()> {
        let mut wire = timeout(WAIT, self.connect()).await.context(UNREACHABLE)??;
        let topic = format!("device/{}/report", self.serial);
        let request = |payload| Packet::Publish(Publish::new(format!("device/{}/request", self.serial), QoS::AtMostOnce, payload));
        wire.send(request(VERSION)).await.context(UNREACHABLE)?;
        let mut requested = false;
        let mut ping = tokio::time::interval_at(Instant::now() + WAIT, WAIT);
        let mut waiting = false;
        let mut last = Instant::now();
        loop {
            tokio::select! {
                _ = sleep_until(*next_push), if !requested => {
                    *next_push = Instant::now() + PUSH_INTERVAL;
                    requested = true;
                    last = Instant::now();
                    wire.send(request(PUSH)).await.context(UNREACHABLE)?;
                }
                _ = ping.tick() => {
                    if waiting { bail!(UNREACHABLE) }
                    if requested && last.elapsed() > Duration::from_secs(60) {
                        bail!("No reports from the printer. Check its serial number and LAN settings.");
                    }
                    wire.send(Packet::PingReq).await.context(UNREACHABLE)?;
                    waiting = true;
                }
                packet = wire.next() => match packet {
                    Some(Ok(Packet::PingResp)) => waiting = false,
                    Some(Ok(Packet::Publish(p))) if p.topic == topic => {
                        if let Some(event) = reports.read(&p.payload) {
                            if matches!(event, Event::Status(..)) { last = Instant::now() }
                            emit(event);
                        }
                    }
                    Some(Ok(_)) => (),
                    _ => bail!(UNREACHABLE),
                }
            }
        }
    }

    async fn follow(&self, mut emit: impl FnMut(Event)) {
        let mut reports = report::Reports::default();
        let mut next_push = Instant::now();
        let mut pause = 1;
        loop {
            let started = Instant::now();
            if let Err(error) = self.session(&mut reports, &mut next_push, &mut emit).await {
                emit(Event::Status(PrinterStatus::Offline { why: error.to_string() }, HashMap::new()));
            }
            if started.elapsed() > Duration::from_secs(60) { pause = 1 }
            sleep(Duration::from_secs(pause)).await;
            pause = (pause * 2).min(60);
        }
    }
}

/// Dropping the future closes the connection, including during reconnect backoff.
pub async fn monitor(ip: IpAddr, serial: &str, code: &str, emit: impl FnMut(Event)) {
    Printer { address: (ip, 8883).into(), serial, code, tls: tls::bambu(serial) }.follow(emit).await;
}

#[cfg(test)]
mod tests;
