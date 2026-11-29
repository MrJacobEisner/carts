use std::net::SocketAddr;
use std::sync::Arc;

use axum::ServiceExt;
use axum::extract::Request;
use carts::config::Config;
use carts::http::{AppState, app};
use carts::metrics::Metrics;
use carts::mongo::{Client, ClientOptions};
use carts::service::CartService;
use carts::store::{MongoStore, Store};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = Config::load(std::env::args().skip(1), |k| std::env::var(k).ok())
        .map_err(anyhow::Error::msg)?;
    tracing::info!(
        "starting carts on port {} (mongo {} db {})",
        config.port,
        config.mongo_address,
        config.database
    );

    let client = Client::new(ClientOptions::new(config.mongo_address.clone()));
    let store: Arc<dyn Store> = Arc::new(MongoStore::new(client, config.database.clone()));
    if let Err(e) = store.ping().await {
        tracing::warn!("mongo not reachable yet, will retry per request: {e:#}");
    }

    let state = AppState {
        service: Arc::new(CartService::new(store)),
        metrics: Arc::new(Metrics::new()),
    };
    let listener =
        tokio::net::TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], config.port))).await?;
    tracing::info!("listening on {}", listener.local_addr()?);
    axum::serve(
        listener,
        ServiceExt::<Request>::into_make_service(app(state)),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c().await.ok();
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutting down");
}
