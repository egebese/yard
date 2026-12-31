use super::*;
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use rumqttc::{ConnAck, SubAck};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use yard_model::PrintPhase;

const SERIAL: &str = "22E000000000001";
// Excerpts of greghesp/ha-bambulab pybambu/mock_data/MOCK-P2S.json, get_version and pushall.
const CAPTURE: &str = r#"{"print":{"command":"push_status","msg":0,"gcode_state":"RUNNING","subtask_name":"Rear Dry Pod AMS 2 PRO ",
    "mc_percent":64,"mc_remaining_time":62,"layer_num":170,"total_layer_num":305,"fun":"60029FD1A3FF9CB7",
    "nozzle_temper":254.0,"nozzle_target_temper":255.0,"bed_temper":70.0,"bed_target_temper":70.0,"nozzle_diameter":"0.4",
    "device":{"ctc":{"info":{"temp":47}},"extruder":{"info":[{"id":0,"snow":3,"temp":16711934}],"state":1}},
    "ams":{"tray_now":"3","ams":[{"id":"0","tray":[{"id":"0","tray_type":"PLA","tray_sub_brands":"PLA Matte","tray_color":"FFFFFFFF","tray_weight":"1000","remain":41},
    {"id":"3","tray_type":"PETG","tray_weight":"0","remain":-1}]}]},"vir_slot":[{"id":"255","tray_type":""}],"hms":[],"print_error":0}}"#;

async fn broker(name: &str) -> (Printer<'static>, TcpListener, TlsAcceptor) {
    let mut root = CertificateParams::default();
    root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    root.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let key = KeyPair::generate().unwrap();
    let ca = root.self_signed(&key).unwrap();
    let issuer = Issuer::new(root, key);
    let mut leaf = CertificateParams::default();
    leaf.distinguished_name.push(DnType::CommonName, name);
    let key = KeyPair::generate().unwrap();
    let cert = leaf.signed_by(&key, &issuer).unwrap();
    let server = ServerConfig::builder_with_provider(Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions().unwrap().with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], PrivatePkcs8KeyDer::from(key.serialize_der()).into()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = Printer { address: listener.local_addr().unwrap(), serial: SERIAL, code: "01234567", tls: tls::config(SERIAL, [ca.der().clone()], vec![]) };
    (client, listener, TlsAcceptor::from(Arc::new(server)))
}

type Server = Framed<tokio_rustls::server::TlsStream<TcpStream>, Codec>;

async fn accept(listener: &TcpListener, tls: &TlsAcceptor) -> Server {
    let stream = tls.accept(listener.accept().await.unwrap().0).await.unwrap();
    let mut wire = Framed::new(stream, CODEC);
    let Some(Ok(Packet::Connect(login))) = wire.next().await else { panic!("missing login") };
    let credentials = login.login.unwrap();
    assert_eq!(credentials.username, "bblp");
    assert_eq!(credentials.password, "01234567");
    wire
}

async fn subscribe(wire: &mut Server) {
    wire.send(Packet::ConnAck(ConnAck::new(ConnectReturnCode::Success, false))).await.unwrap();
    let Some(Ok(Packet::Subscribe(sub))) = wire.next().await else { panic!("missing subscription") };
    assert_eq!(sub.filters[0].path, format!("device/{SERIAL}/report"));
    wire.send(Packet::SubAck(SubAck::new(sub.pkid, vec![SubscribeReasonCode::Success(QoS::AtMostOnce)]))).await.unwrap();
    let Some(Ok(Packet::Publish(p))) = wire.next().await else { panic!("missing version request") };
    assert_eq!(p.topic, format!("device/{SERIAL}/request"));
    assert_eq!(p.payload, VERSION);
}

#[tokio::test]
async fn verified_reports_reconnect_and_finish() {
    let (client, listener, tls) = broker(SERIAL).await;
    let publish = |body| Packet::Publish(Publish::new(format!("device/{SERIAL}/report"), QoS::AtMostOnce, body));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let test = async {
        let mut first = accept(&listener, &tls).await;
        subscribe(&mut first).await;
        let Some(Ok(Packet::Publish(p))) = first.next().await else { panic!("missing pushall") };
        assert_eq!(p.topic, format!("device/{SERIAL}/request"));
        assert_eq!(p.payload, PUSH);
        first.send(publish(r#"{"info":{"module":[{"name":"ota","product_name":"Bambu Lab P2S"}]}}"#)).await.unwrap();
        assert!(matches!(rx.recv().await, Some(Event::Model(m)) if m == "Bambu Lab P2S"));
        first.send(publish(CAPTURE)).await.unwrap();
        let Some(Event::Status(PrinterStatus::Online(live), grams)) = rx.recv().await else { panic!() };
        assert_eq!(live.phase, PrintPhase::Printing);
        assert_eq!(live.trays[0].color, "#FFFFFF");
        assert_eq!(grams["A1"], 410.0);
        assert_eq!(live.trays[1].remain, None);
        assert!(live.trays[1].active);
        assert_eq!(live.developer, Some(false));
        first.send(publish(r#"{"print":{"msg":1,"device":{"ctc":{"info":{"temp":48}}},"mc_percent":95}}"#)).await.unwrap();
        let Some(Event::Status(PrinterStatus::Online(live), _)) = rx.recv().await else { panic!() };
        assert_eq!((live.chamber, live.percent, live.nozzle_size), (Some(48.0), 95, Some(0.4)));
        assert_eq!(live.trays[1].slot, "A4");
        drop(first);
        assert!(matches!(rx.recv().await, Some(Event::Status(PrinterStatus::Offline { .. }, _))));
        let mut second = accept(&listener, &tls).await;
        subscribe(&mut second).await;
        assert!(timeout(Duration::from_millis(50), second.next()).await.is_err(), "requested pushall twice within five minutes");
        second.send(publish(r#"{"print":{"gcode_state":"FINISH","mc_percent":100}}"#)).await.unwrap();
        let Some(Event::Status(PrinterStatus::Online(live), _)) = rx.recv().await else { panic!() };
        assert_eq!(live.job, "Rear Dry Pod AMS 2 PRO");
        assert_eq!(live.phase, PrintPhase::Finished);
    };
    tokio::select! { _ = client.follow(|e| tx.send(e).unwrap()) => unreachable!(), result = timeout(Duration::from_secs(5), test) => result.unwrap() }
}

#[tokio::test]
async fn rejects_other_serial_before_login() {
    let (client, listener, tls) = broker("22E000000000002").await;
    let server = async { assert!(tls.accept(listener.accept().await.unwrap().0).await.is_err()) };
    let (r, ()) = tokio::join!(client.connect(), server);
    assert!(r.unwrap_err().to_string().contains("serial number"));
}

#[tokio::test]
async fn refuses_untrusted_issuer_even_for_matching_name() {
    let (mut client, listener, tls) = broker(SERIAL).await;
    client.tls = tls::bambu(SERIAL);
    let server = async { assert!(tls.accept(listener.accept().await.unwrap().0).await.is_err()) };
    let (r, ()) = tokio::join!(client.connect(), server);
    assert!(r.unwrap_err().to_string().contains("certificate"));
}

#[tokio::test]
async fn explains_wrong_access_code() {
    let (client, listener, tls) = broker(SERIAL).await;
    let server = async { accept(&listener, &tls).await.send(Packet::ConnAck(ConnAck::new(ConnectReturnCode::NotAuthorized, false))).await.unwrap() };
    let (r, ()) = tokio::join!(client.connect(), server);
    assert!(r.unwrap_err().to_string().contains("access code"));
}

#[test]
fn high_temperature_ams_and_errors() {
    let mut reports = report::Reports::default();
    let Event::Status(PrinterStatus::Online(live), grams) = reports.read(br#"{"print":{"flag3":16,"print_error":117456933,"hms":[{"attr":117465088,"code":131073},{"attr":1,"code":262145}],
        "ams":{"tray_now":"129","ams":[{"id":"1","tray":[{"id":2}]},{"id":"129","tray":[{"id":0,"tray_type":"PA","remain":40,"tray_weight":"250"}]}]},"vt_tray":{"tray_type":"PLA","remain":0}}}"#).unwrap() else { panic!() };
    assert_eq!(live.trays[0].slot, "B3");
    assert!(live.trays[1].active);
    assert_eq!(grams["HT2"], 100.0);
    assert_eq!((live.trays[2].slot.as_str(), live.trays[2].remain), ("Ext", None));
    assert_eq!(live.errors[0].code, "07004025");
    assert!(live.errors[1].serious && !live.errors[2].serious);
    let Event::Status(PrinterStatus::Online(live), _) = reports.read(br#"{"print":{"flag3":0,"hms":[],"print_error":0,"ams":{"ams":[],"tray_now":"254"}}}"#).unwrap() else { panic!() };
    assert!(live.errors.is_empty() && live.trays[0].active);
    assert_eq!(live.developer, Some(true));
}
