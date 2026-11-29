//! Prometheus metrics, exposed on `/metrics` like the Java service.

use prometheus::{Encoder, HistogramOpts, HistogramVec, Registry, TextEncoder};

pub const SERVICE_NAME: &str = "carts";

pub struct Metrics {
    registry: Registry,
    request_duration: HistogramVec,
}

impl Metrics {
    pub fn new() -> Self {
        let registry = Registry::new();
        // Same name, labels and buckets as the Java service, used by the Sock Shop dashboards.
        let request_duration = HistogramVec::new(
            HistogramOpts::new("request_duration_seconds", "Request duration in seconds.").buckets(
                vec![
                    0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
                ],
            ),
            &["service", "method", "route", "status_code"],
        )
        .expect("valid histogram");
        registry
            .register(Box::new(request_duration.clone()))
            .expect("register histogram");
        #[cfg(target_os = "linux")]
        registry
            .register(Box::new(
                prometheus::process_collector::ProcessCollector::for_self(),
            ))
            .ok();
        Self {
            registry,
            request_duration,
        }
    }

    pub fn observe(&self, method: &str, route: &str, status: u16, seconds: f64) {
        self.request_duration
            .with_label_values(&[SERVICE_NAME, method, route, &status.to_string()])
            .observe(seconds);
    }

    pub fn render(&self) -> String {
        let mut buf = Vec::new();
        TextEncoder::new()
            .encode(&self.registry.gather(), &mut buf)
            .expect("encode metrics");
        String::from_utf8(buf).unwrap_or_default()
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_request_histogram() {
        let m = Metrics::new();
        m.observe("GET", "/carts/{customerId}/items", 200, 0.003);
        let text = m.render();
        assert!(
            text.contains("# TYPE request_duration_seconds histogram"),
            "{text}"
        );
        assert!(text.contains(
            r#"request_duration_seconds_count{method="GET",route="/carts/{customerId}/items",service="carts",status_code="200"} 1"#
        ), "{text}");
        assert!(text.contains(r#"le="0.005""#));
    }
}
