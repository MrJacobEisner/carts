//! Persistence abstraction. [`crate::mongo::MongoStore`] is the production
//! implementation; [`MemStore`] is an in-memory implementation used by the
//! route tests.

use std::sync::Mutex;

use async_trait::async_trait;
use bson::oid::ObjectId;
use bson::Bson;

use crate::model::{Cart, Item};

#[derive(Debug, Clone)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

pub type StoreResult<T> = Result<T, StoreError>;

#[async_trait]
pub trait Store: Send + Sync + 'static {
    /// First cart for the customer, created (empty) if none exists.
    async fn find_or_create_cart(&self, customer_id: &str) -> StoreResult<Cart>;
    async fn delete_cart(&self, cart_id: &Bson) -> StoreResult<()>;
    /// Replace the cart's item references.
    async fn set_cart_items(&self, cart_id: &Bson, items: &[Bson]) -> StoreResult<()>;
    /// Append item references to the cart.
    async fn push_cart_items(&self, cart_id: &Bson, items: &[Bson]) -> StoreResult<()>;
    /// Resolve item references in order; dangling references yield `None`.
    async fn load_items(&self, ids: &[Bson]) -> StoreResult<Vec<Option<Item>>>;
    /// Insert or replace an item, assigning a new ObjectId if it has no id.
    async fn save_item(&self, item: &Item) -> StoreResult<Item>;
    async fn delete_item(&self, id: &Bson) -> StoreResult<()>;
    async fn find_item(&self, id: &Bson) -> StoreResult<Option<Item>>;
    /// Page of the item collection plus the total count.
    async fn list_items(&self, skip: u64, limit: i64) -> StoreResult<(Vec<Item>, u64)>;
    /// Database liveness check (`buildInfo`).
    async fn ping(&self) -> StoreResult<()>;
}

/// In-memory store, preserving insertion order like MongoDB natural order.
#[derive(Default)]
pub struct MemStore {
    inner: Mutex<Mem>,
}

#[derive(Default)]
struct Mem {
    carts: Vec<Cart>,
    items: Vec<Item>,
    down: bool,
}

impl MemStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Simulate a database outage (all operations fail).
    pub fn set_down(&self, down: bool) {
        self.inner.lock().unwrap().down = down;
    }

    /// Number of stored carts for a customer (test helper).
    pub fn cart_count(&self, customer_id: &str) -> usize {
        let m = self.inner.lock().unwrap();
        m.carts
            .iter()
            .filter(|c| c.customer_id == customer_id)
            .count()
    }

    /// Remove an item document without touching carts (test helper for
    /// dangling DBRefs).
    pub fn remove_item_doc(&self, id: &Bson) {
        self.inner
            .lock()
            .unwrap()
            .items
            .retain(|i| i.id.as_ref() != Some(id));
    }

    fn lock(&self) -> StoreResult<std::sync::MutexGuard<'_, Mem>> {
        let m = self.inner.lock().unwrap();
        if m.down {
            return Err(StoreError(
                "Timed out after 10000 ms while waiting to connect".into(),
            ));
        }
        Ok(m)
    }
}

#[async_trait]
impl Store for MemStore {
    async fn find_or_create_cart(&self, customer_id: &str) -> StoreResult<Cart> {
        let mut m = self.lock()?;
        if let Some(c) = m.carts.iter().find(|c| c.customer_id == customer_id) {
            return Ok(c.clone());
        }
        let c = Cart {
            id: Bson::ObjectId(ObjectId::new()),
            customer_id: customer_id.to_string(),
            items: vec![],
        };
        m.carts.push(c.clone());
        Ok(c)
    }

    async fn delete_cart(&self, cart_id: &Bson) -> StoreResult<()> {
        self.lock()?.carts.retain(|c| &c.id != cart_id);
        Ok(())
    }

    async fn set_cart_items(&self, cart_id: &Bson, items: &[Bson]) -> StoreResult<()> {
        let mut m = self.lock()?;
        if let Some(c) = m.carts.iter_mut().find(|c| &c.id == cart_id) {
            c.items = items.to_vec();
        }
        Ok(())
    }

    async fn push_cart_items(&self, cart_id: &Bson, items: &[Bson]) -> StoreResult<()> {
        let mut m = self.lock()?;
        if let Some(c) = m.carts.iter_mut().find(|c| &c.id == cart_id) {
            c.items.extend_from_slice(items);
        }
        Ok(())
    }

    async fn load_items(&self, ids: &[Bson]) -> StoreResult<Vec<Option<Item>>> {
        let m = self.lock()?;
        Ok(ids
            .iter()
            .map(|id| m.items.iter().find(|i| i.id.as_ref() == Some(id)).cloned())
            .collect())
    }

    async fn save_item(&self, item: &Item) -> StoreResult<Item> {
        let mut m = self.lock()?;
        let mut item = item.clone();
        let id = item
            .id
            .get_or_insert_with(|| Bson::ObjectId(ObjectId::new()))
            .clone();
        match m.items.iter_mut().find(|i| i.id.as_ref() == Some(&id)) {
            Some(existing) => *existing = item.clone(),
            None => m.items.push(item.clone()),
        }
        Ok(item)
    }

    async fn delete_item(&self, id: &Bson) -> StoreResult<()> {
        self.lock()?.items.retain(|i| i.id.as_ref() != Some(id));
        Ok(())
    }

    async fn find_item(&self, id: &Bson) -> StoreResult<Option<Item>> {
        Ok(self
            .lock()?
            .items
            .iter()
            .find(|i| i.id.as_ref() == Some(id))
            .cloned())
    }

    async fn list_items(&self, skip: u64, limit: i64) -> StoreResult<(Vec<Item>, u64)> {
        let m = self.lock()?;
        let page = m
            .items
            .iter()
            .skip(skip as usize)
            .take(limit.max(0) as usize)
            .cloned()
            .collect();
        Ok((page, m.items.len() as u64))
    }

    async fn ping(&self) -> StoreResult<()> {
        self.lock().map(|_| ())
    }
}
