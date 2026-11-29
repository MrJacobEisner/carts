//! Cart business logic, mirroring the Java `CartsController`/`ItemsController` semantics.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use tokio::sync::{Mutex, MutexGuard};

use crate::model::{Cart, Item};
use crate::store::Store;

#[derive(Debug)]
pub enum CartError {
    /// `IllegalArgumentException("Cannot find item in cart")` in the Java service.
    ItemNotFound,
    /// Bean validation failure on save (`itemId` was `null`).
    Validation,
    Store(anyhow::Error),
}

impl From<anyhow::Error> for CartError {
    fn from(e: anyhow::Error) -> Self {
        CartError::Store(e)
    }
}

pub type CartResult<T> = Result<T, CartError>;

const LOCK_STRIPES: usize = 64;

pub struct CartService {
    store: Arc<dyn Store>,
    // Serialises read-modify-write cycles per customer inside this process, so concurrent
    // "add to cart" requests for the same customer do not lose updates.
    locks: Vec<Mutex<()>>,
}

impl CartService {
    pub fn new(store: Arc<dyn Store>) -> Self {
        Self {
            store,
            locks: (0..LOCK_STRIPES).map(|_| Mutex::new(())).collect(),
        }
    }

    pub fn store(&self) -> &Arc<dyn Store> {
        &self.store
    }

    fn stripe(&self, customer_id: &str) -> usize {
        let mut h = DefaultHasher::new();
        customer_id.hash(&mut h);
        (h.finish() as usize) % LOCK_STRIPES
    }

    async fn lock(&self, customer_id: &str) -> MutexGuard<'_, ()> {
        self.locks[self.stripe(customer_id)].lock().await
    }

    /// Returns the customer's cart, creating an empty one if none exists.
    pub async fn get_cart(&self, customer_id: &str) -> CartResult<Cart> {
        if let Some(cart) = self.find_cart(customer_id).await? {
            return Ok(cart);
        }
        let _guard = self.lock(customer_id).await;
        self.get_cart_locked(customer_id).await
    }

    async fn find_cart(&self, customer_id: &str) -> CartResult<Option<Cart>> {
        let carts = self.store.find_carts_by_customer_id(customer_id).await?;
        Ok(carts.into_iter().next())
    }

    /// Like [`Self::get_cart`]; the caller must hold the customer's lock, so a cart is never
    /// created twice for the same customer.
    async fn get_cart_locked(&self, customer_id: &str) -> CartResult<Cart> {
        match self.find_cart(customer_id).await? {
            Some(cart) => Ok(cart),
            None => Ok(self.store.save_cart(Cart::new(customer_id)).await?),
        }
    }

    pub async fn get_items(&self, customer_id: &str) -> CartResult<Vec<Item>> {
        Ok(self.get_cart(customer_id).await?.items)
    }

    pub async fn get_item(&self, customer_id: &str, item_id: &str) -> CartResult<Item> {
        let cart = self.get_cart(customer_id).await?;
        find_in(&cart, &Item::new(item_id, 1, 0.0))
    }

    /// Adds an item; if the cart already contains the same `itemId` its quantity is incremented.
    pub async fn add_item(&self, customer_id: &str, item: Item) -> CartResult<Item> {
        let _guard = self.lock(customer_id).await;
        let mut cart = self.get_cart_locked(customer_id).await?;
        if let Some(found) = cart.find(&item).cloned() {
            let updated = found.with_quantity(found.quantity + 1);
            self.store.save_item(updated.clone()).await?;
            return Ok(updated);
        }
        if item.item_id.is_none() {
            return Err(CartError::Validation);
        }
        let saved = self.store.save_item(item).await?;
        cart.items.push(saved.clone());
        self.store.save_cart(cart).await?;
        Ok(saved)
    }

    /// Sets the quantity of an item already in the cart (other fields are kept).
    pub async fn update_item(&self, customer_id: &str, item: Item) -> CartResult<()> {
        let _guard = self.lock(customer_id).await;
        let cart = self.get_cart_locked(customer_id).await?;
        let found = find_in(&cart, &item)?;
        self.store
            .save_item(found.with_quantity(item.quantity))
            .await?;
        Ok(())
    }

    pub async fn remove_item(&self, customer_id: &str, item_id: &str) -> CartResult<()> {
        let _guard = self.lock(customer_id).await;
        let mut cart = self.get_cart_locked(customer_id).await?;
        let found = cart
            .find(&Item::new(item_id, 1, 0.0))
            .cloned()
            .ok_or(CartError::ItemNotFound)?;
        cart.remove(&found);
        self.store.save_cart(cart).await?;
        self.store.delete_item(&found).await?;
        Ok(())
    }

    pub async fn delete_cart(&self, customer_id: &str) -> CartResult<()> {
        let _guard = self.lock(customer_id).await;
        self.delete_cart_unlocked(customer_id).await
    }

    async fn delete_cart_unlocked(&self, customer_id: &str) -> CartResult<()> {
        let carts = self.store.find_carts_by_customer_id(customer_id).await?;
        if let Some(cart) = carts.first() {
            self.store.delete_cart(cart).await?;
        }
        Ok(())
    }

    /// Appends the session cart's items to the customer's cart and deletes the session cart.
    pub async fn merge(&self, customer_id: &str, session_id: &str) -> CartResult<()> {
        let (a, b) = (self.stripe(customer_id), self.stripe(session_id));
        let _first = self.locks[a.min(b)].lock().await;
        let _second = if a != b {
            Some(self.locks[a.max(b)].lock().await)
        } else {
            None
        };
        let session_cart = self.get_cart_locked(session_id).await?;
        if !session_cart.items.is_empty() {
            let mut cart = self.get_cart_locked(customer_id).await?;
            cart.items.extend(session_cart.items.iter().cloned());
            self.store.save_cart(cart).await?;
        }
        self.delete_cart_unlocked(session_id).await
    }
}

fn find_in(cart: &Cart, probe: &Item) -> CartResult<Item> {
    cart.find(probe).cloned().ok_or(CartError::ItemNotFound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MemoryStore;

    fn service() -> (Arc<MemoryStore>, CartService) {
        let store = Arc::new(MemoryStore::new());
        (store.clone(), CartService::new(store))
    }

    #[tokio::test]
    async fn get_cart_creates_once() {
        let (store, svc) = service();
        let cart = svc.get_cart("c1").await.unwrap();
        assert_eq!(cart.customer_id, "c1");
        assert!(cart.id.is_some());
        svc.get_cart("c1").await.unwrap();
        assert_eq!(store.cart_count(), 1);
    }

    #[tokio::test]
    async fn add_new_then_increment() {
        let (store, svc) = service();
        let first = svc.add_item("c", Item::new("a", 1, 9.5)).await.unwrap();
        assert!(first.id.is_some());
        assert_eq!(first.quantity, 1);
        let second = svc.add_item("c", Item::new("a", 1, 100.0)).await.unwrap();
        assert_eq!(second.id, first.id);
        assert_eq!(second.quantity, 2);
        assert_eq!(second.unit_price, 9.5, "existing price is kept");
        let items = svc.get_items("c").await.unwrap();
        assert_eq!(items, vec![second]);
        assert_eq!(store.item_count(), 1);
    }

    #[tokio::test]
    async fn add_keeps_supplied_quantity_for_new_items() {
        let (_, svc) = service();
        let item = svc.add_item("c", Item::new("b", 3, 1.25)).await.unwrap();
        assert_eq!(item.quantity, 3);
    }

    #[tokio::test]
    async fn add_rejects_null_item_id() {
        let (store, svc) = service();
        let item = Item {
            item_id: None,
            ..Item::default()
        };
        assert!(matches!(
            svc.add_item("c", item).await,
            Err(CartError::Validation)
        ));
        assert_eq!(store.item_count(), 0);
    }

    #[tokio::test]
    async fn get_item_and_missing_item() {
        let (_, svc) = service();
        svc.add_item("c", Item::new("a", 1, 1.0)).await.unwrap();
        assert_eq!(
            svc.get_item("c", "a").await.unwrap().item_id.as_deref(),
            Some("a")
        );
        assert!(matches!(
            svc.get_item("c", "zzz").await,
            Err(CartError::ItemNotFound)
        ));
    }

    #[tokio::test]
    async fn update_sets_quantity_only() {
        let (_, svc) = service();
        svc.add_item("c", Item::new("a", 1, 9.5)).await.unwrap();
        svc.update_item("c", Item::new("a", 7, 0.0)).await.unwrap();
        let item = svc.get_item("c", "a").await.unwrap();
        assert_eq!((item.quantity, item.unit_price), (7, 9.5));
        assert!(matches!(
            svc.update_item("c", Item::new("nope", 7, 0.0)).await,
            Err(CartError::ItemNotFound)
        ));
    }

    #[tokio::test]
    async fn remove_item_deletes_from_cart_and_store() {
        let (store, svc) = service();
        svc.add_item("c", Item::new("a", 1, 1.0)).await.unwrap();
        svc.add_item("c", Item::new("b", 1, 1.0)).await.unwrap();
        svc.remove_item("c", "b").await.unwrap();
        let ids: Vec<_> = svc
            .get_items("c")
            .await
            .unwrap()
            .into_iter()
            .map(|i| i.item_id)
            .collect();
        assert_eq!(ids, vec![Some("a".to_string())]);
        assert_eq!(store.item_count(), 1);
        assert!(matches!(
            svc.remove_item("c", "b").await,
            Err(CartError::ItemNotFound)
        ));
    }

    #[tokio::test]
    async fn delete_cart_is_idempotent() {
        let (store, svc) = service();
        svc.add_item("c", Item::new("a", 1, 1.0)).await.unwrap();
        svc.delete_cart("c").await.unwrap();
        assert_eq!(store.cart_count(), 0);
        svc.delete_cart("never").await.unwrap();
        assert!(svc.get_items("c").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn merge_appends_session_items_and_drops_session_cart() {
        let (store, svc) = service();
        svc.add_item("cust", Item::new("a", 7, 9.5)).await.unwrap();
        svc.add_item("sess", Item::new("c", 1, 2.0)).await.unwrap();
        svc.add_item("sess", Item::new("a", 1, 9.5)).await.unwrap();
        svc.merge("cust", "sess").await.unwrap();
        let items = svc.get_items("cust").await.unwrap();
        let summary: Vec<_> = items
            .iter()
            .map(|i| (i.item_id.clone().unwrap(), i.quantity))
            .collect();
        // Same as the Java service: items are appended, not de-duplicated.
        assert_eq!(
            summary,
            vec![("a".into(), 7), ("c".into(), 1), ("a".into(), 1)]
        );
        assert!(
            store
                .find_carts_by_customer_id("sess")
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn concurrent_adds_do_not_lose_updates() {
        let (_, svc) = service();
        let svc = Arc::new(svc);
        let tasks: Vec<_> = (0..20)
            .map(|_| {
                let svc = svc.clone();
                tokio::spawn(
                    async move { svc.add_item("c", Item::new("a", 1, 1.0)).await.unwrap() },
                )
            })
            .collect();
        for t in tasks {
            t.await.unwrap();
        }
        assert_eq!(svc.get_item("c", "a").await.unwrap().quantity, 20);
    }

    #[tokio::test]
    async fn concurrent_first_view_and_add_share_one_cart() {
        let (store, svc) = service();
        let svc = Arc::new(svc);
        let mut tasks = Vec::new();
        for i in 0..20 {
            let svc = svc.clone();
            tasks.push(tokio::spawn(async move {
                if i % 2 == 0 {
                    svc.get_cart("new").await.map(|_| ())
                } else {
                    svc.add_item("new", Item::new("a", 1, 1.0))
                        .await
                        .map(|_| ())
                }
            }));
        }
        for t in tasks {
            assert!(t.await.unwrap().is_ok());
        }
        assert_eq!(store.cart_count(), 1);
        assert_eq!(svc.get_item("new", "a").await.unwrap().quantity, 10);
    }

    #[tokio::test]
    async fn store_errors_propagate() {
        let (store, svc) = service();
        store.fail.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(matches!(svc.get_cart("c").await, Err(CartError::Store(_))));
    }
}
