//! Every numeric `const` in gm-api, the studies under `bin/` included, is listed in
//! docs/CONSTANTS.md with its kind and basis (#173, principle 3). A row counts only when it names
//! the constant *and* its file (`file.rs` or `bin/name`): several files reuse a name with another
//! value (`MIN_DAYS` is 500 in one study and 1,000 in another), and a name alone would pass both.
//! Text, word lists, rules and embedded study files are not numbers and are left out.

#[test]
fn every_numeric_constant_is_registered_with_its_file() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let register = std::fs::read_to_string(root.join("../../docs/CONSTANTS.md")).unwrap();
    let rows: Vec<&str> = register.lines().collect();
    let (mut found, mut missing) = (0, Vec::new());
    let mut stack = vec![root.join("src")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            // This file's own examples are not constants.
            if path.extension().is_none_or(|e| e != "rs") || path.ends_with("constants_register.rs")
            {
                continue;
            }
            let stem = path.file_stem().unwrap().to_string_lossy().to_string();
            let in_bin = path.parent().is_some_and(|p| p.ends_with("bin"));
            let homes = if in_bin {
                vec![format!("bin/{stem}"), format!("{stem}.rs")]
            } else {
                vec![format!("{stem}.rs")]
            };
            for name in numeric_consts(&std::fs::read_to_string(&path).unwrap()) {
                found += 1;
                let named = format!("`{name}`");
                if !rows
                    .iter()
                    .any(|r| r.contains(&named) && homes.iter().any(|h| r.contains(h.as_str())))
                {
                    missing.push(format!("{name} in {}", homes[0]));
                }
            }
        }
    }
    assert!(found > 100, "the scan found only {found} numeric constants");
    assert!(
        missing.is_empty(),
        "add to docs/CONSTANTS.md, with the file: {missing:#?}"
    );
}

/// Names of `const NAME: <type> = …` whose type is a number, a duration or a list of numbers.
fn numeric_consts(src: &str) -> Vec<String> {
    const NOT_NUMBERS: [&str; 10] = [
        "&str",
        "str]",
        "OnceLock",
        "sync",
        "Rule",
        "Market",
        "Exit",
        "fn",
        "Semaphore",
        "&[",
    ];
    src.lines()
        .filter_map(|line| {
            let mut t = line.trim_start();
            for p in ["pub(crate) ", "pub(super) ", "pub "] {
                t = t.strip_prefix(p).unwrap_or(t);
            }
            let rest = t.strip_prefix("const ")?;
            let (name, ty) = rest.split_once(':')?;
            let ty = ty.split('=').next()?;
            let name = name.trim();
            (name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                && !NOT_NUMBERS.iter().any(|n| ty.contains(n)))
            .then(|| name.to_string())
        })
        .collect()
}

#[test]
fn the_scan_reads_numbers_and_leaves_text_out() {
    let src = "const EVERY: Duration = Duration::from_secs(60);\n\
               pub(crate) const MIN_VALUE: f64 = 1e7;\n\
               const RECORD: &str = \"x.jsonl\";\n\
               const PAIRS: [&str; 2] = [\"A\", \"B\"];\n\
               pub const BANDS: [f64; 2] = [0.1, 0.2];\n\
               const RULES: [(&str, RuleFn); 1] = [];\n\
               let x = 1; // const NOT: f64 = 2.0 in a comment is not at the start\n";
    assert_eq!(numeric_consts(src), ["EVERY", "MIN_VALUE", "BANDS"]);
}
