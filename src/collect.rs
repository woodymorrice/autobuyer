//! Collecting from many dealers in one run, shared by the CLI and the GUI.

use std::collections::HashSet;

use anyhow::Result;

use crate::config::{Config, Dealer};
use crate::db::{Database, SaveSummary};
use crate::fetch::Fetcher;
use crate::listing::Listing;
use crate::readers;
use crate::vpic;

/// Km below this are not used to match vehicles across sources: demo units share low readings.
pub const MIN_KM_FOR_MATCHING: u32 = 1_000;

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
}

/// Progress reports passed to the caller while collecting.
pub enum Event<'a> {
    Started(&'a Dealer),
    Finished(&'a DealerOutcome),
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
        format!(
            "Collected {} vehicles ({} duplicates across sources removed): {} new, {} price \
             changes. {decoded}",
            self.collected, self.duplicates, self.saved.new_vehicles, self.saved.price_changes
        )
    }
}

/// Collects from `dealers`, records the result, timestamped now, in the database named in
/// `config`, then decodes VINs not decoded before.
pub fn collect_and_save(
    config: &Config,
    dealers: &[Dealer],
    mut on_event: impl FnMut(Event),
) -> Result<Run> {
    let collection = collect_all(config, dealers, &mut on_event)?;
    let mut database = Database::open(&config.storage.database)?;
    let saved = database.save(chrono::Local::now().naive_local(), &collection)?;
    let decoded = decode_new_vins(config, &mut database, on_event).map_err(|e| format!("{e:#}"));
    Ok(Run {
        collected: collection.listings.len(),
        duplicates: collection.duplicates,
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
/// run goes on. Placeholder prices are removed, and a vehicle found by more than one source is
/// kept once, from the first.
pub fn collect_all(
    config: &Config,
    dealers: &[Dealer],
    mut on_event: impl FnMut(Event),
) -> Result<Collection> {
    let mut fetcher = Fetcher::new(&config.fetch)?;
    let mut listings = Vec::new();
    let mut outcomes = Vec::new();
    for dealer in dealers {
        on_event(Event::Started(dealer));
        let result = match readers::collect(&mut fetcher, dealer, &config.area) {
            Ok(found) => {
                let count = found.len();
                listings.extend(found.into_iter().map(|listing| Sourced {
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
    })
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
                condition: None,
                days_on_lot: None,
            },
        }
    }

    fn sources(listings: &[Sourced]) -> Vec<&str> {
        listings.iter().map(|s| s.source.as_str()).collect()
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
