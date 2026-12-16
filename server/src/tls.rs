//! TLS for the SMTP server: a certificate from PEM files, or a self-signed one
//! generated at startup.

use std::{path::Path, sync::Arc};

use rustls::ServerConfig;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use tokio_rustls::TlsAcceptor;

pub struct Tls {
    pub acceptor: TlsAcceptor,
    /// The certificate chain as PEM, so clients can be told to trust it.
    pub cert_pem: String,
    pub self_signed: bool,
}

pub fn load(cert: Option<&Path>, key: Option<&Path>, hostname: &str) -> std::io::Result<Tls> {
    let err = |what: &str, e: &dyn std::fmt::Display| std::io::Error::other(format!("{what}: {e}"));
    let (chain, key, cert_pem, self_signed) = match (cert, key) {
        (Some(cert), Some(key)) => {
            let cert_pem = std::fs::read_to_string(cert)?;
            let chain = CertificateDer::pem_slice_iter(cert_pem.as_bytes())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| err("reading --tls-cert", &e))?;
            if chain.is_empty() {
                return Err(std::io::Error::other("--tls-cert contains no certificate"));
            }
            let key =
                PrivateKeyDer::from_pem_file(key).map_err(|e| err("reading --tls-key", &e))?;
            (chain, key, cert_pem, false)
        }
        (None, None) => {
            let mut names = vec![
                "localhost".to_owned(),
                "127.0.0.1".to_owned(),
                "::1".to_owned(),
            ];
            if !names.iter().any(|n| n == hostname) {
                names.insert(0, hostname.to_owned());
            }
            let certified = rcgen::generate_simple_self_signed(names)
                .map_err(|e| err("generating certificate", &e))?;
            let cert_pem = certified.cert.pem();
            let key = PrivateKeyDer::try_from(certified.signing_key.serialize_der())
                .map_err(|e| err("generated key", &e))?;
            (vec![certified.cert.der().clone()], key, cert_pem, true)
        }
        _ => {
            return Err(std::io::Error::other(
                "--tls-cert and --tls-key must be given together",
            ));
        }
    };
    // The process-wide provider (ring) is installed at startup in main.
    #[allow(deprecated)]
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::ring::default_provider()));
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| err("TLS versions", &e))?
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .map_err(|e| err("TLS certificate", &e))?;
    Ok(Tls {
        acceptor: TlsAcceptor::from(Arc::new(config)),
        cert_pem,
        self_signed,
    })
}
