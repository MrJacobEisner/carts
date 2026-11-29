//! Cart operations with the same observable behaviour as the Java controllers/resources.

use crate::model::{Cart, Id, Item, ItemRequest};
use crate::store::{Store, StoreError};

#[derive(Debug)]
pub enum ServiceError {
    /// Java: `IllegalArgumentException("Cannot find item in cart")`.
    ItemNotFound,
    /// Java: bean validation failure because `itemId` was null.
    InvalidItem,
    Store(StoreError),
}

impl From<StoreError> for ServiceError {
    fn from(e: StoreError) -> Self {
        ServiceError::Store(e)
    }
}

pub type Result<T> = std::result::Result<T, ServiceError>;

/// Like Java's `CartResource.value()`: reading a cart creates it when missing.
pub async fn cart<S: Store>(store: &S, customer_id: &str) -> Result<Cart> {
    if let Some(cart) = store.find_cart(customer_id).await? {
        return Ok(cart);
    }
    Ok(store.create_cart(customer_id).await?)
}

/// Resolves the cart's item references in cart order. References to missing item documents are skipped
/// (Spring rendered them as JSON `null`, which broke every client).
async fn resolve<S: Store>(store: &S, cart: &Cart) -> Result<Vec<Item>> {
    let found = store.find_items(&cart.items).await?;
    Ok(cart
        .items
        .iter()
        .filter_map(|id| found.iter().find(|item| &item.id == id).cloned())
        .collect())
}

pub async fn items<S: Store>(store: &S, customer_id: &str) -> Result<Vec<Item>> {
    let cart = cart(store, customer_id).await?;
    resolve(store, &cart).await
}

pub async fn item<S: Store>(store: &S, customer_id: &str, item_id: &str) -> Result<Item> {
    items(store, customer_id)
        .await?
        .into_iter()
        .find(|i| i.item_id == item_id)
        .ok_or(ServiceError::ItemNotFound)
}

/// Adds a new line, or increments the quantity of the existing line with the same `itemId`
/// (the request's quantity and price are then ignored, as in Java).
pub async fn add_item<S: Store>(
    store: &S,
    customer_id: &str,
    request: ItemRequest,
) -> Result<Item> {
    let item_id = request.item_id.ok_or(ServiceError::InvalidItem)?;
    let cart = cart(store, customer_id).await?;
    let existing = resolve(store, &cart)
        .await?
        .into_iter()
        .find(|i| i.item_id == item_id);
    match existing {
        Some(found) => store
            .increment_quantity(&found.id)
            .await?
            .ok_or(ServiceError::ItemNotFound),
        None => {
            let item = Item {
                id: request
                    .id
                    .as_deref()
                    .map(Id::parse)
                    .unwrap_or_else(Id::generate),
                item_id,
                quantity: request.quantity,
                unit_price: request.unit_price,
            };
            store.save_item(&item).await?;
            store
                .push_items(&cart.id, std::slice::from_ref(&item.id))
                .await?;
            Ok(item)
        }
    }
}

/// Sets the quantity of an existing line; other fields of the request are ignored, as in Java.
pub async fn update_item<S: Store>(
    store: &S,
    customer_id: &str,
    request: ItemRequest,
) -> Result<()> {
    let item_id = request.item_id.ok_or(ServiceError::ItemNotFound)?;
    let found = item(store, customer_id, &item_id).await?;
    store.set_quantity(&found.id, request.quantity).await?;
    Ok(())
}

pub async fn remove_item<S: Store>(store: &S, customer_id: &str, item_id: &str) -> Result<()> {
    let cart = cart(store, customer_id).await?;
    let mut items = resolve(store, &cart).await?;
    let pos = items
        .iter()
        .position(|i| i.item_id == item_id)
        .ok_or(ServiceError::ItemNotFound)?;
    let removed = items.remove(pos);
    let remaining: Vec<Id> = items.into_iter().map(|i| i.id).collect();
    store.set_items(&cart.id, &remaining).await?;
    store.delete_item(&removed.id).await?;
    Ok(())
}

pub async fn delete_cart<S: Store>(store: &S, customer_id: &str) -> Result<()> {
    Ok(store.delete_cart(customer_id).await?)
}

/// Appends the session cart's items to the customer's cart (no de-duplication) and deletes the session cart.
pub async fn merge<S: Store>(store: &S, customer_id: &str, session_id: &str) -> Result<()> {
    let session = cart(store, session_id).await?;
    let customer = cart(store, customer_id).await?;
    let ids: Vec<Id> = resolve(store, &session)
        .await?
        .into_iter()
        .map(|i| i.id)
        .collect();
    if !ids.is_empty() {
        store.push_items(&customer.id, &ids).await?;
    }
    store.delete_cart(session_id).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MemoryStore;

    fn request(item_id: &str, quantity: i32, unit_price: f32) -> ItemRequest {
        ItemRequest {
            id: None,
            item_id: Some(item_id.into()),
            quantity,
            unit_price,
        }
    }

    #[tokio::test]
    async fn new_item_then_increment() {
        let store = MemoryStore::new();
        let first = add_item(&store, "c", request("sock", 1, 2.5))
            .await
            .unwrap();
        let second = add_item(&store, "c", request("sock", 9, 7.0))
            .await
            .unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!((second.quantity, second.unit_price), (2, 2.5));
        assert_eq!(items(&store, "c").await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn missing_cart_is_created_on_read() {
        let store = MemoryStore::new();
        assert!(items(&store, "new").await.unwrap().is_empty());
        assert!(store.find_cart("new").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn dangling_references_are_skipped() {
        let store = MemoryStore::new();
        let kept = Item {
            id: Id::generate(),
            item_id: "a".into(),
            quantity: 1,
            unit_price: 1.0,
        };
        store.insert_item(kept.clone());
        store.insert_cart(Cart {
            id: Id::generate(),
            customer_id: "c".into(),
            items: vec![Id::generate(), kept.id.clone()],
        });
        assert_eq!(items(&store, "c").await.unwrap(), vec![kept]);
    }

    #[tokio::test]
    async fn merge_into_self_empties_cart_like_java() {
        let store = MemoryStore::new();
        add_item(&store, "c", request("a", 1, 1.0)).await.unwrap();
        merge(&store, "c", "c").await.unwrap();
        assert!(store.find_cart("c").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn null_item_id_is_rejected() {
        let store = MemoryStore::new();
        let req = ItemRequest {
            id: None,
            item_id: None,
            quantity: 1,
            unit_price: 0.0,
        };
        assert!(matches!(
            add_item(&store, "c", req).await,
            Err(ServiceError::InvalidItem)
        ));
    }
}
