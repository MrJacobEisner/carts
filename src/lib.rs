pub mod config;
pub mod db;
pub mod error;
pub mod handlers;
pub mod metrics;
pub mod models;

use axum::routing::get;
use axum::Router;
use handlers::AppState;
use tower_http::trace::TraceLayer;

pub fn app(state: AppState) -> Router {
    // Axum 0.7 with matchit 0.7 still accepts `:param` (brace `{param}` 404s here).
    Router::new()
        .route("/health", get(handlers::health))
        .route("/metrics", get(metrics::metrics_handler))
        .route(
            "/carts/:customer_id",
            get(handlers::get_cart).delete(handlers::delete_cart),
        )
        .route("/carts/:customer_id/merge", get(handlers::merge_carts))
        .route(
            "/carts/:customer_id/items",
            get(handlers::get_items)
                .post(handlers::add_item)
                .patch(handlers::update_item),
        )
        .route(
            "/carts/:customer_id/items/:item_id",
            get(handlers::get_item).delete(handlers::delete_item),
        )
        .route_layer(axum::middleware::from_fn(metrics::track_metrics))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
