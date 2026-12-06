//! The calibration run (owner decision, 27 Nov 2026): every headline the desk sources carry is
//! appended once to `news.jsonl` in `GM_DATA_DIR` (a Railway volume), with the companies it
//! names and how the built-in readers read it. What prices did afterwards is worked out from
//! price history when the calibration is asked for, so nothing but headlines is stored.
//! ponytail: one append-only JSONL file and an in-memory set of seen titles; fine for a few
//! hundred headlines a day for years (~60 MB/year). Move to Postgres (#80) if it grows past that.

use std::{
    collections::HashSet,
    fs::OpenOptions,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    sync::Mutex,
};

use chrono::{DateTime, Utc};
use gm_domain::analysis::{
    macro_news::read_macro,
    news_reader::{Reading, read_headline},
};
use gm_integrations::{
    news::{Story, dedupe_key},
    universe::companies_named,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub recorded_at: DateTime<Utc>,
    pub seen_at: DateTime<Utc>,
    pub title: String,
    pub url: String,
    pub publisher: String,
    pub source: String,
    /// NIFTY 50 symbols the headline names.
    pub symbols: Vec<String>,
    /// The company reader's reading (built-in).
    pub reading: Reading,
    /// The market-news reader's theme and (asset, direction) effects.
    pub theme: String,
    pub impacts: Vec<(String, i8)>,
}

pub const BACKFILL_FILE: &str = "news_backfill.jsonl";
/// The model's company readings of recorded headlines, one `{title, reading}` per line.
pub const MODEL_FILE: &str = "model_readings.jsonl";
/// The model's market readings of desk headlines (theme and asset effects), kept so a restart
/// doesn't fall back to the keyword reader while the model reads ~150 headlines again (0.22).
pub const MARKET_FILE: &str = "market_readings.jsonl";

#[derive(Serialize, Deserialize)]
struct MarketRow {
    title: String,
    reading: gm_integrations::llm::MarketReading,
}

#[derive(Serialize, Deserialize)]
struct ModelRow {
    title: String,
    reading: Reading,
}

/// A lean that today's news changed (0.21), kept so the change can be scored: did buying (or
/// holding off) on the news pay after costs?
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Flip {
    pub at: DateTime<Utc>,
    pub symbol: String,
    /// The lean the news gave: buy_now, wait or avoid.
    pub action: gm_domain::analysis::lean::Action,
    /// +1 the news favoured buying, −1 against.
    pub stance: i8,
    pub driver: String,
}

pub const FLIPS_FILE: &str = "news_flips.jsonl";

pub struct Recorder {
    path: PathBuf,
    seen: Mutex<HashSet<String>>,
}

impl Recorder {
    /// Opens (creating) `dir/news.jsonl` and remembers every title already in it.
    pub fn open(dir: &std::path::Path) -> std::io::Result<Self> {
        Self::open_file(dir, "news.jsonl")
    }

    /// The historical backfill (`backfill_news` binary) writes here, beside the live file.
    pub fn open_backfill(dir: &std::path::Path) -> std::io::Result<Self> {
        Self::open_file(dir, BACKFILL_FILE)
    }

    fn open_file(dir: &std::path::Path, name: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(name);
        let mut seen = HashSet::new();
        if path.exists() {
            for line in BufReader::new(std::fs::File::open(&path)?).lines() {
                if let Ok(r) = serde_json::from_str::<Record>(&line?) {
                    seen.insert(dedupe_key(&r.title));
                }
            }
        }
        Ok(Self {
            path,
            seen: Mutex::new(seen),
        })
    }

    /// Appends the stories not recorded before; returns how many were new.
    pub fn record(&self, stories: &[Story]) -> std::io::Result<usize> {
        let mut seen = self.seen.lock().expect("recorder lock");
        let now = Utc::now();
        let mut lines = String::new();
        let mut new = 0;
        for story in stories {
            if !seen.insert(dedupe_key(&story.title)) {
                continue;
            }
            let reading = read_macro(&story.title);
            let record = Record {
                recorded_at: now,
                seen_at: story.seen_at,
                title: story.title.clone(),
                url: story.url.clone(),
                publisher: story.publisher.clone(),
                source: story.source.clone(),
                symbols: companies_named(&story.title)
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
                reading: read_headline(&story.title),
                theme: reading.theme.to_string(),
                impacts: reading
                    .impacts
                    .iter()
                    .map(|i| (i.asset.to_string(), i.direction))
                    .collect(),
            };
            lines.push_str(&serde_json::to_string(&record).expect("record serialises"));
            lines.push('\n');
            new += 1;
        }
        if new > 0 {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?
                .write_all(lines.as_bytes())?;
        }
        Ok(new)
    }

    /// Appends records (JSONL, the recorder's format) not already in this file; returns how many
    /// were new. Used to bring the workstation backfill onto the server's volume.
    pub fn import_records(&self, jsonl: &str) -> std::io::Result<usize> {
        let mut seen = self.seen.lock().expect("recorder lock");
        let mut text = String::new();
        let mut new = 0;
        for line in jsonl.lines() {
            let Ok(record) = serde_json::from_str::<Record>(line) else {
                continue;
            };
            if seen.insert(dedupe_key(&record.title)) {
                text.push_str(line.trim());
                text.push('\n');
                new += 1;
            }
        }
        if new > 0 {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?
                .write_all(text.as_bytes())?;
        }
        Ok(new)
    }

    /// Appends model readings (JSONL `{title, reading}`) for titles not yet read.
    pub fn import_model_readings(&self, jsonl: &str) -> std::io::Result<usize> {
        let known = self.model_readings();
        let mut rows = Vec::new();
        let mut titles = HashSet::new();
        for line in jsonl.lines() {
            if let Ok(row) = serde_json::from_str::<ModelRow>(line)
                && !known.contains_key(&row.title)
                && titles.insert(row.title.clone())
            {
                rows.push((row.title, row.reading));
            }
        }
        self.append_model_readings(&rows)?;
        Ok(rows.len())
    }

    /// Where a trading day's 1-minute bars are kept (`intraday/<date>.jsonl`, one line per
    /// instrument). Yahoo keeps only 60 days of 5-minute bars, too few to test day-trading
    /// rules, so the app keeps its own from 28 Nov 2026 on.
    pub fn intraday_path(&self, day: chrono::NaiveDate) -> PathBuf {
        self.path
            .with_file_name("intraday")
            .join(format!("{day}.jsonl"))
    }

    /// Writes a day's bars once; false when that day is already kept.
    pub fn write_intraday(
        &self,
        day: chrono::NaiveDate,
        lines: &[String],
    ) -> std::io::Result<bool> {
        let path = self.intraday_path(day);
        if path.exists() || lines.is_empty() {
            return Ok(false);
        }
        std::fs::create_dir_all(path.parent().expect("has a parent"))?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, lines.join("\n") + "\n")?;
        std::fs::rename(tmp, &path)?;
        Ok(true)
    }

    /// The model's stored market readings, by title.
    pub fn market_readings(
        &self,
    ) -> std::collections::HashMap<String, gm_integrations::llm::MarketReading> {
        let Ok(file) = std::fs::File::open(self.path.with_file_name(MARKET_FILE)) else {
            return Default::default();
        };
        BufReader::new(file)
            .lines()
            .map_while(Result::ok)
            .filter_map(|l| serde_json::from_str::<MarketRow>(&l).ok())
            .map(|r| (r.title, r.reading))
            .collect()
    }

    pub fn append_market_readings(
        &self,
        rows: &[(String, gm_integrations::llm::MarketReading)],
    ) -> std::io::Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let _guard = self.seen.lock().expect("recorder lock");
        let mut text = String::new();
        for (title, reading) in rows {
            text.push_str(
                &serde_json::to_string(&MarketRow {
                    title: title.clone(),
                    reading: reading.clone(),
                })
                .expect("serialises"),
            );
            text.push('\n');
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path.with_file_name(MARKET_FILE))?
            .write_all(text.as_bytes())
    }

    /// The model's stored readings, by title.
    pub fn model_readings(&self) -> std::collections::HashMap<String, Reading> {
        let path = self.path.with_file_name(MODEL_FILE);
        let Ok(file) = std::fs::File::open(path) else {
            return Default::default();
        };
        BufReader::new(file)
            .lines()
            .map_while(Result::ok)
            .filter_map(|l| serde_json::from_str::<ModelRow>(&l).ok())
            .map(|r| (r.title, r.reading))
            .collect()
    }

    pub fn append_model_readings(&self, rows: &[(String, Reading)]) -> std::io::Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let _guard = self.seen.lock().expect("recorder lock");
        let mut text = String::new();
        for (title, reading) in rows {
            text.push_str(
                &serde_json::to_string(&ModelRow {
                    title: title.clone(),
                    reading: reading.clone(),
                })
                .expect("serialises"),
            );
            text.push('\n');
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path.with_file_name(MODEL_FILE))?
            .write_all(text.as_bytes())
    }

    /// Appends a news-driven change once per listing, action and day.
    pub fn record_flip(&self, flip: &Flip) -> std::io::Result<()> {
        let mut seen = self.seen.lock().expect("recorder lock");
        let key = format!(
            "flip:{}:{}:{:?}",
            flip.symbol,
            event_date(flip.at),
            flip.action
        );
        if !seen.insert(key) {
            return Ok(());
        }
        let mut line = serde_json::to_string(flip).expect("serialises");
        line.push('\n');
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path.with_file_name(FLIPS_FILE))?
            .write_all(line.as_bytes())
    }

    /// Every news-driven change recorded, one per listing, action and day.
    pub fn flips(&self) -> Vec<Flip> {
        let _guard = self.seen.lock().expect("recorder lock");
        let Ok(f) = std::fs::File::open(self.path.with_file_name(FLIPS_FILE)) else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        BufReader::new(f)
            .lines()
            .map_while(Result::ok)
            .filter_map(|l| serde_json::from_str::<Flip>(&l).ok())
            .filter(|f| seen.insert((f.symbol.clone(), event_date(f.at), f.action)))
            .collect()
    }

    /// Every record: the live file and, beside it, the historical backfill.
    pub fn read_all(&self) -> std::io::Result<Vec<Record>> {
        let _guard = self.seen.lock().expect("recorder lock");
        let mut out = Vec::new();
        let backfill = self.path.with_file_name(BACKFILL_FILE);
        for path in [&self.path, &backfill] {
            if path.exists() {
                out.extend(
                    BufReader::new(std::fs::File::open(path)?)
                        .lines()
                        .map_while(Result::ok)
                        .filter_map(|l| serde_json::from_str::<Record>(&l).ok()),
                );
            }
        }
        // The live file and the backfill may share a headline: keep the first.
        let mut seen = HashSet::new();
        out.retain(|r| seen.insert(dedupe_key(&r.title)));
        Ok(out)
    }
}

/// The first trading day a story can move the price on an Indian exchange: its own date if it
/// appeared before the 15:30 IST close, otherwise the next day (weekends and holidays fall to
/// the next bar when the window is taken).
pub fn event_date(seen_at: DateTime<Utc>) -> chrono::NaiveDate {
    let ist = seen_at + chrono::Duration::minutes(330);
    let date = ist.date_naive();
    if ist.time() >= chrono::NaiveTime::from_hms_opt(15, 30, 0).expect("valid time") {
        date.succ_opt().unwrap_or(date)
    } else {
        date
    }
}

/// Log return from the close before the first bar on or after `day` to the close `h` sessions
/// later (that bar included). None until the window has completed.
pub fn window_return(
    bars: &[(chrono::NaiveDate, f64)],
    day: chrono::NaiveDate,
    h: usize,
) -> Option<f64> {
    let start = bars.iter().position(|(d, _)| *d >= day)?;
    let before = bars.get(start.checked_sub(1)?)?.1;
    let end = bars.get(start + h.checked_sub(1)?)?.1;
    Some((end / before).ln())
}

/// Log return you could still have earned after the news: from the close of the event day (the
/// first bar on or after `day`, when someone who read it could act) to `h` sessions later.
pub fn window_after(
    bars: &[(chrono::NaiveDate, f64)],
    day: chrono::NaiveDate,
    h: usize,
) -> Option<f64> {
    let start = bars.iter().position(|(d, _)| *d >= day)?;
    let entry = bars.get(start)?.1;
    let exit = bars.get(start + h)?.1;
    Some((exit / entry).ln())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_dates_follow_the_nse_close_and_windows_need_full_data() {
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        let d = |s: &str| s.parse::<chrono::NaiveDate>().unwrap();
        // 09:59 UTC = 15:29 IST: same day; 10:00 UTC = 15:30 IST: next day.
        assert_eq!(event_date(at("2026-11-26T09:59:00Z")), d("2026-11-26"));
        assert_eq!(event_date(at("2026-11-26T10:00:00Z")), d("2026-11-27"));
        let bars = [
            (d("2026-11-24"), 100.0),
            (d("2026-11-25"), 101.0),
            (d("2026-11-27"), 103.0),
            (d("2026-11-30"), 99.0),
        ];
        // Story on the 26th (a holiday): the window starts on the 27th, from the 25th's close.
        assert!(
            (window_return(&bars, d("2026-11-26"), 1).unwrap() - (103.0f64 / 101.0).ln()).abs()
                < 1e-12
        );
        assert!(
            (window_return(&bars, d("2026-11-26"), 2).unwrap() - (99.0f64 / 101.0).ln()).abs()
                < 1e-12
        );
        assert_eq!(window_return(&bars, d("2026-11-26"), 3), None);
        assert_eq!(window_return(&bars, d("2026-11-24"), 1), None);
        // After the news: from the event day's close (27th) one session on (30th).
        assert!(
            (window_after(&bars, d("2026-11-26"), 1).unwrap() - (99.0f64 / 103.0).ln()).abs()
                < 1e-12
        );
        assert_eq!(window_after(&bars, d("2026-11-26"), 2), None);
    }

    fn story(title: &str) -> Story {
        Story {
            title: title.into(),
            url: "https://example.com".into(),
            publisher: "Mint".into(),
            source: "Mint".into(),
            seen_at: "2026-11-27T05:00:00Z".parse().unwrap(),
            summary: None,
        }
    }

    #[test]
    fn intraday_days_are_written_once() {
        let dir = std::env::temp_dir().join(format!("gm-intraday-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let r = Recorder::open(&dir).unwrap();
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        assert!(
            r.write_intraday(day, &["{\"symbol\":\"X\"}".into()])
                .unwrap()
        );
        assert!(
            !r.write_intraday(day, &["{}".into()]).unwrap(),
            "kept already"
        );
        assert_eq!(
            std::fs::read_to_string(r.intraday_path(day)).unwrap(),
            "{\"symbol\":\"X\"}\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn imports_skip_what_is_already_there() {
        let dir = std::env::temp_dir().join(format!("gm-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = Recorder::open_backfill(&dir.join("src")).unwrap();
        src.record(&[
            story("Infosys wins $1.5 billion deal"),
            story("TCS Q2 profit rises 8%"),
        ])
        .unwrap();
        let lines = std::fs::read_to_string(dir.join("src").join(BACKFILL_FILE)).unwrap();
        let dst = Recorder::open_backfill(&dir.join("dst")).unwrap();
        assert_eq!(dst.import_records(&lines).unwrap(), 2);
        assert_eq!(
            dst.import_records(&lines).unwrap(),
            0,
            "a second upload adds nothing"
        );
        assert_eq!(dst.import_records("not json\n").unwrap(), 0);
        let live = Recorder::open(&dir.join("dst")).unwrap();
        assert_eq!(
            live.read_all().unwrap().len(),
            2,
            "the backfill is read with the live file"
        );
        let model = serde_json::json!({"title": "TCS Q2 profit rises 8%", "reading": read_headline("TCS Q2 profit rises 8%")}).to_string();
        assert_eq!(live.import_model_readings(&model).unwrap(), 1);
        assert_eq!(live.import_model_readings(&model).unwrap(), 0);
        assert_eq!(live.model_readings().len(), 1);
        // The model's market readings are kept across a restart too (0.22).
        let reading: gm_integrations::llm::MarketReading = (
            "Rates".into(),
            vec![("banks".into(), 1, "RBI holds".into())],
        );
        live.append_market_readings(&[("RBI holds".into(), reading.clone())])
            .unwrap();
        let reopened = Recorder::open(&dir.join("dst")).unwrap();
        assert_eq!(reopened.market_readings()["RBI holds"], reading);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn records_each_headline_once_across_restarts() {
        let dir = std::env::temp_dir().join(format!("gm-recorder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let r = Recorder::open(&dir).unwrap();
        let batch = [
            story("Infosys wins $1.5 billion deal"),
            story("Crude oil prices rise for a third day"),
            story("INFOSYS wins $1.5 billion deal!"),
        ];
        assert_eq!(r.record(&batch).unwrap(), 2);
        assert_eq!(r.record(&batch).unwrap(), 0);
        // A restart remembers what is already on disk.
        let again = Recorder::open(&dir).unwrap();
        assert_eq!(again.record(&batch).unwrap(), 0);
        let all = again.read_all().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].symbols, ["INFY.NS"]);
        assert_eq!(
            all[0].reading,
            read_headline("Infosys wins $1.5 billion deal")
        );
        assert_eq!(all[1].impacts[0], ("crude".to_string(), 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
