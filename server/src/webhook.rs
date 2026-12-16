//! Webhooks: POST every newly received message to one or more URLs.
//!
//! Slack and Discord incoming-webhook URLs get a chat message; any other URL
//! gets a JSON event. With a secret, requests carry an HMAC-SHA256 signature.

use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};
use tokio::sync::{Semaphore, broadcast::error::RecvError};
use tracing::{debug, warn};

use crate::{
    metrics,
    store::{Event, Store, Summary},
};

const ATTEMPTS: u32 = 3;
const CONCURRENCY: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    Json,
    Slack,
    Discord,
}

#[derive(Clone, Debug)]
pub struct Target {
    url: reqwest::Url,
    format: Format,
}

impl Target {
    pub fn parse(s: &str) -> Result<Self, String> {
        let url = reqwest::Url::parse(s).map_err(|e| format!("invalid webhook URL {s}: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("webhook URL must be http(s): {s}"));
        }
        let host = url.host_str().unwrap_or_default();
        let format = if host == "hooks.slack.com" {
            Format::Slack
        } else if matches!(host, "discord.com" | "discordapp.com")
            && url.path().starts_with("/api/webhooks/")
        {
            Format::Discord
        } else {
            Format::Json
        };
        Ok(Self { url, format })
    }

    /// For logs: scheme and host only (the path often holds a secret token).
    pub fn display(&self) -> String {
        format!(
            "{}://{}",
            self.url.scheme(),
            self.url.host_str().unwrap_or_default()
        )
    }
}

pub struct Config {
    pub targets: Vec<Target>,
    pub secret: Option<String>,
    /// Base URL of the web UI, for links in notifications.
    pub public_url: Option<String>,
}

fn addr(m: &crate::mail::Mailbox) -> String {
    match (&m.name, &m.address) {
        (Some(n), Some(a)) => format!("{n} <{a}>"),
        (_, Some(a)) => a.clone(),
        (Some(n), None) => n.clone(),
        _ => String::new(),
    }
}

fn link(cfg: &Config, id: &str) -> Option<String> {
    cfg.public_url
        .as_deref()
        .map(|base| format!("{}/#{id}", base.trim_end_matches('/')))
}

fn payload(format: Format, cfg: &Config, m: &Summary) -> Value {
    let url = link(cfg, &m.id);
    let from = m
        .from
        .first()
        .map(addr)
        .unwrap_or_else(|| m.envelope_from.clone());
    let to = m.envelope_to.join(", ");
    let subject = m.subject.as_deref().unwrap_or("(no subject)");
    match format {
        Format::Json => json!({
            "event": "message.received",
            "message": m,
            "url": url,
        }),
        Format::Slack => {
            let title = match &url {
                Some(u) => format!("<{u}|{}>", slack_escape(subject)),
                None => format!("*{}*", slack_escape(subject)),
            };
            json!({
                "text": format!("New email: {subject}"),
                "blocks": [{
                    "type": "section",
                    "text": { "type": "mrkdwn", "text": format!(
                        "📬 {title}\nFrom {} to {}", slack_escape(&from), slack_escape(&to)
                    )},
                }],
            })
        }
        Format::Discord => {
            let title = match &url {
                Some(u) => format!("[{subject}]({u})"),
                None => format!("**{subject}**"),
            };
            json!({
                "content": format!("📬 {title}\nFrom {from} to {to}"),
                "allowed_mentions": { "parse": [] },
            })
        }
    }
}

fn slack_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `sha256=<hex>` of HMAC-SHA256(secret, "<timestamp>.<body>").
pub fn signature(secret: &str, timestamp: i64, body: &[u8]) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    let mut ctx = ring::hmac::Context::with_key(&key);
    ctx.update(timestamp.to_string().as_bytes());
    ctx.update(b".");
    ctx.update(body);
    let tag = ctx.sign();
    let hex: String = tag.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256={hex}")
}

async fn deliver(client: &reqwest::Client, cfg: &Config, target: &Target, message: &Summary) {
    let body = serde_json::to_vec(&payload(target.format, cfg, message)).unwrap_or_default();
    for attempt in 1..=ATTEMPTS {
        let timestamp = chrono::Utc::now().timestamp();
        let mut req = client
            .post(target.url.clone())
            .header("content-type", "application/json")
            .header("x-bailee-event", "message.received")
            .header("x-bailee-timestamp", timestamp);
        if let Some(secret) = &cfg.secret {
            req = req.header("x-bailee-signature", signature(secret, timestamp, &body));
        }
        match req.body(body.clone()).send().await {
            Ok(r) if r.status().is_success() => {
                metrics::WEBHOOKS_SENT.inc();
                debug!(target = %target.display(), id = %message.id, "webhook delivered");
                return;
            }
            // Client errors other than rate limiting won't succeed on retry.
            Ok(r) if r.status().is_client_error() && r.status().as_u16() != 429 => {
                warn!(target = %target.display(), status = %r.status(), "webhook rejected");
                break;
            }
            Ok(r) => {
                debug!(target = %target.display(), status = %r.status(), attempt, "webhook failed")
            }
            Err(e) => debug!(target = %target.display(), attempt, "webhook failed: {e}"),
        }
        if attempt < ATTEMPTS {
            tokio::time::sleep(Duration::from_secs(2u64.pow(attempt))).await;
        } else {
            warn!(target = %target.display(), id = %message.id, "webhook failed after {ATTEMPTS} attempts");
        }
    }
    metrics::WEBHOOK_FAILURES.inc();
}

pub fn spawn(store: Arc<Store>, cfg: Config) {
    if cfg.targets.is_empty() {
        return;
    }
    let Ok(client) = reqwest::Client::builder()
        .user_agent(concat!("bailee-webhook/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        warn!("webhooks disabled: could not create an HTTP client");
        return;
    };
    let cfg = Arc::new(cfg);
    let limit = Arc::new(Semaphore::new(CONCURRENCY));
    let mut rx = store.subscribe();
    tokio::spawn(async move {
        loop {
            let message = match rx.recv().await {
                Ok(Event::Created { message }) => Arc::new(message),
                Ok(_) => continue,
                Err(RecvError::Lagged(n)) => {
                    warn!("webhooks skipped {n} messages (too many at once)");
                    metrics::WEBHOOK_FAILURES.add(n);
                    continue;
                }
                Err(RecvError::Closed) => return,
            };
            for target in cfg.targets.clone() {
                let Ok(permit) = limit.clone().acquire_owned().await else {
                    return;
                };
                let (client, cfg, message) = (client.clone(), cfg.clone(), message.clone());
                tokio::spawn(async move {
                    deliver(&client, &cfg, &target, &message).await;
                    drop(permit);
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_by_host() {
        let f = |u: &str| Target::parse(u).unwrap().format;
        assert_eq!(f("https://hooks.slack.com/services/T/B/x"), Format::Slack);
        assert_eq!(f("https://discord.com/api/webhooks/1/abc"), Format::Discord);
        assert_eq!(f("http://localhost:9000/hook"), Format::Json);
        assert!(Target::parse("ftp://x").is_err());
        assert_eq!(
            Target::parse("https://hooks.slack.com/services/T/B/secret")
                .unwrap()
                .display(),
            "https://hooks.slack.com"
        );
    }

    #[test]
    fn signature_is_stable() {
        // Same as: printf '1700000000.{}' | openssl dgst -sha256 -hmac s3cret
        assert_eq!(
            signature("s3cret", 1_700_000_000, b"{}"),
            format!("sha256={}", {
                let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, b"s3cret");
                ring::hmac::sign(&key, b"1700000000.{}")
                    .as_ref()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            })
        );
    }
}
