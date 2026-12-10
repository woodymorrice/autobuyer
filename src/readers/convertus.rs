//! Reader for dealer sites built on Convertus (WordPress "Achilles" theme).
//!
//! The used inventory page embeds the site's settings (`inventoryId`, `vmsApiUrl`, `pluginsUrl`).
//! The browser then fetches vehicles from the VMS API through a proxy on the dealer's own site,
//! `{pluginsUrl}/convertus-vms/include/php/ajax-vehicles.php?endpoint=<API URL>&action=vms_data`,
//! which returns JSON, up to 100 vehicles per page.
//!
//! Some sites return their dealer group's whole inventory. Each vehicle names its store and city,
//! so only vehicles in the configured city are kept, under the store's own name.

use std::collections::HashSet;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use url::Url;

use crate::config::{Area, Dealer};
use crate::fetch::Fetcher;
use crate::listing::Listing;

const PAGE_SIZE: usize = 100;
const MAX_PAGES: u32 = 50;

/// Settings read from the used inventory page, needed to call the inventory API.
#[derive(Debug, PartialEq)]
pub struct SiteSettings {
    pub inventory_id: String,
    pub api_url: String,
    pub plugins_url: String,
}

/// One page of API results: the vehicles kept, how many the page held before the city filter,
/// and how many the API says exist in total.
#[derive(Debug)]
pub struct Page {
    pub listings: Vec<Listing>,
    pub vehicles_on_page: usize,
    pub total: usize,
}

/// Reads every page of the dealer's used inventory.
///
/// The API's ordering is not stable between requests: a vehicle can appear on two pages, so
/// repeats are dropped by URL, and occasionally another vehicle is missed.
pub fn collect(fetcher: &mut Fetcher, dealer: &Dealer, area: &Area) -> Result<Vec<Listing>> {
    let site = Url::parse(&dealer.inventory_url)?;
    let html = fetcher.get(site.as_str())?;
    let settings = parse_site_settings(&html)
        .with_context(|| format!("reading site settings from {}", dealer.inventory_url))?;

    let mut listings = Vec::new();
    let mut seen_urls = HashSet::new();
    let mut vehicles_read = 0;
    for page_number in 1..=MAX_PAGES {
        let url = page_url(&settings, page_number)?;
        let json = fetcher.get(url.as_str())?;
        let page = parse_page(&json, &area.city, &site)
            .with_context(|| format!("parsing page {page_number} of {}", dealer.name))?;
        vehicles_read += page.vehicles_on_page;
        for listing in page.listings {
            if seen_urls.insert(listing.url.clone()) {
                listings.push(listing);
            }
        }
        if page.vehicles_on_page == 0 || vehicles_read >= page.total {
            return Ok(listings);
        }
    }
    bail!("stopped after {MAX_PAGES} pages without reaching the end")
}

pub fn parse_site_settings(html: &str) -> Result<SiteSettings> {
    let value = |key: &str| embedded_string(html, key).with_context(|| format!("no {key} found"));
    Ok(SiteSettings {
        inventory_id: value("inventoryId")?,
        api_url: value("vmsApiUrl")?,
        plugins_url: value("pluginsUrl")?,
    })
}

/// URL of one page of used vehicles, requested through the dealer site's proxy.
pub fn page_url(settings: &SiteSettings, page_number: u32) -> Result<Url> {
    let endpoint = format!(
        "{}filtering/?cp={}&ln=en&sc=used&pc={PAGE_SIZE}&pg={page_number}",
        settings.api_url, settings.inventory_id
    );
    let mut url = Url::parse(&format!(
        "{}/convertus-vms/include/php/ajax-vehicles.php",
        settings.plugins_url
    ))?;
    url.query_pairs_mut()
        .append_pair("endpoint", &endpoint)
        .append_pair("action", "vms_data");
    Ok(url)
}

/// Parses one page of API results, keeping vehicles whose store is in `city`. `site` is the page
/// the results were requested from: relative vehicle links are completed with its address.
pub fn parse_page(json: &str, city: &str, site: &Url) -> Result<Page> {
    let page: ApiPage = serde_json::from_str(json)?;
    let vehicles_on_page = page.results.len();
    let listings = page
        .results
        .into_iter()
        .filter(|vehicle| {
            let store_city = vehicle.company_data.company_city.as_deref().unwrap_or("");
            store_city.trim().eq_ignore_ascii_case(city)
        })
        .map(|vehicle| vehicle.into_listing(site))
        .collect();
    Ok(Page {
        listings,
        vehicles_on_page,
        total: page.summary.total_vehicles,
    })
}

/// `vdp_url` repaired when the site's address was set up with a tracking query in it. Subaru of
/// Saskatoon sends `https://<site>/?utm_source=...dealer-info/vehicles/...`, which opens the home
/// page; the site address plus the `/vehicles/...` part opens the vehicle (checked 2026-12-08).
///
/// Incomplete URLs are completed: some stores in a group feed have only a path
/// (`/vehicles/...`), which opens the vehicle on the site the feed came from (checked on Saskatoon
/// North Hyundai's site, 2026-12-09), and some have no `https://`.
///
/// Well-formed URLs are returned unchanged.
fn vehicle_page_url(vdp_url: String, site: &Url) -> String {
    let vdp_url = if vdp_url.starts_with('/') {
        site.join(&vdp_url).map_or(vdp_url, String::from)
    } else if !vdp_url.contains("://") {
        format!("https://{vdp_url}")
    } else {
        vdp_url
    };
    let Ok(url) = Url::parse(&vdp_url) else {
        return vdp_url;
    };
    if url.path().contains("/vehicles/") {
        return vdp_url;
    }
    match vdp_url.find("/vehicles/") {
        Some(start) => format!(
            "{}{}",
            url.origin().ascii_serialization(),
            &vdp_url[start..]
        ),
        None => vdp_url,
    }
}

/// Finds `"key":"value"` in the page's embedded settings and returns the value, with JSON's
/// escaped slashes (`\/`) restored.
fn embedded_string(html: &str, key: &str) -> Option<String> {
    let marker = format!("\"{key}\":\"");
    let start = html.find(&marker)? + marker.len();
    let length = html[start..].find('"')?;
    let value = html[start..start + length].replace("\\/", "/");
    (!value.is_empty()).then_some(value)
}

#[derive(Deserialize)]
struct ApiPage {
    summary: Summary,
    results: Vec<ApiVehicle>,
}

#[derive(Deserialize)]
struct Summary {
    total_vehicles: usize,
}

/// The fields of one API vehicle that are used. Numbers are read as `f64` in case a site sends
/// decimals.
#[derive(Deserialize)]
struct ApiVehicle {
    vin: Option<String>,
    stock_number: Option<String>,
    year: Option<u16>,
    make: String,
    model: String,
    trim: Option<String>,
    sale_class: Option<String>,
    drive_train: Option<String>,
    body_style: Option<String>,
    odometer: Option<f64>,
    /// The price the site shows: it matched the visible price on Saskatoon Mitsubishi's vehicle
    /// pages and the schema.org offer price on Jubilee Ford's (checked 2026-12-08). Other price
    /// fields (`sale_price`, `final_price`) disagreed with both. 0 means no price.
    asking_price: Option<f64>,
    days_on_lot: Option<u32>,
    vdp_url: String,
    company_data: Company,
}

#[derive(Deserialize)]
struct Company {
    company_name: String,
    company_city: Option<String>,
}

impl ApiVehicle {
    fn into_listing(self, site: &Url) -> Listing {
        let non_empty = |text: Option<String>| text.filter(|t| !t.trim().is_empty());
        Listing {
            dealer: self.company_data.company_name,
            url: vehicle_page_url(self.vdp_url, site),
            vin: non_empty(self.vin),
            stock_number: non_empty(self.stock_number),
            year: self.year,
            make: self.make,
            model: self.model,
            trim: non_empty(self.trim),
            km: self.odometer.map(|km| km.round() as u32),
            price: self
                .asking_price
                .filter(|price| *price > 0.0)
                .map(|price| price.round() as u32),
            drivetrain: non_empty(self.drive_train),
            body: non_empty(self.body_style),
            condition: non_empty(self.sale_class),
            days_on_lot: self.days_on_lot,
            price_rating: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS_PAGE: &str =
        include_str!("../../tests/fixtures/convertus/jubilee-ford-used.html");
    const JUBILEE_P1: &str =
        include_str!("../../tests/fixtures/convertus/jubilee-ford-used-p1.json");
    const CARGET_P2: &str = include_str!("../../tests/fixtures/convertus/carget-used-p2.json");
    const HYUNDAI_GROUP_P1: &str =
        include_str!("../../tests/fixtures/convertus/saskatoon-north-hyundai-used-p1.json");
    const SUBARU_P1: &str =
        include_str!("../../tests/fixtures/convertus/subaru-of-saskatoon-used-p1.json");

    fn site() -> Url {
        Url::parse("https://www.example.com/vehicles/used/").unwrap()
    }

    #[test]
    fn reads_site_settings_from_inventory_page() {
        let settings = parse_site_settings(SETTINGS_PAGE).unwrap();
        assert_eq!(
            settings,
            SiteSettings {
                inventory_id: "4029".into(),
                api_url: "https://vms.prod.convertus.rocks/api/".into(),
                plugins_url: "https://www.jubileeford.com/wp-content/plugins".into(),
            }
        );
    }

    #[test]
    fn page_url_wraps_api_request_in_site_proxy() {
        let settings = parse_site_settings(SETTINGS_PAGE).unwrap();
        let url = page_url(&settings, 2).unwrap();
        assert_eq!(
            url.path(),
            "/wp-content/plugins/convertus-vms/include/php/ajax-vehicles.php"
        );
        let endpoint = url
            .query_pairs()
            .find(|(key, _)| key == "endpoint")
            .unwrap()
            .1;
        assert_eq!(
            endpoint,
            "https://vms.prod.convertus.rocks/api/filtering/?cp=4029&ln=en&sc=used&pc=100&pg=2"
        );
    }

    #[test]
    fn reads_all_fields_of_a_vehicle() {
        let page = parse_page(JUBILEE_P1, "Saskatoon", &site()).unwrap();
        let f150 = page
            .listings
            .iter()
            .find(|l| l.vin.as_deref() == Some("1FTFW1E8XPFC45893"))
            .unwrap();
        let expected = Listing {
            dealer: "Jubilee Ford".into(),
            url: "https://www.jubileeford.com/vehicles/2023/Ford/F%20150/SASKATOON/SK/70995336/\
                  ?sale_class=Used"
                .into(),
            vin: Some("1FTFW1E8XPFC45893".into()),
            stock_number: Some("F-T5893".into()),
            year: Some(2023),
            make: "Ford".into(),
            model: "F-150".into(),
            trim: Some("LARIAT".into()),
            km: Some(126_105),
            price: Some(50_999),
            drivetrain: Some("4x4".into()),
            body: Some("Truck".into()),
            condition: Some("Used".into()),
            days_on_lot: Some(114),
            price_rating: None,
        };
        assert_eq!(f150, &expected);
    }

    #[test]
    fn page_reports_its_size_and_total() {
        let page = parse_page(CARGET_P2, "Saskatoon", &site()).unwrap();
        assert_eq!(page.vehicles_on_page, 76);
        assert_eq!(page.total, 176);
        assert_eq!(page.listings.len(), 76);
    }

    #[test]
    fn group_inventory_keeps_only_vehicles_in_the_city() {
        let page = parse_page(HYUNDAI_GROUP_P1, "Saskatoon", &site()).unwrap();
        assert_eq!(page.vehicles_on_page, 100);
        // Saskatoon stores on this page: DriveNation 11, FFUN Cars 10, Saskatoon Volkswagen 9,
        // Saskatoon North Hyundai 5, Saskatoon South Hyundai 5, Kia of Saskatoon 1.
        assert_eq!(page.listings.len(), 41);
        assert!(
            page.listings
                .iter()
                .any(|l| l.dealer == "Saskatoon South Hyundai")
        );
    }

    #[test]
    fn zero_asking_price_means_no_price() {
        let page = parse_page(HYUNDAI_GROUP_P1, "Yorkton", &site()).unwrap();
        let all_prices_positive = page.listings.iter().all(|l| l.price != Some(0));
        assert!(all_prices_positive);
    }

    #[test]
    fn subaru_vehicle_url_with_tracking_query_is_repaired() {
        let page = parse_page(SUBARU_P1, "Saskatoon", &site()).unwrap();
        assert_eq!(page.listings.len(), 5);
        assert_eq!(
            page.listings[0].url,
            "https://www.subaruofsaskatoon.ca/vehicles/2015/Subaru/Forester/Saskatoon/SK/\
             70990196/?sale_class=Used"
        );
        assert!(page.listings.iter().all(|l| !l.url.contains("utm_source")));
    }

    #[test]
    fn group_store_vehicle_url_without_site_address_is_completed() {
        let page = parse_page(HYUNDAI_GROUP_P1, "Saskatoon", &site()).unwrap();
        assert!(page.listings.iter().all(|l| Url::parse(&l.url).is_ok()));
        assert_eq!(
            vehicle_page_url("/vehicles/2020/Audi/SQ7/Saskatoon/SK/1/".into(), &site()),
            "https://www.example.com/vehicles/2020/Audi/SQ7/Saskatoon/SK/1/"
        );
    }

    #[test]
    fn vehicle_url_without_https_gets_it() {
        assert_eq!(
            vehicle_page_url("other.com/vehicles/2023/Jeep/1/".into(), &site()),
            "https://other.com/vehicles/2023/Jeep/1/"
        );
    }

    #[test]
    fn well_formed_vehicle_url_is_unchanged() {
        let url = "https://www.jubileeford.com/vehicles/2023/Ford/F%20150/SASKATOON/SK/70995336/\
                   ?sale_class=Used";
        assert_eq!(vehicle_page_url(url.into(), &site()), url);
    }
}
