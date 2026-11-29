use bson::oid::ObjectId;
use serde::{Deserialize, Serialize};

/// Cart item as exposed by the HTTP API.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    #[serde(rename = "id", skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub item_id: String,
    pub quantity: i32,
    pub unit_price: f32,
}

impl Item {
    pub fn new(item_id: String, quantity: i32, unit_price: f32) -> Self {
        Self {
            id: Some(ObjectId::new().to_hex()),
            item_id,
            quantity,
            unit_price,
        }
    }

    /// Match the Java FoundItem semantics: compare by catalogue itemId.
    pub fn matches_key(&self, key: &str) -> bool {
        self.item_id == key || self.id.as_deref() == Some(key)
    }
}

/// Request body for POST/PATCH item endpoints (id optional).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub item_id: String,
    #[serde(default = "default_quantity")]
    pub quantity: i32,
    #[serde(default)]
    pub unit_price: f32,
}

fn default_quantity() -> i32 {
    1
}

/// Shopping cart document stored in MongoDB and returned by GET /carts/{id}.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cart {
    #[serde(rename = "_id", skip_serializing, default)]
    pub oid: Option<ObjectId>,
    pub customer_id: String,
    #[serde(default)]
    pub items: Vec<Item>,
}

impl Cart {
    pub fn new(customer_id: String) -> Self {
        Self {
            oid: None,
            customer_id,
            items: Vec::new(),
        }
    }

    pub fn find_item(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.matches_key(key))
    }

    pub fn find_item_mut(&mut self, key: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.matches_key(key))
    }
}

/// Response shape for GET /carts/{customerId}.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CartResponse {
    pub customer_id: String,
    pub items: Vec<Item>,
}

impl From<Cart> for CartResponse {
    fn from(cart: Cart) -> Self {
        Self {
            customer_id: cart.customer_id,
            items: cart.items,
        }
    }
}

/// One entry in the /health payload.
///
/// Field names match the legacy Java HealthCheck JSON (`service`, `status`, `date`)
/// so the Sock Shop healthcheck.rb keeps working. The task brief's
/// serviceName/time aliases are not used by the live Java contract.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthCheck {
    pub service: String,
    pub status: String,
    pub date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResponse {
    pub health: Vec<HealthCheck>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_matches_item_id_or_mongo_id() {
        let item = Item {
            id: Some("abc123".into()),
            item_id: "sock-1".into(),
            quantity: 1,
            unit_price: 9.99,
        };
        assert!(item.matches_key("sock-1"));
        assert!(item.matches_key("abc123"));
        assert!(!item.matches_key("other"));
    }

    #[test]
    fn cart_json_shape() {
        let cart = Cart {
            oid: None,
            customer_id: "cust-1".into(),
            items: vec![Item::new("sock-1".into(), 2, 12.99)],
        };
        let json = serde_json::to_value(CartResponse::from(cart)).unwrap();
        assert_eq!(json["customerId"], "cust-1");
        assert!(json["items"].is_array());
        assert_eq!(json["items"][0]["itemId"], "sock-1");
        assert_eq!(json["items"][0]["quantity"], 2);
    }
}
