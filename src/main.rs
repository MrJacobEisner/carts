use carts::config::Config;
use carts::db::CartStore;
use carts::handlers::AppState;
use carts::app;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();

    // JAVA_OPTS is tolerated / ignored (Compose may still set it).
    let _ = std::env::var("JAVA_OPTS");

    let config = Config::from_args_and_env();
    let uri = config.mongo_uri();
    tracing::info!(%uri, port = config.port, "starting carts service");

    let store = CartStore::connect(&uri).await?;
    let state = AppState { store };
    let router = app(state);

    let listener = tokio::net::TcpListener::bind(config.bind_addr()).await?;
    tracing::info!("listening on {}", config.bind_addr());
    axum::serve(listener, router).await?;
    Ok(())
}
