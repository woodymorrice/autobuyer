//! Loading `config.toml`: request settings, the area to search, and the dealers to collect from.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub fetch: FetchConfig,
    pub area: Area,
    pub listings: ListingRules,
    pub storage: Storage,
    pub vin_decoding: VinDecoding,
    pub dealers: Vec<Dealer>,
}

/// Where VINs are decoded (NHTSA's vPIC batch service) and how many go in one request.
#[derive(Debug, Clone, Deserialize)]
pub struct VinDecoding {
    pub url: String,
    pub batch_size: usize,
}

/// Clean-up applied to every collected listing.
#[derive(Debug, Clone, Deserialize)]
pub struct ListingRules {
    /// Prices below this are placeholders (some dealers list $1) and are recorded as no price.
    pub min_price: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Storage {
    /// Path of the SQLite database file, relative to where the program runs.
    pub database: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FetchConfig {
    /// Minimum pause between two requests, in milliseconds.
    pub delay_ms: u64,
    pub user_agent: String,
}

/// Where vehicles must be. Readers whose source states each vehicle's city drop the rest.
#[derive(Debug, Clone, Deserialize)]
pub struct Area {
    pub city: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Dealer {
    pub name: String,
    pub platform: Platform,
    /// Where the reader starts: the used inventory page, the LeadBox inventory file, or the
    /// Autotrader search URL.
    pub inventory_url: String,
    /// For D2C Media sites that list a dealer group's shared inventory: the store IDs to keep,
    /// each mapped to the dealer name to record. Empty (the default) keeps every vehicle under
    /// `name`.
    #[serde(default)]
    pub stores: BTreeMap<String, String>,
}

/// The website platform a dealer runs on. Each platform has its own reader.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    D2cMedia,
    Convertus,
    Leadbox,
    Autotrader,
}

pub fn load(path: &Path) -> Result<Config> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_config_parses() {
        let config = load(Path::new("config.toml")).unwrap();
        assert!(!config.dealers.is_empty());
    }
}
