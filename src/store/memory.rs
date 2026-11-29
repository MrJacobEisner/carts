use super::{Store, StoreResult};
use crate::model::{Cart, Id, Item};
use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
struct Inner {
    carts: Vec<Cart>,
    items: Vec<Item>,
}

/// In-process store with the same semantics as `MongoStore`.
#[derive(Default)]
pub struct MemoryStore {
    inner: Mutex<Inner>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().expect("memory store lock")
    }

    pub fn insert_cart(&self, cart: Cart) {
        self.lock().carts.push(cart);
    }

    pub fn insert_item(&self, item: Item) {
        self.lock().items.push(item);
    }
}

impl Store for MemoryStore {
    async fn find_cart(&self, customer_id: &str) -> StoreResult<Option<Cart>> {
        Ok(self
            .lock()
            .carts
            .iter()
            .find(|c| c.customer_id == customer_id)
            .cloned())
    }

    async fn create_cart(&self, customer_id: &str) -> StoreResult<Cart> {
        let mut inner = self.lock();
        if let Some(cart) = inner.carts.iter().find(|c| c.customer_id == customer_id) {
            return Ok(cart.clone());
        }
        let cart = Cart {
            id: Id::generate(),
            customer_id: customer_id.to_owned(),
            items: Vec::new(),
        };
        inner.carts.push(cart.clone());
        Ok(cart)
    }

    async fn delete_cart(&self, customer_id: &str) -> StoreResult<()> {
        let mut inner = self.lock();
        if let Some(pos) = inner
            .carts
            .iter()
            .position(|c| c.customer_id == customer_id)
        {
            inner.carts.remove(pos);
        }
        Ok(())
    }

    async fn push_items(&self, cart_id: &Id, item_ids: &[Id]) -> StoreResult<()> {
        if let Some(cart) = self.lock().carts.iter_mut().find(|c| &c.id == cart_id) {
            cart.items.extend_from_slice(item_ids);
        }
        Ok(())
    }

    async fn set_items(&self, cart_id: &Id, item_ids: &[Id]) -> StoreResult<()> {
        if let Some(cart) = self.lock().carts.iter_mut().find(|c| &c.id == cart_id) {
            cart.items = item_ids.to_vec();
        }
        Ok(())
    }

    async fn find_items(&self, ids: &[Id]) -> StoreResult<Vec<Item>> {
        Ok(self
            .lock()
            .items
            .iter()
            .filter(|i| ids.contains(&i.id))
            .cloned()
            .collect())
    }

    async fn save_item(&self, item: &Item) -> StoreResult<()> {
        let mut inner = self.lock();
        match inner.items.iter_mut().find(|i| i.id == item.id) {
            Some(existing) => *existing = item.clone(),
            None => inner.items.push(item.clone()),
        }
        Ok(())
    }

    async fn increment_quantity(&self, id: &Id) -> StoreResult<Option<Item>> {
        Ok(self
            .lock()
            .items
            .iter_mut()
            .find(|i| &i.id == id)
            .map(|item| {
                item.quantity += 1;
                item.clone()
            }))
    }

    async fn set_quantity(&self, id: &Id, quantity: i32) -> StoreResult<()> {
        if let Some(item) = self.lock().items.iter_mut().find(|i| &i.id == id) {
            item.quantity = quantity;
        }
        Ok(())
    }

    async fn delete_item(&self, id: &Id) -> StoreResult<()> {
        self.lock().items.retain(|i| &i.id != id);
        Ok(())
    }

    async fn ping(&self) -> StoreResult<()> {
        Ok(())
    }
}
