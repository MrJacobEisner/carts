use std::net::SocketAddr;
use std::sync::Arc;

use carts::config::Config;
use carts::http::{AppState, app};
use carts::metrics::Metrics;
use carts::mongo::Client;
use carts::repo::MongoRepository;
use carts::service::CartService;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();

    let config = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("carts: configuration error: {e}");
            std::process::exit(2);
        }
    };

    for arg in &config.ignored_args {
        tracing::warn!(%arg, "ignoring unsupported argument");
    }

    let repo = MongoRepository::new(Client::new(config.mongo.clone()));
    let state = AppState {
        service: CartService::new(Arc::new(repo)),
        metrics: Metrics::new(),
    };

    let addr = SocketAddr::from(([0, 0, 0, 0], config.port));
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("carts: cannot listen on {addr}: {e}");
            std::process::exit(1);
        }
    };
    tracing::info!(
        %addr,
        mongo = %config.mongo.address(),
        database = %config.mongo.database,
        "carts listening"
    );

    let service = axum::ServiceExt::<axum::extract::Request>::into_make_service(app(state));
    if let Err(e) = axum::serve(listener, service)
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        eprintln!("carts: server error: {e}");
        std::process::exit(1);
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
    tracing::info!("shutting down");
}
