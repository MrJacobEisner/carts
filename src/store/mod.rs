//! Persistence for carts and items.

mod memory;
mod mongo;

use anyhow::Result;
use async_trait::async_trait;

use crate::model::{Cart, Item};

pub use memory::MemoryStore;
pub use mongo::MongoStore;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SortField {
    Id,
    ItemId,
    Quantity,
    UnitPrice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sort {
    pub field: SortField,
    pub ascending: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageRequest {
    pub page: u64,
    pub size: u64,
    pub sort: Vec<Sort>,
}

#[async_trait]
pub trait Store: Send + Sync {
    async fn find_carts_by_customer_id(&self, customer_id: &str) -> Result<Vec<Cart>>;
    /// Inserts or replaces the cart, assigning an id when it has none.
    async fn save_cart(&self, cart: Cart) -> Result<Cart>;
    async fn delete_cart(&self, cart: &Cart) -> Result<()>;
    /// Inserts or replaces the item, assigning an id when it has none.
    async fn save_item(&self, item: Item) -> Result<Item>;
    async fn delete_item(&self, item: &Item) -> Result<()>;
    async fn find_item(&self, id: &str) -> Result<Option<Item>>;
    async fn find_items(&self, page: &PageRequest) -> Result<(Vec<Item>, u64)>;
    /// Health probe of the backing database.
    async fn ping(&self) -> Result<()>;
}
