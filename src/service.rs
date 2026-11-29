//! Cart behaviour, ported from the Java `CartResource`, `CartContentsResource`,
//! `ItemResource`, `FoundItem` and the two controllers.

use std::sync::Arc;

use crate::model::{CartRecord, Id, Item, ItemInput};
use crate::mongo::MongoError;
use crate::repo::Repository;

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    /// Java threw `IllegalArgumentException("Cannot find item in cart")`,
    /// which Spring rendered as a 500.
    #[error("Cannot find item in cart")]
    ItemNotFound,
    /// Java's bean validation rejected an item with a null `itemId` on save
    /// (`javax.validation.ConstraintViolationException`, a 500).
    #[error("Item Id must not be null")]
    InvalidItem,
    #[error(transparent)]
    Database(#[from] MongoError),
}

pub type ServiceResult<T> = Result<T, ServiceError>;

#[derive(Clone)]
pub struct CartService {
    repo: Arc<dyn Repository>,
}

impl CartService {
    pub fn new(repo: Arc<dyn Repository>) -> CartService {
        CartService { repo }
    }

    pub fn repository(&self) -> &Arc<dyn Repository> {
        &self.repo
    }

    /// The customer's cart, created (and persisted) if it does not exist.
    ///
    /// A concurrent `DELETE` for the same customer can remove the cart
    /// between our insert and the re-read (seen under load when several
    /// sessions share one customer), so the find-or-create is retried a few
    /// times before giving up.
    pub async fn cart(&self, customer_id: &str) -> ServiceResult<CartRecord> {
        const ATTEMPTS: usize = 3;
        for _ in 0..ATTEMPTS {
            if let Some(c) = self.repo.find_cart(customer_id).await? {
                return Ok(c);
            }
            self.repo.insert_cart(customer_id).await?;
            if let Some(c) = self.repo.find_cart(customer_id).await? {
                return Ok(c);
            }
        }
        Err(MongoError::Protocol("cart vanished after insert".into()).into())
    }

    /// Deletes the customer's cart (the referenced item documents are left
    /// in place, as in the Java service).
    pub async fn delete_cart(&self, customer_id: &str) -> ServiceResult<()> {
        let cart = self.cart(customer_id).await?;
        self.repo.delete_cart(&cart.id).await?;
        Ok(())
    }

    /// Appends every item of the session cart to the customer cart and
    /// deletes the session cart. As in Java, the customer cart is only
    /// looked up (and so created) when there is something to merge.
    pub async fn merge(&self, customer_id: &str, session_id: &str) -> ServiceResult<()> {
        let session = self.cart(session_id).await?;
        let session_items = self.repo.find_items(&session.items).await?;
        if !session_items.is_empty() {
            let customer = self.cart(customer_id).await?;
            for item in session_items.iter().flatten() {
                if let Some(id) = &item.id {
                    self.repo.push_item_ref(&customer.id, id).await?;
                }
            }
        }
        self.delete_cart(session_id).await
    }

    /// The resolved items of the cart; dangling references are `None`.
    pub async fn items(&self, customer_id: &str) -> ServiceResult<Vec<Option<Item>>> {
        let cart = self.cart(customer_id).await?;
        Ok(self.repo.find_items(&cart.items).await?)
    }

    /// First item in the cart with the given `itemId` (Java `FoundItem`).
    pub async fn find_item(
        &self,
        customer_id: &str,
        item_id: Option<&str>,
    ) -> ServiceResult<Option<Item>> {
        let Some(item_id) = item_id else {
            return Ok(None);
        };
        Ok(self
            .items(customer_id)
            .await?
            .into_iter()
            .flatten()
            .find(|i| i.item_id == item_id))
    }

    pub async fn get_item(&self, customer_id: &str, item_id: &str) -> ServiceResult<Item> {
        self.find_item(customer_id, Some(item_id))
            .await?
            .ok_or(ServiceError::ItemNotFound)
    }

    /// Adds an item. If an item with the same `itemId` is already in the
    /// cart its quantity is incremented by one (the posted quantity is
    /// ignored); otherwise the posted item is stored and referenced.
    pub async fn add_item(&self, customer_id: &str, input: ItemInput) -> ServiceResult<Item> {
        if let Some(found) = self
            .find_item(customer_id, input.item_id.as_deref())
            .await?
        {
            let updated = Item {
                quantity: found.quantity.wrapping_add(1),
                ..found
            };
            self.update_quantity(customer_id, &updated.item_id, updated.quantity)
                .await?;
            return Ok(updated);
        }
        let item_id = input.item_id.ok_or(ServiceError::InvalidItem)?;
        let id = match &input.id {
            Some(s) => Id::from_api(s),
            None => Id::new_object_id(),
        };
        let item = Item {
            id: Some(id.clone()),
            item_id,
            quantity: input.quantity,
            unit_price: input.unit_price,
        };
        self.repo.save_item(&id, &item).await?;
        let cart = self.cart(customer_id).await?;
        self.repo.push_item_ref(&cart.id, &id).await?;
        Ok(item)
    }

    /// Sets the quantity of the cart item with this `itemId`. Only the
    /// quantity changes; the stored unit price is kept (as in Java).
    pub async fn update_item(&self, customer_id: &str, input: ItemInput) -> ServiceResult<()> {
        let item_id = input.item_id.ok_or(ServiceError::ItemNotFound)?;
        self.update_quantity(customer_id, &item_id, input.quantity)
            .await
    }

    async fn update_quantity(
        &self,
        customer_id: &str,
        item_id: &str,
        quantity: i32,
    ) -> ServiceResult<()> {
        let found = self.get_item(customer_id, item_id).await?;
        let id = found.id.clone().ok_or(ServiceError::ItemNotFound)?;
        let updated = Item { quantity, ..found };
        self.repo.save_item(&id, &updated).await?;
        Ok(())
    }

    /// Removes the first item with this `itemId` from the cart and deletes
    /// its item document.
    pub async fn remove_item(&self, customer_id: &str, item_id: &str) -> ServiceResult<()> {
        let found = self.get_item(customer_id, item_id).await?;
        let id = found.id.ok_or(ServiceError::ItemNotFound)?;
        let cart = self.cart(customer_id).await?;
        self.repo.pull_item_ref(&cart.id, &id).await?;
        self.repo.delete_item(&id).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::MemoryRepository;

    fn service() -> (CartService, Arc<MemoryRepository>) {
        let repo = Arc::new(MemoryRepository::new());
        (CartService::new(repo.clone()), repo)
    }

    fn input(item_id: &str, quantity: i32, price: f32) -> ItemInput {
        ItemInput {
            id: None,
            item_id: Some(item_id.into()),
            quantity,
            unit_price: price,
        }
    }

    #[tokio::test]
    async fn get_creates_cart_once() {
        let (s, repo) = service();
        let a = s.cart("c1").await.unwrap();
        let b = s.cart("c1").await.unwrap();
        assert_eq!(a, b);
        assert_eq!(repo.cart_count(), 1);
        assert!(s.items("c1").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn add_new_then_increment() {
        let (s, repo) = service();
        let first = s.add_item("c1", input("a", 5, 1.5)).await.unwrap();
        assert_eq!(first.quantity, 5);
        assert!(first.id.is_some());
        let second = s.add_item("c1", input("a", 9, 7.0)).await.unwrap();
        assert_eq!(second.quantity, 6);
        assert_eq!(second.unit_price, 1.5);
        assert_eq!(second.id, first.id);
        let items = s.items("c1").await.unwrap();
        assert_eq!(items, vec![Some(second)]);
        assert_eq!(repo.item_count(), 1);
    }

    #[tokio::test]
    async fn add_with_explicit_id_and_null_item_id() {
        let (s, _) = service();
        let mut i = input("b", 1, 0.0);
        i.id = Some("abc".into());
        let item = s.add_item("c1", i).await.unwrap();
        assert_eq!(item.id.unwrap().to_string(), "abc");
        let mut bad = input("x", 1, 0.0);
        bad.item_id = None;
        assert!(matches!(
            s.add_item("c1", bad).await,
            Err(ServiceError::InvalidItem)
        ));
    }

    #[tokio::test]
    async fn get_update_remove() {
        let (s, repo) = service();
        s.add_item("c1", input("a", 1, 2.0)).await.unwrap();
        s.add_item("c1", input("b", 1, 3.0)).await.unwrap();
        assert!(matches!(
            s.get_item("c1", "zz").await,
            Err(ServiceError::ItemNotFound)
        ));

        s.update_item("c1", input("b", 10, 99.0)).await.unwrap();
        let b = s.get_item("c1", "b").await.unwrap();
        assert_eq!((b.quantity, b.unit_price), (10, 3.0));
        assert!(matches!(
            s.update_item("c1", input("zz", 1, 0.0)).await,
            Err(ServiceError::ItemNotFound)
        ));

        s.remove_item("c1", "a").await.unwrap();
        let ids: Vec<_> = s
            .items("c1")
            .await
            .unwrap()
            .into_iter()
            .flatten()
            .map(|i| i.item_id)
            .collect();
        assert_eq!(ids, ["b"]);
        assert_eq!(repo.item_count(), 1);
        assert!(matches!(
            s.remove_item("c1", "a").await,
            Err(ServiceError::ItemNotFound)
        ));
    }

    #[tokio::test]
    async fn delete_cart_keeps_items_and_tolerates_missing() {
        let (s, repo) = service();
        s.add_item("c1", input("a", 1, 2.0)).await.unwrap();
        s.delete_cart("c1").await.unwrap();
        assert_eq!(repo.cart_count(), 0);
        assert_eq!(repo.item_count(), 1);
        s.delete_cart("never").await.unwrap();
        assert_eq!(repo.cart_count(), 0);
    }

    #[tokio::test]
    async fn merge_appends_and_deletes_session_cart() {
        let (s, repo) = service();
        s.add_item("cust", input("a", 7, 1.0)).await.unwrap();
        s.add_item("sess", input("a", 1, 2.0)).await.unwrap();
        s.add_item("sess", input("s", 1, 2.0)).await.unwrap();
        s.merge("cust", "sess").await.unwrap();
        let ids: Vec<_> = s
            .items("cust")
            .await
            .unwrap()
            .into_iter()
            .flatten()
            .map(|i| (i.item_id, i.quantity))
            .collect();
        assert_eq!(
            ids,
            [
                ("a".to_string(), 7),
                ("a".to_string(), 1),
                ("s".to_string(), 1)
            ]
        );
        // only the customer cart remains
        assert_eq!(repo.cart_count(), 1);
        assert!(repo.find_cart("sess").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn merging_an_empty_session_cart_creates_nothing() {
        let (s, repo) = service();
        s.merge("cust", "sess").await.unwrap();
        assert_eq!(repo.cart_count(), 0);
    }

    #[tokio::test]
    async fn dangling_references_are_none() {
        let (s, repo) = service();
        let item = s.add_item("c1", input("a", 1, 2.0)).await.unwrap();
        repo.delete_item(item.id.as_ref().unwrap()).await.unwrap();
        assert_eq!(s.items("c1").await.unwrap(), vec![None]);
        assert!(matches!(
            s.get_item("c1", "a").await,
            Err(ServiceError::ItemNotFound)
        ));
    }

    #[tokio::test]
    async fn database_errors_propagate() {
        let (s, repo) = service();
        repo.set_down(true);
        assert!(matches!(s.cart("c1").await, Err(ServiceError::Database(_))));
    }
}
