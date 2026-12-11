//! Every US-listed common stock, by exchange, from Nasdaq Trader's symbol directory (0.29): the
//! official daily files `nasdaqlisted.txt` (NASDAQ) and `otherlisted.txt` (NYSE, NYSE American,
//! NYSE Arca, Cboe), pipe-separated, ending with a "File Creation Time" line.
//! <https://www.nasdaqtrader.com/trader.aspx?id=symboldirdefs>
//!
//! Kept: common stocks and ADRs on NASDAQ, NYSE and NYSE American. Left out: ETFs, test issues,
//! warrants, rights, units, preferreds and notes (by the directory's flags, the symbol's class
//! suffix and the security name). NYSE American is shown with the NYSE.

use crate::ProviderError;

const NASDAQ_URL: &str = "https://www.nasdaqtrader.com/dynamic/SymDir/nasdaqlisted.txt";
const OTHER_URL: &str = "https://www.nasdaqtrader.com/dynamic/SymDir/otherlisted.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// Yahoo's form: a class letter after a hyphen ("BRK-B").
    pub symbol: String,
    pub name: String,
    /// "nasdaq" or "nyse" (NYSE American included).
    pub board: &'static str,
}

/// Names of securities that are not common shares.
fn not_common(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [
        "warrant",
        " rights",
        " units",
        "preferred",
        "depositary shares, each representing a 1/",
        " notes due",
        "debenture",
        "% ",
        "subordinated",
    ]
    .iter()
    .any(|w| n.contains(w))
        || n.ends_with(" unit")
        || n.ends_with(" right")
}

/// Both files into common-stock listings, NASDAQ first, each symbol once.
pub fn parse(nasdaq: &str, other: &str) -> Vec<Listing> {
    let rows = |text: &str| -> Vec<Vec<String>> {
        text.lines()
            .skip(1)
            .filter(|l| !l.starts_with("File Creation Time"))
            .map(|l| l.split('|').map(|f| f.trim().to_string()).collect())
            .collect()
    };
    let mut out = Vec::new();
    // nasdaqlisted: Symbol|Security Name|Market Category|Test Issue|Financial Status|Round Lot|ETF|NextShares
    for f in rows(nasdaq) {
        if f.len() >= 7 && f[3] == "N" && f[6] == "N" && !not_common(&f[1]) {
            out.push(Listing {
                symbol: f[0].clone(),
                name: f[1].clone(),
                board: "nasdaq",
            });
        }
    }
    // otherlisted: ACT Symbol|Security Name|Exchange|CQS Symbol|ETF|Round Lot|Test Issue|NASDAQ Symbol
    // Exchange: N = NYSE, A = NYSE American, P = NYSE Arca, Z = Cboe BZX, V = IEX.
    for f in rows(other) {
        if f.len() >= 7 && matches!(f[2].as_str(), "N" | "A") && f[4] == "N" && f[6] == "N" {
            // Class shares are "BRK.B"; "$" marks preferreds, ".U"/".W"/".R" units, warrants, rights.
            let sym = &f[0];
            let class_ok = match sym.split_once('.') {
                None => !sym.contains('$') && !sym.contains('='),
                Some((_, c)) => c.len() == 1 && !matches!(c, "U" | "W" | "R"),
            };
            if class_ok && !not_common(&f[1]) {
                out.push(Listing {
                    symbol: sym.replace('.', "-"),
                    name: f[1].clone(),
                    board: "nyse",
                });
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|l| seen.insert(l.symbol.clone()));
    out
}

async fn get(http: &reqwest::Client, url: &str) -> Result<String, ProviderError> {
    let text = http
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| ProviderError::Unavailable(format!("nasdaq trader: {e}")))?
        .text()
        .await
        .map_err(|e| ProviderError::Unavailable(format!("nasdaq trader: {e}")))?;
    // A body without the directory's header is an error page, never "no listings".
    if !text.starts_with("Symbol|") && !text.starts_with("ACT Symbol|") {
        return Err(ProviderError::Unavailable(format!(
            "nasdaq trader: unexpected body: {}",
            text.chars().take(120).collect::<String>()
        )));
    }
    Ok(text)
}

/// Today's directory, both files.
pub async fn fetch(http: &reqwest::Client) -> Result<Vec<Listing>, ProviderError> {
    let (nasdaq, other) = (get(http, NASDAQ_URL).await?, get(http, OTHER_URL).await?);
    Ok(parse(&nasdaq, &other))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Lines as published on 11 Dec 2026.
    const NASDAQ: &str = "Symbol|Security Name|Market Category|Test Issue|Financial Status|Round Lot Size|ETF|NextShares
AAAP|Pacer Barings CLO Market Flex ETF|G|N|N|100|Y|N
AACG|ATA Creativity Global - American Depositary Shares, each representing two common shares|S|N|D|100|N|N
AAPL|Apple Inc. - Common Stock|Q|N|N|100|N|N
ABLLW|Abacus Life, Inc. - Warrant|S|N|N|100|N|N
ZXZZT|NASDAQ TEST STOCK|G|Y|N|100|N|N
File Creation Time: 1211202603:01||||||";
    const OTHER: &str =
        "ACT Symbol|Security Name|Exchange|CQS Symbol|ETF|Round Lot Size|Test Issue|NASDAQ Symbol
A|Agilent Technologies, Inc. Common Stock|N|A|N|100|N|A
AAC.U|Ares Acquisition Corp Units|N|AAC.U|N|100|N|AAC=
ABR$D|Arbor Realty Trust 6.375% Series D Cumulative Redeemable Preferred Stock|N|ABRpD|N|100|N|ABR-D
BRK.B|Berkshire Hathaway Inc. Class B|N|BRK.B|N|100|N|BRK.B
IAU|iShares Gold Trust|P|IAU|Y|100|N|IAU
AE|Adams Resources & Energy, Inc. Common Stock|A|AE|N|100|N|AE
UNH|UnitedHealth Group Incorporated Common Stock|N|UNH|N|100|N|UNH
File Creation Time: 1211202603:01||||||";

    #[test]
    fn common_stocks_by_board_in_yahoo_form() {
        let l = parse(NASDAQ, OTHER);
        let syms: Vec<(&str, &str)> = l.iter().map(|x| (x.symbol.as_str(), x.board)).collect();
        assert_eq!(
            syms,
            vec![
                ("AACG", "nasdaq"),
                ("AAPL", "nasdaq"),
                ("A", "nyse"),
                ("BRK-B", "nyse"),
                ("AE", "nyse"),
                ("UNH", "nyse"),
            ]
        );
    }
}
