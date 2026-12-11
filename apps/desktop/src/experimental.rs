//! Experimental (0.28, owner decision 10 Dec): ideas that have not passed a test, kept off Today
//! and Instrument. Each keeps a live record; one moves to Today only after about three months of
//! scored picks pass the same bar as everything else.
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement as _, Render,
    Styled as _, Task, Window, div,
};

use crate::{api, day_trade::DayTradeView, tokens, ui};

pub struct ExperimentalView {
    day: Entity<DayTradeView>,
    calibration: Option<serde_json::Value>,
    _task: Task<()>,
}

impl ExperimentalView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            day: cx.new(DayTradeView::new),
            calibration: None,
            _task: cx.spawn(async move |this, cx| {
                if let Ok(v) = api::calibration().await {
                    this.update(cx, |e, cx| {
                        e.calibration = Some(v);
                        cx.notify();
                    })
                    .ok();
                }
            }),
        }
    }
}

/// The news-moved leans' live record in a sentence, from `/api/v1/calibration`'s `news_flips`.
pub fn news_flips_line(c: &serde_json::Value) -> String {
    let f = &c["news_flips"];
    let one = &f["after_1_session"];
    match (one["n"].as_u64(), one["mean"].as_f64(), one["beat_costs"].as_f64()) {
        (Some(n), Some(mean), Some(beat)) if n > 0 => format!(
            "{} leans changed by news so far; {} scored a day later: on average they moved {:+.2}% the way the news pointed, and {:.0}% earned more than a trade's costs. No edge yet.",
            crate::fmt::count(f["recorded"].as_u64().unwrap_or(0) as usize),
            crate::fmt::count(n as usize),
            mean * 100.0,
            beat * 100.0
        ),
        _ => "Leans changed by news are recorded and scored once their day has passed; none scored yet.".to_string(),
    }
}

impl Render for ExperimentalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ready(window, cx, "experimental");
        let muted = cx.theme().muted_foreground;
        v_flex()
            .w_full()
            .max_w(tokens::PROSE_MAX)
            .gap_2()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Experimental"))
            .child(div().text_color(muted).child(
                "Ideas that have not passed a test yet, kept off Today. Each keeps a live record; one moves to Today only after about three months of scored picks pass the same test as the rest.",
            ))
            .child(div().mt_3().text_lg().font_weight(FontWeight::BOLD).child("Day trades"))
            .child(self.day.clone())
            .child(
                ui::card(cx)
                    .mt_3()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Leans changed by today's news"))
                    .child(div().text_sm().child(
                        self.calibration
                            .as_ref()
                            .map_or_else(|| "Loading the record…".to_string(), news_flips_line),
                    ))
                    .child(div().text_xs().text_color(muted).child(
                        "News can hold a share's lean back on Today (Wait or Avoid), never make it Buy now: on NSE, news showed no edge after its day.",
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_news_record_reads_as_a_sentence() {
        let c = serde_json::json!({"news_flips": {"recorded": 2753,
            "after_1_session": {"n": 2412, "mean": -0.00036, "beat_costs": 0.418}}});
        assert_eq!(
            super::news_flips_line(&c),
            "2,753 leans changed by news so far; 2,412 scored a day later: on average they moved -0.04% the way the news pointed, and 42% earned more than a trade's costs. No edge yet."
        );
        let empty = serde_json::json!({"news_flips": {"recorded": 3, "after_1_session": {"n": 0}}});
        assert!(super::news_flips_line(&empty).ends_with("none scored yet."));
    }
}
