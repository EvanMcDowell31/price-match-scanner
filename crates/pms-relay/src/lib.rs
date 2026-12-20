//! The relay: an axum service that calls the APIs a browser can't (Keepa,
//! Best Buy, the UPCitemdb trial) for devices that hold a token
//! (docs/PLAN.md 6).
//!
//! - [`config`]: the environment, read once at startup.
//! - [`auth`]: device tokens, their hashes and `mint-token`.
//! - [`cors`], [`routes`]: the HTTP surface and the request log.
//! - [`service`]: cache, limits and budgets around each lookup.
//! - [`upstream`], [`outbound`]: building, sending and classifying upstream
//!   calls, with the host allowlist.

pub mod auth;
pub mod cache;
pub mod clock;
pub mod config;
pub mod cors;
pub mod error;
pub mod limits;
pub mod outbound;
pub mod routes;
pub mod service;
pub mod upstream;

use std::sync::Arc;

use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;

pub use clock::Clock;
pub use config::Config;
pub use error::{ApiError, ErrorBody, UpstreamError};
pub use outbound::{HttpTransport, RawReply, Transport, TransportError, TransportFuture};
pub use routes::router;
pub use service::{Health, Relay};

/// The relay's version, printed by the binary.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The log filter for `spec` (`RUST_LOG` syntax): INFO for anything it
/// doesn't name. `None` when `spec` doesn't parse.
pub fn log_filter(spec: &str) -> Option<EnvFilter> {
    EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .parse(spec)
        .ok()
}

/// Why the service stopped.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error(transparent)]
    Client(#[from] outbound::ClientError),
    #[error("could not listen on {addr}: {source}")]
    Bind {
        addr: std::net::SocketAddr,
        source: std::io::Error,
    },
    #[error("the server failed: {0}")]
    Serve(std::io::Error),
}

/// Serves until SIGTERM or Ctrl-C.
pub async fn run(config: Config) -> Result<(), RunError> {
    let transport = HttpTransport::new()?;
    let addr = config.bind_addr;
    if config.tokens.is_empty() {
        tracing::warn!(
            "RELAY_TOKEN_SHA256 is empty: every lookup gets 401 until a device's hash is added"
        );
    }
    if config.allowed_origins.is_empty() {
        tracing::warn!("RELAY_ALLOWED_ORIGINS is empty: every browser request gets 403");
    }
    let devices = config.tokens.len();
    let relay = Arc::new(Relay::new(config, Arc::new(transport), Clock::system()));
    let health = relay.health();
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|source| RunError::Bind { addr, source })?;
    tracing::info!(
        %addr,
        version = VERSION,
        upcitemdb = ?health.sources.upcitemdb,
        keepa = ?health.sources.keepa,
        bestbuy = ?health.sources.bestbuy,
        devices,
        "listening"
    );
    axum::serve(listener, router(relay))
        .with_graceful_shutdown(shutdown())
        .await
        .map_err(RunError::Serve)
}

async fn shutdown() {
    let interrupt = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
    tracing::info!("shutting down");
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_the_crate_version() {
        assert_eq!(super::VERSION, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn log_filters() {
        assert!(super::log_filter("info").is_some());
        assert!(super::log_filter("warn,pms_relay=debug").is_some());
        assert!(super::log_filter("info,[[").is_none());
    }
}
