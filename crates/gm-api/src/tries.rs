//! The tries ledger (`docs/tries.json`, 0.38, #380): every idea tested and how many variants it
//! took. The bar a new result must pass rises with the total: Bonferroni over every try.

const LEDGER: &str = include_str!("../../../docs/tries.json");

/// Every variant tried so far, across CHART-TO-QUANT.
pub fn total() -> usize {
    let v: serde_json::Value = serde_json::from_str(LEDGER).expect("docs/tries.json parses");
    v["tries"]
        .as_array()
        .expect("a tries list")
        .iter()
        .map(|t| t["variants"].as_u64().expect("variants") as usize)
        .sum()
}

/// The |t| a new result needs now: Bonferroni over the ledger's total.
pub fn bar() -> f64 {
    gm_domain::analysis::evaluate::bonferroni_t(total())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every CHART-TO-QUANT section has a ledger row ("1–10" covers 1 to 10), so a new study
    /// can't be added without counting its tries.
    #[test]
    fn every_idea_tested_is_in_the_tries_ledger() {
        let doc = include_str!("../../../docs/CHART-TO-QUANT.md");
        let v: serde_json::Value = serde_json::from_str(LEDGER).unwrap();
        let mut covered = std::collections::BTreeSet::new();
        for t in v["tries"].as_array().unwrap() {
            let s = t["section"].as_str().unwrap();
            let (a, b) = s.split_once('–').unwrap_or((s, s));
            covered.extend(a.parse::<u32>().unwrap()..=b.parse::<u32>().unwrap());
        }
        let missing: Vec<u32> = doc
            .lines()
            .filter_map(|l| l.strip_prefix("## ")?.split_once(". ")?.0.parse().ok())
            .filter(|n| !covered.contains(n))
            .collect();
        assert!(
            missing.is_empty(),
            "add to docs/tries.json: sections {missing:?}"
        );
        // 698 through §25 (22 Dec 2026); the ledger only grows.
        assert!(total() >= 698, "{}", total());
        assert!(bar() >= 3.96, "{}", bar());
    }
}
