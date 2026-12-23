//! Data providers: Yahoo (bars, quotes, search, stream, company numbers), NSE's daily files and
//! feeds, AMFI fund lists, news feeds, OpenFIGI and the optional language model.
use thiserror::Error;

pub mod amfi;
pub mod bhavcopy;
pub mod gdelt;
pub mod llm;
pub mod markets;
pub mod news;
pub mod openfigi;
pub mod universe;
pub mod upstox;
pub mod upstox_feed;
pub mod us_listings;
pub mod yahoo;
pub mod yahoo_stream;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProviderError {
    #[error("provider unavailable: {0}")]
    Unavailable(String),
    #[error("symbol not found: {0}")]
    SymbolNotFound(String),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
}
