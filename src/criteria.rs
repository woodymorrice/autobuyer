//! Loading `criteria.toml`: the user's rules for which vehicles to keep and how to score them.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::listing::{Drive, Listing};

#[derive(Debug, Clone, Deserialize)]
pub struct Criteria {
    #[serde(default)]
    pub exclude: Exclusions,
    pub market: MarketRules,
    pub mileage: MileageRules,
    /// The file as written, given to Claude in the judgment stage.
    #[serde(skip)]
    pub text: String,
}

/// Vehicles not wanted at all: they are not collected, and hidden if already stored. Text is
/// compared case ignored.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Exclusions {
    /// Whole make names, e.g. `Ford`.
    #[serde(default)]
    pub makes: Vec<String>,
    /// Whole model names, e.g. `Escape`.
    #[serde(default)]
    pub models: Vec<String>,
    /// Parts of body type names, e.g. `truck` (matching `Pick-up Truck`, `Trucks`...).
    #[serde(default)]
    pub bodies: Vec<String>,
    /// Drivetrains as written in the file, e.g. `FWD`; read into `drives` by [`load`].
    #[serde(default, rename = "drives")]
    pub drive_names: Vec<String>,
    #[serde(skip)]
    pub drives: Vec<Drive>,
}

impl Exclusions {
    /// Whether `listing` is excluded. `drive` is its drivetrain, if known; a listing whose body
    /// type or drivetrain is unknown is not excluded on that ground.
    pub fn excludes(&self, listing: &Listing, drive: Option<Drive>) -> bool {
        let same = |names: &[String], value: &str| {
            names
                .iter()
                .any(|name| name.trim().eq_ignore_ascii_case(value.trim()))
        };
        let body = listing.body.as_deref().unwrap_or("").to_lowercase();
        same(&self.makes, &listing.make)
            || same(&self.models, &listing.model)
            || (!body.is_empty()
                && self
                    .bodies
                    .iter()
                    .any(|part| body.contains(&part.trim().to_lowercase())))
            || drive.is_some_and(|drive| self.drives.contains(&drive))
    }
}

/// Which vehicles a listing's price is compared with.
#[derive(Debug, Clone, Deserialize)]
pub struct MarketRules {
    /// Comparable vehicles' model years are within this many years of the listing's.
    pub year_range: u16,
    /// No market estimate is made from fewer comparable vehicles than this.
    pub min_comparables: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MileageRules {
    /// Km per year above this is flagged.
    pub high_km_per_year: u32,
}

pub fn load(path: &Path) -> Result<Criteria> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut criteria: Criteria =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    for name in &criteria.exclude.drive_names {
        match Drive::from_text(name) {
            Some(drive) => criteria.exclude.drives.push(drive),
            None => bail!(
                "{}: [exclude] drives has {name:?}; use AWD, 4WD, FWD or RWD",
                path.display()
            ),
        }
    }
    criteria.text = text;
    Ok(criteria)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(make: &str, model: &str, body: Option<&str>) -> Listing {
        Listing {
            dealer: "Dealer".into(),
            url: "https://example.com/1".into(),
            vin: None,
            stock_number: None,
            year: Some(2020),
            make: make.into(),
            model: model.into(),
            trim: None,
            km: None,
            price: None,
            drivetrain: None,
            body: body.map(String::from),
            condition: None,
            days_on_lot: None,
            price_rating: None,
        }
    }

    #[test]
    fn excluded_make_model_body_and_drive_are_recognised() {
        let exclude = Exclusions {
            makes: vec!["ford".into()],
            models: vec!["Soul".into()],
            bodies: vec!["truck".into()],
            drives: vec![Drive::Fwd],
            ..Exclusions::default()
        };
        let suv = listing("Toyota", "RAV4", Some("SUV"));
        assert!(!exclude.excludes(&suv, Some(Drive::Awd)));
        assert!(exclude.excludes(&listing("Ford", "Escape", Some("SUV")), None));
        assert!(exclude.excludes(&listing("Kia", "Soul", None), None));
        assert!(exclude.excludes(&listing("RAM", "1500", Some("Pick-up Truck")), None));
        assert!(exclude.excludes(&suv, Some(Drive::Fwd)));
    }

    #[test]
    fn unknown_body_or_drive_is_not_excluded() {
        let exclude = Exclusions {
            bodies: vec!["truck".into()],
            drives: vec![Drive::Fwd],
            ..Exclusions::default()
        };
        assert!(!exclude.excludes(&listing("RAM", "1500", None), None));
    }

    #[test]
    fn repo_criteria_parses() {
        let criteria = load(Path::new("criteria.toml")).unwrap();
        assert!(criteria.market.min_comparables > 0);
        assert!(criteria.text.contains("red_flags"));
    }
}
