//! Collecting from many dealers in one run, shared by the CLI and the GUI.

use std::collections::{HashMap, HashSet};

use anyhow::Result;

use crate::config::{Config, Dealer, ListingRules, Platform};
use crate::criteria::Exclusions;
use crate::db::{Database, SaveSummary};
use crate::fetch::Fetcher;
use crate::listing::Listing;
use crate::readers;
use crate::readers::autotrader::{self, Detail};
use crate::vpic;

/// Km below this are not used to match vehicles across sources: demo units share low readings.
pub const MIN_KM_FOR_MATCHING: u32 = 1_000;

/// Reading Autotrader vehicle pages stops for the run after this many failures in a row: the site
/// is most likely refusing requests.
const MAX_DETAIL_FAILURES_IN_A_ROW: usize = 5;

/// How collecting from one dealer went: the number of vehicles read, or the error.
#[derive(Debug, Clone)]
pub struct DealerOutcome {
    pub dealer: String,
    pub result: Result<usize, String>,
}

/// A listing together with the name of the `config.toml` dealer entry it was collected from.
#[derive(Debug, Clone, PartialEq)]
pub struct Sourced {
    pub source: String,
    pub listing: Listing,
}

#[derive(Debug, Clone, Default)]
pub struct Collection {
    pub listings: Vec<Sourced>,
    pub outcomes: Vec<DealerOutcome>,
    /// Vehicles dropped because an earlier source already had them.
    pub duplicates: usize,
    /// Vehicles dropped by the criteria's `[exclude]` rules.
    pub excluded: usize,
    /// Autotrader vehicle pages read in this run, by listing URL.
    pub details: Vec<(String, Detail)>,
    /// Autotrader vehicle pages that could not be read; they are tried again next run.
    pub detail_failures: usize,
}

/// Progress reports passed to the caller while collecting.
pub enum Event<'a> {
    Started(&'a Dealer),
    Finished(&'a DealerOutcome),
    /// Reading this many Autotrader vehicle pages.
    ReadingDetails(usize),
    /// Decoding this many new VINs.
    DecodingVins(usize),
}

/// What one collect-and-save run did.
#[derive(Debug)]
pub struct Run {
    pub outcomes: Vec<DealerOutcome>,
    /// Vehicles kept after removing duplicates.
    pub collected: usize,
    pub duplicates: usize,
    pub excluded: usize,
    pub details_read: usize,
    pub detail_failures: usize,
    pub saved: SaveSummary,
    /// How many new VINs were decoded, or why decoding failed. A failure does not fail the run;
    /// the VINs are tried again next run.
    pub decoded: Result<usize, String>,
}

impl Run {
    /// One-line summary, e.g. for a status line.
    pub fn summary(&self) -> String {
        let decoded = match &self.decoded {
            Ok(count) => format!("{count} VINs decoded."),
            Err(error) => format!("VIN decoding failed: {error}"),
        };
        let failed = match self.detail_failures {
            0 => String::new(),
            count => format!(", {count} failed"),
        };
        format!(
            "Collected {} vehicles ({} duplicates across sources removed, {} excluded by your \
             criteria): {} new, {} price changes. {} Autotrader vehicle pages read{failed}. \
             {decoded}",
            self.collected,
            self.duplicates,
            self.excluded,
            self.saved.new_vehicles,
            self.saved.price_changes,
            self.details_read
        )
    }
}

/// Collects from `dealers`, leaving out vehicles `exclude` rules out, records the result,
/// timestamped now, in the database named in `config`, then decodes VINs not decoded before.
pub fn collect_and_save(
    config: &Config,
    exclude: &Exclusions,
    dealers: &[Dealer],
    mut on_event: impl FnMut(Event),
) -> Result<Run> {
    let mut database = Database::open(&config.storage.database)?;
    let known_details = database.autotrader_details()?;
    let collection = collect_all(config, exclude, dealers, &known_details, &mut on_event)?;
    let saved = database.save(chrono::Local::now().naive_local(), &collection)?;
    let decoded = decode_new_vins(config, &mut database, on_event).map_err(|e| format!("{e:#}"));
    Ok(Run {
        collected: collection.listings.len(),
        duplicates: collection.duplicates,
        excluded: collection.excluded,
        details_read: collection.details.len(),
        detail_failures: collection.detail_failures,
        outcomes: collection.outcomes,
        saved,
        decoded,
    })
}

fn decode_new_vins(
    config: &Config,
    database: &mut Database,
    mut on_event: impl FnMut(Event),
) -> Result<usize> {
    let vins = database.vins_to_decode()?;
    if vins.is_empty() {
        return Ok(0);
    }
    on_event(Event::DecodingVins(vins.len()));
    let mut fetcher = Fetcher::new(&config.fetch)?;
    let decodes = vpic::decode(&mut fetcher, &config.vin_decoding, &vins)?;
    database.save_decodes(chrono::Local::now().naive_local(), &decodes)?;
    Ok(decodes.len())
}

/// Collects from each dealer in turn. A dealer that fails is recorded in the outcomes and the
/// run goes on. Listings with a skipped model or ruled out by `exclude` are dropped, placeholder
/// prices are removed, and a vehicle found by more than one source is kept once, from the first. Autotrader listings get
/// their VINs from their own pages: `known_details` holds the pages read in earlier runs.
pub fn collect_all(
    config: &Config,
    exclude: &Exclusions,
    dealers: &[Dealer],
    known_details: &HashMap<String, Detail>,
    mut on_event: impl FnMut(Event),
) -> Result<Collection> {
    let mut fetcher = Fetcher::new(&config.fetch)?;
    let mut listings = Vec::new();
    let mut outcomes = Vec::new();
    let mut details = Vec::new();
    let mut detail_failures = 0;
    let mut excluded = 0;
    for dealer in dealers {
        on_event(Event::Started(dealer));
        let result = match readers::collect(&mut fetcher, dealer, &config.area) {
            Ok(found) => {
                let mut kept: Vec<Listing> = found
                    .into_iter()
                    .filter(|listing| !is_skipped(listing, &config.listings))
                    .collect();
                let before = kept.len();
                kept.retain(|listing| !exclude.excludes(listing, listing.drive()));
                excluded += before - kept.len();
                if matches!(dealer.platform, Platform::Autotrader) {
                    let to_read = detail_pages_to_read(
                        &kept,
                        &listings,
                        known_details,
                        config.autotrader_details.max_pages_per_run,
                    );
                    if !to_read.is_empty() {
                        on_event(Event::ReadingDetails(to_read.len()));
                    }
                    let (read, failures) = read_detail_pages(&mut fetcher, to_read);
                    add_details(&mut kept, &read, known_details);
                    details.extend(read);
                    detail_failures += failures;
                }
                let count = kept.len();
                listings.extend(kept.into_iter().map(|listing| Sourced {
                    source: dealer.name.clone(),
                    listing: without_placeholder_price(listing, config.listings.min_price),
                }));
                Ok(count)
            }
            Err(error) => Err(format!("{error:#}")),
        };
        outcomes.push(DealerOutcome {
            dealer: dealer.name.clone(),
            result,
        });
        on_event(Event::Finished(outcomes.last().expect("just pushed")));
    }
    let (listings, duplicates) = dedupe(listings);
    Ok(Collection {
        listings,
        outcomes,
        duplicates,
        excluded,
        details,
        detail_failures,
    })
}

/// URLs of the Autotrader `listings` whose own pages should be read: those not read in an earlier
/// run (`known`) and not already found by an `earlier` source in this run, at most `limit`.
pub fn detail_pages_to_read(
    listings: &[Listing],
    earlier: &[Sourced],
    known: &HashMap<String, Detail>,
    limit: usize,
) -> Vec<String> {
    let earlier_keys: HashSet<String> = earlier
        .iter()
        .flat_map(|sourced| match_keys(&sourced.listing))
        .collect();
    listings
        .iter()
        .filter(|listing| !known.contains_key(&listing.url))
        .filter(|listing| {
            !match_keys(listing)
                .iter()
                .any(|key| earlier_keys.contains(key))
        })
        .map(|listing| listing.url.clone())
        .take(limit)
        .collect()
}

/// Reads each page in `urls`, returning the details read and how many pages failed. Stops early
/// after [`MAX_DETAIL_FAILURES_IN_A_ROW`] failures in a row.
fn read_detail_pages(fetcher: &mut Fetcher, urls: Vec<String>) -> (HashMap<String, Detail>, usize) {
    let mut read = HashMap::new();
    let mut failures = 0;
    let mut failures_in_a_row = 0;
    for url in urls {
        match autotrader::fetch_detail(fetcher, &url) {
            Ok(detail) => {
                read.insert(url, detail);
                failures_in_a_row = 0;
            }
            Err(_) => {
                failures += 1;
                failures_in_a_row += 1;
                if failures_in_a_row == MAX_DETAIL_FAILURES_IN_A_ROW {
                    break;
                }
            }
        }
    }
    (read, failures)
}

/// Gives each listing what its own page gave, from the pages just `read` or read in earlier runs
/// (`known`).
fn add_details(
    listings: &mut [Listing],
    read: &HashMap<String, Detail>,
    known: &HashMap<String, Detail>,
) {
    for listing in listings {
        let url = &listing.url;
        if let Some(detail) = read.get(url).or_else(|| known.get(url)) {
            apply_detail(listing, detail);
        }
    }
}

/// Gives `listing` the VIN from its own page, if the search result had none.
pub fn apply_detail(listing: &mut Listing, detail: &Detail) {
    if listing.vin.is_none() {
        listing.vin = detail.vin.clone();
    }
}

/// Whether `listing` has one of `rules.skip_models` and no body type in `rules.keep_bodies`.
pub fn is_skipped(listing: &Listing, rules: &ListingRules) -> bool {
    let model = listing.model.trim();
    let body = listing.body.as_deref().unwrap_or("").to_lowercase();
    rules
        .skip_models
        .iter()
        .any(|skipped| skipped.eq_ignore_ascii_case(model))
        && !rules
            .keep_bodies
            .iter()
            .any(|kept| body.contains(&kept.to_lowercase()))
}

/// `listing` with its price removed if it is below `min_price`.
pub fn without_placeholder_price(mut listing: Listing, min_price: u32) -> Listing {
    if listing.price.is_some_and(|price| price < min_price) {
        listing.price = None;
    }
    listing
}

/// Keeps the first listing of each vehicle and returns the kept listings and how many were
/// dropped. Two listings are the same vehicle if they share a listing URL, a VIN, or the same
/// year, make and exact km (at least [`MIN_KM_FOR_MATCHING`]); the last rule catches sources
/// without VINs.
pub fn dedupe(listings: Vec<Sourced>) -> (Vec<Sourced>, usize) {
    let before = listings.len();
    let mut seen = HashSet::new();
    let kept: Vec<Sourced> = listings
        .into_iter()
        .filter(|sourced| {
            let keys = match_keys(&sourced.listing);
            let already_seen = keys.iter().any(|key| seen.contains(key));
            seen.extend(keys);
            !already_seen
        })
        .collect();
    let dropped = before - kept.len();
    (kept, dropped)
}

/// Whether two listings are the same vehicle by the rules [`dedupe`] uses.
pub fn same_vehicle(a: &Listing, b: &Listing) -> bool {
    let keys = match_keys(a);
    match_keys(b).iter().any(|key| keys.contains(key))
}

fn match_keys(listing: &Listing) -> Vec<String> {
    let mut keys = vec![format!("url:{}", listing.url)];
    if let Some(vin) = &listing.vin {
        keys.push(format!("vin:{}", vin.to_ascii_uppercase()));
    }
    if let (Some(year), Some(km)) = (listing.year, listing.km)
        && km >= MIN_KM_FOR_MATCHING
    {
        keys.push(format!("ykm:{year}:{}:{km}", listing.make.to_lowercase()));
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sourced(source: &str, vin: Option<&str>, year: u16, make: &str, km: u32) -> Sourced {
        Sourced {
            source: source.into(),
            listing: Listing {
                dealer: source.into(),
                url: format!("https://example.com/{source}"),
                vin: vin.map(String::from),
                stock_number: None,
                year: Some(year),
                make: make.into(),
                model: "Model".into(),
                trim: None,
                km: Some(km),
                price: None,
                drivetrain: None,
                body: None,
                condition: None,
                days_on_lot: None,
                price_rating: None,
            },
        }
    }

    #[test]
    fn detail_pages_are_read_only_for_new_listings_no_dealer_site_has() {
        let dealer_site = vec![sourced("dealer", Some("VIN1"), 2020, "Ford", 50_000)];
        let at_same_car = sourced("at-same", None, 2020, "Ford", 50_000).listing;
        let at_read_before = sourced("at-old", None, 2019, "Kia", 80_000).listing;
        let at_new = sourced("at-new", None, 2018, "Kia", 90_000).listing;
        let at_new_too = sourced("at-new-too", None, 2017, "Kia", 95_000).listing;
        let known = HashMap::from([(at_read_before.url.clone(), Detail::default())]);
        let listings = [at_same_car, at_read_before, at_new, at_new_too];

        let to_read = detail_pages_to_read(&listings, &dealer_site, &known, 10);
        assert_eq!(
            to_read,
            [
                "https://example.com/at-new",
                "https://example.com/at-new-too"
            ]
        );

        let limited = detail_pages_to_read(&listings, &dealer_site, &known, 1);
        assert_eq!(limited, ["https://example.com/at-new"]);
    }

    #[test]
    fn detail_vin_fills_in_only_a_missing_vin() {
        let detail = Detail {
            vin: Some("FROMPAGE".into()),
            ..Detail::default()
        };
        let mut without = sourced("a", None, 2020, "Ford", 50_000).listing;
        apply_detail(&mut without, &detail);
        assert_eq!(without.vin.as_deref(), Some("FROMPAGE"));

        let mut with = sourced("b", Some("OWN"), 2020, "Ford", 50_000).listing;
        apply_detail(&mut with, &detail);
        assert_eq!(with.vin.as_deref(), Some("OWN"));
    }

    fn sources(listings: &[Sourced]) -> Vec<&str> {
        listings.iter().map(|s| s.source.as_str()).collect()
    }

    #[test]
    fn unspecified_model_is_skipped_unless_it_is_an_suv() {
        let rules = ListingRules {
            min_price: 100,
            skip_models: vec!["Unspecified".into()],
            keep_bodies: vec!["SUV".into()],
        };
        let mut listing = sourced("a", None, 2017, "Infiniti", 1).listing;
        listing.model = "unspecified".into();
        listing.body = Some("Others".into());
        assert!(is_skipped(&listing, &rules));
        listing.body = Some("SUV".into());
        assert!(!is_skipped(&listing, &rules));
        listing.model = "QX70".into();
        listing.body = None;
        assert!(!is_skipped(&listing, &rules));
    }

    #[test]
    fn same_vin_is_kept_once_case_ignored() {
        let (kept, dropped) = dedupe(vec![
            sourced("a", Some("VIN1"), 2020, "Kia", 10_000),
            sourced("b", Some("vin1"), 2020, "Kia", 99_999),
        ]);
        assert_eq!(sources(&kept), ["a"]);
        assert_eq!(dropped, 1);
    }

    #[test]
    fn listing_without_vin_matches_on_year_make_and_km() {
        let (kept, _) = dedupe(vec![
            sourced("dealer site", Some("VIN1"), 2019, "GMC", 162_208),
            sourced("autotrader", None, 2019, "gmc", 162_208),
            sourced("other car", None, 2019, "GMC", 162_209),
        ]);
        assert_eq!(sources(&kept), ["dealer site", "other car"]);
    }

    #[test]
    fn placeholder_price_is_removed() {
        let mut listing = sourced("a", None, 2020, "Kia", 5_000).listing;
        listing.price = Some(1);
        assert_eq!(without_placeholder_price(listing.clone(), 100).price, None);
        listing.price = Some(2_995);
        assert_eq!(without_placeholder_price(listing, 100).price, Some(2_995));
    }

    #[test]
    fn same_url_without_vin_or_km_is_kept_once() {
        let mut first = sourced("autotrader", None, 2026, "Kia", 0);
        first.listing.year = None;
        let (kept, _) = dedupe(vec![first.clone(), first]);
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn low_km_does_not_match_vehicles() {
        let (kept, _) = dedupe(vec![
            sourced("demo 1", None, 2026, "Kia", 10),
            sourced("demo 2", None, 2026, "Kia", 10),
        ]);
        assert_eq!(kept.len(), 2);
    }
}
