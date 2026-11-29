//! MongoDB backend using the same layout Spring Data MongoDB produced for the Java service:
//!
//! ```text
//! cart: { _id: ObjectId, _class: "works.weave.socks.cart.entities.Cart", customerId: String,
//!         items: [ { $ref: "item", $id: ObjectId }, ... ] }
//! item: { _id: ObjectId, _class: "works.weave.socks.cart.entities.Item", itemId: String,
//!         quantity: Int32, unitPrice: Double }
//! ```

use super::{Store, StoreError, StoreResult};
use crate::model::{Cart, Id, Item};
use crate::wire::{as_f64, as_i64, Client, Error};
use bson::{doc, Bson, Document};

pub const CART_COLLECTION: &str = "cart";
pub const ITEM_COLLECTION: &str = "item";
pub const CART_CLASS: &str = "works.weave.socks.cart.entities.Cart";
pub const ITEM_CLASS: &str = "works.weave.socks.cart.entities.Item";

pub struct MongoStore {
    client: Client,
}

impl MongoStore {
    pub fn new(client: Client) -> Self {
        MongoStore { client }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }
}

impl From<Error> for StoreError {
    fn from(e: Error) -> Self {
        StoreError(e.to_string())
    }
}

fn db_refs(ids: &[Id]) -> Vec<Bson> {
    ids.iter()
        .map(|id| Bson::Document(doc! { "$ref": ITEM_COLLECTION, "$id": id.to_bson() }))
        .collect()
}

fn cart_from_doc(d: &Document) -> Option<Cart> {
    let id = Id::from_bson(d.get("_id")?)?;
    let customer_id = d.get_str("customerId").unwrap_or_default().to_owned();
    let items = d
        .get_array("items")
        .map(|refs| {
            refs.iter()
                .filter_map(|r| match r {
                    Bson::Document(r) => r.get("$id").and_then(Id::from_bson),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Cart {
        id,
        customer_id,
        items,
    })
}

fn item_from_doc(d: &Document) -> Option<Item> {
    Some(Item {
        id: Id::from_bson(d.get("_id")?)?,
        item_id: d.get_str("itemId").unwrap_or_default().to_owned(),
        quantity: d.get("quantity").and_then(as_i64).unwrap_or(0) as i32,
        unit_price: d.get("unitPrice").and_then(as_f64).unwrap_or(0.0) as f32,
    })
}

impl Store for MongoStore {
    async fn find_cart(&self, customer_id: &str) -> StoreResult<Option<Cart>> {
        let docs = self
            .client
            .find(CART_COLLECTION, doc! { "customerId": customer_id }, Some(1))
            .await?;
        Ok(docs.first().and_then(cart_from_doc))
    }

    async fn create_cart(&self, customer_id: &str) -> StoreResult<Cart> {
        self.client
            .update_one(
                CART_COLLECTION,
                doc! { "customerId": customer_id },
                doc! { "$setOnInsert": { "_class": CART_CLASS, "items": [] } },
                true,
            )
            .await?;
        self.find_cart(customer_id)
            .await?
            .ok_or_else(|| StoreError(format!("cart for {customer_id} not found after upsert")))
    }

    async fn delete_cart(&self, customer_id: &str) -> StoreResult<()> {
        self.client
            .delete_one(CART_COLLECTION, doc! { "customerId": customer_id })
            .await?;
        Ok(())
    }

    async fn push_items(&self, cart_id: &Id, item_ids: &[Id]) -> StoreResult<()> {
        self.client
            .update_one(
                CART_COLLECTION,
                doc! { "_id": cart_id.to_bson() },
                doc! { "$push": { "items": { "$each": db_refs(item_ids) } } },
                false,
            )
            .await?;
        Ok(())
    }

    async fn set_items(&self, cart_id: &Id, item_ids: &[Id]) -> StoreResult<()> {
        self.client
            .update_one(
                CART_COLLECTION,
                doc! { "_id": cart_id.to_bson() },
                doc! { "$set": { "items": db_refs(item_ids) } },
                false,
            )
            .await?;
        Ok(())
    }

    async fn find_items(&self, ids: &[Id]) -> StoreResult<Vec<Item>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<Bson> = ids.iter().map(Id::to_bson).collect();
        let docs = self
            .client
            .find(ITEM_COLLECTION, doc! { "_id": { "$in": ids } }, None)
            .await?;
        Ok(docs.iter().filter_map(item_from_doc).collect())
    }

    async fn save_item(&self, item: &Item) -> StoreResult<()> {
        let replacement = doc! {
            "_class": ITEM_CLASS,
            "itemId": &item.item_id,
            "quantity": item.quantity,
            "unitPrice": f64::from(item.unit_price),
        };
        self.client
            .update_one(
                ITEM_COLLECTION,
                doc! { "_id": item.id.to_bson() },
                replacement,
                true,
            )
            .await?;
        Ok(())
    }

    async fn increment_quantity(&self, id: &Id) -> StoreResult<Option<Item>> {
        let updated = self
            .client
            .find_and_update(
                ITEM_COLLECTION,
                doc! { "_id": id.to_bson() },
                doc! { "$inc": { "quantity": 1 } },
            )
            .await?;
        Ok(updated.as_ref().and_then(item_from_doc))
    }

    async fn set_quantity(&self, id: &Id, quantity: i32) -> StoreResult<()> {
        self.client
            .update_one(
                ITEM_COLLECTION,
                doc! { "_id": id.to_bson() },
                doc! { "$set": { "quantity": quantity } },
                false,
            )
            .await?;
        Ok(())
    }

    async fn delete_item(&self, id: &Id) -> StoreResult<()> {
        self.client
            .delete_one(ITEM_COLLECTION, doc! { "_id": id.to_bson() })
            .await?;
        Ok(())
    }

    async fn ping(&self) -> StoreResult<()> {
        self.client.command(doc! { "buildInfo": 1 }).await?;
        Ok(())
    }
}
