//! Persistence abstraction. `MongoStore` is the production backend; `MemoryStore` backs fast tests.

mod memory;
mod mongo;

pub use memory::MemoryStore;
pub use mongo::{MongoStore, CART_CLASS, CART_COLLECTION, ITEM_CLASS, ITEM_COLLECTION};

use crate::model::{Cart, Id, Item};
use std::fmt;
use std::future::Future;

#[derive(Debug, Clone)]
pub struct StoreError(pub String);

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

pub type StoreResult<T> = Result<T, StoreError>;

pub trait Store: Send + Sync + 'static {
    /// First cart with this customer id, like Spring's `findByCustomerId(..).get(0)`.
    fn find_cart(
        &self,
        customer_id: &str,
    ) -> impl Future<Output = StoreResult<Option<Cart>>> + Send;
    /// Returns the customer's cart, creating an empty one if none exists.
    fn create_cart(&self, customer_id: &str) -> impl Future<Output = StoreResult<Cart>> + Send;
    /// Deletes the first cart with this customer id (items are left in place, as in Java).
    fn delete_cart(&self, customer_id: &str) -> impl Future<Output = StoreResult<()>> + Send;
    fn push_items(
        &self,
        cart_id: &Id,
        item_ids: &[Id],
    ) -> impl Future<Output = StoreResult<()>> + Send;
    fn set_items(
        &self,
        cart_id: &Id,
        item_ids: &[Id],
    ) -> impl Future<Output = StoreResult<()>> + Send;
    /// Items with the given ids, in any order; missing ids are skipped.
    fn find_items(&self, ids: &[Id]) -> impl Future<Output = StoreResult<Vec<Item>>> + Send;
    /// Inserts or fully replaces the item document.
    fn save_item(&self, item: &Item) -> impl Future<Output = StoreResult<()>> + Send;
    /// Atomically increments the quantity and returns the updated item.
    fn increment_quantity(&self, id: &Id)
        -> impl Future<Output = StoreResult<Option<Item>>> + Send;
    fn set_quantity(&self, id: &Id, quantity: i32) -> impl Future<Output = StoreResult<()>> + Send;
    fn delete_item(&self, id: &Id) -> impl Future<Output = StoreResult<()>> + Send;
    /// Database liveness check used by `/health`.
    fn ping(&self) -> impl Future<Output = StoreResult<()>> + Send;
}
