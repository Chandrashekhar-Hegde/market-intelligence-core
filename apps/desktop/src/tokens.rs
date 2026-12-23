//! Every size and colour the screens use, in one place. Colours come from the theme at render
//! time, so the light/dark switch reaches every chart; sizes are named here so no screen carries
//! a bare number. A test below fails if a screen does.
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use gm_domain::analysis::plain::Action;

// Window and panels.
pub const WINDOW_W: Pixels = px(1360.);
pub const WINDOW_H: f32 = 900.;
pub const NEWS_DOCK_W: Pixels = px(440.);
/// Live's board of shares, beside the chart.
pub const LIVE_BOARD_W: Pixels = px(420.);
/// One line of status text that is there whether or not it says anything (the page never jumps).
pub const STATUS_LINE_H: Pixels = px(20.);
/// Live's table of the other rules' paper trades, above the chart: about five rows, so the chart stays in view.
pub const LIVE_TRADES_H: Pixels = px(220.);
/// Live's board and chart height: room for about 20 rows.
pub const LIVE_PANE_H: Pixels = px(560.);
pub const SETTINGS_MIN_H: Pixels = px(560.);
/// The "In plain words" box on Instrument keeps this height while Gemini's words load.
pub const EXPLAIN_MIN_H: Pixels = px(96.);
/// The company card keeps this height while it loads.
pub const COMPANY_MIN_H: Pixels = px(330.);
/// The 5-Star Setup card keeps this height while it loads.
pub const SETUP_MIN_H: Pixels = px(320.);
/// Long prose (How it works) stops growing here: longer lines are hard to read. Every other page
/// fills its panel, so closing the news desk gives the space to the page.
pub const PROSE_MAX: Pixels = px(1100.);
/// Pages with tables never get narrower than this; a narrower panel scrolls sideways.
pub const TABLE_MIN: Pixels = px(900.);
/// Explore's stock table: its fixed columns (about 1,420) and room for the reason.
pub const EXPLORE_TABLE_MIN: Pixels = px(1700.);
/// The plan's table: a name column of at least `COL_NAME` beside eight number columns.
pub const PLAN_TABLE_MIN: Pixels = px(1180.);

// Charts.
pub const PRICE_CHART_H: Pixels = px(360.);
/// The price chart's price axis (right) and time labels (below), and the price tags on the axis.
pub const CHART_AXIS_W: Pixels = px(72.);
pub const CHART_AXIS_H: Pixels = px(20.);
pub const CHART_TAG_H: Pixels = px(18.);
/// One time label under the price chart.
pub const CHART_TIME_W: Pixels = px(110.);
/// Nothing: a zero offset or size.
pub const ZERO: Pixels = px(0.);
/// See-through, for a label with no fill.
pub const TRANSPARENT: Hsla = Hsla {
    h: 0.,
    s: 0.,
    l: 0.,
    a: 0.,
};

/// A position worked out from a chart's own geometry (not a design size).
pub fn at(v: f32) -> Pixels {
    px(v)
}
pub const MOUNTAIN_H: Pixels = px(220.);
/// One line of a scroll wheel, for turning line scrolls into pixels.
pub const SCROLL_LINE: Pixels = px(16.);
/// The profit-or-loss range bar: its size, the inset of the middle half, the zero line.
pub const RANGE_BAR_W: Pixels = px(300.);
pub const RANGE_BAR_H: Pixels = px(16.);
/// A heat-map cell's width (a percentage like "50.4%").
pub const HEAT_CELL_W: Pixels = px(64.);
pub const RANGE_MID_INSET: Pixels = px(5.);
pub const ZERO_LINE_OVERHANG: Pixels = px(3.);
pub const ZERO_LINE_W: Pixels = px(2.);
/// The futures chart: its height, and line widths for the faint and highlighted futures.
pub const FUTURES_H: Pixels = px(340.);
/// A one-line status slot (small text) that keeps its height when empty, so loading never moves
/// the page.
pub const STATUS_H: Pixels = px(20.);
/// A lower pane under the price chart (RSI, MACD).
pub const INDICATOR_H: Pixels = px(90.);
/// A status line that may wrap on a narrow panel keeps two lines, so the page doesn't move.
pub const STATUS_2_H: Pixels = px(40.);
/// The hover read-out over a chart: two lines of small text, fixed so the chart never shifts.
pub const HINT_H: Pixels = px(40.);
/// Content kept on screen while its replacement loads is drawn at this opacity.
pub const STALE_OPACITY: f32 = 0.4;
pub const LINE_THIN: Pixels = px(1.);
pub const LINE_BOLD: Pixels = px(2.5);
/// A colour key next to a series name.
pub const SWATCH: Pixels = px(10.);

// The UI kit (0.20, `ui.rs`).
/// The lean's headline and a stat tile's big number.
pub const TEXT_HERO: Pixels = px(26.);
pub const TEXT_STAT: Pixels = px(22.);
/// A sparkline beside a price, and a larger one in a card's header.
pub const SPARK_W: Pixels = px(120.);
pub const SPARK_H: Pixels = px(32.);
pub const SPARK_L_W: Pixels = px(220.);
pub const SPARK_L_H: Pixels = px(48.);
/// A meter: its track, and the tick marking the comparison (e.g. "any day").
pub const METER_W: Pixels = px(240.);
pub const METER_H: Pixels = px(10.);
pub const METER_TICK_W: Pixels = px(2.);
pub const METER_TICK_OVERHANG: Pixels = px(4.);
/// A signal light's dot, and the outline of a lean (not proven) badge.
pub const DOT: Pixels = px(10.);
pub const OUTLINE_W: Pixels = px(2.);
/// A stat tile's least width, so a row of them wraps evenly.
pub const TILE_W: Pixels = px(200.);
/// A holding's card on Today.
pub const CARD_W: Pixels = px(300.);

// Inputs.
pub const INPUT_S: Pixels = px(130.);
pub const INPUT_L: Pixels = px(300.);
pub const INPUT_SEARCH: Pixels = px(520.);
pub const GAP: Pixels = px(16.);

// Table columns: numbers, money, labels, names, wide text.
pub const COL_NUM_S: Pixels = px(80.);
pub const COL_NUM: Pixels = px(90.);
pub const COL_NUM_L: Pixels = px(110.);
pub const COL_MONEY: Pixels = px(130.);
pub const COL_LABEL: Pixels = px(160.);
/// The "What to do" column: wide enough for "Don't buy now · news".
pub const COL_ACTION: Pixels = px(210.);
pub const COL_NAME: Pixels = px(200.);
pub const COL_WIDE: Pixels = px(300.);

/// A table that keeps its columns: it scrolls sideways when the panel is narrower than
/// [`TABLE_MIN`], while the text around it wraps.
pub fn wide_table(id: &'static str, table: impl IntoElement) -> impl IntoElement {
    div()
        .id(id)
        .w_full()
        .overflow_x_scroll()
        .child(div().min_w(TABLE_MIN).child(table))
}

/// The colours every chart draws with, read from the current theme.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    /// Gains and losses (candles, profit bars, the mountain's most likely band).
    pub up: Hsla,
    pub down: Hsla,
    /// Their softer shades, for ranges and less likely bands.
    pub up_soft: Hsla,
    pub down_soft: Hsla,
    /// The empty track behind a bar, the middle-half marker, the zero line.
    pub track: Hsla,
    pub mid: Hsla,
    pub zero: Hsla,
    /// The futures fan: its 9-in-10 and middle-half bands, and the faint simulated futures.
    pub fan_outer: Hsla,
    pub fan_inner: Hsla,
    pub path: Hsla,
}

/// How strongly the middle half of a range shows over its 9-in-10 band.
const MID_OPACITY: f32 = 0.35;
/// The fan's bands and faint futures: light enough that the highlighted three stand out.
const FAN_OUTER_OPACITY: f32 = 0.14;
const FAN_INNER_OPACITY: f32 = 0.28;
const PATH_OPACITY: f32 = 0.22;

pub fn palette(cx: &App) -> Palette {
    let t = cx.theme();
    Palette {
        up: t.green,
        down: t.red,
        up_soft: t.green_light,
        down_soft: t.red_light,
        track: t.muted,
        mid: t.foreground.opacity(MID_OPACITY),
        zero: t.foreground,
        fan_outer: t.info.opacity(FAN_OUTER_OPACITY),
        fan_inner: t.info.opacity(FAN_INNER_OPACITY),
        path: t.muted_foreground.opacity(PATH_OPACITY),
    }
}

/// WCAG contrast ratio between two colours (1 to 21).
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let lum = |c: Hsla| {
        let c = c.to_rgb();
        let f = |v: f32| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Text for a solid colour: the theme's page or text colour, whichever reads better on it.
/// (The theme's own `*_foreground` shades are a darker tone of the same hue in dark mode.)
pub fn text_on(bg: Hsla, cx: &App) -> Hsla {
    let t = cx.theme();
    if contrast(bg, t.background) >= contrast(bg, t.foreground) {
        t.background
    } else {
        t.foreground
    }
}

/// The colour of series `i` in a multi-line chart, from the theme's chart colours.
pub fn series(i: usize, cx: &App) -> Hsla {
    let t = cx.theme();
    let all = [
        t.chart_1, t.chart_2, t.chart_3, t.chart_4, t.chart_5, t.blue, t.magenta, t.cyan, t.yellow,
        t.green,
    ];
    all[i % all.len()]
}

/// Strongest tint of a heat-map cell (at ±1); values near zero are faint.
const HEAT_OPACITY: f32 = 0.5;

/// A heat-map cell's tint for `x` in −1..1: green above, red below, faint near zero.
pub fn heat(x: f64, cx: &App) -> Hsla {
    let t = cx.theme();
    let base = if x >= 0.0 { t.success } else { t.danger };
    base.opacity(x.abs().min(1.0) as f32 * HEAT_OPACITY)
}

/// A label's background and text for each action, from the theme's meaning colours.
pub fn action_colors(action: Action, cx: &App) -> (Hsla, Hsla) {
    let t = cx.theme();
    let bg = match action {
        Action::Buy | Action::Keep => t.success,
        Action::Sell => t.danger,
        Action::Trim => t.warning,
        Action::Watch => t.secondary,
    };
    (bg, text_on(bg, cx))
}

/// WCAG's contrast for normal-size text: what coloured words on the page are taken to.
const INK_CONTRAST: f32 = 4.5;
/// How far each step moves a colour's lightness while looking for that contrast.
const INK_STEP: f32 = 0.04;

/// `c` made dark enough (on a light page) or light enough (on a dark one) to read as text on
/// the page: the theme's green on white, for one, is too pale for words.
pub fn ink(mut c: Hsla, cx: &App) -> Hsla {
    let page = cx.theme().background;
    let darker = page.l > 0.5;
    while contrast(c, page) < INK_CONTRAST && c.l > 0.0 && c.l < 1.0 {
        c.l = if darker {
            (c.l - INK_STEP).max(0.0)
        } else {
            (c.l + INK_STEP).min(1.0)
        };
    }
    c
}

/// The lean's colour: green to buy now, amber to wait, red to avoid.
pub fn lean_color(action: gm_domain::analysis::lean::Action, cx: &App) -> Hsla {
    use gm_domain::analysis::lean::Action as L;
    let t = cx.theme();
    match action {
        L::BuyNow => t.success,
        L::Wait => t.warning,
        L::Avoid => t.danger,
    }
}

/// A vote's light: green for, red against, grey neutral.
pub fn vote_color(state: gm_domain::analysis::lean::State, cx: &App) -> Hsla {
    use gm_domain::analysis::lean::State as S;
    let t = cx.theme();
    match state {
        S::For => t.success,
        S::Against => t.danger,
        S::Neutral => t.muted_foreground,
    }
}

/// A small badge ("Read by ...", "Worded by ..."): background and text.
pub fn badge(cx: &App) -> (Hsla, Hsla) {
    (cx.theme().info, text_on(cx.theme().info, cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use gpui_kit::component::theme::{Theme, ThemeMode};

    #[gpui_kit::test]
    fn switching_the_theme_changes_the_chart_colours(cx: &mut TestAppContext) {
        let (light, dark) = cx.update(|cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Light, None, cx);
            let light = palette(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            (light, palette(cx))
        });
        assert_ne!(light, dark);
        // The parts drawn against the page must flip with it.
        assert_ne!(light.zero, dark.zero);
        assert_ne!(light.track, dark.track);
    }

    #[gpui_kit::test]
    fn every_label_is_readable_in_both_themes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                let actions = [
                    Action::Buy,
                    Action::Sell,
                    Action::Trim,
                    Action::Keep,
                    Action::Watch,
                ];
                for (bg, fg) in actions
                    .map(|a| action_colors(a, cx))
                    .into_iter()
                    .chain([badge(cx)])
                {
                    // WCAG's minimum for bold or large text.
                    assert!(contrast(bg, fg) >= 3.0, "{mode:?}: {}", contrast(bg, fg));
                }
                // A lean's outlined badge writes its colour on the page; a proven call's is solid.
                use gm_domain::analysis::lean::Action as L;
                for a in [L::BuyNow, L::Wait, L::Avoid] {
                    let c = lean_color(a, cx);
                    let page = cx.theme().background;
                    let o = contrast(ink(c, cx), page);
                    assert!(o >= INK_CONTRAST, "{mode:?} {a:?} outlined: {o}");
                    assert!(contrast(c, text_on(c, cx)) >= 3.0, "{mode:?} {a:?} solid");
                }
            }
        });
    }

    /// Chances are said as percentages with what they count ("58% of futures"), never as natural
    /// frequencies ("58 in 100"): the owner found those unclear (30 Nov 2026).
    #[test]
    fn chances_are_percentages_not_frequencies() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let banned = [
            " in 100",
            "9 in 10",
            "1 in 10",
            "1 in 20",
            "2 in 3",
            " of 100 ",
            "of 100 possible",
        ];
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let code = text.split("\n#[cfg(test)]").next().unwrap();
            for (i, line) in code.lines().enumerate() {
                let t = line.trim_start();
                if t.starts_with("//") {
                    continue;
                }
                // Only what is inside string literals reaches the reader.
                let quoted: String = line
                    .split('"')
                    .skip(1)
                    .step_by(2)
                    .collect::<Vec<_>>()
                    .join(" ");
                if banned.iter().any(|b| quoted.contains(b)) {
                    found.push(format!("{}:{}: {}", path.display(), i + 1, t));
                }
            }
        }
        assert!(found.is_empty(), "frequency wording:\n{}", found.join("\n"));
    }

    /// The main screens speak plainly (docs/WRITING.md): technical names and ± live only in
    /// "How it works" (guide.rs) and the numbers behind an answer (numbers.rs).
    #[test]
    fn main_screens_speak_plainly() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let allowed = ["guide.rs", "numbers.rs", "api.rs", "tokens.rs"];
        let banned = [
            "VaR",
            "CVaR",
            "GARCH",
            "EWMA",
            "Brier",
            "quantile",
            "σ",
            "±",
            "Diebold",
            "Kupiec",
            "Christoffersen",
            "Holm",
            "walk-forward",
            "out of sample",
            "simulation itself",
            "p = ",
            "regime",
            "volatility",
            // Internal labels and statistics (0.28: unnecessary jargon only; meaningful terms
            // such as EBITDA, RSI or the 200-day average stay).
            "(t ",
            "Bonferroni",
            "pooled",
            "point in time",
            "kernel",
            "bin/",
        ];
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with(".rs") || allowed.contains(&name.as_str()) {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let code = text.split("\n#[cfg(test)]").next().unwrap();
            for (i, line) in code.lines().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                let quoted: String = line
                    .split('"')
                    .skip(1)
                    .step_by(2)
                    .collect::<Vec<_>>()
                    .join(" ");
                if let Some(b) = banned.iter().find(|b| quoted.contains(*b)) {
                    found.push(format!("{name}:{}: {b}: {}", i + 1, line.trim()));
                }
            }
        }
        assert!(
            found.is_empty(),
            "jargon on a main screen:\n{}",
            found.join("\n")
        );
    }

    /// Screens take sizes and colours from here and the theme, never as bare values.
    #[test]
    fn screens_use_no_bare_sizes_or_colours() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let banned = ["px(", "rgb(", "rgba(", "hsla(", "white()", "black()"];
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if name == "tokens.rs" || !name.ends_with(".rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            // Test modules may build fixtures with literal sizes.
            let code = text.split("\n#[cfg(test)]").next().unwrap();
            for (i, line) in code.lines().enumerate() {
                if banned.iter().any(|b| line.contains(b)) {
                    found.push(format!("{name}:{}: {}", i + 1, line.trim()));
                }
            }
        }
        assert!(
            found.is_empty(),
            "bare sizes or colours:\n{}",
            found.join("\n")
        );
    }
}
