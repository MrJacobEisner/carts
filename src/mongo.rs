//! MongoDB store using the same collections and document layout as the
//! Spring Data MongoDB based Java service:
//!
//! ```text
//! cart: { _id: ObjectId, _class: "works.weave.socks.cart.entities.Cart",
//!         customerId: String, items: [ DBRef("item", <id>) ] }
//! item: { _id: ObjectId|String, _class: "works.weave.socks.cart.entities.Item",
//!         itemId: String, quantity: Int32, unitPrice: Double }
//! ```

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use bson::oid::ObjectId;
use bson::{doc, Bson, Document};
use futures::TryStreamExt;
use mongodb::options::{ClientOptions, FindOptions, ServerAddress};
use mongodb::{Client, Collection, Database};

use crate::config::Config;
use crate::model::{Cart, Item, CART_CLASS, CART_COLLECTION, ITEM_CLASS, ITEM_COLLECTION};
use crate::store::{Store, StoreError, StoreResult};

pub struct MongoStore {
    db: Database,
    carts: Collection<Document>,
    items: Collection<Document>,
}

fn err(e: impl std::fmt::Display) -> StoreError {
    StoreError(e.to_string())
}

impl MongoStore {
    /// Create the client. Connection is lazy (like the Java driver), so the
    /// service starts even when the database is not reachable yet.
    pub fn new(cfg: &Config) -> StoreResult<MongoStore> {
        let mut opts = ClientOptions::default();
        opts.hosts = vec![ServerAddress::Tcp {
            host: cfg.db_host.clone(),
            port: Some(cfg.db_port),
        }];
        opts.app_name = Some(cfg.service_name.clone());
        opts.server_selection_timeout = Some(Duration::from_secs(10));
        opts.max_pool_size = Some(100);
        let client = Client::with_options(opts).map_err(err)?;
        Ok(Self::from_db(client.database(&cfg.db_name)))
    }

    pub fn from_db(db: Database) -> MongoStore {
        MongoStore {
            carts: db.collection(CART_COLLECTION),
            items: db.collection(ITEM_COLLECTION),
            db,
        }
    }

    pub fn database(&self) -> &Database {
        &self.db
    }
}

fn dbref(id: &Bson) -> Bson {
    Bson::Document(doc! { "$ref": ITEM_COLLECTION, "$id": id.clone() })
}

fn cart_from_doc(d: &Document) -> Cart {
    let items = match d.get("items") {
        Some(Bson::Array(a)) => a
            .iter()
            .map(|r| match r {
                Bson::Document(rd) => rd.get("$id").cloned().unwrap_or(Bson::Null),
                other => other.clone(),
            })
            .collect(),
        _ => vec![],
    };
    Cart {
        id: d.get("_id").cloned().unwrap_or(Bson::Null),
        customer_id: d.get_str("customerId").unwrap_or_default().to_string(),
        items,
    }
}

fn num_i32(b: Option<&Bson>) -> i32 {
    match b {
        Some(Bson::Int32(i)) => *i,
        Some(Bson::Int64(i)) => *i as i32,
        Some(Bson::Double(d)) => *d as i32,
        _ => 0,
    }
}

fn num_f32(b: Option<&Bson>) -> f32 {
    match b {
        Some(Bson::Double(d)) => *d as f32,
        Some(Bson::Int32(i)) => *i as f32,
        Some(Bson::Int64(i)) => *i as f32,
        _ => 0.0,
    }
}

pub fn item_from_doc(d: &Document) -> Item {
    Item {
        id: d.get("_id").cloned(),
        item_id: match d.get("itemId") {
            Some(Bson::String(s)) => Some(s.clone()),
            _ => None,
        },
        quantity: num_i32(d.get("quantity")),
        unit_price: num_f32(d.get("unitPrice")),
    }
}

pub fn item_to_doc(item: &Item, id: &Bson) -> Document {
    let mut d = doc! { "_id": id.clone(), "_class": ITEM_CLASS };
    if let Some(item_id) = &item.item_id {
        d.insert("itemId", item_id.clone());
    }
    d.insert("quantity", item.quantity);
    // Java stores the float widened to double (9.99f -> 9.989999771118164).
    d.insert("unitPrice", item.unit_price as f64);
    d
}

#[async_trait]
impl Store for MongoStore {
    async fn find_or_create_cart(&self, customer_id: &str) -> StoreResult<Cart> {
        if let Some(d) = self
            .carts
            .find_one(doc! { "customerId": customer_id }, None)
            .await
            .map_err(err)?
        {
            return Ok(cart_from_doc(&d));
        }
        let id = Bson::ObjectId(ObjectId::new());
        let d = doc! {
            "_id": id.clone(),
            "_class": CART_CLASS,
            "customerId": customer_id,
            "items": [],
        };
        self.carts.insert_one(&d, None).await.map_err(err)?;
        Ok(Cart {
            id,
            customer_id: customer_id.to_string(),
            items: vec![],
        })
    }

    async fn delete_cart(&self, cart_id: &Bson) -> StoreResult<()> {
        self.carts
            .delete_one(doc! { "_id": cart_id.clone() }, None)
            .await
            .map_err(err)?;
        Ok(())
    }

    async fn set_cart_items(&self, cart_id: &Bson, items: &[Bson]) -> StoreResult<()> {
        let refs: Vec<Bson> = items.iter().map(dbref).collect();
        self.carts
            .update_one(
                doc! { "_id": cart_id.clone() },
                doc! { "$set": { "items": refs } },
                None,
            )
            .await
            .map_err(err)?;
        Ok(())
    }

    async fn push_cart_items(&self, cart_id: &Bson, items: &[Bson]) -> StoreResult<()> {
        if items.is_empty() {
            return Ok(());
        }
        let refs: Vec<Bson> = items.iter().map(dbref).collect();
        self.carts
            .update_one(
                doc! { "_id": cart_id.clone() },
                doc! { "$push": { "items": { "$each": refs } } },
                None,
            )
            .await
            .map_err(err)?;
        Ok(())
    }

    async fn load_items(&self, ids: &[Bson]) -> StoreResult<Vec<Option<Item>>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let docs: Vec<Document> = self
            .items
            .find(doc! { "_id": { "$in": ids.to_vec() } }, None)
            .await
            .map_err(err)?
            .try_collect()
            .await
            .map_err(err)?;
        let mut by_id: HashMap<String, Item> = HashMap::with_capacity(docs.len());
        for d in &docs {
            let item = item_from_doc(d);
            if let Some(id) = &item.id {
                by_id.insert(format!("{id:?}"), item);
            }
        }
        Ok(ids
            .iter()
            .map(|id| by_id.get(&format!("{id:?}")).cloned())
            .collect())
    }

    async fn save_item(&self, item: &Item) -> StoreResult<Item> {
        let mut item = item.clone();
        match &item.id {
            Some(id) => {
                let d = item_to_doc(&item, id);
                self.items
                    .replace_one(
                        doc! { "_id": id.clone() },
                        d,
                        mongodb::options::ReplaceOptions::builder()
                            .upsert(true)
                            .build(),
                    )
                    .await
                    .map_err(err)?;
            }
            None => {
                let id = Bson::ObjectId(ObjectId::new());
                let d = item_to_doc(&item, &id);
                self.items.insert_one(d, None).await.map_err(err)?;
                item.id = Some(id);
            }
        }
        Ok(item)
    }

    async fn delete_item(&self, id: &Bson) -> StoreResult<()> {
        self.items
            .delete_one(doc! { "_id": id.clone() }, None)
            .await
            .map_err(err)?;
        Ok(())
    }

    async fn find_item(&self, id: &Bson) -> StoreResult<Option<Item>> {
        Ok(self
            .items
            .find_one(doc! { "_id": id.clone() }, None)
            .await
            .map_err(err)?
            .map(|d| item_from_doc(&d)))
    }

    async fn list_items(&self, skip: u64, limit: i64) -> StoreResult<(Vec<Item>, u64)> {
        let total = self
            .items
            .count_documents(doc! {}, None)
            .await
            .map_err(err)?;
        let opts = FindOptions::builder().skip(skip).limit(limit).build();
        let docs: Vec<Document> = self
            .items
            .find(doc! {}, opts)
            .await
            .map_err(err)?
            .try_collect()
            .await
            .map_err(err)?;
        Ok((docs.iter().map(item_from_doc).collect(), total))
    }

    async fn ping(&self) -> StoreResult<()> {
        self.db
            .run_command(doc! { "buildInfo": 1 }, None)
            .await
            .map_err(err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_roundtrip() {
        let item = Item {
            id: None,
            item_id: Some("abc".into()),
            quantity: 3,
            unit_price: 9.99,
        };
        let id = Bson::ObjectId(ObjectId::new());
        let d = item_to_doc(&item, &id);
        let keys: Vec<&str> = d.keys().map(|k| k.as_str()).collect();
        assert_eq!(keys, ["_id", "_class", "itemId", "quantity", "unitPrice"]);
        assert_eq!(d.get_f64("unitPrice").unwrap(), 9.989999771118164);
        let back = item_from_doc(&d);
        assert_eq!(back.unit_price, 9.99);
        assert_eq!(back.id, Some(id));
    }

    #[test]
    fn cart_dbrefs() {
        let oid = Bson::ObjectId(ObjectId::new());
        let d = doc! { "_id": 1, "customerId": "c", "items": [dbref(&oid), dbref(&Bson::String("zzz".into()))] };
        let c = cart_from_doc(&d);
        assert_eq!(c.items, vec![oid, Bson::String("zzz".into())]);
    }
}
