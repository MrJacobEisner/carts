use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use futures_util::TryStreamExt;
use mongodb::{
    Collection, Database, IndexModel,
    bson::{Bson, doc, oid::ObjectId},
    options::{FindOneAndUpdateOptions, ReturnDocument, UpdateOptions},
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, MutexGuard};

const CART_CLASS: &str = "works.weave.socks.cart.entities.Cart";
const ITEM_CLASS: &str = "works.weave.socks.cart.entities.Item";
const LOCK_COUNT: usize = 64;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemInput {
    pub id: Option<String>,
    #[serde(default)]
    pub item_id: String,
    #[serde(default = "default_quantity")]
    pub quantity: i32,
    #[serde(default)]
    pub unit_price: f32,
}

fn default_quantity() -> i32 {
    1
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    #[serde(rename = "_id")]
    pub id: Bson,
    pub item_id: String,
    pub quantity: i32,
    pub unit_price: f32,
}

impl From<Item> for ItemInput {
    fn from(item: Item) -> Self {
        Self {
            id: Some(match item.id {
                Bson::ObjectId(id) => id.to_hex(),
                Bson::String(id) => id,
                id => id.to_string(),
            }),
            item_id: item.item_id,
            quantity: item.quantity,
            unit_price: item.unit_price,
        }
    }
}

pub fn bson_id(value: &str) -> Bson {
    ObjectId::parse_str(value)
        .map(Bson::ObjectId)
        .unwrap_or_else(|_| Bson::String(value.to_owned()))
}

#[derive(Clone, Deserialize, Serialize)]
struct ItemRef {
    #[serde(rename = "$ref")]
    collection: String,
    #[serde(rename = "$id")]
    id: Bson,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cart {
    #[serde(rename = "_id")]
    id: Bson,
    pub customer_id: String,
    #[serde(default)]
    items: Vec<ItemRef>,
}

pub struct Store {
    pub database: Database,
    carts: Collection<Cart>,
    pub items: Collection<Item>,
    locks: [Mutex<()>; LOCK_COUNT],
}

impl Store {
    pub fn new(database: Database) -> Self {
        Self {
            carts: database.collection("cart"),
            items: database.collection("item"),
            database,
            locks: std::array::from_fn(|_| Mutex::new(())),
        }
    }

    pub async fn index(&self) -> mongodb::error::Result<()> {
        self.carts
            .create_index(
                IndexModel::builder().keys(doc! { "customerId": 1 }).build(),
                None,
            )
            .await?;
        Ok(())
    }

    // Standalone MongoDB cannot transact across the cart and item collections.
    // Serialize mutations for each cart within the service instance.
    pub async fn lock(&self, customer_id: &str) -> MutexGuard<'_, ()> {
        self.locks[Self::lock_index(customer_id)].lock().await
    }

    pub async fn lock_pair(
        &self,
        customer_id: &str,
        session_id: &str,
    ) -> (MutexGuard<'_, ()>, Option<MutexGuard<'_, ()>>) {
        let first = Self::lock_index(customer_id);
        let second = Self::lock_index(session_id);
        let lower = self.locks[first.min(second)].lock().await;
        let upper = if first == second {
            None
        } else {
            Some(self.locks[first.max(second)].lock().await)
        };
        (lower, upper)
    }

    fn lock_index(customer_id: &str) -> usize {
        let mut hash = DefaultHasher::new();
        customer_id.hash(&mut hash);
        hash.finish() as usize % LOCK_COUNT
    }

    pub async fn cart(&self, customer_id: &str) -> mongodb::error::Result<Cart> {
        if let Some(cart) = self
            .carts
            .find_one(doc! { "customerId": customer_id }, None)
            .await?
        {
            return Ok(cart);
        }
        let options = FindOneAndUpdateOptions::builder()
            .upsert(true)
            .return_document(ReturnDocument::After)
            .build();
        self.carts
            .find_one_and_update(
                doc! { "customerId": customer_id },
                doc! { "$setOnInsert": { "_id": ObjectId::new(), "_class": CART_CLASS, "items": [] } },
                options,
            )
            .await?
            .ok_or_else(|| mongodb::error::Error::custom("Mongo upsert returned no cart"))
    }

    pub async fn delete_cart(&self, customer_id: &str) -> mongodb::error::Result<()> {
        self.carts
            .delete_one(doc! { "customerId": customer_id }, None)
            .await?;
        Ok(())
    }

    pub async fn contents(&self, cart: &Cart) -> mongodb::error::Result<Vec<Item>> {
        if cart.items.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<_> = cart
            .items
            .iter()
            .map(|reference| reference.id.clone())
            .collect();
        let items: Vec<Item> = self
            .items
            .find(doc! { "_id": { "$in": ids } }, None)
            .await?
            .try_collect()
            .await?;
        let items: HashMap<_, _> = items
            .into_iter()
            .map(|item| (id_key(&item.id), item))
            .collect();
        Ok(cart
            .items
            .iter()
            .filter_map(|reference| items.get(&id_key(&reference.id)).cloned())
            .collect())
    }

    pub async fn set_quantity(&self, item: &Item, quantity: i32) -> mongodb::error::Result<()> {
        self.items
            .update_one(
                doc! { "_id": &item.id },
                doc! { "$set": { "quantity": quantity } },
                None,
            )
            .await?;
        Ok(())
    }

    pub async fn save_item(&self, id: Bson, input: ItemInput) -> mongodb::error::Result<Item> {
        let item = Item {
            id,
            item_id: input.item_id,
            quantity: input.quantity,
            unit_price: input.unit_price,
        };
        self.items.update_one(
            doc! { "_id": &item.id },
            doc! { "$set": { "_class": ITEM_CLASS, "itemId": &item.item_id, "quantity": item.quantity, "unitPrice": f64::from(item.unit_price) } },
            UpdateOptions::builder().upsert(true).build(),
        ).await?;
        Ok(item)
    }

    pub async fn attach(&self, cart: &Cart, item: &Item) -> mongodb::error::Result<()> {
        self.carts
            .update_one(
                doc! { "_id": &cart.id },
                doc! { "$addToSet": { "items": { "$ref": "item", "$id": &item.id } } },
                None,
            )
            .await?;
        Ok(())
    }

    pub async fn remove(&self, cart: &Cart, item: &Item) -> mongodb::error::Result<()> {
        let mut retained = cart.items.clone();
        if let Some(index) = retained
            .iter()
            .position(|reference| reference.id == item.id)
        {
            retained.remove(index);
        }
        let retained = mongodb::bson::to_bson(&retained)?;
        self.carts
            .update_one(
                doc! { "_id": &cart.id },
                doc! { "$set": { "items": retained } },
                None,
            )
            .await?;
        // Legacy documents can share a DBRef after a merge or an explicit ID.
        let reference = doc! { "$ref": "item", "$id": &item.id };
        if self
            .carts
            .count_documents(doc! { "items": { "$eq": reference } }, None)
            .await?
            == 0
        {
            self.items
                .delete_one(doc! { "_id": &item.id }, None)
                .await?;
        }
        Ok(())
    }

    pub async fn merge(&self, customer_id: &str, session_id: &str) -> mongodb::error::Result<()> {
        if customer_id == session_id {
            return Ok(());
        }
        let Some(session) = self
            .carts
            .find_one(doc! { "customerId": session_id }, None)
            .await?
        else {
            return Ok(());
        };
        if !session.items.is_empty() {
            let destination = self.cart(customer_id).await?;
            let references = session
                .items
                .into_iter()
                .map(|reference| doc! { "$ref": reference.collection, "$id": reference.id })
                .collect::<Vec<_>>();
            self.carts
                .update_one(
                    doc! { "_id": destination.id },
                    doc! { "$addToSet": { "items": { "$each": references } } },
                    None,
                )
                .await?;
        }
        self.carts
            .delete_one(doc! { "_id": session.id }, None)
            .await?;
        Ok(())
    }
}

fn id_key(id: &Bson) -> (bool, String) {
    match id {
        Bson::ObjectId(id) => (true, id.to_hex()),
        Bson::String(id) => (false, id.clone()),
        id => (false, id.to_string()),
    }
}
