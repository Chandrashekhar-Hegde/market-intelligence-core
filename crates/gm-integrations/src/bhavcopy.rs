//! NSE's own end-of-day file (the "bhavcopy"): every listing's official open, high, low, close,
//! previous close and traded quantity for one day, from nsearchives. One file a day covers the
//! whole exchange, which is how the universe screen sees every stock and ETF (roadmap #45).
//! Format changed in July 2024 (UDiFF); both are read. Holidays answer 404.

use chrono::{Datelike, NaiveDate};

use crate::ProviderError;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub symbol: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    /// The exchange's previous close, adjusted on ex-dates for splits and bonuses.
    pub prev_close: f64,
    pub volume: f64,
    /// The company's name (the newer file format carries it; the older one doesn't).
    pub name: Option<String>,
}

const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];
/// The first trading day published only in the new (UDiFF) format.
fn udiff_from() -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 7, 8).expect("date")
}

pub fn urls(base: &str, d: NaiveDate) -> Vec<String> {
    let new = format!(
        "{base}/content/cm/BhavCopy_NSE_CM_0_0_0_{}_F_0000.csv.zip",
        d.format("%Y%m%d")
    );
    let m = MONTHS[d.month0() as usize];
    let old = format!(
        "{base}/content/historical/EQUITIES/{}/{m}/cm{:02}{m}{}bhav.csv.zip",
        d.year(),
        d.day(),
        d.year()
    );
    if d >= udiff_from() {
        vec![new, old]
    } else {
        vec![old, new]
    }
}

/// The one file inside a ZIP archive, inflated (stored or deflate; read via the central
/// directory, so data descriptors are handled).
pub fn unzip_single(zip: &[u8]) -> Result<Vec<u8>, String> {
    let u16_at = |i: usize| {
        zip.get(i..i + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
    };
    let u32_at = |i: usize| {
        zip.get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let eocd = (0..zip.len().saturating_sub(21))
        .rev()
        .find(|&i| u32_at(i) == Some(0x0605_4b50))
        .ok_or("no end of central directory")?;
    let cd = u32_at(eocd + 16).ok_or("bad directory offset")?;
    if u32_at(cd) != Some(0x0201_4b50) {
        return Err("bad central directory".into());
    }
    let method = u16_at(cd + 10).ok_or("short")?;
    let size = u32_at(cd + 20).ok_or("short")?;
    let local = u32_at(cd + 42).ok_or("short")?;
    if u32_at(local) != Some(0x0403_4b50) {
        return Err("bad local header".into());
    }
    let start =
        local + 30 + u16_at(local + 26).ok_or("short")? + u16_at(local + 28).ok_or("short")?;
    let data = zip.get(start..start + size).ok_or("truncated")?;
    match method {
        0 => Ok(data.to_vec()),
        8 => miniz_oxide::inflate::decompress_to_vec(data).map_err(|e| format!("inflate: {e:?}")),
        m => Err(format!("compression method {m} not supported")),
    }
}

/// EQ-series rows (ordinary shares and ETFs) of one day's file, either format.
pub fn parse(csv: &str) -> Vec<Row> {
    let mut lines = csv.lines();
    let Some(header) = lines.next() else {
        return Vec::new();
    };
    let cols: Vec<&str> = header.split(',').map(str::trim).collect();
    let at = |names: &[&str]| cols.iter().position(|c| names.contains(c));
    let (Some(sym), Some(ser), Some(o), Some(h), Some(l), Some(c), Some(pc), Some(v)) = (
        at(&["SYMBOL", "TckrSymb"]),
        at(&["SERIES", "SctySrs"]),
        at(&["OPEN", "OpnPric"]),
        at(&["HIGH", "HghPric"]),
        at(&["LOW", "LwPric"]),
        at(&["CLOSE", "ClsPric"]),
        at(&["PREVCLOSE", "PrvsClsgPric"]),
        at(&["TOTTRDQTY", "TtlTradgVol"]),
    ) else {
        return Vec::new();
    };
    let name = at(&["FinInstrmNm"]);
    lines
        .filter_map(|line| {
            let f: Vec<&str> = line.split(',').map(str::trim).collect();
            if f.get(ser)? != &"EQ" {
                return None;
            }
            let num = |i: usize| f.get(i)?.parse::<f64>().ok();
            let row = Row {
                symbol: f.get(sym)?.to_string(),
                open: num(o)?,
                high: num(h)?,
                low: num(l)?,
                close: num(c)?,
                prev_close: num(pc)?,
                volume: num(v)?,
                name: name
                    .and_then(|i| f.get(i))
                    .filter(|n| !n.is_empty())
                    .map(|n| n.to_string()),
            };
            (row.close > 0.0 && row.prev_close > 0.0).then_some(row)
        })
        .collect()
}

/// An HTTP client suited to the archive (30 s timeout).
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("http client")
}

/// One day's rows from `base` (normally https://nsearchives.nseindia.com). Ok(empty) on a
/// holiday (both formats 404).
pub async fn fetch(
    http: &reqwest::Client,
    base: &str,
    d: NaiveDate,
) -> Result<Vec<Row>, ProviderError> {
    for url in urls(base, d) {
        let resp = http
            .get(&url)
            .header("User-Agent", "Mozilla/5.0 (end-of-day files only)")
            .send()
            .await
            .map_err(|e| ProviderError::Unavailable(format!("bhavcopy: {e}")))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            continue;
        }
        if !resp.status().is_success() {
            return Err(ProviderError::Unavailable(format!(
                "bhavcopy: status {}",
                resp.status()
            )));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| ProviderError::Unavailable(format!("bhavcopy: {e}")))?;
        let csv = unzip_single(&bytes)
            .map_err(|e| ProviderError::Unavailable(format!("bhavcopy {d}: {e}")))?;
        return Ok(parse(&String::from_utf8_lossy(&csv)));
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_formats_parse_eq_rows_only() {
        let old = "SYMBOL,SERIES,OPEN,HIGH,LOW,CLOSE,LAST,PREVCLOSE,TOTTRDQTY,TOTTRDVAL,TIMESTAMP\n\
                   RELIANCE,EQ,1000,1010,990,1005,1004,995,12345,1.2E7,02-JAN-2019\n\
                   RELIANCE,BE,1,1,1,1,1,1,1,1,02-JAN-2019\n";
        let rows = parse(old);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (
                rows[0].symbol.as_str(),
                rows[0].close,
                rows[0].prev_close,
                rows[0].volume
            ),
            ("RELIANCE", 1005.0, 995.0, 12345.0)
        );
        let new = "TradDt,BizDt,Sgmt,Src,FinInstrmTp,FinInstrmId,ISIN,TckrSymb,SctySrs,XpryDt,FininstrmActlXpryDt,StrkPric,OptnTp,FinInstrmNm,OpnPric,HghPric,LwPric,ClsPric,LastPric,PrvsClsgPric,UndrlygPric,SttlmPric,OpnIntrst,ChngInOpnIntrst,TtlTradgVol,TtlTrfVal\n\
                   2025-11-20,2025-11-20,CM,NSE,STK,2885,INE002A01018,RELIANCE,EQ,,,,,RELIANCE INDUSTRIES LTD,1500,1510,1490,1505,1504,1495,,1505,,,54321,8.1E7\n";
        let rows = parse(new);
        assert_eq!(
            (rows[0].symbol.as_str(), rows[0].high, rows[0].volume),
            ("RELIANCE", 1510.0, 54321.0)
        );
        assert_eq!(rows[0].name.as_deref(), Some("RELIANCE INDUSTRIES LTD"));
        assert_eq!(
            urls("https://x", NaiveDate::from_ymd_opt(2019, 1, 2).unwrap())[0],
            "https://x/content/historical/EQUITIES/2019/JAN/cm02JAN2019bhav.csv.zip"
        );
    }

    #[test]
    fn a_stored_zip_entry_is_read_through_the_central_directory() {
        // A minimal ZIP with one stored (uncompressed) file "a.csv" = "hello".
        let data = b"hello";
        let name = b"a.csv";
        let mut z = Vec::new();
        z.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        z.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(name);
        z.extend_from_slice(data);
        let cd = z.len();
        z.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        z.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&0u32.to_le_bytes());
        z.extend_from_slice(name);
        let cd_size = z.len() - cd;
        z.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        z.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
        z.extend_from_slice(&(cd_size as u32).to_le_bytes());
        z.extend_from_slice(&(cd as u32).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        assert_eq!(unzip_single(&z).unwrap(), b"hello");
    }

    /// Real file from NSE (needs network): `cargo test -p gm-integrations -- --ignored live_bhavcopy`.
    #[tokio::test]
    #[ignore]
    async fn live_bhavcopy_reads_a_real_day() {
        let http = reqwest::Client::new();
        let rows = fetch(
            &http,
            "https://nsearchives.nseindia.com",
            NaiveDate::from_ymd_opt(2026, 11, 27).unwrap(),
        )
        .await
        .unwrap();
        assert!(
            rows.len() > 1500 && rows.iter().any(|r| r.symbol == "RELIANCE"),
            "{}",
            rows.len()
        );
    }
}
