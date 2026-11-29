//! Prometheus metrics: `request_duration_seconds` histogram (same name,
//! labels and buckets as the Java service) plus the standard `process_*`
//! collectors.

use std::sync::OnceLock;
use std::time::Instant;

use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;
use prometheus::{Encoder, HistogramOpts, HistogramVec, TextEncoder};

pub const BUCKETS: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
];

fn histogram() -> &'static HistogramVec {
    static H: OnceLock<HistogramVec> = OnceLock::new();
    H.get_or_init(|| {
        let h = HistogramVec::new(
            HistogramOpts::new("request_duration_seconds", "Request duration in seconds.")
                .buckets(BUCKETS.to_vec()),
            &["service", "method", "route", "status_code"],
        )
        .expect("valid histogram");
        prometheus::default_registry()
            .register(Box::new(h.clone()))
            .expect("register histogram");
        h
    })
}

/// Convert an axum route (`/carts/:customerId`) to the Spring style
/// template (`/carts/{customerId}`).
pub fn route_label(path: &str) -> String {
    path.split('/')
        .map(|seg| match seg.strip_prefix(':') {
            Some(name) => format!("{{{name}}}"),
            None => seg.to_string(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub async fn track(req: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = req.method().to_string();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| route_label(p.as_str()));
    let resp = next.run(req).await;
    if let Some(route) = route {
        histogram()
            .with_label_values(&["carts", &method, &route, resp.status().as_str()])
            .observe(start.elapsed().as_secs_f64());
    }
    resp
}

pub fn init() {
    let _ = histogram();
}

pub fn render() -> String {
    init();
    let mut buf = Vec::new();
    TextEncoder::new()
        .encode(&prometheus::gather(), &mut buf)
        .expect("encode metrics");
    String::from_utf8(buf).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(
            route_label("/carts/:customerId/items/:itemId"),
            "/carts/{customerId}/items/{itemId}"
        );
        assert_eq!(route_label("/health"), "/health");
    }
}
