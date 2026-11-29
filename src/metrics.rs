use axum::body::Body;
use axum::extract::MatchedPath;
use axum::http::{Request, Response};
use axum::middleware::Next;
use axum::response::IntoResponse;
use lazy_static::lazy_static;
use prometheus::{Encoder, HistogramOpts, HistogramVec, TextEncoder};
use std::time::Instant;

lazy_static! {
    pub static ref HTTP_REQUEST_DURATION: HistogramVec = {
        let opts = HistogramOpts::new(
            "http_request_duration_seconds",
            "Request duration in seconds.",
        );
        let hist = HistogramVec::new(opts, &["service", "method", "path", "status_code"])
            .expect("metric");
        prometheus::default_registry()
            .register(Box::new(hist.clone()))
            .ok();
        hist
    };
}

pub async fn track_metrics(req: Request<Body>, next: Next) -> Response<Body> {
    let method = req.method().to_string();
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| req.uri().path().to_string());

    // Skip metrics endpoint itself to avoid feedback.
    if path == "/metrics" {
        return next.run(req).await;
    }

    let start = Instant::now();
    let response = next.run(req).await;
    let status = response.status().as_u16().to_string();
    let elapsed = start.elapsed().as_secs_f64();

    HTTP_REQUEST_DURATION
        .with_label_values(&["carts", &method, &path, &status])
        .observe(elapsed);

    response
}

pub async fn metrics_handler() -> Response<Body> {
    let encoder = TextEncoder::new();
    let metric_families = prometheus::gather();
    let mut buffer = Vec::new();
    if encoder.encode(&metric_families, &mut buffer).is_err() {
        return (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "encode error",
        )
            .into_response();
    }
    (
        axum::http::StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        String::from_utf8_lossy(&buffer).to_string(),
    )
        .into_response()
}
