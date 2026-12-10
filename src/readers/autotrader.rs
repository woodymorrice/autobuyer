//! Reader for Autotrader.ca search results.
//!
//! A search page embeds its results as JSON in `<script id="__NEXT_DATA__">`, about 20 listings
//! per page, with the page count alongside. Pages are requested by setting `page=` on the search
//! URL from the config. Listings name their seller and city, so private sellers and other cities
//! are dropped. Search results carry no VIN, body type or drivetrain.
//!
//! Body type and drivetrain come from searching once per choice instead: the page lists the
//! search's body types and drivetrains (`taxonomy.bodyType`, `taxonomy.drivetrain`), and the search
//! URL takes them as `body=` and `dtrain=` (names found in the site's search code and confirmed
//! live, 2026-12-09). The body-type searches together return every listing of the plain search
//! (2,872 = 2,872 on 2026-12-09), so they replace it; each listing is labelled with the body type
//! and drivetrain searches it appeared in. Listings in no drivetrain search keep no drivetrain.
//!
//! The search must use a fixed sort such as `sort=price`. With the default order, results
//! reshuffle between page requests: on 2026-12-08 a 3,040-result search returned 40 listings twice
//! and never showed 40 others.
//!
//! A vehicle's own page (`parse_detail`) embeds the same kind of JSON with more fields. Its VIN is
//! only in the Carfax link: dealers who give a free Carfax report get a report link without the
//! VIN (`vhr.carfax.ca/?id=...`), the others a link to buy one (`carfax.ca/order?vin=...`). In a
//! sample of 40 pages on 2026-12-09, 22 had a VIN, 14 a free report link, and 27 Autotrader's
//! median price for comparable vehicles.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail};
use scraper::{Html, Selector};
use serde::Deserialize;
use url::Url;

use crate::config::{Area, Dealer};
use crate::fetch::Fetcher;
use crate::listing::{Listing, parse_number};

const MAX_PAGES: u32 = 400;

/// The listings kept from one search page, how many pages the search has, and the body types
/// and drivetrains it can be narrowed to.
#[derive(Debug)]
pub struct Page {
    pub listings: Vec<Listing>,
    pub page_count: u32,
    pub body_types: Vec<Choice>,
    pub drivetrains: Vec<Choice>,
}

/// One choice in a search filter: Autotrader's label (e.g. `SUV`, `4x4`) and the value the search
/// URL takes (e.g. `14`, `X`).
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub label: String,
    pub value: String,
}

pub fn collect(fetcher: &mut Fetcher, dealer: &Dealer, area: &Area) -> Result<Vec<Listing>> {
    let search = Url::parse(&dealer.inventory_url)?;
    let first = parse_page(&fetcher.get(page_url(&search, 1).as_str())?, &area.city)
        .context("parsing Autotrader page 1")?;
    if first.body_types.is_empty() {
        return crawl(fetcher, &search, &area.city);
    }
    let mut by_body = Vec::new();
    for body in &first.body_types {
        let narrowed = with_parameter(&search, "body", &body.value);
        by_body.push((body.label.clone(), crawl(fetcher, &narrowed, &area.city)?));
    }
    let mut by_drivetrain = Vec::new();
    for drivetrain in &first.drivetrains {
        let narrowed = with_parameter(&search, "dtrain", &drivetrain.value);
        by_drivetrain.push((
            drivetrain.label.clone(),
            crawl(fetcher, &narrowed, &area.city)?,
        ));
    }
    Ok(label_listings(by_body, by_drivetrain))
}

/// Every listing found by the body-type searches, once, labelled with its body type and with the
/// drivetrain of the drivetrain search it appeared in, if any. Each search is given as its label
/// and the listings it returned.
pub fn label_listings(
    by_body: Vec<(String, Vec<Listing>)>,
    by_drivetrain: Vec<(String, Vec<Listing>)>,
) -> Vec<Listing> {
    let mut drivetrains: HashMap<String, String> = HashMap::new();
    for (label, listings) in by_drivetrain {
        for listing in listings {
            drivetrains
                .entry(listing.url)
                .or_insert_with(|| label.clone());
        }
    }
    let mut seen = HashSet::new();
    let mut labelled = Vec::new();
    for (label, listings) in by_body {
        for mut listing in listings {
            if seen.insert(listing.url.clone()) {
                listing.body = Some(label.clone());
                listing.drivetrain = drivetrains.get(&listing.url).cloned();
                labelled.push(listing);
            }
        }
    }
    labelled
}

/// Every page of one search.
fn crawl(fetcher: &mut Fetcher, search: &Url, city: &str) -> Result<Vec<Listing>> {
    let mut listings = Vec::new();
    let mut page_number = 1;
    loop {
        let url = page_url(search, page_number);
        let html = fetcher.get(url.as_str())?;
        let page =
            parse_page(&html, city).with_context(|| format!("parsing Autotrader page {url}"))?;
        listings.extend(page.listings);
        if page_number >= page.page_count {
            return Ok(listings);
        }
        page_number += 1;
        if page_number > MAX_PAGES {
            bail!("stopped after {MAX_PAGES} pages without reaching the end of {search}");
        }
    }
}

/// `search` with its `page` parameter set to `page_number`, other parameters kept.
pub fn page_url(search: &Url, page_number: u32) -> Url {
    with_parameter(search, "page", &page_number.to_string())
}

/// `url` with the query parameter `key` set to `value`, replacing any earlier value.
fn with_parameter(url: &Url, key: &str, value: &str) -> Url {
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| k != key)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let mut changed = url.clone();
    changed
        .query_pairs_mut()
        .clear()
        .extend_pairs(kept)
        .append_pair(key, value);
    changed
}

pub fn parse_page(html: &str, city: &str) -> Result<Page> {
    let data: NextData = serde_json::from_str(&next_data_json(html)?)?;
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
    let choices = |options: Option<Vec<ApiChoice>>| {
        options
            .unwrap_or_default()
            .into_iter()
            .map(ApiChoice::into_choice)
            .collect()
    };
    Ok(Page {
        listings,
        page_count: results.number_of_pages,
        body_types: choices(results.taxonomy.body_type),
        drivetrains: choices(results.taxonomy.drivetrain),
    })
}

/// What a vehicle's own Autotrader page adds to its search result.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detail {
    /// Taken from the Carfax link to buy a report; absent when the dealer gives a free one.
    pub vin: Option<String>,
    /// Autotrader's `median` price for comparable vehicles; absent when it has too few.
    pub median_price: Option<u32>,
    /// The page's Carfax link: a free report, or where to buy one.
    pub carfax_url: Option<String>,
}

pub fn fetch_detail(fetcher: &mut Fetcher, url: &str) -> Result<Detail> {
    parse_detail(&fetcher.get(url)?).with_context(|| format!("parsing {url}"))
}

pub fn parse_detail(html: &str) -> Result<Detail> {
    let data: DetailData = serde_json::from_str(&next_data_json(html)?)?;
    let details = data.props.page_props.listing_details;
    let carfax_url = details
        .vehicle_report
        .and_then(|report| report.carfax)
        .and_then(|carfax| carfax.report_url_en)
        .filter(|url| !url.trim().is_empty());
    Ok(Detail {
        vin: carfax_url.as_deref().and_then(vin_from_carfax_url),
        median_price: details
            .prices
            .and_then(|prices| prices.public)
            .and_then(|public| public.median)
            .map(|median| median.round() as u32),
        carfax_url,
    })
}

/// The `vin` parameter of a Carfax link, if it is 17 letters and digits.
fn vin_from_carfax_url(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let (_, vin) = url.query_pairs().find(|(key, _)| key == "vin")?;
    let vin = vin.trim().to_ascii_uppercase();
    (vin.len() == 17 && vin.chars().all(|c| c.is_ascii_alphanumeric())).then_some(vin)
}

/// The JSON inside the page's `<script id="__NEXT_DATA__">`.
fn next_data_json(html: &str) -> Result<String> {
    let document = Html::parse_document(html);
    let selector = Selector::parse("script#__NEXT_DATA__").expect("valid CSS");
    Ok(document
        .select(&selector)
        .next()
        .context("no __NEXT_DATA__ script on the page")?
        .text()
        .collect())
}

#[derive(Deserialize)]
struct DetailData {
    props: DetailProps,
}

#[derive(Deserialize)]
struct DetailProps {
    #[serde(rename = "pageProps")]
    page_props: DetailPageProps,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetailPageProps {
    listing_details: ListingDetails,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListingDetails {
    vehicle_report: Option<VehicleReport>,
    prices: Option<DetailPrices>,
}

#[derive(Deserialize)]
struct VehicleReport {
    carfax: Option<Carfax>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Carfax {
    report_url_en: Option<String>,
}

#[derive(Deserialize)]
struct DetailPrices {
    public: Option<PublicPrice>,
}

#[derive(Deserialize)]
struct PublicPrice {
    median: Option<f64>,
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
    #[serde(default)]
    taxonomy: Taxonomy,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Taxonomy {
    body_type: Option<Vec<ApiChoice>>,
    drivetrain: Option<Vec<ApiChoice>>,
}

/// Values are numbers for body types and letters for drivetrains.
#[derive(Deserialize)]
struct ApiChoice {
    label: String,
    value: serde_json::Value,
}

impl ApiChoice {
    fn into_choice(self) -> Choice {
        let value = match self.value {
            serde_json::Value::String(text) => text,
            other => other.to_string(),
        };
        Choice {
            label: self.label,
            value,
        }
    }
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
    price_evaluation: Option<u8>,
}

/// Autotrader's label for a `priceEvaluation` number. The numbers are from the site's code (1
/// VeryGood, 2 Good, 3 Fair, 4 SomewhatExpensive, 5 Expensive, 0 none; autotrader.ca shows only
/// 1 to 4) and the labels from its English page text ("Great Price", "Good Price", "Fair Price",
/// "Above Average price"), checked 2026-12-09. Search results and vehicle pages agreed on all 9
/// listings compared.
fn price_rating_label(evaluation: u8) -> Option<&'static str> {
    match evaluation {
        1 => Some("Great"),
        2 => Some("Good"),
        3 => Some("Fair"),
        4 => Some("Above average"),
        _ => None,
    }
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
            body: None,
            condition: non_empty(self.vehicle.offer_type),
            days_on_lot: None,
            price_rating: self
                .price
                .price_evaluation
                .and_then(price_rating_label)
                .map(String::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST_PAGE: &str = include_str!("../../tests/fixtures/autotrader/saskatoon-used-p1.html");
    const LAST_PAGE: &str =
        include_str!("../../tests/fixtures/autotrader/saskatoon-used-p152.html");
    const DETAIL_WITH_VIN: &str =
        include_str!("../../tests/fixtures/autotrader/detail-with-vin.html");
    const DETAIL_WITH_FREE_CARFAX: &str =
        include_str!("../../tests/fixtures/autotrader/detail-with-free-carfax.html");

    #[test]
    fn price_ratings_outside_the_ones_autotrader_ca_shows_have_no_label() {
        assert_eq!(price_rating_label(1), Some("Great"));
        assert_eq!(price_rating_label(4), Some("Above average"));
        assert_eq!(price_rating_label(0), None);
        assert_eq!(price_rating_label(5), None);
    }

    #[test]
    fn detail_page_gives_vin_from_carfax_order_link() {
        let detail = parse_detail(DETAIL_WITH_VIN).unwrap();
        assert_eq!(detail.vin.as_deref(), Some("3GNAXXEGXRL200244"));
        assert_eq!(detail.median_price, Some(23_600));
        assert!(
            detail
                .carfax_url
                .unwrap()
                .starts_with("https://www.carfax.ca/order?vin=")
        );
    }

    #[test]
    fn detail_page_with_free_carfax_report_has_no_vin() {
        let detail = parse_detail(DETAIL_WITH_FREE_CARFAX).unwrap();
        assert_eq!(detail.vin, None);
        assert_eq!(detail.median_price, Some(39_600));
        assert!(
            detail
                .carfax_url
                .unwrap()
                .starts_with("https://vhr.carfax.ca/?id=")
        );
    }

    #[test]
    fn carfax_link_without_a_proper_vin_gives_none() {
        assert_eq!(
            vin_from_carfax_url("https://www.carfax.ca/order?vin=ABC"),
            None
        );
        assert_eq!(vin_from_carfax_url("not a url"), None);
        assert_eq!(
            vin_from_carfax_url("https://www.carfax.ca/order?report=x&vin=3gnaxueg1rl179233"),
            Some("3GNAXUEG1RL179233".to_string())
        );
    }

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
            body: None,
            condition: Some("U".into()),
            days_on_lot: None,
            price_rating: Some("Great".into()),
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

    #[test]
    fn page_lists_body_types_and_drivetrains() {
        let page = parse_page(FIRST_PAGE, "Saskatoon").unwrap();
        let suv = Choice {
            label: "SUV".into(),
            value: "14".into(),
        };
        assert!(page.body_types.contains(&suv));
        assert_eq!(page.body_types.len(), 9);
        let values: Vec<&str> = page.drivetrains.iter().map(|c| c.value.as_str()).collect();
        assert_eq!(values, ["A", "F", "R", "X"]);
        assert_eq!(page.drivetrains[3].label, "4x4");
    }

    #[test]
    fn listings_are_labelled_by_the_searches_they_appear_in() {
        let all = parse_page(FIRST_PAGE, "Saskatoon").unwrap().listings;
        let (suvs, trucks) = (all[..3].to_vec(), all[3..5].to_vec());
        let labelled = label_listings(
            vec![
                ("SUV".into(), suvs.clone()),
                ("Pick-up Truck".into(), trucks.clone()),
                ("Others".into(), suvs[..1].to_vec()),
            ],
            vec![("4x4".into(), vec![suvs[1].clone(), trucks[0].clone()])],
        );
        assert_eq!(labelled.len(), 5);
        let body: Vec<Option<&str>> = labelled.iter().map(|l| l.body.as_deref()).collect();
        let (suv, truck) = (Some("SUV"), Some("Pick-up Truck"));
        assert_eq!(body, [suv, suv, suv, truck, truck]);
        let drive: Vec<Option<&str>> = labelled.iter().map(|l| l.drivetrain.as_deref()).collect();
        assert_eq!(drive, [None, Some("4x4"), None, Some("4x4"), None]);
        assert_eq!(labelled[1].drive(), Some(crate::listing::Drive::FourWd));
    }
}
