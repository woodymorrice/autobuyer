//! One reader per website platform. Each turns a dealer's inventory into `Listing`s.

pub mod autotrader;
pub mod convertus;
pub mod d2c;
pub mod leadbox;

use anyhow::Result;

use crate::config::{Area, Dealer, Platform};
use crate::fetch::Fetcher;
use crate::listing::Listing;

pub fn collect(fetcher: &mut Fetcher, dealer: &Dealer, area: &Area) -> Result<Vec<Listing>> {
    match dealer.platform {
        Platform::D2cMedia => d2c::collect(fetcher, dealer),
        Platform::Convertus => convertus::collect(fetcher, dealer, area),
        Platform::Leadbox => leadbox::collect(fetcher, dealer),
        Platform::Autotrader => autotrader::collect(fetcher, dealer, area),
    }
}
