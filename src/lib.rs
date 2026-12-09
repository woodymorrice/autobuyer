//! Core of the deal-finder: configuration, fetching, platform readers, the listings database,
//! and the collection, filtering and export steps that both the CLI and the GUI use.

pub mod collect;
pub mod config;
pub mod db;
pub mod export;
pub mod fetch;
pub mod filter;
pub mod listing;
pub mod readers;
pub mod vpic;
