//! API behaviour against the in-memory store.

mod common;

use carts::store::MemoryStore;
use std::sync::Arc;

async fn store() -> Option<Arc<MemoryStore>> {
    Some(Arc::new(MemoryStore::new()))
}

async fn cleanup(_: Arc<MemoryStore>) {}

scenarios!(store(), cleanup);
