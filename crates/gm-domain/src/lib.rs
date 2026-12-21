pub mod analysis;
pub mod asset;
pub mod fx;
pub mod indicators;
pub mod quality;
pub mod types;

pub use types::PriceBar;

#[cfg(test)]
mod register {
    /// Every `const` in this crate is listed in docs/CONSTANTS.md with its kind and source.
    #[test]
    fn every_constant_is_registered() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let register = std::fs::read_to_string(root.join("../../docs/CONSTANTS.md")).unwrap();
        let mut missing = Vec::new();
        let mut found = 0;
        let mut stack = vec![root.join("src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("tests.rs")
                {
                    for name in const_names(&std::fs::read_to_string(&path).unwrap()) {
                        found += 1;
                        if !register.contains(&format!("`{name}`")) {
                            missing.push(format!("{} in {}", name, path.display()));
                        }
                    }
                }
            }
        }
        // Word lists are the reader's vocabulary, documented in METHODOLOGY, not numbers.
        missing.retain(|m| {
            ![
                "UP ",
                "DOWN ",
                "RELIEF ",
                "POSITIVE_WORDS ",
                "NEGATIVE_WORDS ",
                "RULES ",
                "RATE_UP ",
                "RATE_DOWN ",
                "FLOW_UP ",
                "FLOW_DOWN ",
                "MORE_UP ",
                "MORE_DOWN ",
                "RATE_CONTEXT ",
                "RATE_DOUBT ",
                "OTHER_DOLLARS ",
                "CLAUSE_BREAKS ",
                "REPORTS ",
                "AI ",
                "THEMES ",
                "ASSETS ",
            ]
            .iter()
            .any(|w| m.starts_with(w))
        });
        assert!(found > 60, "the scan found only {found} constants");
        assert!(missing.is_empty(), "add to docs/CONSTANTS.md: {missing:#?}");
    }

    /// 0.37 (#375, docs/FAILURES.md 4b): the numbers that were typed in many places, each a
    /// little different, may appear only in a named constant. z values come from the distribution
    /// or a constant; sessions a year from `asset::sessions_a_year`; a year ago from
    /// `lean::MOMENTUM_DAYS`. Comments, strings and tests are not scanned.
    #[test]
    fn typed_statistics_and_calendar_numbers_live_only_in_constants() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let banned = [
            "1.645", "1.96", "1.959", "2.326", "2.576", "252", "252.0", "252f64", "250.0", "250f64",
        ];
        let mut found = Vec::new();
        let mut stack = vec![root.join("gm-domain/src"), root.join("gm-api/src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") || path.ends_with("tests.rs") {
                    continue;
                }
                for (n, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
                    let t = line.trim();
                    if t.starts_with("#[cfg(test)]") {
                        break;
                    }
                    let code = t.split("//").next().unwrap_or("");
                    // Drop string literals ("..."), so wording and fixtures don't count.
                    let code: String = code.split('"').step_by(2).collect::<Vec<_>>().join(" ");
                    let bare = code
                        .trim_start_matches("pub(crate) ")
                        .trim_start_matches("pub ");
                    if bare.starts_with("const ") {
                        continue;
                    }
                    let tokens =
                        code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_'));
                    if tokens
                        .into_iter()
                        .any(|tok| banned.contains(&leading_number(tok)))
                    {
                        found.push(format!("{}:{}: {t}", path.display(), n + 1));
                    }
                }
            }
        }
        assert!(found.is_empty(), "name these in a constant: {found:#?}");
    }

    /// The number a token starts with, as written: "252f64.sqrt" → "252f64", "1.645" → "1.645",
    /// "x252" → "" (not a number). Digits, then a decimal part, then an `f64` suffix.
    fn leading_number(tok: &str) -> &str {
        let b = tok.as_bytes();
        let mut i = 0;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == 0 {
            return "";
        }
        if i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_digit() {
            i += 1;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
        }
        if tok[i..].starts_with("f64") {
            i += 3;
        }
        &tok[..i]
    }

    #[test]
    fn a_number_is_read_from_the_start_of_a_token() {
        assert_eq!(leading_number("252f64.sqrt"), "252f64");
        assert_eq!(leading_number("1.645"), "1.645");
        assert_eq!(leading_number("252.0"), "252.0");
        assert_eq!(leading_number("2520"), "2520");
        assert_eq!(leading_number("x252"), "");
    }

    /// Names declared as `const NAME:` (no regex dependency).
    fn const_names(src: &str) -> Vec<String> {
        src.lines()
            .filter_map(|line| {
                let t = line.trim_start();
                let t = t
                    .strip_prefix("pub(super) ")
                    .or_else(|| t.strip_prefix("pub "))
                    .unwrap_or(t);
                let rest = t.strip_prefix("const ")?;
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
                    .collect();
                (!name.is_empty() && rest[name.len()..].trim_start().starts_with(':'))
                    .then_some(name)
            })
            .collect()
    }
}
