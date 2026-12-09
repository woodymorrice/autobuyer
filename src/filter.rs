//! Filtering and sorting collected listings, shared by the CLI and the GUI.

use std::cmp::Ordering;

use crate::db::Record;
use crate::listing::Drive;

/// What to keep. Empty text and `None` limits mean "any". A listing missing a field that a set
/// limit needs (e.g. no price when `max_price` is set) is left out, since it cannot be shown to
/// meet the limit.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Text the make must contain (case ignored).
    pub make: String,
    /// Text the model must contain (case ignored).
    pub model: String,
    /// Text the dealer name must contain (case ignored).
    pub dealer: String,
    pub min_year: Option<u16>,
    pub max_price: Option<u32>,
    pub max_km: Option<u32>,
    /// Drivetrains to keep, judged by [`Record::drive`]. Empty keeps all, including unknown.
    pub drives: Vec<Drive>,
}

impl Filter {
    pub fn matches(&self, record: &Record) -> bool {
        let listing = &record.listing;
        contains(&listing.make, &self.make)
            && contains(&listing.model, &self.model)
            && contains(&listing.dealer, &self.dealer)
            && at_least(listing.year, self.min_year)
            && at_most(listing.price, self.max_price)
            && at_most(listing.km, self.max_km)
            && (self.drives.is_empty()
                || record
                    .drive()
                    .is_some_and(|drive| self.drives.contains(&drive)))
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
    /// Longest on the lot first.
    DaysOnLot,
    /// Biggest price drop since first seen first.
    PriceDrop,
    /// Most recently first seen first.
    FirstSeen,
    /// Alphabetical by dealer.
    Dealer,
}

impl SortKey {
    pub const ALL: [SortKey; 7] = [
        SortKey::Price,
        SortKey::Km,
        SortKey::Year,
        SortKey::DaysOnLot,
        SortKey::PriceDrop,
        SortKey::FirstSeen,
        SortKey::Dealer,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SortKey::Price => "Price (cheapest first)",
            SortKey::Km => "Km (lowest first)",
            SortKey::Year => "Year (newest first)",
            SortKey::DaysOnLot => "Days on lot (longest first)",
            SortKey::PriceDrop => "Price drop (biggest first)",
            SortKey::FirstSeen => "First seen (newest first)",
            SortKey::Dealer => "Dealer (A-Z)",
        }
    }
}

/// The records that match `filter`, sorted by `sort`. Records missing the sort field go last.
pub fn select(records: &[Record], filter: &Filter, sort: SortKey) -> Vec<Record> {
    let mut selected: Vec<Record> = records
        .iter()
        .filter(|record| filter.matches(record))
        .cloned()
        .collect();
    selected.sort_by(|a, b| compare(a, b, sort));
    selected
}

fn compare(a: &Record, b: &Record, sort: SortKey) -> Ordering {
    let (la, lb) = (&a.listing, &b.listing);
    match sort {
        SortKey::Price => missing_last(la.price, lb.price, false),
        SortKey::Km => missing_last(la.km, lb.km, false),
        SortKey::Year => missing_last(la.year, lb.year, true),
        SortKey::DaysOnLot => missing_last(la.days_on_lot, lb.days_on_lot, true),
        SortKey::PriceDrop => missing_last(a.price_change(), b.price_change(), false),
        SortKey::FirstSeen => b.first_seen.cmp(&a.first_seen),
        SortKey::Dealer => la.dealer.to_lowercase().cmp(&lb.dealer.to_lowercase()),
    }
}

fn missing_last<T: Ord>(a: Option<T>, b: Option<T>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) if descending => b.cmp(&a),
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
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
    use chrono::NaiveDate;

    use super::*;
    use crate::listing::Listing;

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
            condition: None,
            days_on_lot: None,
        }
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
    fn sort_by_price_puts_missing_prices_last() {
        let records = [
            car("A", 2018, None, 1, ""),
            car("B", 2018, Some(30_000), 1, ""),
            car("C", 2018, Some(10_000), 1, ""),
        ]
        .map(record);
        let sorted = select(&records, &Filter::default(), SortKey::Price);
        let makes: Vec<&str> = sorted.iter().map(|r| r.listing.make.as_str()).collect();
        assert_eq!(makes, ["C", "B", "A"]);
    }

    #[test]
    fn sort_by_year_is_newest_first() {
        let records = [car("Old", 2010, None, 1, ""), car("New", 2024, None, 1, "")].map(record);
        let sorted = select(&records, &Filter::default(), SortKey::Year);
        assert_eq!(sorted[0].listing.make, "New");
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
        );
        let makes: Vec<&str> = sorted.iter().map(|r| r.listing.make.as_str()).collect();
        assert_eq!(makes, ["Dropped", "Unchanged", "Raised"]);
    }
}
