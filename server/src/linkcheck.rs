//! Check that the links and images in a message actually resolve.

use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

use futures_util::{StreamExt, stream};
use serde::Serialize;

use crate::extract::{Kind, Resource};

const MAX_URLS: usize = 200;
const CONCURRENCY: usize = 8;

static CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent(concat!("bailee-link-checker/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .ok()
});

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    Broken,
    Error,
    Skipped,
}

#[derive(Debug, Serialize)]
pub struct Checked {
    pub kind: Kind,
    pub url: String,
    pub text: Option<String>,
    pub outcome: Outcome,
    pub status: Option<u16>,
    pub final_url: Option<String>,
    pub error: Option<String>,
    pub ms: u64,
}

async fn check_one(r: Resource) -> Checked {
    let mut out = Checked {
        kind: r.kind,
        url: r.url,
        text: r.text,
        outcome: Outcome::Skipped,
        status: None,
        final_url: None,
        error: None,
        ms: 0,
    };
    let lower = out.url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        // mailto:, tel:, cid:, data:, anchors and template placeholders.
        return out;
    }
    let Some(client) = CLIENT.as_ref() else {
        out.outcome = Outcome::Error;
        out.error = Some("HTTP client unavailable".into());
        return out;
    };

    let started = Instant::now();
    let mut res = client.head(&out.url).send().await;
    // Many servers mishandle HEAD; retry those with GET.
    if matches!(&res, Ok(r) if matches!(r.status().as_u16(), 403 | 404 | 405 | 501)) || res.is_err()
    {
        res = client.get(&out.url).send().await;
    }
    out.ms = started.elapsed().as_millis() as u64;
    match res {
        Ok(r) => {
            let status = r.status();
            out.status = Some(status.as_u16());
            if r.url().as_str() != out.url {
                out.final_url = Some(r.url().to_string());
            }
            out.outcome = if status.is_success() {
                Outcome::Ok
            } else {
                Outcome::Broken
            };
        }
        Err(e) => {
            out.outcome = Outcome::Error;
            out.error = Some(if e.is_timeout() {
                "timed out".into()
            } else if e.is_connect() {
                "could not connect".into()
            } else {
                e.to_string()
            });
        }
    }
    out
}

/// Check resources concurrently, keeping their original order.
pub async fn check(resources: Vec<Resource>) -> Vec<Checked> {
    stream::iter(resources.into_iter().take(MAX_URLS).map(check_one))
        .buffered(CONCURRENCY)
        .collect()
        .await
}
