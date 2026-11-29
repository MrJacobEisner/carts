//! Sock Shop carts service: a Rust drop-in replacement for the original
//! Java/Spring Boot implementation (same routes, JSON shapes, status codes
//! and MongoDB document layout).

pub mod config;
pub mod json;
pub mod metrics;
pub mod model;
pub mod mongo;
pub mod routes;
pub mod store;

pub use routes::app;
