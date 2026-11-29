//! Domain types and their JSON representations, matching the Java entities.

use bson::{oid::ObjectId, Bson};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::fmt;

/// Document id. Spring Data stores String ids that are valid ObjectId hex as ObjectIds and anything else as strings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Id {
    Oid(ObjectId),
    Str(String),
}

impl Id {
    pub fn generate() -> Self {
        Id::Oid(ObjectId::new())
    }

    pub fn parse(s: &str) -> Self {
        ObjectId::parse_str(s)
            .map(Id::Oid)
            .unwrap_or_else(|_| Id::Str(s.to_owned()))
    }

    pub fn from_bson(value: &Bson) -> Option<Self> {
        match value {
            Bson::ObjectId(oid) => Some(Id::Oid(*oid)),
            Bson::String(s) => Some(Id::Str(s.clone())),
            _ => None,
        }
    }

    pub fn to_bson(&self) -> Bson {
        match self {
            Id::Oid(oid) => Bson::ObjectId(*oid),
            Id::Str(s) => Bson::String(s.clone()),
        }
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Id::Oid(oid) => write!(f, "{}", oid.to_hex()),
            Id::Str(s) => f.write_str(s),
        }
    }
}

/// A cart line, stored in the `item` collection.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: Id,
    pub item_id: String,
    pub quantity: i32,
    /// `float` in the Java entity; JSON output relies on f32 formatting to match Jackson (e.g. `9.99`, `18.0`).
    pub unit_price: f32,
}

impl Serialize for Item {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct ItemJson<'a> {
            id: String,
            item_id: &'a str,
            quantity: i32,
            unit_price: f32,
        }
        ItemJson {
            id: self.id.to_string(),
            item_id: &self.item_id,
            quantity: self.quantity,
            unit_price: self.unit_price,
        }
        .serialize(serializer)
    }
}

/// A customer's cart, stored in the `cart` collection with DBRefs to its items.
#[derive(Clone, Debug, PartialEq)]
pub struct Cart {
    pub id: Id,
    pub customer_id: String,
    pub items: Vec<Id>,
}

/// JSON body of `GET /carts/{customerId}`; the Java entity only exposes `customerId`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CartJson<'a> {
    pub customer_id: &'a str,
}

/// Item as sent by clients. Defaults and coercions mirror Jackson binding of the Java `Item`:
/// missing `itemId` is `""`, missing `quantity` is 1, `null` numbers are 0, numeric strings are accepted,
/// fractional quantities are truncated and unknown fields are ignored.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRequest {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default = "empty_item_id")]
    pub item_id: Option<String>,
    #[serde(default = "default_quantity", deserialize_with = "lenient_i32")]
    pub quantity: i32,
    #[serde(default, deserialize_with = "lenient_f32")]
    pub unit_price: f32,
}

fn empty_item_id() -> Option<String> {
    Some(String::new())
}

fn default_quantity() -> i32 {
    1
}

fn lenient_i32<'de, D: Deserializer<'de>>(d: D) -> Result<i32, D::Error> {
    use serde::de::Error;
    let out_of_range = || D::Error::custom("Numeric value out of range of int");
    match Value::deserialize(d)? {
        Value::Null => Ok(0),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i32::try_from(i).map_err(|_| out_of_range()),
            None => {
                let f = n.as_f64().unwrap_or(f64::NAN);
                if f.is_finite()
                    && f.trunc() >= f64::from(i32::MIN)
                    && f.trunc() <= f64::from(i32::MAX)
                {
                    Ok(f.trunc() as i32)
                } else {
                    Err(out_of_range())
                }
            }
        },
        Value::String(s) if s.trim().is_empty() => Ok(0),
        Value::String(s) => s.trim().parse::<i32>().map_err(|_| {
            D::Error::custom(format!(
                "Can not deserialize value of type int from String \"{s}\""
            ))
        }),
        other => Err(D::Error::custom(format!(
            "Can not deserialize value of type int from {other}"
        ))),
    }
}

fn lenient_f32<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    use serde::de::Error;
    match Value::deserialize(d)? {
        Value::Null => Ok(0.0),
        Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0) as f32),
        Value::String(s) if s.trim().is_empty() => Ok(0.0),
        Value::String(s) => s.trim().parse::<f32>().map_err(|_| {
            D::Error::custom(format!(
                "Can not deserialize value of type float from String \"{s}\""
            ))
        }),
        other => Err(D::Error::custom(format!(
            "Can not deserialize value of type float from {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> ItemRequest {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn defaults_match_java_entity() {
        let r = parse("{}");
        assert_eq!(r.item_id.as_deref(), Some(""));
        assert_eq!(r.quantity, 1);
        assert_eq!(r.unit_price, 0.0);
        assert!(r.id.is_none());
    }

    #[test]
    fn coercions_match_jackson() {
        let r = parse(r#"{"itemId":"a","quantity":"5","unitPrice":"2.5","other":true}"#);
        assert_eq!((r.quantity, r.unit_price), (5, 2.5));
        let r = parse(r#"{"itemId":null,"quantity":2.7,"unitPrice":null}"#);
        assert_eq!((r.item_id, r.quantity, r.unit_price), (None, 2, 0.0));
        assert!(serde_json::from_str::<ItemRequest>(r#"{"quantity":3000000000}"#).is_err());
        assert!(serde_json::from_str::<ItemRequest>(r#"[1]"#).is_err());
    }

    #[test]
    fn item_json_shape_and_float_formatting() {
        let item = Item {
            id: Id::parse("579f227698689ebf2bf1cd31"),
            item_id: "sock".into(),
            quantity: 2,
            unit_price: 9.989_999_771_118_164_f64 as f32,
        };
        assert_eq!(
            serde_json::to_string(&item).unwrap(),
            r#"{"id":"579f227698689ebf2bf1cd31","itemId":"sock","quantity":2,"unitPrice":9.99}"#
        );
        let whole = Item {
            unit_price: 18.0,
            ..item
        };
        assert!(serde_json::to_string(&whole)
            .unwrap()
            .ends_with(r#""unitPrice":18.0}"#));
    }

    #[test]
    fn ids_follow_spring_conversion() {
        assert!(matches!(Id::parse("579f227698689ebf2bf1cd31"), Id::Oid(_)));
        assert_eq!(Id::parse("not-an-oid"), Id::Str("not-an-oid".into()));
    }
}
