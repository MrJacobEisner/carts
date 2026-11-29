use crate::error::{AppError, AppResult};
use crate::models::{Cart, Item};
use futures::TryStreamExt;
use mongodb::bson::{doc, oid::ObjectId};
use mongodb::options::ReplaceOptions;
use mongodb::{Client, Collection, Database};

#[derive(Clone)]
pub struct CartStore {
    carts: Collection<Cart>,
    client: Client,
}

impl CartStore {
    pub async fn connect(uri: &str) -> AppResult<Self> {
        let client = Client::with_uri_str(uri)
            .await
            .map_err(AppError::Db)?;
        let db: Database = client.database("data");
        Ok(Self {
            carts: db.collection::<Cart>("cart"),
            client,
        })
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    /// GET-or-create cart for a customer (Java CartResource.value behaviour).
    pub async fn get_or_create(&self, customer_id: &str) -> AppResult<Cart> {
        if let Some(cart) = self.find_by_customer(customer_id).await? {
            return Ok(cart);
        }
        let cart = Cart::new(customer_id.to_string());
        self.carts.insert_one(&cart).await?;
        self.find_by_customer(customer_id)
            .await?
            .ok_or_else(|| AppError::Internal("failed to create cart".into()))
    }

    pub async fn find_by_customer(&self, customer_id: &str) -> AppResult<Option<Cart>> {
        Ok(self
            .carts
            .find_one(doc! { "customerId": customer_id })
            .await?)
    }

    pub async fn save(&self, cart: &Cart) -> AppResult<()> {
        let filter = doc! { "customerId": &cart.customer_id };
        let opts = ReplaceOptions::builder().upsert(true).build();
        self.carts.replace_one(filter, cart).with_options(opts).await?;
        Ok(())
    }

    pub async fn delete(&self, customer_id: &str) -> AppResult<()> {
        self.carts
            .delete_many(doc! { "customerId": customer_id })
            .await?;
        Ok(())
    }

    pub async fn add_item(&self, customer_id: &str, item: Item) -> AppResult<Item> {
        let mut cart = self.get_or_create(customer_id).await?;
        if let Some(existing) = cart.find_item_mut(&item.item_id) {
            existing.quantity += 1;
            let updated = existing.clone();
            self.save(&cart).await?;
            return Ok(updated);
        }
        let created = item;
        cart.items.push(created.clone());
        self.save(&cart).await?;
        Ok(created)
    }

    pub async fn update_item(
        &self,
        customer_id: &str,
        item_id: &str,
        quantity: i32,
        unit_price: Option<f32>,
    ) -> AppResult<()> {
        let mut cart = self.get_or_create(customer_id).await?;
        let item = cart
            .find_item_mut(item_id)
            .ok_or_else(|| AppError::Internal("Cannot find item in cart".into()))?;
        item.quantity = quantity;
        // Java ItemResource.merge only updates quantity; optionally accept price too.
        if let Some(price) = unit_price {
            item.unit_price = price;
        }
        self.save(&cart).await?;
        Ok(())
    }

    pub async fn remove_item(&self, customer_id: &str, item_key: &str) -> AppResult<()> {
        let mut cart = self.get_or_create(customer_id).await?;
        let before = cart.items.len();
        cart.items.retain(|i| !i.matches_key(item_key));
        if cart.items.len() == before {
            return Err(AppError::Internal("Cannot find item in cart".into()));
        }
        self.save(&cart).await?;
        Ok(())
    }

    /// Merge session cart items into customer cart, then delete the session cart.
    /// Matches Java CartResource.merge: append each session item (no coalesce).
    pub async fn merge(&self, customer_id: &str, session_id: &str) -> AppResult<()> {
        let session = self.get_or_create(session_id).await?;
        let mut customer = self.get_or_create(customer_id).await?;
        for item in session.items {
            customer.items.push(item);
        }
        self.save(&customer).await?;
        self.delete(session_id).await?;
        Ok(())
    }

    pub async fn ping(&self) -> bool {
        self.client
            .database("data")
            .run_command(doc! { "buildInfo": 1 })
            .await
            .is_ok()
    }

    /// Seed helper used by integration / load tests.
    pub async fn seed_cart(&self, customer_id: &str, items: Vec<Item>) -> AppResult<Cart> {
        let mut cart = Cart::new(customer_id.to_string());
        cart.oid = Some(ObjectId::new());
        cart.items = items;
        self.save(&cart).await?;
        self.get_or_create(customer_id).await
    }

    pub async fn list_all_customer_ids(&self) -> AppResult<Vec<String>> {
        let mut cursor = self.carts.find(doc! {}).await?;
        let mut ids = Vec::new();
        while let Some(cart) = cursor.try_next().await? {
            ids.push(cart.customer_id);
        }
        Ok(ids)
    }
}
