//! Persistence: a small repository trait with a MongoDB implementation and
//! an in-memory one used by unit tests.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use bson::{Bson, doc};

use crate::model::{CART_COLLECTION, CartRecord, ITEM_COLLECTION, Id, Item, item_ref};
use crate::mongo::{Client, MongoError};

pub type RepoResult<T> = Result<T, MongoError>;

#[async_trait]
pub trait Repository: Send + Sync + 'static {
    /// First cart (in natural order) owned by `customer_id`.
    async fn find_cart(&self, customer_id: &str) -> RepoResult<Option<CartRecord>>;
    /// Inserts a new, empty cart for `customer_id`.
    async fn insert_cart(&self, customer_id: &str) -> RepoResult<()>;
    async fn delete_cart(&self, cart_id: &Id) -> RepoResult<()>;
    /// Appends a reference to item document `item_id` to the cart.
    async fn push_item_ref(&self, cart_id: &Id, item_id: &Id) -> RepoResult<()>;
    /// Removes references to item document `item_id` from the cart.
    async fn pull_item_ref(&self, cart_id: &Id, item_id: &Id) -> RepoResult<()>;
    /// Resolves item documents by id, preserving order and duplicates.
    /// Dangling references resolve to `None` (Spring Data rendered `null`).
    async fn find_items(&self, ids: &[Id]) -> RepoResult<Vec<Option<Item>>>;
    /// Inserts or replaces the item document with id `id`.
    async fn save_item(&self, id: &Id, item: &Item) -> RepoResult<()>;
    async fn delete_item(&self, id: &Id) -> RepoResult<()>;
    /// Checks the database is reachable (Java ran `{buildInfo: 1}`).
    async fn ping(&self) -> RepoResult<()>;
}

pub struct MongoRepository {
    client: Client,
}

impl MongoRepository {
    pub fn new(client: Client) -> MongoRepository {
        MongoRepository { client }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }
}

#[async_trait]
impl Repository for MongoRepository {
    async fn find_cart(&self, customer_id: &str) -> RepoResult<Option<CartRecord>> {
        Ok(self
            .client
            .find_one(CART_COLLECTION, doc! { "customerId": customer_id })
            .await?
            .map(|d| CartRecord::from_document(&d)))
    }

    async fn insert_cart(&self, customer_id: &str) -> RepoResult<()> {
        let id = Id::new_object_id();
        self.client
            .insert_one(CART_COLLECTION, CartRecord::new_document(&id, customer_id))
            .await
    }

    async fn delete_cart(&self, cart_id: &Id) -> RepoResult<()> {
        self.client
            .delete_one(CART_COLLECTION, doc! { "_id": cart_id.bson() })
            .await
            .map(|_| ())
    }

    async fn push_item_ref(&self, cart_id: &Id, item_id: &Id) -> RepoResult<()> {
        self.client
            .update_one(
                CART_COLLECTION,
                doc! { "_id": cart_id.bson() },
                doc! { "$push": { "items": item_ref(item_id) } },
                false,
            )
            .await
            .map(|_| ())
    }

    async fn pull_item_ref(&self, cart_id: &Id, item_id: &Id) -> RepoResult<()> {
        self.client
            .update_one(
                CART_COLLECTION,
                doc! { "_id": cart_id.bson() },
                doc! { "$pull": { "items": item_ref(item_id) } },
                false,
            )
            .await
            .map(|_| ())
    }

    async fn find_items(&self, ids: &[Id]) -> RepoResult<Vec<Option<Item>>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let wanted: Vec<Bson> = ids.iter().map(Id::bson).collect();
        let docs = self
            .client
            .find(ITEM_COLLECTION, doc! { "_id": { "$in": wanted } }, None)
            .await?;
        let found: Vec<Item> = docs.iter().map(Item::from_document).collect();
        Ok(ids
            .iter()
            .map(|id| found.iter().find(|i| i.id.as_ref() == Some(id)).cloned())
            .collect())
    }

    async fn save_item(&self, id: &Id, item: &Item) -> RepoResult<()> {
        self.client
            .update_one(
                ITEM_COLLECTION,
                doc! { "_id": id.bson() },
                item.to_document(id),
                true,
            )
            .await
            .map(|_| ())
    }

    async fn delete_item(&self, id: &Id) -> RepoResult<()> {
        self.client
            .delete_one(ITEM_COLLECTION, doc! { "_id": id.bson() })
            .await
            .map(|_| ())
    }

    async fn ping(&self) -> RepoResult<()> {
        self.client
            .run_command(doc! { "buildInfo": 1 })
            .await
            .map(|_| ())
    }
}

/// In-memory repository with the same semantics, for tests.
#[derive(Default)]
pub struct MemoryRepository {
    state: Mutex<MemoryState>,
}

#[derive(Default)]
struct MemoryState {
    carts: Vec<CartRecord>,
    items: HashMap<String, Item>,
    down: bool,
}

impl MemoryRepository {
    pub fn new() -> MemoryRepository {
        MemoryRepository::default()
    }

    /// Simulates the database being unreachable.
    pub fn set_down(&self, down: bool) {
        self.state.lock().unwrap().down = down;
    }

    pub fn cart_count(&self) -> usize {
        self.state.lock().unwrap().carts.len()
    }

    pub fn item_count(&self) -> usize {
        self.state.lock().unwrap().items.len()
    }

    fn with<T>(&self, f: impl FnOnce(&mut MemoryState) -> T) -> RepoResult<T> {
        let mut s = self.state.lock().unwrap();
        if s.down {
            return Err(MongoError::Io {
                addr: "memory".into(),
                source: std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "down"),
            });
        }
        Ok(f(&mut s))
    }
}

fn key(id: &Id) -> String {
    format!("{:?}", id.0)
}

#[async_trait]
impl Repository for MemoryRepository {
    async fn find_cart(&self, customer_id: &str) -> RepoResult<Option<CartRecord>> {
        self.with(|s| {
            s.carts
                .iter()
                .find(|c| c.customer_id == customer_id)
                .cloned()
        })
    }

    async fn insert_cart(&self, customer_id: &str) -> RepoResult<()> {
        self.with(|s| {
            s.carts.push(CartRecord {
                id: Id::new_object_id(),
                customer_id: customer_id.to_string(),
                items: Vec::new(),
            })
        })
    }

    async fn delete_cart(&self, cart_id: &Id) -> RepoResult<()> {
        self.with(|s| {
            if let Some(pos) = s.carts.iter().position(|c| &c.id == cart_id) {
                s.carts.remove(pos);
            }
        })
    }

    async fn push_item_ref(&self, cart_id: &Id, item_id: &Id) -> RepoResult<()> {
        self.with(|s| {
            if let Some(c) = s.carts.iter_mut().find(|c| &c.id == cart_id) {
                c.items.push(item_id.clone());
            }
        })
    }

    async fn pull_item_ref(&self, cart_id: &Id, item_id: &Id) -> RepoResult<()> {
        self.with(|s| {
            if let Some(c) = s.carts.iter_mut().find(|c| &c.id == cart_id) {
                c.items.retain(|i| i != item_id);
            }
        })
    }

    async fn find_items(&self, ids: &[Id]) -> RepoResult<Vec<Option<Item>>> {
        self.with(|s| {
            ids.iter()
                .map(|id| s.items.get(&key(id)).cloned())
                .collect()
        })
    }

    async fn save_item(&self, id: &Id, item: &Item) -> RepoResult<()> {
        self.with(|s| {
            let mut stored = item.clone();
            stored.id = Some(id.clone());
            s.items.insert(key(id), stored);
        })
    }

    async fn delete_item(&self, id: &Id) -> RepoResult<()> {
        self.with(|s| {
            s.items.remove(&key(id));
        })
    }

    async fn ping(&self) -> RepoResult<()> {
        self.with(|_| ())
    }
}
