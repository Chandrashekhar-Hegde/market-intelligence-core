//! docs/FAILURES.md names a guard for every failure (0.37, #374): a test function, a script or a
//! file. This test fails if a named guard doesn't exist, so an entry can't promise a check that
//! nobody wrote.

/// Repo-relative paths are files; bare names ending in a source extension are files anywhere in
/// the repo; anything else is a test function that must be defined somewhere.
#[test]
fn every_failure_names_a_guard_that_exists() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let doc = std::fs::read_to_string(root.join("docs/FAILURES.md")).unwrap();
    let guards: Vec<&str> = doc
        .lines()
        .filter(|l| l.trim_start().starts_with("- **Guard:**"))
        .collect();
    assert!(guards.len() >= 15, "only {} guard lines", guards.len());
    let sources = all_sources(&root);
    let mut missing = Vec::new();
    for line in &guards {
        let named = backticked(line);
        if named.is_empty() {
            missing.push(format!("no guard named in: {line}"));
        }
        for item in named {
            let first = item.split_whitespace().next().unwrap_or(item);
            let ok = if first.contains('/') || first.starts_with('.') || root.join(first).is_file()
            {
                root.join(first).exists()
            } else if [".rs", ".sh", ".md", ".yml", ".mjs"]
                .iter()
                .any(|x| first.ends_with(x))
            {
                sources.iter().any(|(p, _)| p.ends_with(first))
            } else {
                let def = format!("fn {first}(");
                sources.iter().any(|(_, text)| text.contains(&def))
            };
            if !ok {
                missing.push(format!("`{item}` in: {line}"));
            }
        }
    }
    assert!(missing.is_empty(), "guards that don't exist: {missing:#?}");
}

fn backticked(line: &str) -> Vec<&str> {
    line.split('`').skip(1).step_by(2).collect()
}

/// Every text file under the source folders, with its path.
fn all_sources(root: &std::path::Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack: Vec<std::path::PathBuf> = [
        "crates",
        "apps/desktop/src",
        "scripts",
        "tests/browser",
        ".github",
    ]
    .iter()
    .map(|d| root.join(d))
    .collect();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if p.is_dir() {
                if name != "target" && name != "node_modules" && name != "fixtures" {
                    stack.push(p);
                }
            } else if let Ok(text) = std::fs::read_to_string(&p) {
                out.push((p.to_string_lossy().to_string(), text));
            }
        }
    }
    out
}

#[test]
fn guards_are_read_from_backticks() {
    assert_eq!(
        backticked("- **Guard:** `a_test` and `scripts/x.sh --self-test`."),
        ["a_test", "scripts/x.sh --self-test"]
    );
}

/// 0.38 (FAILURES 1d): a docs file the server compiles in (`include_str!` outside its tests)
/// must be copied into the Docker build, or production can't build while the local gate passes.
#[test]
fn every_doc_the_server_embeds_is_copied_into_the_docker_build() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let docker = std::fs::read_to_string(root.join("Dockerfile")).expect("Dockerfile");
    let mut missing = Vec::new();
    let mut stack = vec![root.join("crates/gm-api/src")];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).expect("dir").flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let src = std::fs::read_to_string(&p).unwrap_or_default();
            // The code before its tests: what the server itself is built from.
            let code = src.split("#[cfg(test)]").next().unwrap_or("");
            for part in code.split("include_str!(\"").skip(1) {
                let path = part.split('"').next().unwrap_or("");
                if let Some(doc) = path.split("docs/").nth(1) {
                    let line = format!("COPY docs/{doc} ");
                    if !docker.contains(&line) {
                        missing.push(format!("docs/{doc} (in {})", p.display()));
                    }
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "copy these in the Dockerfile's API stage: {missing:?}"
    );
}
