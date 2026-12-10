//! Reader for dealer sites built on LeadBox.
//!
//! The site publishes its whole inventory, new and used, as one JSON file at
//! `/wp-content/uploads/data/inventory.json`. Records carry no page URL, but the site's listing
//! URLs follow `/view/{condition}-{year}-{make}-{model}-{id}/`, lowercased, with every run of other
//! characters turned into `-` (matched all 17 listings on SMP Chev's used page, 2026-12-08).

use anyhow::{Context, Result};
use serde::Deserialize;
use url::Url;

use crate::config::Dealer;
use crate::fetch::Fetcher;
use crate::listing::Listing;

pub fn collect(fetcher: &mut Fetcher, dealer: &Dealer) -> Result<Vec<Listing>> {
    let json = fetcher.get(&dealer.inventory_url)?;
    let site = Url::parse(&dealer.inventory_url)?;
    parse_inventory(&json, &dealer.name, &site)
        .with_context(|| format!("parsing {}", dealer.inventory_url))
}

/// Parses the inventory file and returns its used vehicles. `site` is any URL on the dealer's
/// site; listing URLs are built on it.
pub fn parse_inventory(json: &str, dealer: &str, site: &Url) -> Result<Vec<Listing>> {
    let inventory: Inventory = serde_json::from_str(json)?;
    inventory
        .vehicles
        .into_iter()
        .filter(|vehicle| vehicle.condition == "Used")
        .map(|vehicle| vehicle.into_listing(dealer, site))
        .collect()
}

#[derive(Deserialize)]
struct Inventory {
    vehicles: Vec<Vehicle>,
}

/// The fields of one inventory record that are used.
#[derive(Deserialize)]
struct Vehicle {
    id: u64,
    condition: String,
    vin: Option<String>,
    stocknumber: Option<String>,
    /// Sent as text, e.g. `"2018"`.
    year: Option<String>,
    make: String,
    model: String,
    trim: Option<String>,
    mileage: Option<f64>,
    /// Matched the schema.org offer price on the site's listing page (checked 2026-12-08).
    price: Option<f64>,
    drivetrain: Option<String>,
    bodystyle: Option<String>,
    /// Days in inventory.
    age: Option<u32>,
}

impl Vehicle {
    fn into_listing(self, dealer: &str, site: &Url) -> Result<Listing> {
        let year = self.year.as_deref().and_then(|y| y.trim().parse().ok());
        let slug = slugify(&format!(
            "{} {} {} {} {}",
            self.condition,
            self.year.as_deref().unwrap_or(""),
            self.make,
            self.model,
            self.id
        ));
        let non_empty = |text: Option<String>| text.filter(|t| !t.trim().is_empty());
        Ok(Listing {
            dealer: dealer.to_string(),
            url: site.join(&format!("/view/{slug}/"))?.to_string(),
            vin: non_empty(self.vin),
            stock_number: non_empty(self.stocknumber),
            year,
            make: self.make,
            model: self.model,
            trim: non_empty(self.trim),
            km: self.mileage.map(|km| km.round() as u32),
            price: self
                .price
                .filter(|price| *price > 0.0)
                .map(|price| price.round() as u32),
            drivetrain: non_empty(self.drivetrain),
            body: non_empty(self.bodystyle),
            condition: Some(self.condition),
            days_on_lot: self.age,
            price_rating: None,
        })
    }
}

/// Lowercases `text` and replaces every run of characters other than `a-z` and `0-9` with `-`.
fn slugify(text: &str) -> String {
    let mut slug = String::new();
    for c in text.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_end_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVENTORY: &str = include_str!("../../tests/fixtures/leadbox/smp-chev-inventory.json");

    fn parse() -> Vec<Listing> {
        let site = Url::parse("https://www.smpchev.ca/wp-content/uploads/data/inventory.json");
        parse_inventory(INVENTORY, "SMP Chev", &site.unwrap()).unwrap()
    }

    #[test]
    fn keeps_only_used_vehicles() {
        assert_eq!(parse().len(), 228);
    }

    #[test]
    fn reads_all_fields_of_a_vehicle() {
        let listings = parse();
        let sonic = listings
            .iter()
            .find(|l| l.vin.as_deref() == Some("1G1JD6SH0J4109186"))
            .unwrap();
        let expected = Listing {
            dealer: "SMP Chev".into(),
            url: "https://www.smpchev.ca/view/used-2018-chevrolet-sonic-40546/".into(),
            vin: Some("1G1JD6SH0J4109186".into()),
            stock_number: Some("8430B".into()),
            year: Some(2018),
            make: "Chevrolet".into(),
            model: "Sonic".into(),
            trim: Some("LT".into()),
            km: Some(158_910),
            price: Some(10_249),
            drivetrain: Some("FWD".into()),
            body: Some("Hatchback".into()),
            condition: Some("Used".into()),
            days_on_lot: Some(49),
            price_rating: None,
        };
        assert_eq!(sonic, &expected);
    }

    #[test]
    fn slugify_joins_words_with_single_dashes() {
        assert_eq!(
            slugify("Used 2024 Chevrolet Silverado 1500 41234"),
            "used-2024-chevrolet-silverado-1500-41234"
        );
        assert_eq!(
            slugify("Used 2020 GMC Sierra 2500HD  / Crew 9"),
            "used-2020-gmc-sierra-2500hd-crew-9"
        );
    }
}
