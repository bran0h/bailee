mod auth;
mod deliverability;
mod extract;
mod http;
mod linkcheck;
mod mail;
mod mailhog;
mod mcp;
mod metrics;
mod relay;
mod smtp;
mod store;
mod tls;
mod webhook;

use std::{path::PathBuf, sync::Arc};

use clap::Parser;
use tokio::net::TcpListener;
use tracing::{info, warn};

/// bailee: catches outgoing email during development and shows it in a web UI.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    /// SMTP listen address
    #[arg(long, env = "BAILEE_SMTP", default_value = "0.0.0.0:1025")]
    smtp: String,

    /// HTTP (UI + API) listen address
    #[arg(long, env = "BAILEE_HTTP", default_value = "0.0.0.0:8025")]
    http: String,

    /// Maximum number of messages kept in memory (oldest are dropped)
    #[arg(long, env = "BAILEE_MAX_MESSAGES", default_value_t = 5000)]
    max_messages: usize,

    /// Maximum accepted message size in megabytes
    #[arg(long, env = "BAILEE_MAX_SIZE_MB", default_value_t = 32)]
    max_size_mb: usize,

    /// Delete messages older than this, e.g. 30m, 12h or 7d
    #[arg(long, env = "BAILEE_MAX_AGE", value_parser = parse_duration)]
    max_age: Option<std::time::Duration>,

    /// Directory to persist messages in (one .eml + .json per message).
    /// Without it, messages are kept in memory only.
    #[arg(long, env = "BAILEE_STORAGE")]
    storage: Option<PathBuf>,

    /// JSON file with named upstream SMTP servers to release messages to
    /// (bailee or MailHog `outgoing-smtp` format)
    #[arg(long, env = "BAILEE_RELAY_CONFIG")]
    relay_config: Option<PathBuf>,

    /// Upstream SMTP server as NAME=URL, e.g. gmail=smtp://user:pass@smtp.gmail.com:587?tls=required
    /// (smtp:// = plain, ?tls=required = STARTTLS, smtps:// = implicit TLS)
    #[arg(long = "relay", env = "BAILEE_RELAY", value_delimiter = ',')]
    relays: Vec<String>,

    /// Allow the MailHog release API to send to any server, not only configured relays
    #[arg(long, env = "BAILEE_RELAY_ALLOW_ANY")]
    relay_allow_any: bool,

    /// Protect the web UI and API with HTTP basic auth, as user:password
    #[arg(long, env = "BAILEE_UI_AUTH")]
    ui_auth: Option<String>,

    /// Offer STARTTLS on the SMTP port. Off by default: clients such as
    /// nodemailer upgrade automatically and then reject a self-signed certificate.
    #[arg(long, env = "BAILEE_SMTP_TLS")]
    smtp_tls: bool,

    /// Reject AUTH, MAIL and RCPT on the SMTP port until the client uses STARTTLS
    /// (implies --smtp-tls)
    #[arg(long, env = "BAILEE_SMTP_REQUIRE_TLS")]
    smtp_require_tls: bool,

    /// Also listen for implicit-TLS SMTP (SMTPS, like port 465), e.g. 0.0.0.0:1465
    #[arg(long, env = "BAILEE_SMTPS")]
    smtps: Option<String>,

    /// TLS certificate chain (PEM) for STARTTLS and SMTPS. Without it, a
    /// self-signed certificate is generated at startup.
    #[arg(long, env = "BAILEE_TLS_CERT", requires = "tls_key")]
    tls_cert: Option<PathBuf>,

    /// Private key (PEM) for --tls-cert
    #[arg(long, env = "BAILEE_TLS_KEY", requires = "tls_cert")]
    tls_key: Option<PathBuf>,

    /// POST every new message to this URL (repeatable or comma-separated).
    /// Slack and Discord webhook URLs get a chat message, others a JSON event.
    #[arg(long = "webhook", env = "BAILEE_WEBHOOK", value_delimiter = ',')]
    webhooks: Vec<String>,

    /// Sign webhook requests: X-Bailee-Signature = sha256=HMAC(secret, "<timestamp>.<body>")
    #[arg(long, env = "BAILEE_WEBHOOK_SECRET")]
    webhook_secret: Option<String>,

    /// Public URL of the web UI, used for links in webhook notifications
    #[arg(long, env = "BAILEE_PUBLIC_URL")]
    public_url: Option<String>,

    /// Hostname announced in the SMTP greeting
    #[arg(long, env = "BAILEE_HOSTNAME", default_value = "bailee")]
    hostname: String,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    tracing_subscriber::fmt()
        .with_target(false)
        // No color codes in Docker/Kubernetes logs or when piped to a file.
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .with_max_level(tracing::Level::INFO)
        .init();

    // One TLS backend for both the relay client and the link checker. ring is
    // "deprecated" only for lacking post-quantum key exchange; it keeps the
    // build free of C/CMake dependencies, which matters more for a dev tool.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let args = Args::parse();
    let store = Arc::new(
        store::Store::new(args.max_messages, args.storage.clone())?.with_max_age(args.max_age),
    );
    if let Some(age) = args.max_age {
        info!("deleting messages older than {}", humantime(age));
        let store = store.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
            loop {
                tick.tick().await;
                let n = store.expire();
                if n > 0 {
                    info!("expired {n} messages");
                }
            }
        });
    }

    let auth = match args.ui_auth.as_deref() {
        Some(spec) => Some(
            auth::Credentials::parse(spec)
                .ok_or_else(|| std::io::Error::other("--ui-auth must be user:password"))?,
        ),
        None => None,
    };

    let relays = Arc::new(relay::Relays::load(
        args.relay_config.as_deref(),
        &args.relays,
        args.relay_allow_any,
    )?);
    for r in relays.list() {
        info!("relay {} → {}", r.name, r.host);
    }

    let targets = args
        .webhooks
        .iter()
        .map(|u| webhook::Target::parse(u))
        .collect::<Result<Vec<_>, _>>()
        .map_err(std::io::Error::other)?;
    for t in &targets {
        info!("webhook → {}", t.display());
    }
    webhook::spawn(
        store.clone(),
        webhook::Config {
            targets,
            secret: args.webhook_secret.clone(),
            public_url: args.public_url.clone(),
        },
    );

    let starttls = args.smtp_tls || args.smtp_require_tls;
    let tls = if starttls || args.smtps.is_some() {
        let tls = tls::load(
            args.tls_cert.as_deref(),
            args.tls_key.as_deref(),
            &args.hostname,
        )?;
        if tls.self_signed {
            info!(
                "using a self-signed TLS certificate (download it from /api/smtp/certificate.pem)"
            );
        }
        Some(tls)
    } else {
        None
    };
    let smtp_cfg = Arc::new(smtp::Config {
        hostname: args.hostname,
        max_size: args.max_size_mb * 1024 * 1024,
        starttls: tls
            .as_ref()
            .filter(|_| starttls)
            .map(|t| t.acceptor.clone()),
        require_tls: args.smtp_require_tls,
    });

    let smtp_listener = TcpListener::bind(&args.smtp).await?;
    let http_listener = TcpListener::bind(&args.http).await?;
    info!(
        "SMTP listening on {}{}",
        smtp_listener.local_addr()?,
        match (starttls, args.smtp_require_tls) {
            (_, true) => " (STARTTLS required)",
            (true, _) => " (STARTTLS available)",
            _ => "",
        }
    );
    if let (Some(addr), Some(tls)) = (&args.smtps, &tls) {
        let listener = TcpListener::bind(addr).await?;
        info!(
            "SMTPS (implicit TLS) listening on {}",
            listener.local_addr()?
        );
        tokio::spawn(smtp::serve(
            listener,
            store.clone(),
            smtp_cfg.clone(),
            Some(tls.acceptor.clone()),
        ));
    }
    info!("Web UI on http://{}", http_listener.local_addr()?);
    if !http::ui_embedded() {
        warn!(
            "this build has no web UI; run `pnpm generate` in ui/ before `cargo build` (the API still works)"
        );
    }

    tokio::spawn(smtp::serve(smtp_listener, store.clone(), smtp_cfg, None));

    let app = http::router(http::AppState {
        store,
        relays,
        smtp_addr: args.smtp,
        smtps_addr: args.smtps,
        starttls,
        tls_cert_pem: tls.map(|t| Arc::<str>::from(t.cert_pem)),
    })
    .layer(axum::middleware::from_fn_with_state(
        auth.clone(),
        auth::require,
    ));
    if auth.is_some() {
        info!("web UI and API require basic auth");
    }
    axum::serve(http_listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            info!("shutting down");
        })
        .await
}

/// `90s`, `30m`, `12h`, `7d`, `2w`, or plain seconds.
fn parse_duration(s: &str) -> Result<std::time::Duration, String> {
    let s = s.trim();
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: u64 = num.parse().map_err(|_| format!("invalid duration: {s}"))?;
    let secs = match unit.trim() {
        "" | "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 604_800,
        _ => {
            return Err(format!(
                "invalid duration unit in {s} (use s, m, h, d or w)"
            ));
        }
    };
    if n == 0 {
        return Err("duration must be greater than zero".into());
    }
    Ok(std::time::Duration::from_secs(n * secs))
}

fn humantime(d: std::time::Duration) -> String {
    let s = d.as_secs();
    for (unit, n) in [("w", 604_800), ("d", 86_400), ("h", 3600), ("m", 60)] {
        if s.is_multiple_of(n) {
            return format!("{}{unit}", s / n);
        }
    }
    format!("{s}s")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("7d").unwrap().as_secs(), 604_800);
        assert_eq!(parse_duration("90").unwrap().as_secs(), 90);
        assert_eq!(parse_duration("30m").unwrap().as_secs(), 1800);
        assert!(parse_duration("0h").is_err());
        assert!(parse_duration("5y").is_err());
        assert_eq!(humantime(parse_duration("48h").unwrap()), "2d");
    }
}
