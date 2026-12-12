//! Numbers the way an Indian reader writes them.

/// ₹1,23,456 (lakh grouping) for INR; 1,234,567 with the currency code otherwise.
pub fn money(v: f64, currency: &str) -> String {
    let n = v.round().abs() as u64;
    let digits = n.to_string();
    let grouped = if currency == "INR" || currency.is_empty() {
        if digits.len() <= 3 {
            digits
        } else {
            let (head, tail) = digits.split_at(digits.len() - 3);
            let mut parts: Vec<String> = Vec::new();
            let mut h = head.to_string();
            while h.len() > 2 {
                parts.insert(0, h.split_off(h.len() - 2));
            }
            if !h.is_empty() {
                parts.insert(0, h);
            }
            format!("{},{tail}", parts.join(","))
        }
    } else {
        let b = digits.as_bytes();
        b.rchunks(3)
            .rev()
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join(",")
    };
    let sign = if v < 0.0 { "−" } else { "" };
    match currency {
        "INR" | "" => format!("{sign}₹{grouped}"),
        c => format!("{sign}{grouped} {c}"),
    }
}

/// A company-sized amount: ₹1,05,722 crore for INR, 105.7 bn USD otherwise.
pub fn big(v: f64, currency: &str) -> String {
    match currency {
        "INR" | "" => format!("{} crore", money(v / 1e7, "INR")),
        c => format!(
            "{}{:.1} bn {c}",
            if v < 0.0 { "−" } else { "" },
            v.abs() / 1e9
        ),
    }
}

/// A name written all in capitals (NSE's file: "TATA STEEL LIMITED") in normal case ("Tata Steel
/// Limited"); words of one or two letters ("(I)", "&") and names with any lowercase letter are kept.
pub fn title_case(name: &str) -> String {
    if name.chars().any(|c| c.is_lowercase()) {
        return name.to_string();
    }
    name.split(' ')
        .map(|w| {
            let letters = w.chars().filter(|c| c.is_alphabetic()).count();
            // Short words with at most one vowel are usually acronyms (HDFC, ITC, BSE); short
            // words with more (TATA) and common ones (LTD, BANK) are words.
            const WORDS: [&str; 12] = [
                "LTD", "LTD.", "BANK", "AND", "THE", "OF", "CORP", "CORP.", "IND", "CO", "CO.",
                "INC",
            ];
            let vowels = w.chars().filter(|c| "AEIOU".contains(*c)).count();
            if letters <= 2 || (letters <= 4 && vowels <= 1 && !WORDS.contains(&w)) {
                return w.to_string();
            }
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A count with Indian grouping: 2,000 or 1,23,456.
pub fn count(n: usize) -> String {
    money(n as f64, "INR").trim_start_matches('₹').to_string()
}

pub fn price(v: f64) -> String {
    let s = format!("{:.2}", v.abs());
    let (whole, cents) = s.split_once('.').unwrap_or((&s, "00"));
    let grouped = money(whole.parse().unwrap_or(0.0), "INR")
        .trim_start_matches('₹')
        .to_string();
    format!("{}{grouped}.{cents}", if v < 0.0 { "−" } else { "" })
}

pub fn pct(x: f64) -> String {
    format!(
        "{}{:.2}%",
        if x >= 0.0 { "+" } else { "−" },
        (x * 100.0).abs()
    )
}

/// This computer's clock (the browser's in the web build, through chrono's `wasmbind`): for
/// ages that keep counting between fetches.
pub fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}

/// An exchange timestamp ("2026-11-27T09:59:10Z") as India time, "27 Nov 15:29 IST". From the
/// string itself, so the browser build needs no clock.
pub fn ist(utc: &str) -> String {
    let parse = || -> Option<String> {
        let (date, time) = utc.trim_end_matches('Z').split_once('T')?;
        let mut d = date.split('-').map(|p| p.parse::<u32>().ok());
        let (_, month, day) = (d.next()??, d.next()??, d.next()??);
        let mut t = time.split(':').map(|p| p.parse::<u32>().ok());
        let (h, m) = (t.next()??, t.next()??);
        let mins = h * 60 + m + 330;
        // ponytail: a time after 18:30 UTC rolls into the next Indian day; months end on day 28+.
        let (day, mins) = if mins >= 1440 {
            (day + 1, mins - 1440)
        } else {
            (day, mins)
        };
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        Some(format!(
            "{day} {} {:02}:{:02} IST",
            MONTHS.get(month as usize - 1)?,
            mins / 60,
            mins % 60
        ))
    };
    parse().unwrap_or_else(|| utc.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn capitals_become_normal_case_and_mixed_names_stay() {
        assert_eq!(
            super::title_case("TATA STEEL LIMITED"),
            "Tata Steel Limited"
        );
        assert_eq!(super::title_case("HDFC BANK LTD"), "HDFC Bank Ltd");
        assert_eq!(
            super::title_case("BANCO PRODUCTS (I) LTD"),
            "Banco Products (I) Ltd"
        );
        assert_eq!(super::title_case("Apple Inc."), "Apple Inc.");
    }

    use super::*;

    #[test]
    fn exchange_times_read_as_india_time() {
        assert_eq!(ist("2026-11-27T09:59:10Z"), "27 Nov 15:29 IST");
        assert_eq!(ist("2026-11-27T19:00:00Z"), "28 Nov 00:30 IST");
        assert_eq!(ist("nonsense"), "nonsense");
    }

    #[test]
    fn lakh_grouping() {
        assert_eq!(count(2000), "2,000");
        assert_eq!(count(123456), "1,23,456");
        assert_eq!(money(10_000.0, "INR"), "₹10,000");
        assert_eq!(money(123_456.0, "INR"), "₹1,23,456");
        assert_eq!(money(12_345_678.0, "INR"), "₹1,23,45,678");
        assert_eq!(money(999.4, "INR"), "₹999");
        assert_eq!(money(1_234_567.0, "USD"), "1,234,567 USD");
        assert_eq!(price(25607.2), "25,607.20");
        assert_eq!(pct(-0.0123), "−1.23%");
    }
}

/// How late an exchange's prices reach us, in minutes (measured 25 Nov 2026, AGENTS.md):
/// BSE about 15, CME futures about 10. Everything else streams within seconds (#238).
pub fn feed_delay(symbol: &str) -> Option<u32> {
    if symbol.ends_with(".BO") {
        Some(15)
    } else if symbol.ends_with("=F") {
        Some(10)
    } else {
        None
    }
}

#[cfg(test)]
mod delay_tests {
    #[test]
    fn bse_and_futures_are_late_and_nse_is_not() {
        assert_eq!(super::feed_delay("RELIANCE.BO"), Some(15));
        assert_eq!(super::feed_delay("GC=F"), Some(10));
        assert_eq!(super::feed_delay("RELIANCE.NS"), None);
        assert_eq!(super::feed_delay("BTC-USD"), None);
    }
}
