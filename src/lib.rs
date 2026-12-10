//! Core of the deal-finder: configuration and criteria, fetching, platform readers, the listings
//! database, VIN decoding, and the collection, scoring, filtering and export steps that both the
//! CLI and the GUI use.

pub mod collect;
pub mod config;
pub mod criteria;
pub mod db;
pub mod export;
pub mod fetch;
pub mod filter;
pub mod judge;
pub mod listing;
pub mod readers;
pub mod scoring;
pub mod vpic;
