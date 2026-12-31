//! Bambu uses the serial as the subject CN, often with no DNS SAN. Check it exactly, not as a wildcard or an IP.

use std::sync::Arc;

use tokio_rustls::rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use tokio_rustls::rustls::client::verify_server_cert_signed_by_trust_anchor;
use tokio_rustls::rustls::crypto::{self, WebPkiSupportedAlgorithms};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime, pem::PemObject};
use tokio_rustls::rustls::server::ParsedCertificate;
use tokio_rustls::rustls::{CertificateError, ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme};
use x509_parser::parse_x509_certificate;

#[derive(Debug)]
struct PrinterCertificates {
    serial: String,
    roots: RootCertStore,
    devices: Vec<CertificateDer<'static>>,
    algorithms: WebPkiSupportedAlgorithms,
}

pub fn bambu(serial: &str) -> Arc<ClientConfig> {
    // Doridian/OpenBambuAPI @ cc383a2 examples/ca_cert.pem: BBL CA and BBL CA2 (RSA and ECC).
    // Some printers omit their intermediate. greghesp/ha-bambulab @ f68d1d3 pybambu/certs:
    // N7-V2 (P2S), O1C2-V2 (H2C), N10 and N6-V2. These are NOT trust anchors.
    let roots = CertificateDer::pem_slice_iter(include_bytes!("ca_cert.pem")).map(|c| c.expect("Bambu CA"));
    let devices = CertificateDer::pem_slice_iter(include_bytes!("devices.pem")).map(|c| c.expect("Bambu intermediate")).collect();
    config(serial, roots, devices)
}

pub(super) fn config(serial: &str, roots: impl IntoIterator<Item = CertificateDer<'static>>, devices: Vec<CertificateDer<'static>>) -> Arc<ClientConfig> {
    let builder = ClientConfig::builder_with_provider(Arc::new(crypto::aws_lc_rs::default_provider())).with_safe_default_protocol_versions().expect("TLS versions");
    let mut store = RootCertStore::empty();
    for cert in roots { store.add(cert).expect("Bambu root") }
    let verifier = PrinterCertificates { serial: serial.to_owned(), roots: store, devices, algorithms: builder.crypto_provider().signature_verification_algorithms };
    Arc::new(builder.dangerous().with_custom_certificate_verifier(Arc::new(verifier)).with_no_client_auth())
}

impl ServerCertVerifier for PrinterCertificates {
    fn verify_server_cert(&self, leaf: &CertificateDer<'_>, chain: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], now: UnixTime) -> Result<ServerCertVerified, Error> {
        let intermediates: Vec<_> = chain.iter().chain(&self.devices).map(|c| CertificateDer::from(c.as_ref())).collect();
        verify_server_cert_signed_by_trust_anchor(&ParsedCertificate::try_from(leaf)?, &self.roots, &intermediates, now, self.algorithms.all)?;
        let (_, certificate) = parse_x509_certificate(leaf).map_err(|_| CertificateError::BadEncoding)?;
        let mut names = certificate.subject().iter_common_name();
        let serial = names.next().and_then(|n| n.as_str().ok()).ok_or(CertificateError::BadEncoding)?;
        if names.next().is_some() || !serial.eq_ignore_ascii_case(&self.serial) {
            return Err(CertificateError::NotValidForName.into());
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}
