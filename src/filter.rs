//! Filtering and sorting collected listings, shared by the CLI and the GUI.

use std::cmp::Ordering;

use chrono::NaiveDate;

use crate::db::Record;
use crate::listing::Drive;

/// What to keep. Empty text, `None` limits and `false` switches mean "any". A listing missing a
/// field that a set limit needs (e.g. no price when `max_price` is set) is left out, since it
/// cannot be shown to meet the limit. Text fields match parts of words, case ignored.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Words that must each appear somewhere in the listing: make, model, trim, dealer, source,
    /// VIN, stock number, drivetrain, body, or the VIN decode's trim, body and fuel.
    pub text: String,
    pub make: String,
    pub model: String,
    pub trim: String,
    pub dealer: String,
    /// The `config.toml` entry the listing was collected from, e.g. `Autotrader`.
    pub source: String,
    /// Body type as the source names it (e.g. `SUV`, `Pick-up Truck`) or as the VIN decode does
    /// (e.g. `Sport Utility Vehicle [SUV]/Multipurpose Vehicle [MPV]`); either may match.
    pub body: String,
    /// Fuel type from the VIN decode, e.g. `Gasoline`, `Diesel`.
    pub fuel: String,
    pub min_year: Option<u16>,
    pub max_year: Option<u16>,
    pub min_price: Option<u32>,
    pub max_price: Option<u32>,
    pub min_km: Option<u32>,
    pub max_km: Option<u32>,
    pub max_km_per_year: Option<u32>,
    pub min_days_on_lot: Option<u32>,
    /// Highest price compared with the market estimate, in percent: `-10` keeps listings at
    /// least 10% below their expected price.
    pub max_market_percent: Option<i64>,
    /// Keeps vehicles this tool first saw on or after this date.
    pub first_seen_since: Option<NaiveDate>,
    /// Drivetrains to keep, judged by [`Record::drive`]. Empty keeps all, including unknown.
    pub drives: Vec<Drive>,
    /// Only vehicles whose price has dropped since first seen.
    pub price_dropped: bool,
    pub has_vin: bool,
    pub starred: bool,
}

impl Filter {
    pub fn matches(&self, record: &Record) -> bool {
        let l = &record.listing;
        let decoded = |field: fn(&crate::vpic::VinDecode) -> &Option<String>| {
            record
                .decode
                .as_ref()
                .and_then(|d| field(d).clone())
                .unwrap_or_default()
        };
        words_found(&self.text, record)
            && contains(&l.make, &self.make)
            && contains(&l.model, &self.model)
            && contains(l.trim.as_deref().unwrap_or(""), &self.trim)
            && contains(&l.dealer, &self.dealer)
            && contains(&record.source, &self.source)
            && (contains(l.body.as_deref().unwrap_or(""), &self.body)
                || contains(&decoded(|d| &d.body_class), &self.body))
            && contains(&decoded(|d| &d.fuel_type), &self.fuel)
            && at_least(l.year, self.min_year)
            && at_most(l.year, self.max_year)
            && at_least(l.price, self.min_price)
            && at_most(l.price, self.max_price)
            && at_least(l.km, self.min_km)
            && at_most(l.km, self.max_km)
            && at_most(record.score.km_per_year, self.max_km_per_year)
            && at_least(l.days_on_lot, self.min_days_on_lot)
            && at_most(record.market_difference_percent(), self.max_market_percent)
            && at_least(Some(record.first_seen.date()), self.first_seen_since)
            && (self.drives.is_empty()
                || record
                    .drive()
                    .is_some_and(|drive| self.drives.contains(&drive)))
            && (!self.price_dropped || record.price_change().is_some_and(|change| change < 0))
            && (!self.has_vin || l.vin.is_some())
            && (!self.starred || record.starred)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum SortKey {
    /// Cheapest first.
    #[default]
    Price,
    /// Lowest km first.
    Km,
    /// Newest first.
    Year,
    /// Lowest km per year first.
    KmPerYear,
    /// Furthest below the market estimate first, as a percentage of the expected price.
    Market,
    /// Biggest price drop since first seen first.
    PriceDrop,
    /// Longest on the lot first.
    DaysOnLot,
    /// Most recently first seen first.
    FirstSeen,
    /// Alphabetical by make, then model, then newest first.
    Make,
    /// Alphabetical by dealer.
    Dealer,
}

impl SortKey {
    pub const ALL: [SortKey; 10] = [
        SortKey::Price,
        SortKey::Km,
        SortKey::Year,
        SortKey::KmPerYear,
        SortKey::Market,
        SortKey::PriceDrop,
        SortKey::DaysOnLot,
        SortKey::FirstSeen,
        SortKey::Make,
        SortKey::Dealer,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SortKey::Price => "Price (cheapest first)",
            SortKey::Km => "Km (lowest first)",
            SortKey::Year => "Year (newest first)",
            SortKey::KmPerYear => "Km per year (lowest first)",
            SortKey::Market => "Vs market (furthest below first)",
            SortKey::PriceDrop => "Price drop (biggest first)",
            SortKey::DaysOnLot => "Days on lot (longest first)",
            SortKey::FirstSeen => "First seen (newest first)",
            SortKey::Make => "Make and model (A-Z)",
            SortKey::Dealer => "Dealer (A-Z)",
        }
    }
}

/// The records that match `filter`, sorted by `sort`, the other way round if `reverse`. Records
/// missing the sort field go last either way.
pub fn select(records: &[Record], filter: &Filter, sort: SortKey, reverse: bool) -> Vec<Record> {
    let mut selected: Vec<Record> = records
        .iter()
        .filter(|record| filter.matches(record))
        .cloned()
        .collect();
    selected.sort_by(|a, b| compare(a, b, sort, reverse));
    selected
}

fn compare(a: &Record, b: &Record, sort: SortKey, reverse: bool) -> Ordering {
    let (la, lb) = (&a.listing, &b.listing);
    // `descending` gives each key its natural order; `reverse` flips it.
    let order = |a, b, descending: bool| missing_last(a, b, descending != reverse);
    let text = |a: &str, b: &str| {
        let ordering = a.to_lowercase().cmp(&b.to_lowercase());
        if reverse {
            ordering.reverse()
        } else {
            ordering
        }
    };
    match sort {
        SortKey::Price => order(la.price.map(i64::from), lb.price.map(i64::from), false),
        SortKey::Km => order(la.km.map(i64::from), lb.km.map(i64::from), false),
        SortKey::Year => order(la.year.map(i64::from), lb.year.map(i64::from), true),
        SortKey::KmPerYear => order(
            a.score.km_per_year.map(i64::from),
            b.score.km_per_year.map(i64::from),
            false,
        ),
        SortKey::Market => order(
            a.market_difference_percent(),
            b.market_difference_percent(),
            false,
        ),
        SortKey::PriceDrop => order(a.price_change(), b.price_change(), false),
        SortKey::DaysOnLot => order(
            la.days_on_lot.map(i64::from),
            lb.days_on_lot.map(i64::from),
            true,
        ),
        SortKey::FirstSeen => {
            let ordering = b.first_seen.cmp(&a.first_seen);
            if reverse {
                ordering.reverse()
            } else {
                ordering
            }
        }
        SortKey::Make => text(&la.make, &lb.make)
            .then_with(|| text(&la.model, &lb.model))
            .then_with(|| order(la.year.map(i64::from), lb.year.map(i64::from), true)),
        SortKey::Dealer => text(&la.dealer, &lb.dealer),
    }
}

fn missing_last(a: Option<i64>, b: Option<i64>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) if descending => b.cmp(&a),
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn words_found(words: &str, record: &Record) -> bool {
    if words.trim().is_empty() {
        return true;
    }
    let l = &record.listing;
    let mut haystack = vec![
        l.make.as_str(),
        l.model.as_str(),
        l.dealer.as_str(),
        record.source.as_str(),
    ];
    haystack.extend(
        [&l.trim, &l.vin, &l.stock_number, &l.drivetrain, &l.body]
            .into_iter()
            .flatten()
            .map(String::as_str),
    );
    if let Some(d) = &record.decode {
        haystack.extend(
            [&d.trim, &d.body_class, &d.fuel_type]
                .into_iter()
                .flatten()
                .map(String::as_str),
        );
    }
    if let Some(drive) = record.drive() {
        haystack.push(drive.label());
    }
    let haystack = haystack.join(" ").to_lowercase();
    words
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

fn contains(text: &str, wanted: &str) -> bool {
    wanted.trim().is_empty() || text.to_lowercase().contains(&wanted.trim().to_lowercase())
}

fn at_least<T: PartialOrd>(value: Option<T>, limit: Option<T>) -> bool {
    match limit {
        None => true,
        Some(limit) => value.is_some_and(|value| value >= limit),
    }
}

fn at_most<T: PartialOrd>(value: Option<T>, limit: Option<T>) -> bool {
    match limit {
        None => true,
        Some(limit) => value.is_some_and(|value| value <= limit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::Listing;
    use crate::scoring::{MarketEstimate, Score};

    fn record(listing: Listing) -> Record {
        let day = NaiveDate::from_ymd_opt(2026, 12, 1)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        Record {
            first_price: listing.price,
            listing,
            source: "Source".into(),
            first_seen: day,
            last_seen: day,
            decode: None,
            score: Score::default(),
            starred: false,
            autotrader: None,
        }
    }

    fn car(make: &str, year: u16, price: Option<u32>, km: u32, drive: &str) -> Listing {
        Listing {
            dealer: "Some Dealer".into(),
            url: format!("https://example.com/{make}/{year}"),
            vin: None,
            stock_number: None,
            year: Some(year),
            make: make.into(),
            model: "Model".into(),
            trim: None,
            km: Some(km),
            price,
            drivetrain: Some(drive.into()),
            body: None,
            condition: None,
            days_on_lot: None,
            price_rating: None,
        }
    }

    fn makes(records: &[Record]) -> Vec<&str> {
        records.iter().map(|r| r.listing.make.as_str()).collect()
    }

    #[test]
    fn empty_filter_keeps_everything() {
        let listing = car("Toyota", 2018, None, 100_000, "");
        assert!(Filter::default().matches(&record(listing)));
    }

    #[test]
    fn text_filters_ignore_case_and_match_parts() {
        let filter = Filter {
            make: "toy".into(),
            ..Filter::default()
        };
        assert!(filter.matches(&record(car("Toyota", 2018, Some(1), 1, "AWD"))));
        assert!(!filter.matches(&record(car("Honda", 2018, Some(1), 1, "AWD"))));
    }

    #[test]
    fn search_words_must_each_appear_somewhere() {
        let mut listing = car("Toyota", 2018, Some(1), 1, "All-wheel drive");
        listing.trim = Some("XLE Premium".into());
        let found = |text: &str| {
            Filter {
                text: text.into(),
                ..Filter::default()
            }
            .matches(&record(listing.clone()))
        };
        assert!(found("toyota xle"));
        assert!(found("awd premium"));
        assert!(!found("toyota limited"));
    }

    #[test]
    fn limits_exclude_listings_missing_the_field() {
        let filter = Filter {
            max_price: Some(20_000),
            ..Filter::default()
        };
        assert!(filter.matches(&record(car("Toyota", 2018, Some(20_000), 1, "AWD"))));
        assert!(!filter.matches(&record(car("Toyota", 2018, Some(20_001), 1, "AWD"))));
        assert!(!filter.matches(&record(car("Toyota", 2018, None, 1, "AWD"))));
    }

    #[test]
    fn body_filter_matches_source_or_decoded_body() {
        let filter = Filter {
            body: "suv".into(),
            ..Filter::default()
        };
        let mut from_source = car("A", 2020, None, 1, "");
        from_source.body = Some("SUV".into());
        assert!(filter.matches(&record(from_source)));
        assert!(!filter.matches(&record(car("A", 2020, None, 1, ""))));
    }

    #[test]
    fn year_range_keeps_both_ends() {
        let filter = Filter {
            min_year: Some(2018),
            max_year: Some(2020),
            ..Filter::default()
        };
        assert!(filter.matches(&record(car("A", 2018, None, 1, ""))));
        assert!(filter.matches(&record(car("A", 2020, None, 1, ""))));
        assert!(!filter.matches(&record(car("A", 2021, None, 1, ""))));
    }

    #[test]
    fn drive_filter_uses_normalised_drivetrain() {
        let filter = Filter {
            drives: vec![Drive::Awd, Drive::FourWd],
            ..Filter::default()
        };
        assert!(filter.matches(&record(car("Ford", 2020, Some(1), 1, "4x4"))));
        assert!(filter.matches(&record(car("Kia", 2020, Some(1), 1, "All-wheel drive"))));
        assert!(!filter.matches(&record(car("Kia", 2020, Some(1), 1, "Front-wheel drive"))));
        assert!(!filter.matches(&record(car("Kia", 2020, Some(1), 1, ""))));
    }

    #[test]
    fn switches_keep_only_dropped_starred_or_vin_listings() {
        let plain = record(car("A", 2020, Some(9_000), 1, ""));
        let mut special = plain.clone();
        special.first_price = Some(10_000);
        special.starred = true;
        special.listing.vin = Some("VIN".into());
        for filter in [
            Filter {
                price_dropped: true,
                ..Filter::default()
            },
            Filter {
                starred: true,
                ..Filter::default()
            },
            Filter {
                has_vin: true,
                ..Filter::default()
            },
        ] {
            assert!(filter.matches(&special));
            assert!(!filter.matches(&plain));
        }
    }

    #[test]
    fn max_km_per_year_excludes_unknown_and_high() {
        let filter = Filter {
            max_km_per_year: Some(20_000),
            ..Filter::default()
        };
        let mut low = record(car("A", 2020, None, 1, ""));
        low.score.km_per_year = Some(15_000);
        let mut high = low.clone();
        high.score.km_per_year = Some(30_000);
        assert!(filter.matches(&low));
        assert!(!filter.matches(&high));
        assert!(!filter.matches(&record(car("A", 2020, None, 1, ""))));
    }

    #[test]
    fn sort_by_price_puts_missing_prices_last_even_reversed() {
        let records = [
            car("A", 2018, None, 1, ""),
            car("B", 2018, Some(30_000), 1, ""),
            car("C", 2018, Some(10_000), 1, ""),
        ]
        .map(record);
        let sorted = select(&records, &Filter::default(), SortKey::Price, false);
        assert_eq!(makes(&sorted), ["C", "B", "A"]);
        let reversed = select(&records, &Filter::default(), SortKey::Price, true);
        assert_eq!(makes(&reversed), ["B", "C", "A"]);
    }

    #[test]
    fn sort_by_year_is_newest_first() {
        let records = [car("Old", 2010, None, 1, ""), car("New", 2024, None, 1, "")].map(record);
        let sorted = select(&records, &Filter::default(), SortKey::Year, false);
        assert_eq!(sorted[0].listing.make, "New");
    }

    #[test]
    fn sort_by_make_then_model_then_newest() {
        let mut civic_old = car("Honda", 2015, None, 1, "");
        civic_old.model = "Civic".into();
        let mut civic_new = civic_old.clone();
        civic_new.year = Some(2020);
        let mut accord = civic_old.clone();
        accord.model = "Accord".into();
        let acura = car("acura", 2018, None, 1, "");
        let records = [civic_old, acura, civic_new, accord].map(record);
        let sorted = select(&records, &Filter::default(), SortKey::Make, false);
        let order: Vec<String> = sorted
            .iter()
            .map(|r| {
                format!(
                    "{} {} {}",
                    r.listing.make,
                    r.listing.model,
                    r.listing.year.unwrap()
                )
            })
            .collect();
        assert_eq!(
            order,
            [
                "acura Model 2018",
                "Honda Accord 2015",
                "Honda Civic 2020",
                "Honda Civic 2015"
            ]
        );
    }

    #[test]
    fn sort_by_price_drop_puts_biggest_drop_first() {
        let mut dropped = record(car("Dropped", 2020, Some(9_000), 1, ""));
        dropped.first_price = Some(12_000);
        let mut raised = record(car("Raised", 2020, Some(9_000), 1, ""));
        raised.first_price = Some(8_000);
        let unchanged = record(car("Unchanged", 2020, Some(9_000), 1, ""));
        let sorted = select(
            &[raised, unchanged, dropped],
            &Filter::default(),
            SortKey::PriceDrop,
            false,
        );
        assert_eq!(makes(&sorted), ["Dropped", "Unchanged", "Raised"]);
    }

    #[test]
    fn sort_by_market_puts_furthest_below_first_and_unknown_last() {
        let with_estimate = |make: &str, expected: u32| {
            let mut r = record(car(make, 2020, Some(9_000), 1, ""));
            r.score.market = Some(MarketEstimate {
                expected_price: expected,
                comparables: 5,
            });
            r
        };
        let sorted = select(
            &[
                record(car("Unknown", 2020, Some(9_000), 1, "")),
                with_estimate("Above", 8_000),
                with_estimate("Below", 12_000),
            ],
            &Filter::default(),
            SortKey::Market,
            false,
        );
        assert_eq!(makes(&sorted), ["Below", "Above", "Unknown"]);
    }
}
