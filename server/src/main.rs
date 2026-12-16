mod extract;
mod http;
mod mail;
mod mailhog;
mod metrics;
mod smtp;
mod store;

use std::{path::PathBuf, sync::Arc};

use clap::Parser;
use tokio::net::TcpListener;
use tracing::info;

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

    let args = Args::parse();
    let store = Arc::new(store::Store::new(args.max_messages, args.storage.clone())?);

    let smtp_listener = TcpListener::bind(&args.smtp).await?;
    let http_listener = TcpListener::bind(&args.http).await?;
    info!("SMTP listening on {}", smtp_listener.local_addr()?);
    info!("Web UI on http://{}", http_listener.local_addr()?);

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
        smtp_addr: args.smtp,
    });
    axum::serve(http_listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            info!("shutting down");
        })
        .await
}
