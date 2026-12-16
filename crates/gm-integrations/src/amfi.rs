//! Mutual funds from AMFI (the Association of Mutual Funds in India): every scheme's latest NAV
//! with its category, and the NAV on any past date, from AMFI's own public files.

use std::collections::HashMap;

use chrono::NaiveDate;

use crate::ProviderError;

pub const NAV_ALL: &str = "https://portal.amfiindia.com/spages/NAVAll.txt";
pub const NAV_HISTORY: &str = "https://portal.amfiindia.com/DownloadNAVHistoryReport_Po.aspx";

#[derive(Debug, Clone, PartialEq)]
pub struct Scheme {
    pub code: u32,
    pub name: String,
    /// e.g. "Debt Scheme - Overnight Fund", "Other Scheme - Index Funds".
    pub category: String,
    pub plan: String,
    pub option: String,
    pub nav: f64,
    pub date: NaiveDate,
}

impl Scheme {
    /// The plan a direct investor should hold: no distributor commission, growth (no payouts).
    pub fn direct_growth(&self) -> bool {
        let text = format!("{} {} {}", self.name, self.plan, self.option).to_ascii_lowercase();
        text.contains("direct")
            && text.contains("growth")
            && !text.contains("idcw")
            && !text.contains("unclaimed")
    }
}

fn date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%d-%b-%Y").ok()
}

/// `NAVAll.txt`: category headers ("Open Ended Schemes(Debt Scheme - Overnight Fund)"), fund
/// house names, and `code;isin;isin;name;plan;option;nav;date` rows.
pub fn parse_nav_all(text: &str) -> Vec<Scheme> {
    let mut category = String::new();
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line
            .strip_prefix("Open Ended Schemes")
            .or_else(|| line.strip_prefix("Close Ended Schemes"))
            .or_else(|| line.strip_prefix("Interval Fund Schemes"))
        {
            category = rest
                .trim()
                .trim_start_matches('(')
                .trim_end_matches(')')
                .trim()
                .to_string();
            continue;
        }
        let f: Vec<&str> = line.split(';').collect();
        if f.len() < 8 {
            continue;
        }
        let (Ok(code), Ok(nav), Some(d)) = (f[0].parse::<u32>(), f[6].parse::<f64>(), date(f[7]))
        else {
            continue;
        };
        out.push(Scheme {
            code,
            name: f[3].to_string(),
            category: category.clone(),
            plan: f[4].to_string(),
            option: f[5].to_string(),
            nav,
            date: d,
        });
    }
    out
}

/// The history report: `code;name;plan;option;isin;isin;nav;date` rows. Returns NAV by code.
pub fn parse_history(text: &str) -> HashMap<u32, f64> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(';').collect();
            if f.len() < 8 {
                return None;
            }
            Some((f[0].trim().parse().ok()?, f[6].trim().parse().ok()?))
        })
        .collect()
}

async fn get(http: &reqwest::Client, url: &str) -> Result<String, ProviderError> {
    let resp = http
        .get(url)
        .header("User-Agent", "Mozilla/5.0 (daily NAV files only)")
        .send()
        .await
        .map_err(|e| {
            ProviderError::Unavailable(format!("amfi: {e} ({:?})", std::error::Error::source(&e)))
        })?;
    if !resp.status().is_success() {
        return Err(ProviderError::Unavailable(format!(
            "amfi: status {}",
            resp.status()
        )));
    }
    resp.text()
        .await
        .map_err(|e| ProviderError::Unavailable(format!("amfi: {e}")))
}

pub async fn nav_all(http: &reqwest::Client) -> Result<Vec<Scheme>, ProviderError> {
    Ok(parse_nav_all(&get(http, NAV_ALL).await?))
}

/// A business day's history file lists every open scheme (over 10,000 plans in 2026). A weekend
/// or a holiday lists only the funds that price every calendar day: 616 on Saturday 14 Nov 2026.
pub const FULL_DAY: usize = 5000;

/// Each scheme's NAV on `day`, or on its nearest earlier day with one (up to a week back).
///
/// Before 0.33 this returned the first day with any NAVs. When `day` fell on a weekend that was
/// the weekend's short file, so every fund that doesn't price on weekends had no past NAV and
/// no 1-month or 1-year return. Now it reads back until a full business day and keeps, for each
/// scheme, its latest NAV on or before `day`.
pub async fn nav_on(
    http: &reqwest::Client,
    day: NaiveDate,
) -> Result<HashMap<u32, f64>, ProviderError> {
    let mut navs = HashMap::new();
    for back in 0..7 {
        let d = day - chrono::Days::new(back);
        let ds = d.format("%d-%b-%Y");
        let earlier =
            parse_history(&get(http, &format!("{NAV_HISTORY}?frmdt={ds}&todt={ds}")).await?);
        if merge_earlier(&mut navs, earlier) {
            return Ok(navs);
        }
    }
    if navs.len() > 100 {
        return Ok(navs);
    }
    Err(ProviderError::Unavailable(format!(
        "amfi: no NAVs in the week before {day}"
    )))
}

/// Adds an earlier day's NAVs for the schemes `navs` has none for yet; true when that day was a
/// full business day, so nothing earlier is needed.
fn merge_earlier(navs: &mut HashMap<u32, f64>, earlier: HashMap<u32, f64>) -> bool {
    let full = earlier.len() >= FULL_DAY;
    for (code, nav) in earlier {
        navs.entry(code).or_insert(nav);
    }
    full
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_carry_down_and_direct_growth_is_recognised() {
        let text = "Scheme Code;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Scheme Name;Plan;Option;Net Asset Value;Date\n \n\
            Open Ended Schemes(Debt Scheme - Overnight Fund)\n \nAxis Mutual Fund\n \n\
            120000;INF1;-;Axis Overnight Fund;Direct Plan;Growth Option;1300.5;27-Nov-2026\n\
            120001;INF2;-;Axis Overnight Fund;Direct Plan;Daily IDCW;1000.0;27-Nov-2026\n\
            Open Ended Schemes(Other Scheme - Index Funds)\n\
            130000;INF3;-;UTI Nifty 50 Index Fund - Direct Plan - Growth Option;;;170.2;27-Nov-2026\n";
        let s = parse_nav_all(text);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].category, "Debt Scheme - Overnight Fund");
        assert!(s[0].direct_growth() && !s[1].direct_growth() && s[2].direct_growth());
        assert_eq!(s[2].category, "Other Scheme - Index Funds");
        let h = parse_history(
            "Scheme Code;NAV Name;Plan;Option;ISIN1;ISIN2;Net Asset Value;Date\n120000;Axis Overnight Fund;Direct Plan;Growth;INF1;-;1220.25;27-Nov-2025\n",
        );
        assert_eq!(h[&120000], 1220.25);
    }

    #[test]
    fn a_weekend_reads_back_to_the_last_business_day() {
        // Saturday: only an overnight fund priced. Friday: every scheme.
        let saturday = HashMap::from([(1u32, 1000.5)]);
        let friday: HashMap<u32, f64> = (1..=FULL_DAY as u32).map(|c| (c, 10.0)).collect();
        let mut navs = HashMap::new();
        assert!(!merge_earlier(&mut navs, saturday));
        assert!(merge_earlier(&mut navs, friday));
        assert_eq!(navs.len(), FULL_DAY);
        // The overnight fund keeps its own Saturday NAV, the latest on or before the day.
        assert_eq!(navs[&1], 1000.5);
        assert_eq!(navs[&2], 10.0);
    }
}

#[cfg(test)]
mod live {
    /// Real AMFI files (needs network): `cargo test -p gm-integrations -- --ignored live_amfi`.
    #[tokio::test]
    #[ignore]
    async fn live_amfi_lists_schemes_and_past_navs() {
        let http = crate::bhavcopy::client();
        let all = match super::nav_all(&http).await {
            Ok(a) => a,
            Err(e) => panic!("{e:?} / {:?}", std::error::Error::source(&e)),
        };
        assert!(all.len() > 5000, "{}", all.len());
        let day = all.iter().map(|s| s.date).max().unwrap() - chrono::Days::new(30);
        let past = super::nav_on(&http, day).await.unwrap();
        assert!(past.len() > 5000, "{} NAVs on {day}", past.len());
    }
}
