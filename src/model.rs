//! Domain model: carts and items, plus the Spring Data style id mapping.

use bson::oid::ObjectId;
use bson::Bson;
use serde_json::Value;

use crate::json::J;

pub const CART_CLASS: &str = "works.weave.socks.cart.entities.Cart";
pub const ITEM_CLASS: &str = "works.weave.socks.cart.entities.Item";
pub const ITEM_COLLECTION: &str = "item";
pub const CART_COLLECTION: &str = "cart";

/// A cart document: `_id`, `customerId` and the list of `DBRef` ids
/// (the `$id` values of the item references, in order).
#[derive(Debug, Clone, PartialEq)]
pub struct Cart {
    pub id: Bson,
    pub customer_id: String,
    pub items: Vec<Bson>,
}

/// A cart item. Equality in the Java service is by `itemId` only.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: Option<Bson>,
    pub item_id: Option<String>,
    pub quantity: i32,
    pub unit_price: f32,
}

impl Default for Item {
    fn default() -> Self {
        // Java: `new Item()` => (null, "", 1, 0F)
        Item {
            id: None,
            item_id: Some(String::new()),
            quantity: 1,
            unit_price: 0.0,
        }
    }
}

impl Item {
    pub fn same_item_id(&self, item_id: Option<&str>) -> bool {
        self.item_id.as_deref() == item_id
    }

    /// JSON representation used by the carts endpoints:
    /// `{"id":..,"itemId":..,"quantity":..,"unitPrice":..}`.
    pub fn to_json(&self) -> J {
        J::obj(vec![
            ("id", self.id.as_ref().map(id_to_json).unwrap_or(J::Null)),
            ("itemId", opt_str(&self.item_id)),
            ("quantity", J::int(self.quantity as i64)),
            ("unitPrice", J::float(self.unit_price)),
        ])
    }
}

fn opt_str(s: &Option<String>) -> J {
    s.as_ref().map(|s| J::str(s.clone())).unwrap_or(J::Null)
}

/// Spring Data MongoDB stores a `String` id as an `ObjectId` when it is a
/// valid 24 hex char ObjectId, otherwise as a plain string.
pub fn id_from_string(s: &str) -> Bson {
    match ObjectId::parse_str(s) {
        Ok(oid) if s.len() == 24 => Bson::ObjectId(oid),
        _ => Bson::String(s.to_string()),
    }
}

/// Inverse of [`id_from_string`].
pub fn id_to_string(id: &Bson) -> String {
    match id {
        Bson::ObjectId(oid) => oid.to_hex(),
        Bson::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn id_to_json(id: &Bson) -> J {
    J::str(id_to_string(id))
}

/// Error raised while reading a JSON request body (maps to HTTP 400).
#[derive(Debug, Clone, PartialEq)]
pub struct BodyError(pub String);

/// Parse a request body into an [`Item`] with Jackson-like leniency:
/// unknown fields are ignored, missing fields take the Java defaults, numeric
/// strings are coerced, `null` primitives become 0.
pub fn parse_item(body: &[u8]) -> Result<Item, BodyError> {
    let v: Value = serde_json::from_slice(body)
        .map_err(|e| BodyError(format!("Could not read document: {e}")))?;
    let obj = match v {
        Value::Object(o) => o,
        other => {
            return Err(BodyError(format!(
                "Could not read document: Can not deserialize instance of works.weave.socks.cart.entities.Item out of {} token",
                token_name(&other)
            )))
        }
    };
    let mut item = Item::default();
    for (k, v) in obj {
        match k.as_str() {
            "id" => item.id = string_field(&k, &v)?.map(|s| id_from_string(&s)),
            "itemId" => item.item_id = string_field(&k, &v)?,
            "quantity" => item.quantity = int_field(&k, &v)?,
            "unitPrice" => item.unit_price = float_field(&k, &v)?,
            _ => {}
        }
    }
    Ok(item)
}

fn token_name(v: &Value) -> &'static str {
    match v {
        Value::Array(_) => "START_ARRAY",
        Value::String(_) => "VALUE_STRING",
        Value::Number(_) => "VALUE_NUMBER_INT",
        Value::Bool(true) => "VALUE_TRUE",
        Value::Bool(false) => "VALUE_FALSE",
        Value::Null => "VALUE_NULL",
        Value::Object(_) => "START_OBJECT",
    }
}

fn bad(field: &str, ty: &str, v: &Value) -> BodyError {
    BodyError(format!(
        "Could not read document: Can not deserialize value of type {ty} from {v} (through reference chain: works.weave.socks.cart.entities.Item[\"{field}\"])"
    ))
}

fn string_field(field: &str, v: &Value) -> Result<Option<String>, BodyError> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        Value::Number(n) => Ok(Some(n.to_string())),
        Value::Bool(b) => Ok(Some(b.to_string())),
        other => Err(bad(field, "java.lang.String", other)),
    }
}

fn int_field(field: &str, v: &Value) -> Result<i32, BodyError> {
    match v {
        Value::Null => Ok(0),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i32::try_from(i).map_err(|_| bad(field, "int", v))
            } else {
                Ok(n.as_f64().unwrap_or(0.0) as i32)
            }
        }
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                Ok(0)
            } else {
                t.parse::<i32>().map_err(|_| {
                    BodyError(format!(
                        "Could not read document: Can not deserialize value of type int from String \"{s}\": not a valid Integer value (through reference chain: works.weave.socks.cart.entities.Item[\"{field}\"])"
                    ))
                })
            }
        }
        other => Err(bad(field, "int", other)),
    }
}

fn float_field(field: &str, v: &Value) -> Result<f32, BodyError> {
    match v {
        Value::Null => Ok(0.0),
        Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0) as f32),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                Ok(0.0)
            } else {
                t.parse::<f32>().map_err(|_| {
                    BodyError(format!(
                        "Could not read document: Can not deserialize value of type float from String \"{s}\": not a valid Float value (through reference chain: works.weave.socks.cart.entities.Item[\"{field}\"])"
                    ))
                })
            }
        }
        other => Err(bad(field, "float", other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_defaults() {
        let i = parse_item(br#"{"itemId":"abc"}"#).unwrap();
        assert_eq!(i.item_id.as_deref(), Some("abc"));
        assert_eq!(i.quantity, 1);
        assert_eq!(i.unit_price, 0.0);
        assert_eq!(i.id, None);
        let i = parse_item(br#"{"unitPrice":1}"#).unwrap();
        assert_eq!(i.item_id.as_deref(), Some(""));
    }

    #[test]
    fn parse_lenient() {
        let i = parse_item(br#"{"itemId":"a","quantity":"3","unitPrice":"9.99","x":1}"#).unwrap();
        assert_eq!(i.quantity, 3);
        assert_eq!(i.unit_price, 9.99);
        let i = parse_item(br#"{"itemId":null,"quantity":null}"#).unwrap();
        assert_eq!(i.item_id, None);
        assert_eq!(i.quantity, 0);
    }

    #[test]
    fn parse_errors() {
        assert!(parse_item(b"garbage").is_err());
        assert!(parse_item(b"[]").is_err());
        assert!(parse_item(br#"{"quantity":"x"}"#).is_err());
        assert!(parse_item(br#"{"unitPrice":[1]}"#).is_err());
    }

    #[test]
    fn ids() {
        let hex = "57a98d98e4b00679b4a830af";
        assert!(matches!(id_from_string(hex), Bson::ObjectId(_)));
        assert_eq!(id_to_string(&id_from_string(hex)), hex);
        assert_eq!(id_from_string("zzz"), Bson::String("zzz".into()));
    }

    #[test]
    fn item_json() {
        let i = Item {
            id: Some(Bson::String("x".into())),
            item_id: Some("abc".into()),
            quantity: 2,
            unit_price: 2.0,
        };
        assert_eq!(
            i.to_json().compact(),
            r#"{"id":"x","itemId":"abc","quantity":2,"unitPrice":2.0}"#
        );
    }
}
