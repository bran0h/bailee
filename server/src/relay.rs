//! Release caught messages to real SMTP servers ("relays"), e.g. to check
//! rendering in a real inbox.
//!
//! Relays come from a JSON file (`--relay-config`) or `--relay name=URL`.
//! The file accepts bailee's own format and MailHog's `outgoing-smtp` format:
//!
//! ```json
//! { "gmail": { "host": "smtp.gmail.com", "port": 587, "tls": "starttls",
//!              "username": "me@gmail.com", "password": "app-password",
//!              "email": "me@gmail.com" } }
//! ```

use std::{collections::BTreeMap, path::Path, time::Duration};

use lettre::{
    Address, AsyncSmtpTransport, AsyncTransport, Tokio1Executor,
    address::Envelope,
    transport::smtp::{
        authentication::Credentials,
        client::{Tls, TlsParameters},
    },
};
use serde::{Deserialize, Deserializer, Serialize};

use crate::metrics;

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TlsMode {
    /// No encryption at all.
    None,
    /// Use STARTTLS when the server offers it (default for non-465 ports).
    #[default]
    Opportunistic,
    /// Require STARTTLS.
    Starttls,
    /// Implicit TLS (SMTPS, usually port 465).
    Tls,
}

fn port_any<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u16>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum P {
        N(u16),
        S(String),
    }
    Ok(match Option::<P>::deserialize(d)? {
        Some(P::N(n)) => Some(n),
        Some(P::S(s)) if s.trim().is_empty() => None,
        Some(P::S(s)) => Some(s.trim().parse().map_err(serde::de::Error::custom)?),
        None => None,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct RelayConfig {
    /// An `smtp://` / `smtps://` URL instead of the fields below.
    pub url: Option<String>,
    #[serde(default, alias = "Host")]
    pub host: String,
    #[serde(default, deserialize_with = "port_any", alias = "Port")]
    pub port: Option<u16>,
    pub tls: Option<TlsMode>,
    #[serde(alias = "Username")]
    pub username: Option<String>,
    #[serde(alias = "Password")]
    pub password: Option<String>,
    /// Default recipient when the release request names none (MailHog's `email`).
    #[serde(alias = "Email", alias = "to")]
    pub email: Option<String>,
    /// Override the envelope sender.
    pub from: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RelayInfo {
    pub name: String,
    pub host: String,
    pub port: Option<u16>,
    pub email: Option<String>,
}

#[derive(Default)]
pub struct Relays {
    relays: BTreeMap<String, RelayConfig>,
    allow_any: bool,
}

#[derive(Debug)]
pub enum ReleaseError {
    UnknownRelay,
    NotAllowed,
    BadAddress(String),
    NoRecipients,
    Send(String),
}

impl std::fmt::Display for ReleaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownRelay => write!(f, "unknown relay"),
            Self::NotAllowed => write!(
                f,
                "releasing to arbitrary servers is disabled (start bailee with --relay-allow-any)"
            ),
            Self::BadAddress(a) => write!(f, "invalid address: {a}"),
            Self::NoRecipients => write!(f, "no recipients"),
            Self::Send(e) => write!(f, "{e}"),
        }
    }
}

impl Relays {
    pub fn load(file: Option<&Path>, urls: &[String], allow_any: bool) -> std::io::Result<Self> {
        let mut relays = BTreeMap::new();
        if let Some(path) = file {
            let data = std::fs::read(path)?;
            let parsed: BTreeMap<String, RelayConfig> = serde_json::from_slice(&data)
                .map_err(|e| std::io::Error::other(format!("{}: {e}", path.display())))?;
            relays.extend(parsed);
        }
        for spec in urls {
            let (name, url) = spec.split_once('=').unwrap_or(("default", spec.as_str()));
            relays.insert(
                name.to_owned(),
                RelayConfig {
                    url: Some(url.to_owned()),
                    host: url.to_owned(),
                    port: None,
                    tls: None,
                    username: None,
                    password: None,
                    email: None,
                    from: None,
                },
            );
        }
        Ok(Self { relays, allow_any })
    }

    pub fn list(&self) -> Vec<RelayInfo> {
        self.relays
            .iter()
            .map(|(name, c)| RelayInfo {
                name: name.clone(),
                // Never expose credentials embedded in a URL.
                host: c
                    .url
                    .as_deref()
                    .map(redact_url)
                    .unwrap_or_else(|| c.host.clone()),
                port: c.port,
                email: c.email.clone(),
            })
            .collect()
    }

    /// MailHog's GET /api/v2/outgoing-smtp shape.
    pub fn mailhog_listing(&self) -> serde_json::Value {
        let map: serde_json::Map<String, serde_json::Value> = self
            .list()
            .into_iter()
            .map(|r| {
                let v = serde_json::json!({
                    "name": r.name, "host": r.host,
                    "port": r.port.map(|p| p.to_string()).unwrap_or_default(),
                    "email": r.email.unwrap_or_default(),
                });
                (r.name, v)
            })
            .collect();
        serde_json::Value::Object(map)
    }

    pub fn get(&self, name: &str) -> Option<&RelayConfig> {
        self.relays.get(name)
    }

    /// A relay from an ad-hoc request (MailHog v1 release), if allowed.
    pub fn adhoc(&self, cfg: RelayConfig) -> Result<RelayConfig, ReleaseError> {
        if self.allow_any {
            return Ok(cfg);
        }
        // Allowed when it names a configured relay's host and port.
        self.relays
            .values()
            .find(|r| {
                r.url.is_none()
                    && r.host.eq_ignore_ascii_case(&cfg.host)
                    && (cfg.port.is_none() || r.port == cfg.port)
            })
            .map(|r| RelayConfig {
                email: cfg.email.clone().or_else(|| r.email.clone()),
                ..r.clone()
            })
            .ok_or(ReleaseError::NotAllowed)
    }
}

fn redact_url(url: &str) -> String {
    match (url.find("://"), url.rfind('@')) {
        (Some(s), Some(at)) if at > s => format!("{}{}", &url[..s + 3], &url[at + 1..]),
        _ => url.to_owned(),
    }
}

fn transport(c: &RelayConfig) -> Result<AsyncSmtpTransport<Tokio1Executor>, ReleaseError> {
    let send = |e: lettre::transport::smtp::Error| ReleaseError::Send(e.to_string());
    let mut b = if let Some(url) = &c.url {
        AsyncSmtpTransport::<Tokio1Executor>::from_url(url).map_err(send)?
    } else {
        let port = c.port.unwrap_or(25);
        let mode = c.tls.unwrap_or(if port == 465 {
            TlsMode::Tls
        } else {
            TlsMode::Opportunistic
        });
        let params = || TlsParameters::new(c.host.clone()).map_err(send);
        let tls = match mode {
            TlsMode::None => Tls::None,
            TlsMode::Opportunistic => Tls::Opportunistic(params()?),
            TlsMode::Starttls => Tls::Required(params()?),
            TlsMode::Tls => Tls::Wrapper(params()?),
        };
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&c.host)
            .port(port)
            .tls(tls)
    };
    if let (Some(u), Some(p)) = (&c.username, &c.password) {
        if !u.is_empty() {
            b = b.credentials(Credentials::new(u.clone(), p.clone()));
        }
    }
    Ok(b.timeout(Some(Duration::from_secs(30))).build())
}

fn addr(s: &str) -> Result<Address, ReleaseError> {
    s.trim()
        .parse()
        .map_err(|_| ReleaseError::BadAddress(s.to_owned()))
}

/// Send `raw` through the relay. Recipients: explicit list, else the relay's
/// default `email`, else the original envelope recipients.
pub async fn release(
    c: &RelayConfig,
    envelope_from: &str,
    original_to: &[String],
    to: &[String],
    raw: &[u8],
) -> Result<Vec<String>, ReleaseError> {
    let rcpts: Vec<String> = if !to.is_empty() {
        to.to_vec()
    } else if let Some(e) = c.email.as_deref().filter(|e| !e.is_empty()) {
        vec![e.to_owned()]
    } else {
        original_to.to_vec()
    };
    if rcpts.is_empty() {
        return Err(ReleaseError::NoRecipients);
    }
    let from = c.from.as_deref().unwrap_or(envelope_from);
    let from = if from.is_empty() {
        None
    } else {
        Some(addr(from)?)
    };
    let to_addrs = rcpts
        .iter()
        .map(|a| addr(a))
        .collect::<Result<Vec<_>, _>>()?;
    let envelope = Envelope::new(from, to_addrs).map_err(|e| ReleaseError::Send(e.to_string()))?;

    let res = match transport(c) {
        Ok(t) => t
            .send_raw(&envelope, raw)
            .await
            .map_err(|e| ReleaseError::Send(e.to_string())),
        Err(e) => Err(e),
    };
    match res {
        Ok(_) => {
            metrics::RELEASED.inc();
            Ok(rcpts)
        }
        Err(e) => {
            metrics::RELEASE_FAILED.inc();
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mailhog_outgoing_format() {
        let cfg: BTreeMap<String, RelayConfig> = serde_json::from_str(
            r#"{"gmail":{"name":"gmail","host":"smtp.gmail.com","port":"587","email":"me@x.test","username":"u","password":"p","mechanism":"PLAIN"}}"#,
        )
        .unwrap();
        let g = &cfg["gmail"];
        assert_eq!(g.port, Some(587));
        assert_eq!(g.email.as_deref(), Some("me@x.test"));
    }

    #[test]
    fn redacts_url_credentials() {
        assert_eq!(
            redact_url("smtps://user:secret@smtp.test:465"),
            "smtps://smtp.test:465"
        );
    }

    #[test]
    fn adhoc_requires_known_host() {
        let r = Relays::load(None, &[], false).unwrap();
        let cfg = RelayConfig {
            url: None,
            host: "evil.test".into(),
            port: Some(25),
            tls: None,
            username: None,
            password: None,
            email: None,
            from: None,
        };
        assert!(matches!(r.adhoc(cfg), Err(ReleaseError::NotAllowed)));
    }
}
