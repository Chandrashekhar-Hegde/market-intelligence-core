//! News: every headline with the companies and markets it touches, good or bad, and how much
//! it matters. The full screen sits in the middle; a compact copy ("Live headlines") docks right.
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window,
    div, prelude::FluentBuilder as _,
};

use crate::api;

pub struct NewsView {
    /// The right dock's short list, without the leans, filters and sources.
    compact: bool,
    filter: Filter,
    desk: Option<Result<api::Desk, String>>,
    /// The headlines on screen. New ones wait behind a "show" line, so the list a reader is
    /// reading never moves under them (#248).
    shown: Vec<api::Story>,
    waiting: usize,
    _task: Task<()>,
}

/// Which headlines the full screen lists.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    Important,
    Companies,
    Market,
}

impl Filter {
    const ALL: [Filter; 4] = [
        Filter::All,
        Filter::Important,
        Filter::Companies,
        Filter::Market,
    ];

    fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Important => "Important",
            Filter::Companies => "About a company",
            Filter::Market => "Moves a market",
        }
    }

    pub fn keeps(self, s: &api::Story) -> bool {
        match self {
            Filter::All => true,
            Filter::Important => s.importance == "high",
            Filter::Companies => !s.companies.is_empty(),
            Filter::Market => !s.impacts.is_empty(),
        }
    }
}

impl gpui_kit::EventEmitter<crate::today::Open> for NewsView {}

/// "Good", "Bad" or "Unclear" for the company.
fn good_bad(d: Option<i32>) -> &'static str {
    match d.unwrap_or(0).signum() {
        1 => "Good",
        -1 => "Bad",
        _ => "Unclear",
    }
}

fn weight(m: Option<u8>) -> &'static str {
    match m.unwrap_or(0) {
        3.. => "matters a lot",
        2 => "matters some",
        _ => "minor",
    }
}

/// One line per company a headline names: "Tata Motors · Good, matters a lot: results beat ·
/// Wait: own it? Sell below ₹612.40".
pub fn company_line(c: &api::Named) -> String {
    let name = c
        .name
        .clone()
        .unwrap_or_else(|| c.symbol.trim_end_matches(".NS").to_string());
    let reason = c
        .reason
        .as_deref()
        .map(|r| format!(": {r}"))
        .unwrap_or_default();
    let lean = c
        .lean
        .as_ref()
        .and_then(|l| {
            let a = l.action?;
            Some(match &l.exit {
                Some(e) => format!(
                    " · {}: {}",
                    crate::ui::lean_label(a, false),
                    crate::ui::exit_short(a, e)
                ),
                None => format!(" · {}", crate::ui::lean_label(a, false)),
            })
        })
        .unwrap_or_default();
    format!(
        "{name} · {}, {}{reason}{lean}",
        good_bad(c.direction),
        weight(c.materiality)
    )
}

/// "Market · Bad for Indian banks: a rate rise squeezes lending".
pub fn market_line(i: &api::Impact, leans: &[api::Lean]) -> String {
    let way = match i.direction.signum() {
        1 => "Good for",
        -1 => "Bad for",
        _ => "Unclear for",
    };
    let reason = if i.reason.is_empty() {
        String::new()
    } else {
        format!(": {}", i.reason)
    };
    // The asset's plain name ("Indian shares (NIFTY 50)"), not its key ("nifty").
    let name = leans
        .iter()
        .find(|l| l.asset == i.asset)
        .map_or(i.asset.as_str(), |l| l.label.as_str());
    format!("Market · {way} {name}{reason}")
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
    /// The full News screen.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::with(false, cx)
    }

    /// The right dock's live headlines.
    pub fn compact(cx: &mut Context<Self>) -> Self {
        Self::with(true, cx)
    }

    fn with(compact: bool, cx: &mut Context<Self>) -> Self {
        let task = cx.spawn(async move |this, cx| {
            loop {
                let desk = api::desk().await;
                let alive = this.update(cx, |v, cx| {
                    // A failed refresh keeps the last desk on screen.
                    match desk {
                        Ok(d) => v.take(d),
                        Err(e) if v.desk.is_none() => v.desk = Some(Err(e)),
                        Err(_) => {}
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
            compact,
            filter: Filter::All,
            desk: None,
            shown: Vec::new(),
            waiting: 0,
            _task: task,
        }
    }

    /// A fresh desk: the leans update at once; new headlines wait to be shown.
    fn take(&mut self, desk: api::Desk) {
        if self.shown.is_empty() {
            self.shown = desk.stories.clone();
        } else {
            let on_screen: std::collections::HashSet<&str> =
                self.shown.iter().map(|s| s.title.as_str()).collect();
            self.waiting = desk
                .stories
                .iter()
                .filter(|s| !on_screen.contains(s.title.as_str()))
                .count();
            // Rows already shown keep their place but take the newest reading.
            for row in &mut self.shown {
                if let Some(s) = desk.stories.iter().find(|s| s.title == row.title) {
                    *row = s.clone();
                }
            }
        }
        self.desk = Some(Ok(desk));
    }

    fn show_new(&mut self) {
        if let Some(Ok(d)) = &self.desk {
            self.shown = d.stories.clone();
        }
        self.waiting = 0;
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
        let (muted, border) = (t.muted_foreground, t.border);
        let header = div()
            .text_2xl()
            .font_weight(FontWeight::BOLD)
            .child(if self.compact {
                "Live headlines"
            } else {
                "News"
            });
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
        crate::ready(window, cx, if self.compact { "headlines" } else { "news" });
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
        let filter = if self.compact {
            Filter::All
        } else {
            self.filter
        };
        let rows: Vec<(usize, api::Story)> = self
            .shown
            .iter()
            .filter(|s| filter.keeps(s))
            .take(if self.compact { 40 } else { 80 })
            .cloned()
            .enumerate()
            .collect();
        let new_line = (self.waiting > 0).then(|| {
            let n = self.waiting;
            div()
                .id("news-show-new")
                .test_support()
                .cursor_pointer()
                .py_1()
                .text_sm()
                .text_color(cx.theme().link)
                .child(format!(
                    "{n} new {} · show",
                    if n == 1 { "headline" } else { "headlines" }
                ))
                .on_click(cx.listener(|v, _, _, cx| {
                    v.show_new();
                    cx.notify();
                }))
        });
        let list = v_flex().children(rows.into_iter().map(|(ix, s)| {
            let important = s.importance == "high";
            v_flex()
                .py_1p5()
                .border_b_1()
                .border_color(border)
                .child(
                    h_flex()
                        .gap_2()
                        .items_start()
                        .children(important.then(|| {
                            div()
                                .flex_none()
                                .px_1p5()
                                .rounded_md()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .bg(crate::tokens::badge(cx).0)
                                .text_color(crate::tokens::badge(cx).1)
                                .child("Important")
                        }))
                        .child(
                            div().flex_1().min_w_0().child(
                                crate::ui::link(("story", ix), s.title.clone(), &s.url, cx)
                                    .test_support(),
                            ),
                        ),
                )
                .child(div().text_xs().text_color(muted).child(format!(
                    "{} · {} · {}",
                    ago(Some(crate::fmt::now()), s.seen_at),
                    s.publisher,
                    s.theme
                )))
                .children(s.companies.iter().enumerate().map(|(k, c)| {
                    let color = match c.direction.unwrap_or(0).signum() {
                        1 => crate::tokens::ink(cx.theme().green, cx),
                        -1 => crate::tokens::ink(cx.theme().red, cx),
                        _ => muted,
                    };
                    let symbol = c.symbol.clone();
                    div()
                        .id(SharedString::from(format!("co-{ix}-{k}")))
                        .cursor_pointer()
                        .text_sm()
                        .text_color(color)
                        .child(company_line(c))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(crate::today::Open(symbol.clone()))
                        }))
                }))
                .children(
                    s.impacts
                        .iter()
                        .take(if self.compact { 1 } else { 3 })
                        .map(|i| {
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child(market_line(i, &desk.leans))
                        }),
                )
        }));
        let top = h_flex()
            .gap_3()
            .flex_wrap()
            .items_center()
            .child(header)
            .child(
                div()
                    .min_w_0()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .bg(crate::tokens::badge(cx).0)
                    .text_color(crate::tokens::badge(cx).1)
                    .text_xs()
                    .child(reader),
            );
        if self.compact {
            return v_flex()
                .child(top)
                .child(div().mt_2().text_xs().text_color(muted).child(
                    "Each headline with the companies and markets it touches. The News screen in the sidebar has filters, the leans and how fresh each source is.",
                ))
                .children(new_line)
                .child(list);
        }
        let leaning: Vec<_> = desk.leans.iter().filter(|l| l.lean != 0).collect();
        let tabs = h_flex()
            .mt_4()
            .gap_2()
            .flex_wrap()
            .children(Filter::ALL.into_iter().map(|f| {
                let n = self.shown.iter().filter(|s| f.keeps(s)).count();
                let on = f == self.filter;
                div()
                    .id(SharedString::from(format!("news-filter-{}", f.label())))
                    .test_support()
                    .cursor_pointer()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .when(on, |d| {
                        d.bg(cx.theme().secondary).font_weight(FontWeight::BOLD)
                    })
                    .child(format!("{} ({n})", f.label()))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.filter = f;
                        cx.notify();
                    }))
            }));
        let sources = {
            let mut src = desk.sources.clone();
            src.sort_by(|a, b| a.name.cmp(&b.name));
            v_flex()
                .gap_0p5()
                .text_sm()
                .children(src.into_iter().map(|s| {
                    let state = match (s.ok, s.lag_minutes) {
                        (false, _) => format!(
                            "not answering{}",
                            s.error
                                .map(|e| format!(" ({})", e.chars().take(60).collect::<String>()))
                                .unwrap_or_default()
                        ),
                        (true, Some(m)) => format!(
                            "{} stories · about {m:.0} min behind the publisher",
                            s.count
                        ),
                        (true, None) => format!("{} stories", s.count),
                    };
                    div()
                        .text_color(if s.ok {
                            cx.theme().foreground
                        } else {
                            cx.theme().red
                        })
                        .child(format!("{}: {state}", s.name))
                }))
        };
        v_flex()
            .child(top)
            .child(div().mt_4().font_weight(FontWeight::BOLD).child("Where today's news leans"))
            .child(if leaning.is_empty() {
                div().text_sm().text_color(muted).child("No clear lean on any market today.")
            } else {
                v_flex().gap_1().children(leaning.iter().map(|l| {
                    let why = l
                        .drivers
                        .iter()
                        .take(2)
                        .filter_map(|&i| desk.stories.get(i))
                        .map(|s| format!("\"{}\"", s.title))
                        .collect::<Vec<_>>()
                        .join("; ");
                    div().child(format!(
                        "{} {}{}",
                        arrow(l.lean),
                        l.label,
                        if why.is_empty() { String::new() } else { format!(": {why}") }
                    ))
                }))
            })
            .child(div().text_sm().text_color(muted).child(
                "These leans reach every share tied to them: a bank share follows Indian banks, a metal maker follows copper. When they are strong they change that share's answer, marked \"Changed by today's news (no track record yet)\". On 3 years of headlines, prices moved on the day the news came out and not after, so treat a news-driven answer as a quick reaction. Good or bad, and how much it matters, are read from the headline alone (by Gemini, or the built-in reader); they are not yet scored against prices. Click a headline to read it at its source, or a company to open it.",
            ))
            .child(tabs)
            .child(div().mt_2().font_weight(FontWeight::BOLD).child(format!("{} headlines", self.shown.len())))
            .children(new_line)
            .child(list)
            .child(div().mt_6().font_weight(FontWeight::BOLD).child("Sources"))
            .child(div().text_sm().text_color(muted).child(
                "Each feed we read, how many stories it gave in the last day and a half, and how long after the publisher's time they reached us.",
            ))
            .child(sources)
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
    fn each_headline_says_who_it_touches_and_which_way() {
        let story: crate::api::Story = serde_json::from_value(serde_json::json!({
            "title": "Tata Motors Q2 profit beats estimates; RBI hikes repo rate",
            "publisher": "Mint", "theme": "Rates", "importance": "high",
            "impacts": [{"asset": "Indian banks", "direction": -1, "reason": "a rate rise squeezes lending"}],
            "companies": [{"symbol": "TATAMOTORS.NS", "name": "Tata Motors", "direction": 1,
                "materiality": 3, "reason": "results beat",
                "lean": {"action": "wait", "exit": {"stop": 612.4}}}],
        }))
        .unwrap();
        assert_eq!(
            super::company_line(&story.companies[0]),
            "Tata Motors · Good, matters a lot: results beat · Wait: Own it? Sell below 612.40"
        );
        assert_eq!(
            super::market_line(&story.impacts[0], &[]),
            "Market · Bad for Indian banks: a rate rise squeezes lending"
        );
        use super::Filter;
        assert!(Filter::Important.keeps(&story) && Filter::Companies.keeps(&story));
        let mut plain = story.clone();
        plain.importance = "low".into();
        plain.companies.clear();
        plain.impacts.clear();
        assert!(Filter::All.keeps(&plain));
        assert!(
            !Filter::Important.keeps(&plain)
                && !Filter::Companies.keeps(&plain)
                && !Filter::Market.keeps(&plain)
        );
    }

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
                v.take(desk);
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

    /// A new headline waits behind "1 new headline · show": the row being read stays put.
    #[gpui_kit::test]
    async fn a_new_headline_never_pushes_the_list_down(cx: &mut TestAppContext) {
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
        let desk = |titles: &[&str]| -> api::Desk {
            serde_json::from_value(serde_json::json!({
                "reader": "built-in", "leans": [],
                "stories": titles.iter().map(|t| serde_json::json!({"title": t, "publisher": "P", "theme": "Other"})).collect::<Vec<_>>(),
            }))
            .unwrap()
        };
        cx.update(|cx| view.update(cx, |v, _| v.take(desk(&["Old story"]))));
        cx.update(|cx| view.update(cx, |v, _| v.take(desk(&["New story", "Old story"]))));
        cx.run_until_parked();
        cx.update(|cx| {
            view.update(cx, |v, _| {
                assert_eq!((v.shown[0].title.as_str(), v.waiting), ("Old story", 1));
            })
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("news-show-new", cx);
        })
        .unwrap();
        cx.update(|cx| {
            view.update(cx, |v, _| {
                assert_eq!((v.shown[0].title.as_str(), v.waiting), ("New story", 0));
            })
        });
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
