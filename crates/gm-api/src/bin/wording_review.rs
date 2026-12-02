//! Asks Gemini whether each sentence the app shows makes sense to a normal person (#228), with
//! the rules in `docs/WRITING.md`: `cargo run --release -p gm-api --bin wording_review -- [out.md]`
//! with `GM_LLM_BASE_URL`, `GM_LLM_MODEL` and `GM_LLM_API_KEY` set.
//!
//! It only suggests: a person reads the table and applies what keeps the maths true (a rewrite
//! may drop a caveat or change a number's meaning). Each batch of sentences is one request.
use gm_integrations::llm::{LlmConfig, LlmReader};
use serde_json::Value;

/// The files whose strings people read on the main screens, and the domain's answer wording.
const SOURCES: [&str; 3] = [
    "apps/desktop/src",
    "crates/gm-domain/src/analysis/plain.rs",
    "crates/gm-domain/src/analysis/validation.rs",
];
/// Where technical names belong (docs/WRITING.md): not reviewed.
const SKIP: [&str; 3] = ["guide.rs", "numbers.rs", "tokens.rs"];
const BATCH: usize = 30;
/// Shorter strings are labels, ids and format fragments, not sentences.
const MIN_LEN: usize = 40;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "target/wording_review.md".into());
    let config = LlmConfig::from_env()
        .ok_or_else(|| anyhow::anyhow!("set GM_LLM_BASE_URL, GM_LLM_MODEL and GM_LLM_API_KEY"))?;
    let llm = LlmReader::new(config);
    let rules = std::fs::read_to_string("docs/WRITING.md")?;
    let system = format!(
        "You review the wording of an investment app for ordinary Indian savers who are not \
         traders. The house rules:\n\n{rules}\n\nYou get numbered sentences. Placeholders such \
         as {{}} or {{:.0}} stand for numbers filled in later: keep every placeholder, in order. \
         Never change what a number means, and keep every caveat. Reply with only a JSON \
         array, one object per sentence: {{\"n\": 1, \"ok\": true}} when a normal person \
         understands it as written, or {{\"n\": 1, \"ok\": false, \"why\": \"…\", \
         \"rewrite\": \"…\"}}."
    );
    let strings = collect()?;
    eprintln!("{} sentences to review", strings.len());
    let mut table = String::from(
        "# Wording review (Gemini's suggestions; apply by hand)\n\n| Where | Now | Why | Suggested |\n|---|---|---|---|\n",
    );
    let mut flagged = 0;
    for batch in strings.chunks(BATCH) {
        let numbered = batch
            .iter()
            .enumerate()
            .map(|(i, (_, s))| format!("{}. {s}", i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let reply = match llm.complete(&system, &numbered).await {
            Ok(r) => r,
            Err(e) => {
                eprintln!("batch skipped: {e}");
                continue;
            }
        };
        let start = reply.find('[').unwrap_or(0);
        let end = reply.rfind(']').map_or(reply.len(), |i| i + 1);
        let items: Vec<Value> = serde_json::from_str(&reply[start..end]).unwrap_or_default();
        for item in items {
            if item["ok"] == true {
                continue;
            }
            let Some((at, now)) = item["n"].as_u64().and_then(|n| batch.get(n as usize - 1)) else {
                continue;
            };
            flagged += 1;
            let cell = |v: &str| v.replace('|', "\\|").replace('\n', " ");
            table.push_str(&format!(
                "| {at} | {} | {} | {} |\n",
                cell(now),
                cell(item["why"].as_str().unwrap_or("")),
                cell(item["rewrite"].as_str().unwrap_or(""))
            ));
        }
    }
    std::fs::write(&out, table)?;
    eprintln!("{flagged} flagged; written to {out}");
    Ok(())
}

/// Every string literal of `MIN_LEN` or more outside test modules and comments, with its place.
fn collect() -> anyhow::Result<Vec<(String, String)>> {
    let mut files = Vec::new();
    for src in SOURCES {
        let path = std::path::Path::new(src);
        if path.is_dir() {
            for e in std::fs::read_dir(path)? {
                let p = e?.path();
                let name = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                if name.ends_with(".rs") && !SKIP.contains(&name.as_str()) {
                    files.push(p);
                }
            }
        } else {
            files.push(path.to_path_buf());
        }
    }
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f)?;
        let code = text.split("\n#[cfg(test)]").next().unwrap_or("");
        for (i, line) in code.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for s in line.split('"').skip(1).step_by(2) {
                if s.len() >= MIN_LEN && s.contains(' ') {
                    out.push((format!("{}:{}", f.display(), i + 1), s.to_string()));
                }
            }
        }
    }
    out.dedup_by(|a, b| a.1 == b.1);
    Ok(out)
}
