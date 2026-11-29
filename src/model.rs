//! Domain types and their JSON / BSON representations.
//!
//! The JSON shapes and the MongoDB document layout mirror what the original
//! Spring Boot service (`works.weave.socks.cart`) produced, so both
//! implementations can share the same `data` database:
//!
//! ```text
//! cart: { _id: ObjectId, _class: "works.weave.socks.cart.entities.Cart",
//!         customerId: String, items: [ DBRef("item", <item _id>), ... ] }
//! item: { _id: ObjectId | String, _class: "works.weave.socks.cart.entities.Item",
//!         itemId: String, quantity: Int32, unitPrice: Double }
//! ```

use std::fmt;

use bson::oid::ObjectId;
use bson::{Bson, Document, doc};
use serde::Serialize;
use serde::ser::Serializer;
use serde_json::Value;

use crate::mongo::as_i64;

pub const CART_COLLECTION: &str = "cart";
pub const ITEM_COLLECTION: &str = "item";
pub const CART_CLASS: &str = "works.weave.socks.cart.entities.Cart";
pub const ITEM_CLASS: &str = "works.weave.socks.cart.entities.Item";

/// A document `_id`. Spring Data stores a `String` id as an `ObjectId` when
/// it is a valid 24 digit hex string and as a plain string otherwise; this
/// type keeps whatever BSON value is stored and renders it as a string.
#[derive(Debug, Clone, PartialEq)]
pub struct Id(pub Bson);

impl Id {
    pub fn new_object_id() -> Id {
        Id(Bson::ObjectId(ObjectId::new()))
    }

    /// Converts an id received over the API to its stored form.
    pub fn from_api(s: &str) -> Id {
        match ObjectId::parse_str(s) {
            Ok(oid) if s.len() == 24 => Id(Bson::ObjectId(oid)),
            _ => Id(Bson::String(s.to_string())),
        }
    }

    pub fn bson(&self) -> Bson {
        self.0.clone()
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Bson::ObjectId(o) => write!(f, "{}", o.to_hex()),
            Bson::String(s) => f.write_str(s),
            other => write!(f, "{other}"),
        }
    }
}

impl Serialize for Id {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// A cart line item. Serialises exactly like the Java `Item` entity:
/// `{"id": ..., "itemId": ..., "quantity": ..., "unitPrice": ...}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: Option<Id>,
    pub item_id: String,
    pub quantity: i32,
    /// Java used a `float`; keeping `f32` reproduces its JSON rendering
    /// (e.g. `99.99`) and the stored double (`99.98999786376953`).
    pub unit_price: f32,
}

impl Item {
    pub fn to_document(&self, id: &Id) -> Document {
        doc! {
            "_id": id.bson(),
            "_class": ITEM_CLASS,
            "itemId": &self.item_id,
            "quantity": self.quantity,
            "unitPrice": self.unit_price as f64,
        }
    }

    pub fn from_document(d: &Document) -> Item {
        Item {
            id: d.get("_id").cloned().map(Id),
            item_id: match d.get("itemId") {
                Some(Bson::String(s)) => s.clone(),
                Some(Bson::Null) | None => String::new(),
                Some(other) => other.to_string(),
            },
            quantity: d.get("quantity").and_then(as_i64).unwrap_or(0) as i32,
            unit_price: match d.get("unitPrice") {
                Some(Bson::Double(v)) => *v as f32,
                Some(b) => as_i64(b).unwrap_or(0) as f32,
                None => 0.0,
            },
        }
    }
}

/// A cart as stored: its document id, owner and the ids of the referenced
/// item documents (in order; duplicates are possible after a merge).
#[derive(Debug, Clone, PartialEq)]
pub struct CartRecord {
    pub id: Id,
    pub customer_id: String,
    pub items: Vec<Id>,
}

impl CartRecord {
    pub fn new_document(id: &Id, customer_id: &str) -> Document {
        doc! {
            "_id": id.bson(),
            "_class": CART_CLASS,
            "customerId": customer_id,
            "items": [],
        }
    }

    pub fn from_document(d: &Document) -> CartRecord {
        let items = match d.get("items") {
            Some(Bson::Array(a)) => a.iter().filter_map(item_ref_id).collect(),
            _ => Vec::new(),
        };
        CartRecord {
            id: Id(d.get("_id").cloned().unwrap_or(Bson::Null)),
            customer_id: d.get_str("customerId").unwrap_or_default().to_string(),
            items,
        }
    }
}

/// The DBRef Spring Data writes for each entry of `cart.items`.
pub fn item_ref(id: &Id) -> Document {
    doc! { "$ref": ITEM_COLLECTION, "$id": id.bson() }
}

fn item_ref_id(b: &Bson) -> Option<Id> {
    match b {
        Bson::Document(d) => d.get("$id").cloned().map(Id),
        Bson::DbPointer(_) | Bson::Null => None,
        other => Some(Id(other.clone())),
    }
}

/// The JSON body of `GET /carts/{customerId}`. The Java `Cart` entity only
/// exposed its public `customerId` field to Jackson.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CartView<'a> {
    pub customer_id: &'a str,
}

/// An item as received in a POST/PATCH body, after Jackson-compatible
/// coercion. `item_id` is `None` only for an explicit JSON `null`.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemInput {
    pub id: Option<String>,
    pub item_id: Option<String>,
    pub quantity: i32,
    pub unit_price: f32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct InputError(pub String);

/// Parses a request body the way Jackson bound it to the Java `Item`:
/// missing fields keep the constructor defaults (`itemId=""`, `quantity=1`,
/// `unitPrice=0`), `null` primitives become 0, numeric strings are
/// accepted, floats are truncated to ints and unknown fields are ignored.
pub fn parse_item_input(body: &[u8]) -> Result<ItemInput, InputError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(InputError(
            "Could not read document: No content to map due to end-of-input".to_string(),
        ));
    }
    let value: Value = serde_json::from_slice(body)
        .map_err(|e| InputError(format!("Could not read document: {e}")))?;
    let obj = match value {
        Value::Object(o) => o,
        other => {
            return Err(InputError(format!(
                "Could not read document: Can not deserialize instance of works.weave.socks.cart.entities.Item out of {} token",
                token_name(&other)
            )));
        }
    };
    let id = match obj.get("id") {
        None | Some(Value::Null) => None,
        Some(v) => Some(scalar_string(v, "id")?),
    };
    let item_id = match obj.get("itemId") {
        None => Some(String::new()),
        Some(Value::Null) => None,
        Some(v) => Some(scalar_string(v, "itemId")?),
    };
    let quantity = match obj.get("quantity") {
        None => 1,
        Some(v) => coerce_i32(v)?,
    };
    let unit_price = match obj.get("unitPrice") {
        None => 0.0,
        Some(v) => coerce_f32(v)?,
    };
    Ok(ItemInput {
        id,
        item_id,
        quantity,
        unit_price,
    })
}

fn token_name(v: &Value) -> &'static str {
    match v {
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
        Value::String(_) => "VALUE_STRING",
        Value::Number(_) => "VALUE_NUMBER",
        Value::Bool(true) => "VALUE_TRUE",
        Value::Bool(false) => "VALUE_FALSE",
        Value::Null => "VALUE_NULL",
    }
}

fn mapping_error(target: &str, v: &Value, field: &str) -> InputError {
    InputError(format!(
        "Could not read document: Can not deserialize instance of {target} out of {} token (through reference chain: works.weave.socks.cart.entities.Item[\"{field}\"])",
        token_name(v)
    ))
}

fn scalar_string(v: &Value, field: &str) -> Result<String, InputError> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Bool(b) => Ok(b.to_string()),
        other => Err(mapping_error("java.lang.String", other, field)),
    }
}

fn coerce_i32(v: &Value) -> Result<i32, InputError> {
    let err = || mapping_error("int", v, "quantity");
    match v {
        Value::Null => Ok(0),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i32::try_from(i).map_err(|_| err())
            } else {
                let f = n.as_f64().ok_or_else(err)?;
                if f.is_finite() && f >= i32::MIN as f64 && f <= i32::MAX as f64 {
                    Ok(f.trunc() as i32)
                } else {
                    Err(err())
                }
            }
        }
        Value::String(s) if s.trim().is_empty() => Ok(0),
        Value::String(s) => s.trim().parse::<i32>().map_err(|_| err()),
        _ => Err(err()),
    }
}

fn coerce_f32(v: &Value) -> Result<f32, InputError> {
    let err = || mapping_error("float", v, "unitPrice");
    match v {
        Value::Null => Ok(0.0),
        Value::Number(n) => n.as_f64().map(|f| f as f32).ok_or_else(err),
        Value::String(s) if s.trim().is_empty() => Ok(0.0),
        Value::String(s) => s.trim().parse::<f32>().map_err(|_| err()),
        _ => Err(err()),
    }
}

/// Spring MVC's suffix pattern matching meant `/carts/{customerId}` also
/// matched `/carts/{customerId}.*`, so `GET /carts/a.b` addressed customer
/// `a`. Reproduce that for the two routes it applied to.
pub fn strip_suffix_extension(customer_id: &str) -> &str {
    match customer_id.rfind('.') {
        Some(i) => &customer_id[..i],
        None => customer_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_json_matches_java() {
        let item = Item {
            id: Some(Id::from_api("6b0b738959386b000759c054")),
            item_id: "a1".into(),
            quantity: 2,
            unit_price: 99.99,
        };
        assert_eq!(
            serde_json::to_string(&item).unwrap(),
            r#"{"id":"6b0b738959386b000759c054","itemId":"a1","quantity":2,"unitPrice":99.99}"#
        );
        let zero = Item {
            id: None,
            item_id: "".into(),
            quantity: 1,
            unit_price: 0.0,
        };
        assert_eq!(
            serde_json::to_string(&zero).unwrap(),
            r#"{"id":null,"itemId":"","quantity":1,"unitPrice":0.0}"#
        );
        assert_eq!(
            serde_json::to_string(&CartView { customer_id: "c1" }).unwrap(),
            r#"{"customerId":"c1"}"#
        );
    }

    #[test]
    fn ids_follow_spring_conversion() {
        assert!(matches!(
            Id::from_api("579f21ae98684924944651bf").0,
            Bson::ObjectId(_)
        ));
        assert_eq!(Id::from_api("abc").0, Bson::String("abc".into()));
        assert_eq!(
            Id::from_api("579f21ae98684924944651bf").to_string(),
            "579f21ae98684924944651bf"
        );
        assert_eq!(Id::from_api("abc").to_string(), "abc");
    }

    #[test]
    fn item_document_round_trip() {
        let id = Id::from_api("579f227698689ebf2bf1cd31");
        let item = Item {
            id: Some(id.clone()),
            item_id: "819e1fbf-8b7e-4f6d-811f-693534916a8b".into(),
            quantity: 20,
            unit_price: 99.99,
        };
        let d = item.to_document(&id);
        assert_eq!(d.get_str("_class").unwrap(), ITEM_CLASS);
        assert_eq!(d.get_i32("quantity").unwrap(), 20);
        assert_eq!(d.get_f64("unitPrice").unwrap(), 99.99f32 as f64);
        assert_eq!(Item::from_document(&d), item);
        let keys: Vec<_> = d.keys().cloned().collect();
        assert_eq!(keys, ["_id", "_class", "itemId", "quantity", "unitPrice"]);
    }

    #[test]
    fn reads_java_written_documents() {
        // Fixtures from api-spec/hooks.js (written by the Java service).
        let cart = doc! {
            "_id": ObjectId::parse_str("579f21de98689ebf2bf1cd2f").unwrap(),
            "_class": CART_CLASS,
            "customerId": "579f21ae98684924944651bf",
            "items": [
                {"$ref": "item", "$id": ObjectId::parse_str("579f227698689ebf2bf1cd31").unwrap()},
                {"$ref": "item", "$id": "abc"},
            ],
        };
        let rec = CartRecord::from_document(&cart);
        assert_eq!(rec.customer_id, "579f21ae98684924944651bf");
        assert_eq!(
            rec.items,
            vec![
                Id::from_api("579f227698689ebf2bf1cd31"),
                Id::from_api("abc")
            ]
        );

        let item = doc! {"_id": "x", "itemId": "i", "quantity": 3i64, "unitPrice": 5};
        let it = Item::from_document(&item);
        assert_eq!((it.quantity, it.unit_price), (3, 5.0));
    }

    #[test]
    fn input_defaults_and_coercion() {
        let i = parse_item_input(br#"{"itemId":"a","unitPrice":99.99}"#).unwrap();
        assert_eq!(
            i,
            ItemInput {
                id: None,
                item_id: Some("a".into()),
                quantity: 1,
                unit_price: 99.99
            }
        );
        let i = parse_item_input(br#"{}"#).unwrap();
        assert_eq!(
            (i.item_id.as_deref(), i.quantity, i.unit_price),
            (Some(""), 1, 0.0)
        );
        let i = parse_item_input(br#"{"itemId":null,"quantity":null,"unitPrice":null}"#).unwrap();
        assert_eq!((i.item_id, i.quantity, i.unit_price), (None, 0, 0.0));
        let i =
            parse_item_input(br#"{"itemId":5,"quantity":"3","unitPrice":"1.5","x":[1]}"#).unwrap();
        assert_eq!(
            (i.item_id.as_deref(), i.quantity, i.unit_price),
            (Some("5"), 3, 1.5)
        );
        let i = parse_item_input(br#"{"quantity":2.7,"id":"abc"}"#).unwrap();
        assert_eq!((i.quantity, i.id.as_deref()), (2, Some("abc")));
    }

    #[test]
    fn input_errors() {
        assert!(parse_item_input(b"{bad").is_err());
        assert!(parse_item_input(b"").is_err());
        let e = parse_item_input(b"[]").unwrap_err();
        assert!(e.0.contains("START_ARRAY"), "{}", e.0);
        assert!(
            parse_item_input(br#"{"quantity":true}"#)
                .unwrap_err()
                .0
                .contains("VALUE_TRUE")
        );
        assert!(parse_item_input(br#"{"quantity":"x"}"#).is_err());
        assert!(parse_item_input(br#"{"quantity":99999999999}"#).is_err());
        assert!(parse_item_input(br#"{"unitPrice":{}}"#).is_err());
        assert!(parse_item_input(br#"{"itemId":[]}"#).is_err());
    }

    #[test]
    fn suffix_extension() {
        assert_eq!(strip_suffix_extension("c1"), "c1");
        assert_eq!(strip_suffix_extension("c1.json"), "c1");
        assert_eq!(strip_suffix_extension("a.b.c"), "a.b");
    }
}
