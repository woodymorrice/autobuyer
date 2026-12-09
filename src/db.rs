//! The listings database (SQLite): every vehicle seen, when it was first and last seen, and its
//! price history.
//!
//! A vehicle is identified by its VIN, or by its listing URL when the source gives no VIN. A
//! vehicle counts as currently listed when it was seen in its source's latest successful
//! collection, so a dealer that fails or is skipped keeps showing its last known vehicles rather
//! than looking sold out. Sightings are timestamped, not just dated, so this also holds for
//! several runs on one day.
//!
//! VIN decodes are kept in their own table, one per VIN, and attached to records when read.

use std::path::Path;

use anyhow::{Context, Result};
use chrono::NaiveDateTime;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::collect::Collection;
use crate::listing::{Drive, Listing};
use crate::vpic::VinDecode;

/// A vehicle as stored: its latest listing details plus what the database adds.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub listing: Listing,
    /// The `config.toml` dealer entry it was last collected from.
    pub source: String,
    pub first_seen: NaiveDateTime,
    pub last_seen: NaiveDateTime,
    /// The price when first seen.
    pub first_price: Option<u32>,
    /// What vPIC says about the VIN, once decoded.
    pub decode: Option<VinDecode>,
}

impl Record {
    /// The listing's drivetrain, or the VIN decode's when the listing gives none.
    pub fn drive(&self) -> Option<Drive> {
        self.listing
            .drive()
            .or_else(|| self.decode.as_ref().and_then(VinDecode::drive))
    }

    /// Current price minus first price: negative when the price has dropped.
    pub fn price_change(&self) -> Option<i64> {
        Some(i64::from(self.listing.price?) - i64::from(self.first_price?))
    }
}

/// What saving one collection changed.
#[derive(Debug, Default, PartialEq)]
pub struct SaveSummary {
    pub new_vehicles: usize,
    pub price_changes: usize,
}

pub struct Database {
    connection: Connection,
}

impl Database {
    /// Opens the database file, creating it and its folder if needed.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("creating {}", folder.display()))?;
        }
        let connection =
            Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::set_up(connection)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::set_up(Connection::open_in_memory()?)
    }

    fn set_up(connection: Connection) -> Result<Self> {
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS vehicles (
                key TEXT PRIMARY KEY,
                source TEXT NOT NULL,
                dealer TEXT NOT NULL,
                url TEXT NOT NULL,
                vin TEXT,
                stock_number TEXT,
                year INTEGER,
                make TEXT NOT NULL,
                model TEXT NOT NULL,
                trim TEXT,
                km INTEGER,
                price INTEGER,
                drivetrain TEXT,
                condition TEXT,
                days_on_lot INTEGER,
                first_seen TEXT NOT NULL,
                last_seen TEXT NOT NULL,
                first_price INTEGER
            );
            CREATE TABLE IF NOT EXISTS prices (
                key TEXT NOT NULL,
                seen_on TEXT NOT NULL,
                price INTEGER,
                PRIMARY KEY (key, seen_on)
            );
            CREATE TABLE IF NOT EXISTS source_runs (
                source TEXT PRIMARY KEY,
                last_success TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS vin_decodes (
                vin TEXT PRIMARY KEY,
                decoded_at TEXT NOT NULL,
                make TEXT,
                model TEXT,
                model_year INTEGER,
                trim TEXT,
                series TEXT,
                drive_type TEXT,
                body_class TEXT,
                displacement_l TEXT,
                cylinders TEXT,
                fuel_type TEXT,
                plant_country TEXT,
                error_code TEXT,
                error_text TEXT
            );",
        )?;
        Ok(Self { connection })
    }

    /// Records one collection made at `seen_at`. All of it is saved, or none of it if anything
    /// fails.
    pub fn save(&mut self, seen_at: NaiveDateTime, collection: &Collection) -> Result<SaveSummary> {
        let transaction = self.connection.transaction()?;
        let mut summary = SaveSummary::default();
        for outcome in collection.outcomes.iter().filter(|o| o.result.is_ok()) {
            transaction.execute(
                "INSERT INTO source_runs (source, last_success) VALUES (?1, ?2)
                 ON CONFLICT (source) DO UPDATE SET last_success = excluded.last_success",
                params![outcome.dealer, seen_at],
            )?;
        }
        for sourced in &collection.listings {
            let l = &sourced.listing;
            let key = vehicle_key(l);
            let stored_price: Option<Option<u32>> = transaction
                .query_row("SELECT price FROM vehicles WHERE key = ?1", [&key], |row| {
                    row.get(0)
                })
                .optional()?;
            match stored_price {
                None => summary.new_vehicles += 1,
                Some(price) if price != l.price => summary.price_changes += 1,
                Some(_) => {}
            }
            transaction.execute(
                "INSERT INTO vehicles (key, source, dealer, url, vin, stock_number, year, make,
                     model, trim, km, price, drivetrain, condition, days_on_lot, first_seen,
                     last_seen, first_price)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?16, ?12)
                 ON CONFLICT (key) DO UPDATE SET
                     source = excluded.source, dealer = excluded.dealer, url = excluded.url,
                     vin = excluded.vin, stock_number = excluded.stock_number,
                     year = excluded.year, make = excluded.make, model = excluded.model,
                     trim = excluded.trim, km = excluded.km, price = excluded.price,
                     drivetrain = excluded.drivetrain, condition = excluded.condition,
                     days_on_lot = excluded.days_on_lot, last_seen = excluded.last_seen",
                params![
                    key,
                    sourced.source,
                    l.dealer,
                    l.url,
                    l.vin,
                    l.stock_number,
                    l.year,
                    l.make,
                    l.model,
                    l.trim,
                    l.km,
                    l.price,
                    l.drivetrain,
                    l.condition,
                    l.days_on_lot,
                    seen_at,
                ],
            )?;
            if stored_price != Some(l.price) {
                transaction.execute(
                    "INSERT INTO prices (key, seen_on, price) VALUES (?1, ?2, ?3)
                     ON CONFLICT (key, seen_on) DO UPDATE SET price = excluded.price",
                    params![key, seen_at, l.price],
                )?;
            }
        }
        transaction.commit()?;
        Ok(summary)
    }

    /// Vehicles seen in their source's latest successful collection.
    pub fn current(&self) -> Result<Vec<Record>> {
        let mut statement = self.connection.prepare(
            "SELECT v.dealer, v.url, v.vin, v.stock_number, v.year, v.make, v.model, v.trim,
                 v.km, v.price, v.drivetrain, v.condition, v.days_on_lot, v.source,
                 v.first_seen, v.last_seen, v.first_price,
                 d.vin, d.make, d.model, d.model_year, d.trim, d.series, d.drive_type,
                 d.body_class, d.displacement_l, d.cylinders, d.fuel_type, d.plant_country,
                 d.error_code, d.error_text
             FROM vehicles v
             JOIN source_runs r ON r.source = v.source
             LEFT JOIN vin_decodes d ON d.vin = upper(v.vin)
             WHERE v.last_seen >= r.last_success",
        )?;
        let records = statement
            .query_map([], record_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(records)
    }

    /// VINs of stored vehicles that have not been decoded yet.
    pub fn vins_to_decode(&self) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT DISTINCT upper(vin) FROM vehicles
             WHERE vin IS NOT NULL AND upper(vin) NOT IN (SELECT vin FROM vin_decodes)
             ORDER BY 1",
        )?;
        let vins = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(vins)
    }

    /// Stores VIN decodes made at `decoded_at`, replacing any earlier decode of the same VIN.
    pub fn save_decodes(&mut self, decoded_at: NaiveDateTime, decodes: &[VinDecode]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        for d in decodes {
            transaction.execute(
                "INSERT OR REPLACE INTO vin_decodes (vin, decoded_at, make, model, model_year,
                     trim, series, drive_type, body_class, displacement_l, cylinders, fuel_type,
                     plant_country, error_code, error_text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    d.vin,
                    decoded_at,
                    d.make,
                    d.model,
                    d.model_year,
                    d.trim,
                    d.series,
                    d.drive_type,
                    d.body_class,
                    d.displacement_l,
                    d.cylinders,
                    d.fuel_type,
                    d.plant_country,
                    d.error_code,
                    d.error_text,
                ],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Every price recorded for the vehicle with this VIN (or URL, if it has no VIN), oldest
    /// first.
    pub fn price_history(&self, key: &str) -> Result<Vec<(NaiveDateTime, Option<u32>)>> {
        let mut statement = self
            .connection
            .prepare("SELECT seen_on, price FROM prices WHERE key = ?1 ORDER BY seen_on")?;
        let history = statement
            .query_map([key], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(history)
    }
}

/// The database key for a listing: its VIN in capitals, or its URL when it has no VIN.
pub fn vehicle_key(listing: &Listing) -> String {
    match &listing.vin {
        Some(vin) => vin.to_ascii_uppercase(),
        None => listing.url.clone(),
    }
}

fn record_from_row(row: &Row) -> rusqlite::Result<Record> {
    Ok(Record {
        listing: Listing {
            dealer: row.get(0)?,
            url: row.get(1)?,
            vin: row.get(2)?,
            stock_number: row.get(3)?,
            year: row.get(4)?,
            make: row.get(5)?,
            model: row.get(6)?,
            trim: row.get(7)?,
            km: row.get(8)?,
            price: row.get(9)?,
            drivetrain: row.get(10)?,
            condition: row.get(11)?,
            days_on_lot: row.get(12)?,
        },
        source: row.get(13)?,
        first_seen: row.get(14)?,
        last_seen: row.get(15)?,
        first_price: row.get(16)?,
        decode: decode_from_row(row)?,
    })
}

/// The VIN decode columns of a `current` row, starting at column 17; `None` when the vehicle's
/// VIN has not been decoded.
fn decode_from_row(row: &Row) -> rusqlite::Result<Option<VinDecode>> {
    let Some(vin) = row.get::<_, Option<String>>(17)? else {
        return Ok(None);
    };
    Ok(Some(VinDecode {
        vin,
        make: row.get(18)?,
        model: row.get(19)?,
        model_year: row.get(20)?,
        trim: row.get(21)?,
        series: row.get(22)?,
        drive_type: row.get(23)?,
        body_class: row.get(24)?,
        displacement_l: row.get(25)?,
        cylinders: row.get(26)?,
        fuel_type: row.get(27)?,
        plant_country: row.get(28)?,
        error_code: row.get(29)?,
        error_text: row.get(30)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::{DealerOutcome, Sourced};

    fn day(d: u32) -> NaiveDateTime {
        at(d, 9)
    }

    fn at(d: u32, hour: u32) -> NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 12, d)
            .unwrap()
            .and_hms_opt(hour, 0, 0)
            .unwrap()
    }

    fn car(vin: &str, price: u32) -> Listing {
        Listing {
            dealer: "Dealer".into(),
            url: format!("https://example.com/{vin}"),
            vin: Some(vin.into()),
            stock_number: None,
            year: Some(2020),
            make: "Kia".into(),
            model: "Soul".into(),
            trim: None,
            km: Some(50_000),
            price: Some(price),
            drivetrain: None,
            condition: None,
            days_on_lot: None,
        }
    }

    fn collection(source: &str, ok: bool, cars: Vec<Listing>) -> Collection {
        Collection {
            listings: cars
                .into_iter()
                .map(|listing| Sourced {
                    source: source.into(),
                    listing,
                })
                .collect(),
            outcomes: vec![DealerOutcome {
                dealer: source.into(),
                result: if ok { Ok(0) } else { Err("down".into()) },
            }],
            duplicates: 0,
        }
    }

    #[test]
    fn first_save_records_new_vehicles() {
        let mut db = Database::open_in_memory().unwrap();
        let summary = db
            .save(day(1), &collection("A", true, vec![car("V1", 10_000)]))
            .unwrap();
        assert_eq!(summary.new_vehicles, 1);
        let current = db.current().unwrap();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].first_seen, day(1));
        assert_eq!(current[0].first_price, Some(10_000));
    }

    #[test]
    fn price_drop_is_recorded_and_first_seen_kept() {
        let mut db = Database::open_in_memory().unwrap();
        db.save(day(1), &collection("A", true, vec![car("V1", 10_000)]))
            .unwrap();
        let summary = db
            .save(day(2), &collection("A", true, vec![car("V1", 9_000)]))
            .unwrap();
        assert_eq!(summary.price_changes, 1);
        let record = &db.current().unwrap()[0];
        assert_eq!(record.first_seen, day(1));
        assert_eq!(record.last_seen, day(2));
        assert_eq!(record.price_change(), Some(-1_000));
        let history = db.price_history("V1").unwrap();
        assert_eq!(history, [(day(1), Some(10_000)), (day(2), Some(9_000))]);
    }

    #[test]
    fn vehicle_missing_from_a_successful_run_is_no_longer_current() {
        let mut db = Database::open_in_memory().unwrap();
        db.save(
            day(1),
            &collection("A", true, vec![car("V1", 1), car("V2", 1)]),
        )
        .unwrap();
        db.save(day(2), &collection("A", true, vec![car("V1", 1)]))
            .unwrap();
        let current = db.current().unwrap();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].listing.vin.as_deref(), Some("V1"));
    }

    #[test]
    fn vehicle_gone_in_a_later_run_the_same_day_is_not_current() {
        let mut db = Database::open_in_memory().unwrap();
        db.save(
            at(8, 9),
            &collection("A", true, vec![car("V1", 1), car("V2", 1)]),
        )
        .unwrap();
        db.save(at(8, 15), &collection("A", true, vec![car("V1", 1)]))
            .unwrap();
        assert_eq!(db.current().unwrap().len(), 1);
    }

    #[test]
    fn failed_run_keeps_last_known_vehicles_current() {
        let mut db = Database::open_in_memory().unwrap();
        db.save(day(1), &collection("A", true, vec![car("V1", 1)]))
            .unwrap();
        db.save(day(2), &collection("A", false, vec![])).unwrap();
        assert_eq!(db.current().unwrap().len(), 1);
    }

    fn decode(vin: &str, drive_type: Option<&str>) -> VinDecode {
        VinDecode {
            vin: vin.into(),
            make: Some("KIA".into()),
            model: Some("Soul".into()),
            model_year: Some(2020),
            trim: None,
            series: None,
            drive_type: drive_type.map(String::from),
            body_class: None,
            displacement_l: Some("2.0".into()),
            cylinders: Some("4".into()),
            fuel_type: None,
            plant_country: None,
            error_code: Some("0".into()),
            error_text: None,
        }
    }

    #[test]
    fn only_undecoded_vins_are_listed_for_decoding() {
        let mut db = Database::open_in_memory().unwrap();
        let mut no_vin = car("V3", 1);
        no_vin.vin = None;
        db.save(
            day(1),
            &collection("A", true, vec![car("V1", 1), car("v2", 1), no_vin]),
        )
        .unwrap();
        assert_eq!(db.vins_to_decode().unwrap(), ["V1", "V2"]);
        db.save_decodes(day(1), &[decode("V1", None)]).unwrap();
        assert_eq!(db.vins_to_decode().unwrap(), ["V2"]);
    }

    #[test]
    fn current_records_carry_their_decode() {
        let mut db = Database::open_in_memory().unwrap();
        db.save(
            day(1),
            &collection("A", true, vec![car("v1", 1), car("V2", 1)]),
        )
        .unwrap();
        let decoded = decode("V1", Some("AWD/All-Wheel Drive"));
        db.save_decodes(day(1), std::slice::from_ref(&decoded))
            .unwrap();
        let mut current = db.current().unwrap();
        current.sort_by(|a, b| a.listing.vin.cmp(&b.listing.vin));
        assert_eq!(current[0].decode, None);
        assert_eq!(current[1].decode, Some(decoded));
        assert_eq!(current[1].drive(), Some(Drive::Awd));
    }

    #[test]
    fn listing_drivetrain_wins_over_decode() {
        let mut listing = car("V1", 1);
        listing.drivetrain = Some("FWD".into());
        let record = Record {
            listing,
            source: "A".into(),
            first_seen: day(1),
            last_seen: day(1),
            first_price: None,
            decode: Some(decode("V1", Some("AWD/All-Wheel Drive"))),
        };
        assert_eq!(record.drive(), Some(Drive::Fwd));
    }

    #[test]
    fn listing_without_vin_is_keyed_by_url() {
        let mut listing = car("V1", 1);
        listing.vin = None;
        assert_eq!(vehicle_key(&listing), "https://example.com/V1");
    }
}
