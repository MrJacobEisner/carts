use anyhow::{Context, Result};
use async_trait::async_trait;
use bson::oid::ObjectId;
use bson::{Bson, Document, doc};

use super::{PageRequest, SortField, Store};
use crate::model::{Cart, Item};
use crate::mongo::{Client, bson_to_i64};

pub const CART_COLLECTION: &str = "cart";
pub const ITEM_COLLECTION: &str = "item";
pub const CART_CLASS: &str = "works.weave.socks.cart.entities.Cart";
pub const ITEM_CLASS: &str = "works.weave.socks.cart.entities.Item";

/// Stores carts and items in the same documents and collections as the Spring Data MongoDB
/// implementation (`data.cart` with `@DBRef` links into `data.item`), so existing data keeps
/// working and both implementations can share a database.
pub struct MongoStore {
    client: Client,
    db: String,
}

impl MongoStore {
    pub fn new(client: Client, db: impl Into<String>) -> Self {
        Self {
            client,
            db: db.into(),
        }
    }
}

/// Spring converts `String` ids that are valid ObjectIds into `ObjectId`s.
pub fn id_to_bson(id: &str) -> Bson {
    match ObjectId::parse_str(id) {
        Ok(oid) if id.len() == 24 => Bson::ObjectId(oid),
        _ => Bson::String(id.to_string()),
    }
}

pub fn bson_to_id(value: &Bson) -> String {
    match value {
        Bson::ObjectId(oid) => oid.to_hex(),
        Bson::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn item_to_document(item: &Item) -> Document {
    let id = item
        .id
        .as_deref()
        .map(id_to_bson)
        .unwrap_or_else(|| Bson::ObjectId(ObjectId::new()));
    let mut d = doc! { "_id": id, "_class": ITEM_CLASS };
    if let Some(item_id) = &item.item_id {
        d.insert("itemId", item_id.as_str());
    }
    d.insert("quantity", item.quantity);
    d.insert("unitPrice", f64::from(item.unit_price));
    d
}

pub fn item_from_document(d: &Document) -> Item {
    Item {
        id: d.get("_id").map(bson_to_id),
        item_id: d.get_str("itemId").ok().map(str::to_string),
        quantity: d
            .get("quantity")
            .and_then(bson_to_i64)
            .and_then(|q| i32::try_from(q).ok())
            .unwrap_or(0),
        unit_price: match d.get("unitPrice") {
            Some(Bson::Double(v)) => *v as f32,
            Some(other) => bson_to_i64(other).map(|v| v as f32).unwrap_or(0.0),
            None => 0.0,
        },
    }
}

pub fn cart_to_document(cart: &Cart) -> Document {
    let id = cart
        .id
        .as_deref()
        .map(id_to_bson)
        .unwrap_or_else(|| Bson::ObjectId(ObjectId::new()));
    let refs: Vec<Bson> = cart
        .items
        .iter()
        .filter_map(|i| i.id.as_deref())
        .map(|id| Bson::Document(doc! { "$ref": ITEM_COLLECTION, "$id": id_to_bson(id) }))
        .collect();
    doc! {
        "_id": id,
        "_class": CART_CLASS,
        "customerId": cart.customer_id.as_str(),
        "items": refs,
    }
}

/// Item ids referenced by a cart document, in order.
pub fn cart_item_refs(d: &Document) -> Vec<Bson> {
    d.get_array("items")
        .map(|items| {
            items
                .iter()
                .filter_map(|r| match r {
                    Bson::Document(r) => r.get("$id").cloned(),
                    Bson::DbPointer(_) => None,
                    other => Some(other.clone()),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn sort_document(page: &PageRequest) -> Option<Document> {
    if page.sort.is_empty() {
        return None;
    }
    let mut d = Document::new();
    for s in &page.sort {
        let field = match s.field {
            SortField::Id => "_id",
            SortField::ItemId => "itemId",
            SortField::Quantity => "quantity",
            SortField::UnitPrice => "unitPrice",
        };
        d.insert(field, if s.ascending { 1 } else { -1 });
    }
    Some(d)
}

#[async_trait]
impl Store for MongoStore {
    async fn find_carts_by_customer_id(&self, customer_id: &str) -> Result<Vec<Cart>> {
        let docs = self
            .client
            .find(
                &self.db,
                CART_COLLECTION,
                doc! { "customerId": customer_id },
                None,
                None,
                None,
            )
            .await
            .context("finding carts")?;
        let mut carts = Vec::with_capacity(docs.len());
        for d in docs {
            let refs = cart_item_refs(&d);
            let items = if refs.is_empty() {
                Vec::new()
            } else {
                let found = self
                    .client
                    .find(
                        &self.db,
                        ITEM_COLLECTION,
                        doc! { "_id": { "$in": refs.clone() } },
                        None,
                        None,
                        None,
                    )
                    .await
                    .context("resolving cart items")?;
                refs.iter()
                    .filter_map(|r| found.iter().find(|i| i.get("_id") == Some(r)))
                    .map(item_from_document)
                    .collect()
            };
            carts.push(Cart {
                id: d.get("_id").map(bson_to_id),
                customer_id: d.get_str("customerId").unwrap_or_default().to_string(),
                items,
            });
        }
        Ok(carts)
    }

    async fn save_cart(&self, mut cart: Cart) -> Result<Cart> {
        let d = cart_to_document(&cart);
        cart.id = d.get("_id").map(bson_to_id);
        self.client
            .upsert_by_id(&self.db, CART_COLLECTION, d)
            .await
            .context("saving cart")?;
        Ok(cart)
    }

    async fn delete_cart(&self, cart: &Cart) -> Result<()> {
        if let Some(id) = &cart.id {
            self.client
                .delete_by_id(&self.db, CART_COLLECTION, id_to_bson(id))
                .await
                .context("deleting cart")?;
        }
        Ok(())
    }

    async fn save_item(&self, mut item: Item) -> Result<Item> {
        let d = item_to_document(&item);
        item.id = d.get("_id").map(bson_to_id);
        self.client
            .upsert_by_id(&self.db, ITEM_COLLECTION, d)
            .await
            .context("saving item")?;
        Ok(item)
    }

    async fn delete_item(&self, item: &Item) -> Result<()> {
        if let Some(id) = &item.id {
            self.client
                .delete_by_id(&self.db, ITEM_COLLECTION, id_to_bson(id))
                .await
                .context("deleting item")?;
        }
        Ok(())
    }

    async fn find_item(&self, id: &str) -> Result<Option<Item>> {
        let docs = self
            .client
            .find(
                &self.db,
                ITEM_COLLECTION,
                doc! { "_id": id_to_bson(id) },
                None,
                None,
                Some(1),
            )
            .await
            .context("finding item")?;
        Ok(docs.first().map(item_from_document))
    }

    async fn find_items(&self, page: &PageRequest) -> Result<(Vec<Item>, u64)> {
        let total = self
            .client
            .count(&self.db, ITEM_COLLECTION, Document::new())
            .await
            .context("counting items")?;
        let skip = (page.page.saturating_mul(page.size)).min(i64::MAX as u64) as i64;
        let docs = if page.size == 0 || skip as u64 >= total {
            Vec::new()
        } else {
            self.client
                .find(
                    &self.db,
                    ITEM_COLLECTION,
                    Document::new(),
                    sort_document(page),
                    Some(skip),
                    Some(page.size as i64),
                )
                .await
                .context("listing items")?
        };
        Ok((docs.iter().map(item_from_document).collect(), total))
    }

    async fn ping(&self) -> Result<()> {
        self.client
            .run_command(&self.db, doc! { "buildInfo": 1 })
            .await
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_convert_like_spring() {
        let hex = "579f21ae98684924944651bf";
        assert!(matches!(id_to_bson(hex), Bson::ObjectId(_)));
        assert_eq!(bson_to_id(&id_to_bson(hex)), hex);
        assert_eq!(id_to_bson("abc"), Bson::String("abc".into()));
        assert_eq!(bson_to_id(&id_to_bson("abc")), "abc");
    }

    #[test]
    fn item_document_matches_spring_layout() {
        let mut item = Item::new("808a2de1", 1, 17.32);
        item.id = Some("6b0b731e237dfa0006a424a2".into());
        let d = item_to_document(&item);
        assert_eq!(
            d.keys().collect::<Vec<_>>(),
            ["_id", "_class", "itemId", "quantity", "unitPrice"]
        );
        assert_eq!(d.get_str("_class").unwrap(), ITEM_CLASS);
        assert_eq!(d.get_i32("quantity").unwrap(), 1);
        // Java widens the float to a double when persisting.
        assert_eq!(d.get_f64("unitPrice").unwrap(), 17.32f32 as f64);
        assert_eq!(item_from_document(&d), item);
    }

    #[test]
    fn reads_documents_written_by_java() {
        let d = doc! {
            "_id": ObjectId::parse_str("6b0b731e237dfa0006a4249f").unwrap(),
            "_class": ITEM_CLASS,
            "itemId": "3395a43e",
            "quantity": 1,
            "unitPrice": 18.0,
        };
        let item = item_from_document(&d);
        assert_eq!(item.id.as_deref(), Some("6b0b731e237dfa0006a4249f"));
        assert_eq!(item.unit_price, 18.0);
    }

    #[test]
    fn cart_document_uses_dbrefs() {
        let mut cart = Cart::new("57a98d98e4b00679b4a830b2");
        let mut item = Item::new("x", 1, 1.0);
        item.id = Some("6b0b7321237dfa0006a424e2".into());
        cart.items.push(item);
        let d = cart_to_document(&cart);
        assert_eq!(d.get_str("_class").unwrap(), CART_CLASS);
        let refs = d.get_array("items").unwrap();
        let r = refs[0].as_document().unwrap();
        assert_eq!(r.get_str("$ref").unwrap(), "item");
        assert!(matches!(r.get("$id"), Some(Bson::ObjectId(_))));
        assert_eq!(
            cart_item_refs(&d),
            vec![id_to_bson("6b0b7321237dfa0006a424e2")]
        );
    }

    #[test]
    fn sort_document_order() {
        let page = PageRequest {
            page: 0,
            size: 20,
            sort: vec![
                super::super::Sort {
                    field: SortField::UnitPrice,
                    ascending: false,
                },
                super::super::Sort {
                    field: SortField::Id,
                    ascending: true,
                },
            ],
        };
        assert_eq!(
            sort_document(&page).unwrap(),
            doc! { "unitPrice": -1, "_id": 1 }
        );
        assert_eq!(sort_document(&PageRequest::default()), None);
    }
}
