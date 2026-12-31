use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use yard_model::PrinterLink;

// The model_id and name from Studio's BBL machine profiles.
pub fn model(id: &str) -> String {
    let short = match id {
        "N1" => "A1 mini",
        "N2S" => "A1",
        "N9" => "A2L",
        "O1C2" => "H2C",
        "O1E" => "H2D Pro",
        "O1D" => "H2D",
        "O1S" => "H2S",
        "N10" => "H3C",
        "C11" => "P1P",
        "C12" => "P1S",
        "N7" => "P2S",
        "N11" => "P3C",
        "BL-P001" | "X1C" => "X1 Carbon",
        "BL-P002" => "X1",
        "C13" => "X1E",
        "N6" => "X2D",
        "" => return String::new(),
        other => other.trim_start_matches("Bambu Lab "),
    };
    format!("Bambu Lab {short}")
}

pub fn valid_serial(s: &str) -> bool {
    (1..=63).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric())
}

fn parse(bytes: &[u8], source: SocketAddr) -> Option<PrinterLink> {
    let mut lines = std::str::from_utf8(bytes).ok()?.lines();
    if lines.next()? != "NOTIFY * HTTP/1.1" { return None }
    let (mut serial, mut name, mut kind) = ("", "", "");
    let mut printer = false;
    for (key, value) in lines.filter_map(|l| l.split_once(':')) {
        let value = value.trim();
        if key.eq_ignore_ascii_case("NT") { printer = value == "urn:bambulab-com:device:3dprinter:1" }
        if key.eq_ignore_ascii_case("USN") { serial = value }
        if key.eq_ignore_ascii_case("DevName.bambu.com") { name = value }
        if key.eq_ignore_ascii_case("DevModel.bambu.com") { kind = value }
        if key.eq_ignore_ascii_case("NTS") && value != "ssdp:alive" { return None }
    }
    if !printer || !valid_serial(serial) { return None }
    let model = model(kind);
    let name = if name.is_empty() { &model } else { name };
    Some(PrinterLink { serial: serial.to_ascii_uppercase(), name: name.to_owned(), ip: source.ip().to_string(), model })
}

fn listen(port: u16) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    socket.set_reuse_port(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)).into())?;
    // Broadcast announcements still arrive on networks without multicast.
    let _ = socket.join_multicast_v4(&Ipv4Addr::new(239, 255, 255, 250), &Ipv4Addr::UNSPECIFIED);
    UdpSocket::from_std(socket.into())
}

async fn receive(socket: UdpSocket, mut found: impl FnMut(PrinterLink)) -> io::Result<()> {
    let mut buf = [0; 4096];
    loop {
        let (n, source) = socket.recv_from(&mut buf).await?;
        if let Some(link) = parse(&buf[..n], source) { found(link) }
    }
}

/// Listen for just over one five-second announcement period. Never send probes.
pub async fn discover(found: impl Fn(PrinterLink)) -> io::Result<()> {
    let sockets = [listen(2021), listen(1990)];
    let listen = async {
        match sockets {
            [Ok(a), Ok(b)] => tokio::select! { r = receive(a, &found) => r, r = receive(b, &found) => r },
            [Ok(s), _] | [_, Ok(s)] => receive(s, &found).await,
            [Err(e), _] => Err(e),
        }
    };
    tokio::time::timeout(Duration::from_secs(8), listen).await.unwrap_or(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_printer_announcements() {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = socket.local_addr().unwrap();
        let source = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let message = "NOTIFY * HTTP/1.1\r\nNT: urn:bambulab-com:device:3dprinter:1\r\nUSN: 22E000000000001\r\nDevName.bambu.com: Atelier\r\nDevModel.bambu.com: N7\r\n\r\n";
        source.send_to(message.replace("3dprinter", "other").as_bytes(), address).await.unwrap();
        source.send_to(message.as_bytes(), address).await.unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let next = async { tokio::select! { _ = receive(socket, |l| tx.send(l).unwrap()) => unreachable!(), v = rx.recv() => v.unwrap() } };
        let link = tokio::time::timeout(Duration::from_secs(1), next).await.unwrap();
        assert_eq!(link, PrinterLink { serial: "22E000000000001".into(), model: "Bambu Lab P2S".into(), ip: "127.0.0.1".into(), name: "Atelier".into() });
    }
}
