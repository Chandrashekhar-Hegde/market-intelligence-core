//! What kind of thing an instrument is, how a resident of India can hold it, and what a round
//! trip costs (0.18). Pure: the symbol, Yahoo's instrument type and the name come in.
//!
//! Costs are each class's real Indian route, from a discount broker's published schedule
//! (zerodha.com/charges, read 3 Dec 2026). Every figure is listed with its arithmetic in
//! docs/CONSTANTS.md.
use serde::{Deserialize, Serialize};

use crate::analysis::{plain::DP_CHARGE, signals::ROUND_TRIP_COST};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetClass {
    /// One company's shares.
    Share,
    /// Exchange-traded funds and other funds (Yahoo calls Indian ETFs "EQUITY").
    Etf,
    /// An index: held through an index fund or ETF.
    Index,
    Currency,
    /// Gold, silver, platinum, palladium, copper, aluminium (futures).
    Metal,
    /// Crude oil (WTI, Brent), natural gas, petrol and heating oil (futures).
    Energy,
    /// Any other futures contract.
    Future,
    Crypto,
}

/// Metal futures codes (Yahoo's `XX=F`): COMEX and NYMEX.
const METALS: [&str; 7] = ["GC", "MGC", "SI", "PL", "PA", "HG", "ALI"];
/// Energy futures codes: NYMEX WTI crude, ICE Brent, natural gas, RBOB petrol, heating oil.
const ENERGY: [&str; 5] = ["CL", "BZ", "NG", "RB", "HO"];

pub fn classify(symbol: &str, instrument_type: Option<&str>, name: Option<&str>) -> AssetClass {
    let s = symbol.to_ascii_uppercase();
    let t = instrument_type.unwrap_or("");
    if t == "CRYPTOCURRENCY" {
        return AssetClass::Crypto;
    }
    if t == "CURRENCY" || s.ends_with("=X") {
        return AssetClass::Currency;
    }
    if let Some(code) = s.strip_suffix("=F") {
        return if METALS.contains(&code) {
            AssetClass::Metal
        } else if ENERGY.contains(&code) {
            AssetClass::Energy
        } else {
            AssetClass::Future
        };
    }
    if t == "FUTURE" {
        return AssetClass::Future;
    }
    if t == "INDEX" || s.starts_with('^') {
        return AssetClass::Index;
    }
    let fund = name.is_some_and(|n| {
        let n = n.to_lowercase();
        ["etf", "bees", " fund", "index", "nifty", "sensex"]
            .iter()
            .any(|w| n.contains(w))
    });
    if matches!(t, "ETF" | "MUTUALFUND") || fund {
        AssetClass::Etf
    } else {
        AssetClass::Share
    }
}

/// A round trip's cost: a share of the amount plus a fixed charge (₹) on selling.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Costs {
    pub rate: f64,
    pub fixed: f64,
}

impl Default for Costs {
    fn default() -> Self {
        EQUITY_DELIVERY
    }
}

impl Costs {
    /// What a round trip on `amount` costs, in rupees.
    pub fn on(&self, amount: f64) -> f64 {
        amount * self.rate + self.fixed
    }
}

/// NSE's sessions a year, measured from its daily files (0.37, #375): 247.8 on average over
/// 2016–2025 (weekend and Muhurat sessions included, holidays excluded).
pub const NSE_SESSIONS_A_YEAR: f64 = 248.0;
/// NYSE's and NASDAQ's sessions a year (their 252-day calendar).
pub const US_SESSIONS_A_YEAR: f64 = 252.0;
/// Currency pairs: Yahoo has a bar every weekday (52 × 5).
pub const FX_SESSIONS_A_YEAR: f64 = 260.0;

/// Sessions a year for a symbol's market, to turn a daily figure into a yearly one: India's
/// exchanges (`.NS`, `.BO`, `^NSE…`, `^BSE…`, `^CNX…`) 248, currency pairs (`=X`) 260, the rest 252.
pub fn sessions_a_year(symbol: &str) -> f64 {
    let s = symbol.to_ascii_uppercase();
    if s.ends_with(".NS")
        || s.ends_with(".BO")
        || ["^NSE", "^BSE", "^CNX"].iter().any(|p| s.starts_with(p))
    {
        NSE_SESSIONS_A_YEAR
    } else if s.ends_with("=X") {
        FX_SESSIONS_A_YEAR
    } else {
        US_SESSIONS_A_YEAR
    }
}

/// NSE delivery (shares and ETFs): STT, stamp, exchange and SEBI fees, GST, spread, plus DP.
pub const EQUITY_DELIVERY: Costs = Costs {
    rate: ROUND_TRIP_COST,
    fixed: DP_CHARGE,
};
/// NSE intraday equity (bought and sold the same day, 0.23), a round trip: brokerage 0.03% a
/// side (capped at ₹20 an order, so large orders pay less), STT 0.025% on the sell, exchange
/// 0.00297% a side (NSE's uniform charge since 1 Oct 2024), SEBI ₹10/crore a side, stamp 0.003% on
/// the buy, GST 18% on brokerage, exchange and SEBI fees, and the same kind of spread allowance
/// as delivery (0.02%); no DP charge, nothing is delivered. 0.06 + 0.025 + 0.00594 + 0.0002 +
/// 0.003 + 18% × 0.06614 + 0.02 = 0.126%.
pub const EQUITY_INTRADAY: Costs = Costs {
    rate: 0.00126,
    fixed: 0.0,
};
/// A liquid US share or ETF (SPY, QQQ, the most traded), a round trip: a commission-free broker,
/// SEC and FINRA fees, and a cent's spread on a large-cap price, about 0.02% (0.37, #375: it was
/// typed as 0.0002 in five places).
pub const US_EQUITY_INTRADAY: Costs = Costs {
    rate: 0.0002,
    fixed: 0.0,
};
/// A US share held for weeks, a round trip with a wider spread allowance for smaller names, as
/// the S&P 500 reversal study used (0.1%).
pub const US_EQUITY_SWING: Costs = Costs {
    rate: 0.001,
    fixed: 0.0,
};
/// NSE currency futures, a round trip: brokerage 0.03% a side (capped at ₹20 an order, so large
/// orders pay less), exchange 0.00035% a side, SEBI 0.0001% a side, stamp 0.0001% on the buy,
/// GST 18% on brokerage, exchange and SEBI fees; no STT. 0.06% + 0.0007% + 0.0002% + 0.0001% +
/// 18% × 0.0609% = 0.072%.
pub const CURRENCY_FUTURES: Costs = Costs {
    rate: 0.00072,
    fixed: 0.0,
};
/// MCX commodity futures (non-agri), a round trip: brokerage 0.03% a side, CTT 0.01% on the
/// sell, exchange 0.0021% a side, SEBI 0.0001% a side, stamp 0.002% on the buy, GST 18% on
/// brokerage, exchange and SEBI fees. 0.06% + 0.01% + 0.0042% + 0.0002% + 0.002% + 18% × 0.0644%
/// = 0.088%.
pub const MCX_FUTURES: Costs = Costs {
    rate: 0.00088,
    fixed: 0.0,
};

/// The Yahoo code of a futures or currency symbol: "GC=F" → "GC", "INR=X" → "USDINR".
fn code(symbol: &str) -> String {
    let s = symbol.to_ascii_uppercase();
    if let Some(c) = s.strip_suffix("=F") {
        return c.to_string();
    }
    let c = s.trim_end_matches("=X");
    // Yahoo writes the dollar's own pairs without "USD": INR=X is USD/INR, JPY=X is USD/JPY.
    // Only currency symbols: ALI=F (aluminium) is not a pair.
    if c.len() == 3 && s.ends_with("=X") {
        format!("USD{c}")
    } else {
        c.to_string()
    }
}

/// The currency pairs a resident of India may trade: those listed on NSE and BSE currency
/// derivatives. RBI allows residents to deal in forex only with authorised persons and on
/// platforms it authorises or the recognised exchanges (RBI Alert List, updated 19 Nov 2025).
pub const INDIAN_PAIRS: [&str; 7] = [
    "USDINR", "EURINR", "GBPINR", "JPYINR", "EURUSD", "GBPUSD", "USDJPY",
];

/// Gold and silver are held in India through ETFs on NSE; other metals and energy as MCX futures.
pub fn costs(symbol: &str, class: AssetClass) -> Costs {
    match class {
        AssetClass::Currency => CURRENCY_FUTURES,
        AssetClass::Metal if matches!(code(symbol).as_str(), "GC" | "MGC" | "SI") => {
            EQUITY_DELIVERY
        }
        AssetClass::Metal | AssetClass::Energy | AssetClass::Future => MCX_FUTURES,
        // ponytail: crypto keeps the share rate until an Indian exchange's fee schedule is
        // confirmed (CoinDCX refused the fetch, WazirX publishes none for spot).
        _ => EQUITY_DELIVERY,
    }
}

/// How a resident of India can hold it, in one plain sentence; None for shares, ETFs and indices
/// (the page already says how).
pub fn route(symbol: &str, class: AssetClass) -> Option<String> {
    let c = code(symbol);
    Some(match class {
        AssetClass::Currency if INDIAN_PAIRS.contains(&c.as_str()) => format!(
            "Tradable in India: {}/{} futures on NSE and BSE.{}",
            &c[..3],
            &c[3..],
            if c.ends_with("INR") {
                " Up means a weaker rupee."
            } else {
                ""
            }
        ),
        AssetClass::Currency => "Watch only: RBI lets residents trade forex only in the pairs listed on Indian exchanges (the rupee against the dollar, euro, pound and yen, and euro-dollar, pound-dollar and dollar-yen). Offshore forex platforms are on RBI's alert list.".into(),
        AssetClass::Metal => match c.as_str() {
            "GC" | "MGC" => "To hold gold in India: a gold ETF on NSE (GOLDBEES and others), priced in rupees.".into(),
            "SI" => "To hold silver in India: a silver ETF on NSE (SILVERBEES and others), priced in rupees.".into(),
            "HG" | "ALI" => "Traded in India as MCX futures, in large lots; there is no ETF.".into(),
            _ => "Watch only: no Indian ETF or exchange contract.".into(),
        },
        AssetClass::Energy => match c.as_str() {
            "CL" | "NG" => "Traded in India as MCX futures, in large lots; there is no ETF.".into(),
            _ => "Watch only: no Indian ETF or exchange contract.".into(),
        },
        AssetClass::Future => "A futures contract: check whether an Indian exchange lists it.".into(),
        AssetClass::Crypto => "Tradable on Indian crypto exchanges; 1% of each sale is held back as tax (TDS, Income-tax Act section 194S).".into(),
        AssetClass::Share | AssetClass::Etf | AssetClass::Index => return None,
    })
}

/// Splits and bonuses exist only for shares and funds; a jump in a currency, futures or index
/// series is a real move or a contract roll, never a split.
pub fn can_split(class: AssetClass) -> bool {
    matches!(class, AssetClass::Share | AssetClass::Etf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_are_sorted_into_their_classes() {
        let c = |s: &str, t: Option<&str>, n: Option<&str>| classify(s, t, n);
        assert_eq!(
            c("RELIANCE.NS", Some("EQUITY"), Some("Reliance Industries")),
            AssetClass::Share
        );
        assert_eq!(
            c(
                "GOLDBEES.NS",
                Some("EQUITY"),
                Some("Nippon India ETF Gold BeES")
            ),
            AssetClass::Etf
        );
        assert_eq!(c("^NSEI", Some("INDEX"), None), AssetClass::Index);
        assert_eq!(c("INR=X", Some("CURRENCY"), None), AssetClass::Currency);
        assert_eq!(c("EURUSD=X", None, None), AssetClass::Currency);
        assert_eq!(c("GC=F", Some("FUTURE"), None), AssetClass::Metal);
        assert_eq!(c("BZ=F", Some("FUTURE"), None), AssetClass::Energy);
        assert_eq!(c("ES=F", Some("FUTURE"), None), AssetClass::Future);
        assert_eq!(
            c("BTC-USD", Some("CRYPTOCURRENCY"), None),
            AssetClass::Crypto
        );
        // A hyphen is not crypto: Bajaj Auto is a share.
        assert_eq!(
            c("BAJAJ-AUTO.NS", Some("EQUITY"), Some("Bajaj Auto")),
            AssetClass::Share
        );
    }

    #[test]
    fn costs_follow_the_indian_route() {
        assert_eq!(costs("RELIANCE.NS", AssetClass::Share), EQUITY_DELIVERY);
        assert_eq!(
            costs("GC=F", AssetClass::Metal),
            EQUITY_DELIVERY,
            "gold through an ETF"
        );
        assert_eq!(costs("HG=F", AssetClass::Metal), MCX_FUTURES);
        assert_eq!(costs("CL=F", AssetClass::Energy), MCX_FUTURES);
        assert_eq!(costs("INR=X", AssetClass::Currency), CURRENCY_FUTURES);
        // ₹1 lakh: currency futures about ₹72, shares ₹250 plus DP.
        assert!((CURRENCY_FUTURES.on(100_000.0) - 72.0).abs() < 1e-9);
        assert!((EQUITY_DELIVERY.on(100_000.0) - 250.0 - DP_CHARGE).abs() < 1e-9);
        // The arithmetic in the doc comments.
        let fx = 2.0 * 0.0003
            + 2.0 * 0.0000035
            + 2.0 * 0.000001
            + 0.000001
            + 0.18 * (2.0 * 0.0003 + 2.0 * 0.0000035 + 2.0 * 0.000001);
        assert!((fx - CURRENCY_FUTURES.rate).abs() < 2e-6, "{fx}");
        let mcx = 2.0 * 0.0003
            + 0.0001
            + 2.0 * 0.000021
            + 2.0 * 0.000001
            + 0.00002
            + 0.18 * (2.0 * 0.0003 + 2.0 * 0.000021 + 2.0 * 0.000001);
        assert!((mcx - MCX_FUTURES.rate).abs() < 2e-6, "{mcx}");
    }

    #[test]
    fn the_route_says_what_a_resident_may_do() {
        let r = |s: &str, c| route(s, c).unwrap();
        assert!(r("INR=X", AssetClass::Currency).starts_with("Tradable in India: USD/INR"));
        assert!(r("INR=X", AssetClass::Currency).contains("weaker rupee"));
        assert!(r("JPY=X", AssetClass::Currency).starts_with("Tradable in India: USD/JPY"));
        assert!(r("AUDUSD=X", AssetClass::Currency).starts_with("Watch only"));
        assert!(r("GC=F", AssetClass::Metal).contains("GOLDBEES"));
        assert!(r("PL=F", AssetClass::Metal).starts_with("Watch only"));
        assert!(r("BZ=F", AssetClass::Energy).starts_with("Watch only"));
        assert!(r("CL=F", AssetClass::Energy).contains("MCX"));
        // Three-letter futures codes are not dollar pairs.
        assert!(r("ALI=F", AssetClass::Metal).contains("MCX"));
        assert!(r("MGC=F", AssetClass::Metal).contains("GOLDBEES"));
        assert_eq!(costs("MGC=F", AssetClass::Metal), EQUITY_DELIVERY);
        assert_eq!(route("RELIANCE.NS", AssetClass::Share), None);
        assert!(!can_split(AssetClass::Metal) && can_split(AssetClass::Share));
    }
}
