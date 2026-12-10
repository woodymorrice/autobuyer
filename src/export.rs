//! Writing records to CSV, shared by the CLI and the GUI.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};

use crate::db::Record;
use crate::vpic::VinDecode;

const HEADER: [&str; 37] = [
    "dealer",
    "url",
    "vin",
    "stock_number",
    "year",
    "make",
    "model",
    "trim",
    "km",
    "price",
    "drivetrain",
    "body",
    "condition",
    "days_on_lot",
    "first_seen",
    "last_seen",
    "first_price",
    "price_change",
    "km_per_year",
    "expected_price",
    "comparables",
    "market_difference",
    "autotrader_price_rating",
    "autotrader_median_price",
    "carfax_url",
    "vin_year",
    "vin_make",
    "vin_model",
    "vin_trim",
    "vin_series",
    "vin_drive_type",
    "vin_body_class",
    "vin_displacement_l",
    "vin_cylinders",
    "vin_fuel_type",
    "vin_plant_country",
    "vin_error_code",
];

/// Writes `records` as CSV with a header row. Missing values are empty cells. Columns starting
/// `vin_` are from the VIN decode.
pub fn write_csv(records: &[Record], out: impl Write) -> Result<()> {
    let mut writer = csv::Writer::from_writer(out);
    writer.write_record(HEADER)?;
    for record in records {
        let l = &record.listing;
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        let number = |value: Option<u32>| value.map_or(String::new(), |n| n.to_string());
        let decoded = |field: fn(&VinDecode) -> Option<String>| {
            record.decode.as_ref().and_then(field).unwrap_or_default()
        };
        writer.write_record([
            l.dealer.clone(),
            l.url.clone(),
            text(&l.vin),
            text(&l.stock_number),
            number(l.year.map(u32::from)),
            l.make.clone(),
            l.model.clone(),
            text(&l.trim),
            number(l.km),
            number(l.price),
            text(&l.drivetrain),
            text(&l.body),
            text(&l.condition),
            number(l.days_on_lot),
            record.first_seen.format("%Y-%m-%d %H:%M").to_string(),
            record.last_seen.format("%Y-%m-%d %H:%M").to_string(),
            number(record.first_price),
            record
                .price_change()
                .map_or(String::new(), |change| change.to_string()),
            number(record.score.km_per_year),
            number(record.score.market.as_ref().map(|m| m.expected_price)),
            record
                .score
                .market
                .as_ref()
                .map_or(String::new(), |m| m.comparables.to_string()),
            record
                .market_difference()
                .map_or(String::new(), |difference| difference.to_string()),
            text(&l.price_rating),
            number(record.autotrader.as_ref().and_then(|a| a.median_price)),
            record
                .autotrader
                .as_ref()
                .and_then(|a| a.carfax_url.clone())
                .unwrap_or_default(),
            decoded(|d| d.model_year.map(|year| year.to_string())),
            decoded(|d| d.make.clone()),
            decoded(|d| d.model.clone()),
            decoded(|d| d.trim.clone()),
            decoded(|d| d.series.clone()),
            decoded(|d| d.drive_type.clone()),
            decoded(|d| d.body_class.clone()),
            decoded(|d| d.displacement_l.clone()),
            decoded(|d| d.cylinders.clone()),
            decoded(|d| d.fuel_type.clone()),
            decoded(|d| d.plant_country.clone()),
            decoded(|d| d.error_code.clone()),
        ])?;
    }
    writer.flush()?;
    Ok(())
}

pub fn save_csv(records: &[Record], path: &Path) -> Result<()> {
    let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
    write_csv(records, file).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::listing::Listing;
    use crate::scoring::Score;

    fn record() -> Record {
        Record {
            listing: Listing {
                dealer: "Dealer, Inc".into(),
                url: "https://example.com/1".into(),
                vin: Some("VIN1".into()),
                stock_number: None,
                year: Some(2020),
                make: "Kia".into(),
                model: "Soul".into(),
                trim: None,
                km: Some(50_000),
                price: Some(9_000),
                drivetrain: Some("FWD".into()),
                body: Some("Hatchback".into()),
                condition: Some("Used".into()),
                days_on_lot: None,
                price_rating: None,
            },
            source: "Source".into(),
            first_seen: NaiveDate::from_ymd_opt(2026, 12, 1)
                .unwrap()
                .and_hms_opt(9, 30, 0)
                .unwrap(),
            last_seen: NaiveDate::from_ymd_opt(2026, 12, 8)
                .unwrap()
                .and_hms_opt(14, 5, 0)
                .unwrap(),
            first_price: Some(10_000),
            decode: None,
            score: Score::default(),
            starred: false,
            autotrader: None,
        }
    }

    fn csv_lines(record: Record) -> Vec<String> {
        let mut out = Vec::new();
        write_csv(&[record], &mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(String::from)
            .collect()
    }

    #[test]
    fn decoded_fields_fill_the_vin_columns() {
        let mut record = record();
        record.decode = Some(VinDecode {
            vin: "VIN1".into(),
            make: Some("KIA".into()),
            model: Some("Soul".into()),
            model_year: Some(2020),
            trim: Some("EX".into()),
            series: None,
            drive_type: Some("FWD/Front-Wheel Drive".into()),
            body_class: Some("Hatchback".into()),
            displacement_l: Some("2.0".into()),
            cylinders: Some("4".into()),
            fuel_type: Some("Gasoline".into()),
            plant_country: Some("SOUTH KOREA".into()),
            error_code: Some("0".into()),
            error_text: None,
        });
        assert!(csv_lines(record)[1].ends_with(
            ",2020,KIA,Soul,EX,,FWD/Front-Wheel Drive,Hatchback,2.0,4,Gasoline,SOUTH KOREA,0"
        ));
    }

    #[test]
    fn csv_has_header_and_empty_cells_for_missing_values() {
        let record = record();
        let mut out = Vec::new();
        write_csv(&[record], &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next().unwrap(), HEADER.join(","));
        assert_eq!(
            lines.next().unwrap(),
            "\"Dealer, Inc\",https://example.com/1,VIN1,,2020,Kia,Soul,,50000,9000,FWD,Hatchback,Used,,\
             2026-12-01 09:30,2026-12-08 14:05,10000,-1000,,,,,,,,,,,,,,,,,,,"
        );
    }
}
