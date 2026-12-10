//! Reader for dealer sites built on D2C Media.
//!
//! The used search page (`/used/search.html`) is rendered on the server: every vehicle is an
//! `li.carBoxWrapper` card in the HTML, 36 per page, and the next page is linked with
//! `rel="next"`. No JavaScript is needed.
//!
//! Some sites list their dealer group's shared inventory. Each card's `div.carBoxOuter` carries a
//! `data-owner` store ID, which the dealer's `stores` setting filters on.

use std::collections::HashSet;

use anyhow::{Context, Result, bail};
use scraper::{ElementRef, Html, Selector};
use url::Url;

use crate::config::Dealer;
use crate::fetch::Fetcher;
use crate::listing::{Listing, parse_number};

/// The vehicles on one search results page, and the link to the next page if there is one.
#[derive(Debug)]
pub struct Page {
    pub listings: Vec<Listing>,
    pub next: Option<Url>,
}

/// Follows the dealer's search pages from the first to the last and returns every vehicle.
pub fn collect(fetcher: &mut Fetcher, dealer: &Dealer) -> Result<Vec<Listing>> {
    let mut listings = Vec::new();
    let mut visited = HashSet::new();
    let mut next = Some(Url::parse(&dealer.inventory_url)?);
    while let Some(url) = next {
        if !visited.insert(url.clone()) {
            bail!("{url} links back to a page already read");
        }
        let html = fetcher.get(url.as_str())?;
        let page = parse_page(&html, &url, dealer).with_context(|| format!("parsing {url}"))?;
        listings.extend(page.listings);
        next = page.next;
    }
    Ok(listings)
}

/// Parses one search results page. `page_url` is where the page came from, used to turn its
/// relative links into full URLs.
///
/// A page with no vehicle cards is an error: it most likely means the site's layout changed, and
/// returning an empty list would hide that.
pub fn parse_page(html: &str, page_url: &Url, dealer: &Dealer) -> Result<Page> {
    let document = Html::parse_document(html);
    let cards: Vec<ElementRef> = document.select(&selector("li.carBoxWrapper")).collect();
    if cards.is_empty() {
        bail!("no vehicle cards found");
    }
    let mut listings = Vec::new();
    for card in cards {
        if let Some(store) = store_name(card, dealer) {
            listings.push(parse_card(card, page_url, store)?);
        }
    }
    let next = document
        .select(&selector(r#"a[rel="next"]"#))
        .next()
        .and_then(|link| link.value().attr("href"))
        .map(|href| page_url.join(href))
        .transpose()?;
    Ok(Page { listings, next })
}

/// The dealer name to record for `card`, or `None` if the card belongs to a store the dealer's
/// `stores` setting leaves out.
fn store_name<'a>(card: ElementRef, dealer: &'a Dealer) -> Option<&'a str> {
    if dealer.stores.is_empty() {
        return Some(&dealer.name);
    }
    let owner = card
        .select(&selector("div.carBoxOuter"))
        .next()?
        .value()
        .attr("data-owner")?;
    dealer.stores.get(owner).map(String::as_str)
}

fn parse_card(card: ElementRef, page_url: &Url, dealer: &str) -> Result<Listing> {
    let data = card
        .select(&selector(r#"input[name="vehicledata"]"#))
        .next()
        .context("vehicle card without its vehicledata input")?;
    let attr = |name: &str| {
        data.value()
            .attr(name)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(String::from)
    };
    let href = card
        .select(&selector("a.carTitle"))
        .next()
        .and_then(|link| link.value().attr("href"))
        .context("vehicle card without a title link")?;

    Ok(Listing {
        dealer: dealer.to_string(),
        url: page_url.join(href)?.to_string(),
        vin: attr("data-vin"),
        stock_number: attr("data-stock-number"),
        year: attr("data-year").and_then(|year| year.parse().ok()),
        make: attr("data-make").context("vehicle card without a make")?,
        model: attr("data-model").context("vehicle card without a model")?,
        trim: first_text(card, "span.divTrim"),
        km: first_text(card, "span.s-km").and_then(|km| parse_number(&km)),
        price: first_text(card, ".carPrice span.p-base").and_then(|price| parse_number(&price)),
        drivetrain: labelled_value(card, "Drive train:"),
        body: labelled_value(card, "Category:"),
        condition: attr("data-condition"),
        days_on_lot: None,
        price_rating: None,
    })
}

/// Text of the first element matching `css` inside `card`, trimmed. `None` if absent or blank.
fn first_text(card: ElementRef, css: &str) -> Option<String> {
    let element = card.select(&selector(css)).next()?;
    let text = element.text().collect::<String>().trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Value from the card's details tooltip, where each row is a `div.box-lc` holding a label span
/// and a value span, e.g. `Drive train:` / `All-wheel drive`.
fn labelled_value(card: ElementRef, label: &str) -> Option<String> {
    let span = selector("span");
    card.select(&selector("div.box-lc")).find_map(|row| {
        let mut spans = row.select(&span).map(|s| s.text().collect::<String>());
        let row_label = spans.next()?;
        if row_label.trim() != label {
            return None;
        }
        Some(spans.next()?.trim().to_string())
    })
}

fn selector(css: &str) -> Selector {
    Selector::parse(css).expect("selectors in this file are valid CSS")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::config::Platform;

    const DODGE_PAGE_1: &str = include_str!("../../tests/fixtures/d2c/dodge-city-used-p1.html");
    const DODGE_PAGE_5: &str = include_str!("../../tests/fixtures/d2c/dodge-city-used-p5.html");
    const KIA_PAGE_1: &str = include_str!("../../tests/fixtures/d2c/kia-of-saskatoon-used-p1.html");

    fn dealer(name: &str, stores: &[(&str, &str)]) -> Dealer {
        Dealer {
            name: name.into(),
            platform: Platform::D2cMedia,
            inventory_url: "https://www.example.com/used/search.html".into(),
            stores: stores
                .iter()
                .map(|(id, name)| (id.to_string(), name.to_string()))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    fn parse(html: &str) -> Page {
        let url = Url::parse("https://www.dodgecityauto.com/used/search.html").unwrap();
        parse_page(html, &url, &dealer("Dodge City Auto", &[])).unwrap()
    }

    #[test]
    fn reads_every_card_on_a_full_page() {
        assert_eq!(parse(DODGE_PAGE_1).listings.len(), 36);
    }

    #[test]
    fn reads_all_fields_of_a_card() {
        let first = &parse(DODGE_PAGE_1).listings[0];
        let expected = Listing {
            dealer: "Dodge City Auto".into(),
            url: "https://www.dodgecityauto.com/used/2005-Ford-Freestyle-id14638700.html".into(),
            vin: Some("1FMDK041X5GA24153".into()),
            stock_number: Some("K4037B".into()),
            year: Some(2005),
            make: "Ford".into(),
            model: "Freestyle".into(),
            trim: Some("SE | AWD | Bucket Seats | 3rd Row Seats".into()),
            km: Some(233_377),
            price: Some(6_998),
            drivetrain: Some("All-wheel drive".into()),
            body: Some("Cars".into()),
            condition: Some("USED".into()),
            days_on_lot: None,
            price_rating: None,
        };
        assert_eq!(first, &expected);
    }

    #[test]
    fn next_page_link_becomes_a_full_url() {
        let next = parse(DODGE_PAGE_1).next.unwrap();
        assert_eq!(
            next.as_str(),
            "https://www.dodgecityauto.com/inventory/a1b21q1-10x0-0-0.html"
        );
    }

    #[test]
    fn last_page_has_no_next_link() {
        let page = parse(DODGE_PAGE_5);
        assert_eq!(page.listings.len(), 5);
        assert!(page.next.is_none());
    }

    #[test]
    fn call_for_pricing_gives_no_price() {
        let page = parse(DODGE_PAGE_5);
        let demo = page
            .listings
            .iter()
            .find(|l| l.vin.as_deref() == Some("1C6SRFHP7VN562000"))
            .unwrap();
        assert_eq!(demo.price, None);
        assert!(demo.km.is_some());
    }

    #[test]
    fn page_without_cards_is_an_error() {
        let url = Url::parse("https://www.dodgecityauto.com/used/search.html").unwrap();
        let empty = "<html><body></body></html>";
        assert!(parse_page(empty, &url, &dealer("Dodge City Auto", &[])).is_err());
    }

    #[test]
    fn group_inventory_keeps_only_listed_stores_under_their_names() {
        let url = Url::parse("https://www.kiaofsaskatoon.com/used/search.html").unwrap();
        let kia = dealer("Kia of Saskatoon", &[("5410", "Kia of Saskatoon (store)")]);
        let page = parse_page(KIA_PAGE_1, &url, &kia).unwrap();
        assert_eq!(page.listings.len(), 33);
        assert!(
            page.listings
                .iter()
                .all(|l| l.dealer == "Kia of Saskatoon (store)")
        );
    }

    #[test]
    fn group_inventory_without_stores_setting_keeps_everything() {
        let url = Url::parse("https://www.kiaofsaskatoon.com/used/search.html").unwrap();
        let page = parse_page(KIA_PAGE_1, &url, &dealer("Kia of Saskatoon", &[])).unwrap();
        assert_eq!(page.listings.len(), 36);
    }

    #[test]
    fn page_of_only_other_stores_is_not_an_error() {
        let url = Url::parse("https://www.kiaofsaskatoon.com/used/search.html").unwrap();
        let none_kept = dealer("Kia of Saskatoon", &[("1", "Nobody")]);
        let page = parse_page(KIA_PAGE_1, &url, &none_kept).unwrap();
        assert!(page.listings.is_empty());
    }
}
