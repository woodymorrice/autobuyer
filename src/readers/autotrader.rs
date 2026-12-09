//! Reader for Autotrader.ca search results.
//!
//! A search page embeds its results as JSON in `<script id="__NEXT_DATA__">`, about 20 listings
//! per page, with the page count alongside. Pages are requested by setting `page=` on the search
//! URL from the config. Listings name their seller and city, so private sellers and other cities
//! are dropped. Search results carry no VIN or drivetrain.
//!
//! The search must use a fixed sort such as `sort=price`. With the default order, results
//! reshuffle between page requests: on 2026-12-08 a 3,040-result search returned 40 listings twice
//! and never showed 40 others.

use anyhow::{Context, Result, bail};
use scraper::{Html, Selector};
use serde::Deserialize;
use url::Url;

use crate::config::{Area, Dealer};
use crate::fetch::Fetcher;
use crate::listing::{Listing, parse_number};

const MAX_PAGES: u32 = 400;

/// The listings kept from one search page, and how many pages the search has.
#[derive(Debug)]
pub struct Page {
    pub listings: Vec<Listing>,
    pub page_count: u32,
}

pub fn collect(fetcher: &mut Fetcher, dealer: &Dealer, area: &Area) -> Result<Vec<Listing>> {
    let search = Url::parse(&dealer.inventory_url)?;
    let mut listings = Vec::new();
    let mut page_number = 1;
    loop {
        let url = page_url(&search, page_number);
        let html = fetcher.get(url.as_str())?;
        let page = parse_page(&html, &area.city)
            .with_context(|| format!("parsing Autotrader page {page_number}"))?;
        listings.extend(page.listings);
        if page_number >= page.page_count {
            return Ok(listings);
        }
        page_number += 1;
        if page_number > MAX_PAGES {
            bail!("stopped after {MAX_PAGES} pages without reaching the end");
        }
    }
}

/// `search` with its `page` parameter set to `page_number`, other parameters kept.
pub fn page_url(search: &Url, page_number: u32) -> Url {
    let kept: Vec<(String, String)> = search
        .query_pairs()
        .filter(|(key, _)| key != "page")
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let mut url = search.clone();
    url.query_pairs_mut()
        .clear()
        .extend_pairs(kept)
        .append_pair("page", &page_number.to_string());
    url
}

pub fn parse_page(html: &str, city: &str) -> Result<Page> {
    let document = Html::parse_document(html);
    let selector = Selector::parse("script#__NEXT_DATA__").expect("valid CSS");
    let json: String = document
        .select(&selector)
        .next()
        .context("no __NEXT_DATA__ script on the page")?
        .text()
        .collect();
    let data: NextData = serde_json::from_str(&json)?;
    let results = data.props.page_props;
    let listings = results
        .listings
        .into_iter()
        .filter(|listing| listing.seller.kind == "Dealer")
        .filter(|listing| {
            let listing_city = listing.location.city.as_deref().unwrap_or("");
            listing_city.trim().eq_ignore_ascii_case(city)
        })
        .map(SearchListing::into_listing)
        .collect();
    Ok(Page {
        listings,
        page_count: results.number_of_pages,
    })
}

#[derive(Deserialize)]
struct NextData {
    props: Props,
}

#[derive(Deserialize)]
struct Props {
    #[serde(rename = "pageProps")]
    page_props: SearchResults,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchResults {
    listings: Vec<SearchListing>,
    number_of_pages: u32,
}

#[derive(Deserialize)]
struct SearchListing {
    url: String,
    price: Price,
    vehicle: Vehicle,
    location: Location,
    seller: Seller,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Price {
    price_raw: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vehicle {
    make: String,
    model: String,
    model_year: Option<u16>,
    /// Text such as `162,208 km`.
    mileage_in_km: Option<String>,
    /// The dealer's own headline for the vehicle, e.g. `Denali - 6.2L V8 | Rear TV | Bose |`.
    model_version_input: Option<String>,
    /// Autotrader's offer code, kept as is: `U` on almost every used listing; the meaning of the
    /// rarer `A` is not known.
    offer_type: Option<String>,
}

#[derive(Deserialize)]
struct Location {
    city: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Seller {
    /// `Dealer` or `PrivateSeller`.
    #[serde(rename = "type")]
    kind: String,
    company_name: Option<String>,
}

impl SearchListing {
    fn into_listing(self) -> Listing {
        let non_empty = |text: Option<String>| text.filter(|t| !t.trim().is_empty());
        Listing {
            dealer: self.seller.company_name.unwrap_or_default(),
            url: self.url,
            vin: None,
            stock_number: None,
            year: self.vehicle.model_year,
            make: self.vehicle.make,
            model: self.vehicle.model,
            trim: non_empty(self.vehicle.model_version_input).map(|t| t.trim().to_string()),
            km: self.vehicle.mileage_in_km.as_deref().and_then(parse_number),
            price: self
                .price
                .price_raw
                .filter(|price| *price > 0.0)
                .map(|price| price.round() as u32),
            drivetrain: None,
            condition: non_empty(self.vehicle.offer_type),
            days_on_lot: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST_PAGE: &str = include_str!("../../tests/fixtures/autotrader/saskatoon-used-p1.html");
    const LAST_PAGE: &str =
        include_str!("../../tests/fixtures/autotrader/saskatoon-used-p152.html");

    #[test]
    fn keeps_dealer_listings_and_drops_private_sellers() {
        let page = parse_page(FIRST_PAGE, "Saskatoon").unwrap();
        assert_eq!(page.listings.len(), 19);
        assert!(page.listings.iter().all(|l| !l.dealer.is_empty()));
        assert_eq!(page.page_count, 152);
    }

    #[test]
    fn reads_all_fields_of_a_listing() {
        let page = parse_page(FIRST_PAGE, "Saskatoon").unwrap();
        let expected = Listing {
            dealer: "Carget Automotive".into(),
            url: "https://www.autotrader.ca/offers/gmc-yukon-denali-6-2l-v8-rear-tv-bose-7-seats-\
                  gasoline-black-cat_ma2153gr200599va4510mt15052tr11742-1dc55b35-6e34-49fc-a1b8-\
                  a63e29f717eb"
                .into(),
            vin: None,
            stock_number: None,
            year: Some(2019),
            make: "GMC".into(),
            model: "Yukon".into(),
            trim: Some("Denali - 6.2L V8 | Rear TV | Bose | 7 Seats |".into()),
            km: Some(162_208),
            price: Some(37_995),
            drivetrain: None,
            condition: Some("U".into()),
            days_on_lot: None,
        };
        assert_eq!(page.listings[0], expected);
    }

    #[test]
    fn other_cities_are_dropped() {
        let page = parse_page(FIRST_PAGE, "Regina").unwrap();
        assert!(page.listings.is_empty());
    }

    #[test]
    fn last_page_reads_its_partial_results() {
        let page = parse_page(LAST_PAGE, "Saskatoon").unwrap();
        assert_eq!(page.listings.len(), 8);
    }

    #[test]
    fn page_url_replaces_only_the_page_parameter() {
        let search = Url::parse("https://www.autotrader.ca/cars/x?zipr=15&offer=U&page=3").unwrap();
        let url = page_url(&search, 7);
        let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
        let expected = [("zipr", "15"), ("offer", "U"), ("page", "7")]
            .map(|(k, v)| (k.to_string(), v.to_string()));
        assert_eq!(pairs, expected);
    }

    #[test]
    fn page_without_next_data_is_an_error() {
        assert!(parse_page("<html></html>", "Saskatoon").is_err());
    }
}
