mod auth;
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

    /// Hostname announced in the SMTP greeting
    #[arg(long, env = "BAILEE_HOSTNAME", default_value = "bailee")]
    hostname: String,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    tracing_subscriber::fmt()
        .with_target(false)
        .with_max_level(tracing::Level::INFO)
        .init();

    // One TLS backend for both the relay client and the link checker. ring is
    // "deprecated" only for lacking post-quantum key exchange; it keeps the
    // build free of C/CMake dependencies, which matters more for a dev tool.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let args = Args::parse();
    let store = Arc::new(store::Store::new(args.max_messages, args.storage.clone())?);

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

    let smtp_listener = TcpListener::bind(&args.smtp).await?;
    let http_listener = TcpListener::bind(&args.http).await?;
    info!("SMTP listening on {}", smtp_listener.local_addr()?);
    info!("Web UI on http://{}", http_listener.local_addr()?);
    if !http::ui_embedded() {
        warn!(
            "this build has no web UI; run `pnpm generate` in ui/ before `cargo build` (the API still works)"
        );
    }

    tokio::spawn(smtp::serve(
        smtp_listener,
        store.clone(),
        smtp::Config {
            hostname: args.hostname,
            max_size: args.max_size_mb * 1024 * 1024,
        },
    ));

    let app = http::router(http::AppState {
        store,
        relays,
        smtp_addr: args.smtp,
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
