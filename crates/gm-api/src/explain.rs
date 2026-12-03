//! Plain words for one part of a screen, worded by Gemini from the numbers the app shows (#228).
//!
//! `POST /api/v1/explain` with `{"section": "...", "facts": {...}}`. The model gets the house
//! rules (docs/WRITING.md) and only these facts; every number in its reply must appear in the
//! facts, or the reply is dropped and the app keeps its own wording (the brief's guard). Replies
//! are kept per section and facts, so the same answer never costs a second request.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::{Json, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{ApiError, AppState};

const RULES: &str = include_str!("../../../docs/WRITING.md");
/// Facts larger than this aren't a screen section: refuse rather than spend a large request.
const MAX_FACTS: usize = 8_000;
/// Longer replies aren't "2 to 4 short sentences".
const MAX_REPLY: usize = 900;
/// At most this many model requests an hour for explanations, so the news reader (which shares
/// the daily quota of 500 a key) is never starved; past it the app keeps its own wording.
const PER_HOUR: usize = 60;
/// ponytail: one entry per distinct (section, facts) ever asked, never evicted; facts change
/// once a day per instrument, so this grows slowly. Add an LRU if memory matters.
pub type Cache = Arc<Mutex<Explained>>;

#[derive(Default)]
pub struct Explained {
    replies: HashMap<u64, Value>,
    /// (hour since the epoch, requests made in it).
    hour: (u64, usize),
}

#[derive(Deserialize)]
pub struct Ask {
    section: String,
    facts: Value,
}

pub async fn explain(
    State(state): State<AppState>,
    Json(ask): Json<Ask>,
) -> Result<Json<Value>, ApiError> {
    let facts = ask.facts.to_string();
    if facts.len() > MAX_FACTS || ask.section.len() > 60 {
        return Err(ApiError::bad_request(format!(
            "facts must be under {MAX_FACTS} bytes and the section name short"
        )));
    }
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&ask.section, &facts).hash(&mut h);
        h.finish()
    };
    let template = |note: &str| Json(json!({ "text": null, "writer": "template", "note": note }));
    if let Some(done) = state
        .explained
        .lock()
        .expect("explain lock")
        .replies
        .get(&key)
    {
        return Ok(Json(done.clone()));
    }
    let Some(llm) = &state.llm else {
        return Ok(template("no model configured"));
    };
    if !within_budget(&state.explained, now_hour()) {
        return Ok(template("the hour's explanations are used up"));
    }
    let system = format!(
        "You explain one part of an investment app to an ordinary Indian saver who is not a \
         trader. The house rules:\n\n{RULES}\n\nThe part: {}. Use ONLY the facts in the JSON you \
         are given. Write 2 to 4 short sentences of plain text: what it means for them and what \
         to do, as the facts say. No lists, headings or markdown. Copy numbers exactly as written \
         in the facts; never add a number, a price target or a forecast that is not in the facts.",
        ask.section
    );
    let reply = match llm.complete(&system, &facts).await {
        Ok(r) => r.trim().trim_matches('`').trim().to_string(),
        Err(e) => {
            tracing::warn!(error = %e, "explain: model unavailable");
            return Ok(template("the model was unavailable"));
        }
    };
    if !usable(&reply, &facts) {
        return Ok(template("the model's wording didn't check out"));
    }
    let body = json!({ "text": reply, "writer": llm.model() });
    state
        .explained
        .lock()
        .expect("explain lock")
        .replies
        .insert(key, body.clone());
    Ok(Json(body))
}

/// Short enough, and every number in it is one of the facts' (as the brief checks).
fn usable(reply: &str, facts: &str) -> bool {
    !reply.is_empty()
        && reply.len() <= MAX_REPLY
        && crate::brief::numbers(reply)
            .iter()
            .all(|n| facts.contains(n.as_str()))
}

fn now_hour() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 3600)
}

/// Counts a request against this hour's allowance; false once it is spent.
fn within_budget(cache: &Cache, hour: u64) -> bool {
    let mut c = cache.lock().expect("explain lock");
    if c.hour.0 != hour {
        c.hour = (hour, 0);
    }
    if c.hour.1 >= PER_HOUR {
        return false;
    }
    c.hour.1 += 1;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_must_only_use_the_facts_numbers_and_be_short() {
        let facts = r#"{"low":"−₹272","high":"+₹229","profit":"39%"}"#;
        assert!(usable(
            "On ₹10,000 you would usually end between a loss of ₹272 and a gain of ₹229; 39% of past cases ended in profit.",
            &format!("{facts} 10,000")
        ));
        assert!(!usable("It should reach ₹1,500 by March.", facts));
        assert!(!usable("", facts));
        assert!(!usable(&"word ".repeat(300), facts));
    }

    #[test]
    fn the_hourly_allowance_runs_out_and_comes_back() {
        let cache = Cache::default();
        for _ in 0..PER_HOUR {
            assert!(within_budget(&cache, 7));
        }
        assert!(!within_budget(&cache, 7));
        assert!(within_budget(&cache, 8), "a new hour, a new allowance");
    }
}
