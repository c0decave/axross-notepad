//! A small stock-keeping module: items, movements and a report.

use std::collections::BTreeMap;
use std::fmt;

/// Something that is kept in the warehouse.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub sku: String,
    pub name: String,
    pub quantity: u32,
    pub price_cents: u64,
}

#[derive(Debug)]
pub enum Error {
    UnknownSku(String),
    NotEnough { sku: String, wanted: u32, have: u32 },
    Duplicate(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnknownSku(s) => write!(f, "no item with sku {s}"),
            Error::NotEnough { sku, wanted, have } => {
                write!(f, "{sku}: wanted {wanted}, only {have} left")
            }
            Error::Duplicate(s) => write!(f, "sku {s} exists already"),
        }
    }
}

impl std::error::Error for Error {}

/// A change of stock, kept for the report.
#[derive(Clone, Debug)]
pub enum Movement {
    Received { sku: String, quantity: u32 },
    Shipped { sku: String, quantity: u32 },
    Adjusted { sku: String, delta: i64 },
}

#[derive(Default)]
pub struct Inventory {
    items: BTreeMap<String, Item>,
    log: Vec<Movement>,
}

impl Inventory {
    pub fn new() -> Inventory {
        Inventory::default()
    }

    /// Add a new kind of item.
    pub fn add(&mut self, item: Item) -> Result<(), Error> {
        if self.items.contains_key(&item.sku) {
            return Err(Error::Duplicate(item.sku));
        }
        self.items.insert(item.sku.clone(), item);
        Ok(())
    }

    /// Goods came in.
    pub fn receive(&mut self, sku: &str, quantity: u32) -> Result<(), Error> {
        let item = self.items.get_mut(sku).ok_or_else(|| Error::UnknownSku(sku.to_string()))?;
        item.quantity += quantity;
        self.log.push(Movement::Received { sku: sku.to_string(), quantity });
        Ok(())
    }

    /// Goods went out; never more than there is.
    pub fn ship(&mut self, sku: &str, quantity: u32) -> Result<(), Error> {
        let item = self.items.get_mut(sku).ok_or_else(|| Error::UnknownSku(sku.to_string()))?;
        if item.quantity < quantity {
            return Err(Error::NotEnough { sku: sku.to_string(), wanted: quantity, have: item.quantity });
        }
        item.quantity -= quantity;
        self.log.push(Movement::Shipped { sku: sku.to_string(), quantity });
        Ok(())
    }

    // TODO: reservations (stock that is promised but not yet shipped)
    pub fn adjust(&mut self, sku: &str, delta: i64) -> Result<(), Error> {
        let item = self.items.get_mut(sku).ok_or_else(|| Error::UnknownSku(sku.to_string()))?;
        let now = (item.quantity as i64 + delta).max(0);
        item.quantity = now as u32;
        self.log.push(Movement::Adjusted { sku: sku.to_string(), delta });
        Ok(())
    }

    /// The value of everything in stock, in cents.
    pub fn value_cents(&self) -> u64 {
        self.items.values().map(|i| i.quantity as u64 * i.price_cents).sum()
    }

    /// Items with fewer than `limit` pieces left.
    pub fn low_stock(&self, limit: u32) -> Vec<&Item> {
        self.items.values().filter(|i| i.quantity < limit).collect()
    }

    // FIXME: the report should be sorted by value, not by sku
    pub fn report(&self) -> String {
        let mut out = String::new();
        for item in self.items.values() {
            let value = item.quantity as u64 * item.price_cents;
            out.push_str(&format!(
                "{:<8} {:<24} {:>6} {:>10}\n",
                item.sku,
                item.name,
                item.quantity,
                money(value)
            ));
        }
        out.push_str(&format!("{:>40} {:>10}\n", "total", money(self.value_cents())));
        out
    }

    pub fn movements(&self) -> &[Movement] {
        &self.log
    }
}

fn money(cents: u64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stocked() -> Inventory {
        let mut inv = Inventory::new();
        inv.add(Item { sku: "A-1".into(), name: "Bolt M6".into(), quantity: 100, price_cents: 12 }).unwrap();
        inv.add(Item { sku: "B-2".into(), name: "Nut M6".into(), quantity: 5, price_cents: 8 }).unwrap();
        inv
    }

    #[test]
    fn shipping_more_than_there_is_fails() {
        let mut inv = stocked();
        assert!(matches!(inv.ship("B-2", 6), Err(Error::NotEnough { .. })));
        assert!(inv.ship("B-2", 5).is_ok());
    }

    #[test]
    fn value_follows_the_movements() {
        let mut inv = stocked();
        let before = inv.value_cents();
        inv.receive("A-1", 10).unwrap();
        assert_eq!(inv.value_cents(), before + 120);
    }
}
