//! The news desk: what today's headlines lean towards, and who read them.
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::{
    Context, FontWeight, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task,
    TestSupportExt as _, Window, div,
};

use crate::api;

pub struct NewsView {
    desk: Option<Result<api::Desk, String>>,
    _task: Task<()>,
}

/// How often the desk is fetched again. The server rebuilds it every minute around the clock,
/// so a new story shows within about a minute and a half of reaching a feed.
pub const REFRESH: std::time::Duration = std::time::Duration::from_secs(30);

/// A story's age at `now` (this computer's clock): "just now", "12 min ago", "3 h ago", "2 days ago".
pub fn ago(
    as_of: Option<chrono::DateTime<chrono::Utc>>,
    published: Option<chrono::DateTime<chrono::Utc>>,
) -> String {
    let (Some(now), Some(at)) = (as_of, published) else {
        return String::new();
    };
    match (now - at).num_minutes().max(0) {
        0 => "just now".into(),
        m if m < 60 => format!("{m} min ago"),
        m if m < 48 * 60 => format!("{} h ago", m / 60),
        m => format!("{} days ago", m / (24 * 60)),
    }
}

/// The desk's time in IST, e.g. "09:42 IST".
pub fn ist(t: chrono::DateTime<chrono::Utc>) -> String {
    (t + chrono::Duration::minutes(330))
        .format("%H:%M IST")
        .to_string()
}

impl NewsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let task = cx.spawn(async move |this, cx| {
            loop {
                let desk = api::desk().await;
                let alive = this.update(cx, |v, cx| {
                    // A failed refresh keeps the last desk on screen.
                    if desk.is_ok() || v.desk.is_none() {
                        v.desk = Some(desk);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(REFRESH).await;
            }
        });
        Self {
            desk: None,
            _task: task,
        }
    }
}

fn arrow(d: i32) -> &'static str {
    match d.signum() {
        1 => "↑",
        -1 => "↓",
        _ => "→",
    }
}

impl Render for NewsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (muted, _blue, border) = (t.muted_foreground, t.blue, t.border);
        let header = div()
            .text_2xl()
            .font_weight(FontWeight::BOLD)
            .child("News desk");
        let desk = match &self.desk {
            None => {
                return v_flex()
                    .child(header)
                    .child(div().mt_6().child("Reading today's headlines…"));
            }
            Some(Err(e)) => {
                return v_flex()
                    .child(header)
                    .child(div().mt_6().child(SharedString::from(e.clone())));
            }
            Some(Ok(d)) => d.clone(),
        };
        crate::ready(window, cx, "news");
        // "built-in (gemini-… over its free daily limit; …)" says why the model isn't reading.
        let reader = format!(
            "Read by {}{}",
            reader_name(&desk.reader),
            desk.as_of
                .map(|t| format!(
                    " · as of {} · updated {}",
                    ist(t),
                    ago(Some(crate::fmt::now()), Some(t))
                ))
                .unwrap_or_default()
        );
        let leaning: Vec<_> = desk.leans.iter().filter(|l| l.lean != 0).collect();
        v_flex()
            .child(h_flex().gap_3().flex_wrap().items_center().child(header).child(div().min_w_0().px_2().py_0p5().rounded_md().bg(crate::tokens::badge(cx).0).text_color(crate::tokens::badge(cx).1).text_xs().child(reader)))
            .child(div().mt_4().font_weight(FontWeight::BOLD).child("Where today's news leans"))
            .child(if leaning.is_empty() {
                div().text_sm().text_color(muted).child("No clear lean on any market today.")
            } else {
                div().child(h_flex().flex_wrap().gap_3().children(leaning.iter().map(|l| div().child(format!("{} {}", arrow(l.lean), l.label)))))
            })
            .child(div().text_sm().text_color(muted).child(
                "These leans reach every share tied to them: a bank share follows Indian banks, a metal maker follows copper. When they are strong they change that share's answer, marked \"Changed by today's news (no track record yet)\". On 3 years of headlines, prices moved on the day the news came out and not after, so treat a news-driven answer as a quick reaction. Click a headline to read it at its source.",
            ))
            .child(div().mt_4().font_weight(FontWeight::BOLD).child(format!("{} headlines", desk.stories.len())))
            .children(desk.stories.iter().take(60).enumerate().map(|(ix, s)| {
                let effects = s.impacts.iter().map(|i| format!("{} {}", arrow(i.direction), i.asset)).collect::<Vec<_>>().join("  ");
                v_flex()
                    .py_1p5()
                    .border_b_1()
                    .border_color(border)
                    .child(crate::ui::link(("story", ix), s.title.clone(), &s.url, cx).test_support())
                    .child(div().text_xs().text_color(muted).child(format!("{} · {} · {}{}", ago(Some(crate::fmt::now()), s.seen_at), s.publisher, s.theme, if effects.is_empty() { String::new() } else { format!(" · {effects}") })))
            }))
    }
}

/// "built-in (…)" alone means the model isn't reading; a model's own line already says
/// "the rest by the built-in reader", which mustn't be rewritten again.
fn reader_name(reader: &str) -> String {
    match reader.strip_prefix("built-in") {
        Some(rest) => format!("the built-in reader{rest}"),
        None => reader.to_string(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_reader_is_named_once() {
        assert_eq!(
            super::reader_name(
                "gemini-3.1-flash-lite (41 of 150 headlines so far; the rest by the built-in reader)"
            ),
            "gemini-3.1-flash-lite (41 of 150 headlines so far; the rest by the built-in reader)"
        );
        assert_eq!(
            super::reader_name("built-in (gemini over its limit)"),
            "the built-in reader (gemini over its limit)"
        );
    }

    use super::*;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Bounds, Point, TestAppContext, WindowBounds, WindowOptions, px, size,
    };

    /// A headline opens its article, so it can be read and checked at the source.
    #[gpui_kit::test]
    async fn clicking_a_headline_opens_the_article(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::settings::init(cx);
        });
        let (window, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1200.), px(1600.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| cx.new(NewsView::new)).expect("window")
        });
        let desk: api::Desk = serde_json::from_value(serde_json::json!({
            "reader": "built-in", "leans": [],
            "stories": [{"title": "RBI raises repo rate by 50 bps to 6%", "publisher": "RBI press releases",
                "url": "https://www.rbi.org.in/scripts/BS_PressReleaseDisplay.aspx?prid=1", "theme": "Rates"}],
        }))
        .unwrap();
        cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.desk = Some(Ok(desk));
                cx.notify();
            })
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("story", 0usize), cx);
        })
        .unwrap();
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://www.rbi.org.in/scripts/BS_PressReleaseDisplay.aspx?prid=1")
        );
    }

    #[test]
    fn ages_read_plainly() {
        let t = |s: &str| Some(s.parse::<chrono::DateTime<chrono::Utc>>().unwrap());
        let now = t("2026-11-30T04:00:00Z");
        assert_eq!(ago(now, t("2026-11-30T03:59:40Z")), "just now");
        assert_eq!(ago(now, t("2026-11-30T03:48:00Z")), "12 min ago");
        assert_eq!(ago(now, t("2026-11-30T01:00:00Z")), "3 h ago");
        assert_eq!(ago(now, t("2026-11-27T04:00:00Z")), "3 days ago");
        assert_eq!(ago(now, None), "");
        assert_eq!(ist(now.unwrap()), "09:30 IST");
    }
}
