//! Process-wide counters, rendered in the Prometheus text format.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub struct Counter(AtomicU64);

impl Counter {
    pub const fn new() -> Self {
        Self(AtomicU64::new(0))
    }
    pub fn inc(&self) {
        self.add(1);
    }
    pub fn add(&self, n: u64) {
        self.0.fetch_add(n, Relaxed);
    }
    pub fn set(&self, n: u64) {
        self.0.store(n, Relaxed);
    }
    pub fn get(&self) -> u64 {
        self.0.load(Relaxed)
    }
}

pub static STORED: Counter = Counter::new();
pub static RECEIVED: Counter = Counter::new();
pub static RECEIVED_BYTES: Counter = Counter::new();
pub static REJECTED: Counter = Counter::new();
pub static SMTP_SESSIONS: Counter = Counter::new();
pub static RELEASED: Counter = Counter::new();
pub static RELEASE_FAILED: Counter = Counter::new();
pub static WEBHOOKS_SENT: Counter = Counter::new();
pub static WEBHOOK_FAILURES: Counter = Counter::new();

pub fn render() -> String {
    let rows: [(&str, &str, &str, &Counter); 9] = [
        (
            "bailee_messages_stored",
            "gauge",
            "Messages currently stored.",
            &STORED,
        ),
        (
            "bailee_messages_received_total",
            "counter",
            "Messages accepted over SMTP.",
            &RECEIVED,
        ),
        (
            "bailee_received_bytes_total",
            "counter",
            "Bytes of message data accepted over SMTP.",
            &RECEIVED_BYTES,
        ),
        (
            "bailee_messages_rejected_total",
            "counter",
            "Messages rejected (too large).",
            &REJECTED,
        ),
        (
            "bailee_smtp_sessions_total",
            "counter",
            "SMTP connections accepted.",
            &SMTP_SESSIONS,
        ),
        (
            "bailee_messages_released_total",
            "counter",
            "Messages released to an upstream SMTP server.",
            &RELEASED,
        ),
        (
            "bailee_release_failures_total",
            "counter",
            "Failed release attempts.",
            &RELEASE_FAILED,
        ),
        (
            "bailee_webhooks_sent_total",
            "counter",
            "Webhook deliveries that succeeded.",
            &WEBHOOKS_SENT,
        ),
        (
            "bailee_webhook_failures_total",
            "counter",
            "Webhook deliveries that failed after retries.",
            &WEBHOOK_FAILURES,
        ),
    ];
    let mut out = String::with_capacity(1024);
    for (name, kind, help, c) in rows {
        out.push_str(&format!(
            "# HELP {name} {help}\n# TYPE {name} {kind}\n{name} {}\n",
            c.get()
        ));
    }
    out
}
