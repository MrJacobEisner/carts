//! Cart and item entities, with JSON mapping compatible with the original Jackson behaviour.

use serde::Serialize;
use serde::ser::{SerializeStruct, Serializer};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: Option<String>,
    /// `None` only when a client explicitly sends `"itemId": null`, which the Java service rejected
    /// on save with a `ConstraintViolationException`.
    pub item_id: Option<String>,
    pub quantity: i32,
    pub unit_price: f32,
}

impl Default for Item {
    fn default() -> Self {
        Self {
            id: None,
            item_id: Some(String::new()),
            quantity: 1,
            unit_price: 0.0,
        }
    }
}

impl Item {
    pub fn new(item_id: impl Into<String>, quantity: i32, unit_price: f32) -> Self {
        Self {
            id: None,
            item_id: Some(item_id.into()),
            quantity,
            unit_price,
        }
    }

    /// Items are equal when their `itemId`s are equal (mirrors `Item.equals` in the Java service).
    pub fn same_item(&self, other: &Item) -> bool {
        self.item_id == other.item_id
    }

    pub fn with_quantity(&self, quantity: i32) -> Self {
        Self {
            quantity,
            ..self.clone()
        }
    }

    /// Builds an item from a request body the way Jackson did: missing fields keep their defaults
    /// (`itemId=""`, `quantity=1`, `unitPrice=0`), unknown fields are ignored, `null` resets
    /// numbers to zero, and numeric strings are coerced.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| format!("Can not deserialize instance of Item out of {value}"))?;
        let mut item = Item::default();
        if let Some(v) = obj.get("id") {
            item.id = opt_string(v, "id")?;
        }
        if let Some(v) = obj.get("itemId") {
            item.item_id = opt_string(v, "itemId")?;
        }
        if let Some(v) = obj.get("quantity") {
            item.quantity = int_value(v, "quantity")?;
        }
        if let Some(v) = obj.get("unitPrice") {
            item.unit_price = float_value(v, "unitPrice")?;
        }
        Ok(item)
    }
}

fn opt_string(v: &Value, field: &str) -> Result<Option<String>, String> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        Value::Number(n) => Ok(Some(n.to_string())),
        Value::Bool(b) => Ok(Some(b.to_string())),
        _ => Err(format!(
            "Can not deserialize String out of {v} for field '{field}'"
        )),
    }
}

fn int_value(v: &Value, field: &str) -> Result<i32, String> {
    let err = || format!("Can not deserialize value of type int from {v} for field '{field}'");
    match v {
        Value::Null => Ok(0),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .and_then(|i| i32::try_from(i).ok())
            .ok_or_else(err),
        Value::String(s) if s.trim().is_empty() => Ok(0),
        Value::String(s) => s.trim().parse::<i32>().map_err(|_| err()),
        _ => Err(err()),
    }
}

fn float_value(v: &Value, field: &str) -> Result<f32, String> {
    let err = || format!("Can not deserialize value of type float from {v} for field '{field}'");
    match v {
        Value::Null => Ok(0.0),
        Value::Number(n) => n.as_f64().map(|f| f as f32).ok_or_else(err),
        Value::String(s) if s.trim().is_empty() => Ok(0.0),
        Value::String(s) => s.trim().parse::<f32>().map_err(|_| err()),
        _ => Err(err()),
    }
}

/// Serialises as `{"id","itemId","quantity","unitPrice"}`, the shape returned by `/carts/*/items`
/// and consumed by the front-end and the orders service.
impl Serialize for Item {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("Item", 4)?;
        st.serialize_field("id", &self.id)?;
        st.serialize_field("itemId", &self.item_id)?;
        st.serialize_field("quantity", &self.quantity)?;
        st.serialize_field("unitPrice", &JavaFloat(self.unit_price))?;
        st.end()
    }
}

/// Formats an `f32` the way Jackson does for Java floats (always with a fractional part).
pub struct JavaFloat(pub f32);

impl Serialize for JavaFloat {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0.is_finite() {
            // Go through the shortest f32 representation so that values stay e.g. `17.32` even
            // when serialised via `serde_json::Value` (which stores numbers as f64).
            let shortest: f64 = self.0.to_string().parse().unwrap_or(f64::from(self.0));
            s.serialize_f64(shortest)
        } else {
            s.serialize_none()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cart {
    pub id: Option<String>,
    pub customer_id: String,
    pub items: Vec<Item>,
}

impl Cart {
    pub fn new(customer_id: impl Into<String>) -> Self {
        Self {
            id: None,
            customer_id: customer_id.into(),
            items: Vec::new(),
        }
    }

    pub fn find(&self, probe: &Item) -> Option<&Item> {
        self.items.iter().find(|i| i.same_item(probe))
    }

    /// Removes the first item equal to `probe` (`List.remove(Object)` semantics).
    pub fn remove(&mut self, probe: &Item) {
        if let Some(pos) = self.items.iter().position(|i| i.same_item(probe)) {
            self.items.remove(pos);
        }
    }
}

/// `GET /carts/{customerId}` only ever exposed `customerId`.
impl Serialize for Cart {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("Cart", 1)?;
        st.serialize_field("customerId", &self.customer_id)?;
        st.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_match_java() {
        let item = Item::from_json(&json!({})).unwrap();
        assert_eq!(item, Item::default());
        assert_eq!(item.item_id.as_deref(), Some(""));
        assert_eq!(item.quantity, 1);
    }

    #[test]
    fn parses_front_end_payload() {
        let item = Item::from_json(&json!({"itemId": "abc", "unitPrice": 17.32})).unwrap();
        assert_eq!(item, Item::new("abc", 1, 17.32));
    }

    #[test]
    fn coerces_strings_and_ignores_unknown() {
        let item = Item::from_json(
            &json!({"itemId": "q", "quantity": "4", "unitPrice": "1.5", "extra": [1]}),
        )
        .unwrap();
        assert_eq!(item, Item::new("q", 4, 1.5));
        let item = Item::from_json(&json!({"quantity": 2.9, "unitPrice": null})).unwrap();
        assert_eq!((item.quantity, item.unit_price), (2, 0.0));
    }

    #[test]
    fn explicit_null_item_id() {
        let item = Item::from_json(&json!({"itemId": null})).unwrap();
        assert_eq!(item.item_id, None);
    }

    #[test]
    fn rejects_non_objects_and_bad_numbers() {
        assert!(Item::from_json(&json!([1])).is_err());
        assert!(Item::from_json(&json!({"quantity": "x"})).is_err());
        assert!(Item::from_json(&json!({"quantity": true})).is_err());
        assert!(Item::from_json(&json!({"itemId": {}})).is_err());
    }

    #[test]
    fn serialises_like_jackson() {
        let mut item = Item::new("a1", 2, 9.5);
        assert_eq!(
            serde_json::to_string(&item).unwrap(),
            r#"{"id":null,"itemId":"a1","quantity":2,"unitPrice":9.5}"#
        );
        item.id = Some("6b0b".into());
        item.unit_price = 2.0;
        assert_eq!(
            serde_json::to_string(&item).unwrap(),
            r#"{"id":"6b0b","itemId":"a1","quantity":2,"unitPrice":2.0}"#
        );
        item.unit_price = 17.32;
        assert!(
            serde_json::to_string(&item)
                .unwrap()
                .contains(r#""unitPrice":17.32"#)
        );
        assert_eq!(
            serde_json::to_string(&Cart::new("c1")).unwrap(),
            r#"{"customerId":"c1"}"#
        );
    }

    #[test]
    fn cart_find_and_remove_first_match() {
        let mut cart = Cart::new("c");
        cart.items = vec![
            Item::new("a", 1, 1.0),
            Item::new("b", 1, 1.0),
            Item::new("a", 3, 1.0),
        ];
        assert_eq!(cart.find(&Item::new("a", 0, 0.0)).unwrap().quantity, 1);
        cart.remove(&Item::new("a", 0, 0.0));
        assert_eq!(cart.items.len(), 2);
        assert_eq!(cart.find(&Item::new("a", 0, 0.0)).unwrap().quantity, 3);
        cart.remove(&Item::new("zzz", 0, 0.0));
        assert_eq!(cart.items.len(), 2);
    }
}
