//! Scoring listings: km per year, and the price compared with similar vehicles in the database.
//!
//! The market estimate for a listing comes from comparable vehicles: same make and model (compared
//! ignoring case, spaces and punctuation, so `F-150` matches `F150`), model year within
//! `year_range`, with a price and km. Every vehicle ever stored counts, sold ones included, except
//! the listing itself. Price is fitted against km and model year through them (least squares), and
//! the expected price is the fit's value at the listing's km and year. Trim is not compared:
//! sources write it too inconsistently, so trucks with a wide trim spread get rough estimates.

use std::collections::HashMap;

use anyhow::Result;
use chrono::Datelike;

use crate::collect::same_vehicle;
use crate::config::Config;
use crate::criteria::{Criteria, MarketRules};
use crate::db::{Database, Record};
use crate::listing::{Listing, format_thousands};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Score {
    pub km_per_year: Option<u32>,
    /// Km per year is above the criteria's `high_km_per_year`.
    pub high_km_per_year: bool,
    pub market: Option<MarketEstimate>,
}

impl Score {
    /// Km per year with separators, ending in `!` when flagged as high; blank when unknown.
    pub fn km_per_year_text(&self) -> String {
        let mark = if self.high_km_per_year { "!" } else { "" };
        self.km_per_year.map_or(String::new(), |km| {
            format!("{}{mark}", format_thousands(km))
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MarketEstimate {
    pub expected_price: u32,
    /// How many vehicles the estimate is based on.
    pub comparables: usize,
}

/// Current listings from the database named in `config`, without those `criteria` excludes,
/// scored with `criteria`.
pub fn load_scored(config: &Config, criteria: &Criteria) -> Result<Vec<Record>> {
    let database = Database::open(&config.storage.database)?;
    let mut records = database.current()?;
    records.retain(|record| !criteria.exclude.excludes(&record.listing, record.drive()));
    let history = database.all()?;
    let this_year = chrono::Local::now().year();
    score_all(&mut records, &history, criteria, this_year);
    Ok(records)
}

/// Fills in each record's score, comparing prices with the vehicles in `history`.
pub fn score_all(records: &mut [Record], history: &[Record], criteria: &Criteria, this_year: i32) {
    let mut by_model: HashMap<String, Vec<&Listing>> = HashMap::new();
    for record in history {
        let l = &record.listing;
        if l.price.is_some() && l.km.is_some() && l.year.is_some() {
            by_model.entry(model_key(l)).or_default().push(l);
        }
    }
    for record in records {
        let l = &record.listing;
        let km_per_year =
            l.km.zip(l.year)
                .map(|(km, year)| km_per_year(km, year, this_year));
        let comparables: Vec<&Listing> = by_model
            .get(&model_key(l))
            .map(|group| comparable_vehicles(l, group, criteria.market.year_range))
            .unwrap_or_default();
        let market =
            l.km.zip(l.year)
                .filter(|_| comparables.len() >= criteria.market.min_comparables)
                .and_then(|(km, year)| expected_price(&points(&comparables), km, year))
                .map(|expected_price| MarketEstimate {
                    expected_price,
                    comparables: comparables.len(),
                });
        record.score = Score {
            km_per_year,
            high_km_per_year: km_per_year
                .is_some_and(|value| value > criteria.mileage.high_km_per_year),
            market,
        };
    }
}

/// Km divided by the vehicle's age in years, counted as this year minus the model year and at
/// least 1. Approximate: a model year goes on sale the year before.
pub fn km_per_year(km: u32, model_year: u16, this_year: i32) -> u32 {
    let age = (this_year - i32::from(model_year)).max(1);
    km / age as u32
}

/// A comparable vehicle's km, model year and price.
pub type Point = (u32, u16, u32);

/// The price predicted at `km` and `year` by fitting price against km and model year through
/// `points` by least squares. When the points cannot separate the two (e.g. all one model year),
/// the fit uses whichever varies, or the average price if neither does. `None` with no points.
/// Never below 0.
pub fn expected_price(points: &[Point], km: u32, year: u16) -> Option<u32> {
    if points.is_empty() {
        return None;
    }
    let n = points.len() as f64;
    let mean = |value: fn(&Point) -> f64| points.iter().map(value).sum::<f64>() / n;
    let (mean_km, mean_year, mean_price) = (
        mean(|p| f64::from(p.0)),
        mean(|p| f64::from(p.1)),
        mean(|p| f64::from(p.2)),
    );
    // Sums of products of deviations from the means: k = km, y = year, p = price.
    let (mut kk, mut yy, mut ky, mut kp, mut yp) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for &(k, y, p) in points {
        let (dk, dy, dp) = (
            f64::from(k) - mean_km,
            f64::from(y) - mean_year,
            f64::from(p) - mean_price,
        );
        kk += dk * dk;
        yy += dy * dy;
        ky += dk * dy;
        kp += dk * dp;
        yp += dy * dp;
    }
    let determinant = kk * yy - ky * ky;
    let (km_slope, year_slope) = if determinant > 1e-9 * kk * yy && determinant > 0.0 {
        (
            (kp * yy - yp * ky) / determinant,
            (yp * kk - kp * ky) / determinant,
        )
    } else if kk > 0.0 {
        (kp / kk, 0.0)
    } else if yy > 0.0 {
        (0.0, yp / yy)
    } else {
        (0.0, 0.0)
    };
    let expected = mean_price
        + km_slope * (f64::from(km) - mean_km)
        + year_slope * (f64::from(year) - mean_year);
    Some(expected.max(0.0).round() as u32)
}

/// Up to `limit` vehicles from `history` comparable with `listing` (as for the market estimate),
/// closest in model year and km first.
pub fn comparables<'a>(
    listing: &Listing,
    history: &'a [Record],
    rules: &MarketRules,
    limit: usize,
) -> Vec<&'a Listing> {
    let group: Vec<&Listing> = history
        .iter()
        .map(|record| &record.listing)
        .filter(|l| l.price.is_some() && l.km.is_some() && l.year.is_some())
        .filter(|l| model_key(l) == model_key(listing))
        .collect();
    let mut found = comparable_vehicles(listing, &group, rules.year_range);
    let distance = |other: &Listing| {
        let years = listing
            .year
            .zip(other.year)
            .map_or(0, |(a, b)| u32::from(a.abs_diff(b)));
        let km = listing.km.zip(other.km).map_or(0, |(a, b)| a.abs_diff(b));
        (years, km)
    };
    found.sort_by_key(|other| distance(other));
    found.truncate(limit);
    found
}

fn comparable_vehicles<'a>(
    listing: &Listing,
    group: &[&'a Listing],
    year_range: u16,
) -> Vec<&'a Listing> {
    let Some(year) = listing.year else {
        return Vec::new();
    };
    group
        .iter()
        .copied()
        .filter(|other| other.year.is_some_and(|y| y.abs_diff(year) <= year_range))
        .filter(|other| !same_vehicle(listing, other))
        .collect()
}

fn points(listings: &[&Listing]) -> Vec<Point> {
    listings
        .iter()
        .filter_map(|l| Some((l.km?, l.year?, l.price?)))
        .collect()
}

fn model_key(listing: &Listing) -> String {
    let squash = |text: &str| -> String {
        text.chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    format!("{}|{}", squash(&listing.make), squash(&listing.model))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::criteria::MileageRules;

    fn criteria() -> Criteria {
        Criteria {
            exclude: Default::default(),
            market: MarketRules {
                year_range: 2,
                min_comparables: 3,
            },
            mileage: MileageRules {
                high_km_per_year: 25_000,
            },
            text: String::new(),
        }
    }

    fn record(id: u32, model: &str, year: u16, km: u32, price: u32) -> Record {
        let day = NaiveDate::from_ymd_opt(2026, 12, 1)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        Record {
            listing: Listing {
                dealer: "Dealer".into(),
                url: format!("https://example.com/{id}"),
                vin: None,
                stock_number: None,
                year: Some(year),
                make: "Toyota".into(),
                model: model.into(),
                trim: None,
                km: Some(km),
                price: Some(price),
                drivetrain: None,
                body: None,
                condition: None,
                days_on_lot: None,
                price_rating: None,
            },
            source: "Source".into(),
            first_seen: day,
            last_seen: day,
            first_price: Some(price),
            decode: None,
            score: Score::default(),
            starred: false,
            autotrader: None,
        }
    }

    #[test]
    fn expected_price_follows_km_within_one_year() {
        let points = [
            (50_000, 2020, 30_000),
            (100_000, 2020, 25_000),
            (150_000, 2020, 20_000),
        ];
        assert_eq!(expected_price(&points, 75_000, 2020), Some(27_500));
        assert_eq!(expected_price(&points, 400_000, 2020), Some(0));
    }

    #[test]
    fn expected_price_separates_km_and_year() {
        // price = 40,000 - 0.1 per km + 2,000 per year after 2020
        let price = |km: u32, year: u16| 40_000 - km / 10 + 2_000 * u32::from(year - 2020);
        let points: Vec<Point> = [
            (50_000, 2020),
            (90_000, 2021),
            (60_000, 2022),
            (20_000, 2023),
        ]
        .map(|(km, year)| (km, year, price(km, year)))
        .to_vec();
        assert_eq!(
            expected_price(&points, 80_000, 2022),
            Some(price(80_000, 2022))
        );
    }

    #[test]
    fn expected_price_with_nothing_varying_is_the_average() {
        assert_eq!(
            expected_price(&[(10, 2020, 1_000), (10, 2020, 3_000)], 99_999, 2024),
            Some(2_000)
        );
        assert_eq!(expected_price(&[], 1, 2020), None);
    }

    #[test]
    fn km_per_year_counts_at_least_one_year() {
        assert_eq!(km_per_year(120_000, 2020, 2026), 20_000);
        assert_eq!(km_per_year(15_000, 2026, 2026), 15_000);
        assert_eq!(km_per_year(15_000, 2027, 2026), 15_000);
    }

    #[test]
    fn listing_is_compared_with_the_same_model_in_the_year_range_but_not_itself() {
        let history = vec![
            record(1, "RAV4", 2020, 50_000, 30_000),
            record(2, "rav-4", 2021, 100_000, 25_000),
            record(3, "RAV4", 2019, 150_000, 20_000),
            record(4, "RAV4", 2010, 100_000, 5_000),
            record(5, "Corolla", 2020, 100_000, 1_000),
            record(6, "RAV4", 2020, 75_000, 22_000),
        ];
        let mut current = vec![history[5].clone()];
        score_all(&mut current, &history, &criteria(), 2026);
        let market = current[0].score.market.clone().unwrap();
        assert_eq!(market.comparables, 3);
        assert_eq!(market.expected_price, 27_500);
        assert_eq!(current[0].score.km_per_year, Some(12_500));
        assert!(!current[0].score.high_km_per_year);
    }

    #[test]
    fn comparables_are_closest_first_and_limited() {
        let history = vec![
            record(1, "RAV4", 2022, 50_000, 30_000),
            record(2, "RAV4", 2020, 90_000, 25_000),
            record(3, "RAV4", 2020, 60_000, 20_000),
            record(4, "Corolla", 2020, 60_000, 1_000),
            record(5, "RAV4", 2020, 61_000, 22_000),
        ];
        let found = comparables(&history[4].listing, &history, &criteria().market, 2);
        let urls: Vec<&str> = found.iter().map(|l| l.url.as_str()).collect();
        assert_eq!(urls, ["https://example.com/3", "https://example.com/2"]);
    }

    #[test]
    fn too_few_comparables_gives_no_estimate() {
        let history = vec![
            record(1, "RAV4", 2020, 50_000, 30_000),
            record(2, "RAV4", 2020, 60_000, 29_000),
        ];
        let mut current = vec![record(3, "RAV4", 2020, 55_000, 1)];
        score_all(&mut current, &history, &criteria(), 2026);
        assert_eq!(current[0].score.market, None);
    }

    #[test]
    fn high_km_per_year_is_flagged() {
        let mut current = vec![record(1, "RAV4", 2024, 60_000, 1)];
        score_all(&mut current, &[], &criteria(), 2026);
        assert_eq!(current[0].score.km_per_year, Some(30_000));
        assert!(current[0].score.high_km_per_year);
        assert_eq!(current[0].score.km_per_year_text(), "30,000!");
    }
}
