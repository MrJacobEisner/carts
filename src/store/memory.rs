use std::cmp::Ordering;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use anyhow::Result;
use async_trait::async_trait;

use super::{PageRequest, SortField, Store};
use crate::model::{Cart, Item};

/// In-memory store used by tests and for running without MongoDB. Carts store item ids and
/// resolve them on read, like the `@DBRef` mapping in MongoDB.
#[derive(Default)]
pub struct MemoryStore {
    carts: Mutex<Vec<(String, String, Vec<String>)>>,
    items: Mutex<Vec<Item>>,
    next_id: AtomicU64,
    pub fail: std::sync::atomic::AtomicBool,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn new_id(&self) -> String {
        format!(
            "{:024x}",
            self.next_id.fetch_add(1, AtomicOrdering::Relaxed) + 1
        )
    }

    fn check(&self) -> Result<()> {
        if self.fail.load(AtomicOrdering::Relaxed) {
            anyhow::bail!("store unavailable");
        }
        Ok(())
    }

    pub fn item_count(&self) -> usize {
        self.items.lock().unwrap().len()
    }

    pub fn cart_count(&self) -> usize {
        self.carts.lock().unwrap().len()
    }
}

#[async_trait]
impl Store for MemoryStore {
    async fn find_carts_by_customer_id(&self, customer_id: &str) -> Result<Vec<Cart>> {
        self.check()?;
        let carts = self.carts.lock().unwrap();
        let items = self.items.lock().unwrap();
        Ok(carts
            .iter()
            .filter(|(_, c, _)| c == customer_id)
            .map(|(id, c, refs)| Cart {
                id: Some(id.clone()),
                customer_id: c.clone(),
                items: refs
                    .iter()
                    .filter_map(|r| items.iter().find(|i| i.id.as_ref() == Some(r)).cloned())
                    .collect(),
            })
            .collect())
    }

    async fn save_cart(&self, mut cart: Cart) -> Result<Cart> {
        self.check()?;
        let id = cart.id.clone().unwrap_or_else(|| self.new_id());
        cart.id = Some(id.clone());
        let refs = cart.items.iter().filter_map(|i| i.id.clone()).collect();
        let mut carts = self.carts.lock().unwrap();
        let entry = (id.clone(), cart.customer_id.clone(), refs);
        match carts.iter_mut().find(|(cid, _, _)| *cid == id) {
            Some(existing) => *existing = entry,
            None => carts.push(entry),
        }
        Ok(cart)
    }

    async fn delete_cart(&self, cart: &Cart) -> Result<()> {
        self.check()?;
        self.carts
            .lock()
            .unwrap()
            .retain(|(id, _, _)| Some(id) != cart.id.as_ref());
        Ok(())
    }

    async fn save_item(&self, mut item: Item) -> Result<Item> {
        self.check()?;
        if item.id.is_none() {
            item.id = Some(self.new_id());
        }
        let mut items = self.items.lock().unwrap();
        match items.iter_mut().find(|i| i.id == item.id) {
            Some(existing) => *existing = item.clone(),
            None => items.push(item.clone()),
        }
        Ok(item)
    }

    async fn delete_item(&self, item: &Item) -> Result<()> {
        self.check()?;
        self.items.lock().unwrap().retain(|i| i.id != item.id);
        Ok(())
    }

    async fn find_item(&self, id: &str) -> Result<Option<Item>> {
        self.check()?;
        Ok(self
            .items
            .lock()
            .unwrap()
            .iter()
            .find(|i| i.id.as_deref() == Some(id))
            .cloned())
    }

    async fn find_items(&self, page: &PageRequest) -> Result<(Vec<Item>, u64)> {
        self.check()?;
        let mut items = self.items.lock().unwrap().clone();
        items.sort_by(|a, b| {
            for s in &page.sort {
                let ord = match s.field {
                    SortField::Id => a.id.cmp(&b.id),
                    SortField::ItemId => a.item_id.cmp(&b.item_id),
                    SortField::Quantity => a.quantity.cmp(&b.quantity),
                    SortField::UnitPrice => a
                        .unit_price
                        .partial_cmp(&b.unit_price)
                        .unwrap_or(Ordering::Equal),
                };
                let ord = if s.ascending { ord } else { ord.reverse() };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            Ordering::Equal
        });
        let total = items.len() as u64;
        let content = items
            .into_iter()
            .skip((page.page * page.size) as usize)
            .take(page.size as usize)
            .collect();
        Ok((content, total))
    }

    async fn ping(&self) -> Result<()> {
        self.check()
    }
}
