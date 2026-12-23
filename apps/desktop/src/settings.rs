//! What the app remembers between runs: theme, server, the planner's defaults, and the panel
//! layout. Desktop: a JSON file in the user's settings folder. Web: the browser's localStorage.
use gpui_kit::component::dock::DockAreaState;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{App, BorrowAppContext as _, Global, Window};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePref {
    pub const ALL: [(ThemePref, &str); 3] = [
        (ThemePref::System, "Same as the computer"),
        (ThemePref::Light, "Light"),
        (ThemePref::Dark, "Dark"),
    ];

    pub fn label(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(t, _)| *t == self)
            .expect("listed")
            .1
    }

    /// The next one in the title bar's switch: system, light, dark, system...
    pub fn next(self) -> Self {
        match self {
            ThemePref::System => ThemePref::Light,
            ThemePref::Light => ThemePref::Dark,
            ThemePref::Dark => ThemePref::System,
        }
    }
}

/// Layouts saved by an older build are dropped rather than misread.
/// 3: the Markets screen (0.22). 4: only Today in the middle, at most four tabs (0.23, #249). 5: News in the middle, live headlines on the right (0.23).
pub const LAYOUT_VERSION: usize = 6;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Prefs {
    pub theme: ThemePref,
    /// Desktop only; empty means production. The web app always uses the server it came from.
    pub server: String,
    /// The planner's starting amount and loss limit (rupees) and period (trading days). These
    /// are the user's own choices, not estimates: the planner works for any values.
    pub amount: f64,
    pub max_loss: f64,
    /// The profit wanted (rupees after costs); 0 means no goal.
    pub goal: f64,
    pub days: usize,
    pub sidebar_collapsed: bool,
    /// Instruments opened last, newest first (the Instrument home lists them).
    pub recent: Vec<String>,
    pub status_bar: bool,
    pub layout: Option<DockAreaState>,
    /// The price chart's style: candles, line, area, bars or heikin (owner, 30 Nov 2026).
    pub chart_style: String,
    /// What the price chart draws over the prices: avg50, avg200, volume, log (0.23).
    pub chart_layers: Vec<String>,
    /// The risk level and the money it applies to (0.39, #384).
    pub level: crate::trades::Level,
    pub money: f64,
    /// My trades, kept on this computer only (0.39, #383).
    pub trades: Vec<crate::trades::Trade>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: ThemePref::System,
            server: String::new(),
            amount: 10_000.0,
            // 10% of the default amount (0.29): at 5% only cash ever fit, for any period up to a
            // year (bin/replay_plan: cash was the pick 76–100% of the time at a 5% limit).
            max_loss: 1_000.0,
            goal: 0.0,
            days: 3,
            sidebar_collapsed: false,
            recent: Vec::new(),
            status_bar: true,
            layout: None,
            chart_style: "candles".into(),
            chart_layers: Vec::new(),
            level: crate::trades::Level::Safe,
            money: 50_000.0,
            trades: Vec::new(),
        }
    }
}

impl Global for Prefs {}

/// Reads the saved settings (defaults when there are none or they don't parse) and installs
/// them; call once after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let prefs: Prefs = read()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    crate::api::set_server(&prefs.server);
    cx.set_global(prefs);
}

pub fn get(cx: &App) -> &Prefs {
    cx.global::<Prefs>()
}

/// Changes the settings and saves them at once.
pub fn update(cx: &mut App, f: impl FnOnce(&mut Prefs)) {
    cx.update_global::<Prefs, _>(|p, _| f(p));
    if let Ok(json) = serde_json::to_string(cx.global::<Prefs>()) {
        write(&json);
    }
}

/// How many recently opened instruments are remembered.
pub const RECENT: usize = 8;

/// Puts `symbol` first in the recently opened list.
pub fn remember(cx: &mut App, symbol: &str) {
    update(cx, |p| {
        p.recent.retain(|s| s != symbol);
        p.recent.insert(0, symbol.to_string());
        p.recent.truncate(RECENT);
    });
}

/// Paints the whole app in the chosen theme. "Same as the computer" follows the system's
/// light or dark setting (the browser's, on the web).
pub fn apply_theme(window: Option<&mut Window>, cx: &mut App) {
    match get(cx).theme {
        ThemePref::System => Theme::sync_system_appearance(window, cx),
        ThemePref::Light => Theme::change(ThemeMode::Light, window, cx),
        ThemePref::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }
    // The browser has no system fonts to lend: keep the bundled one after a theme change.
    if cfg!(target_family = "wasm") {
        Theme::update(cx, |t| t.font_family = "Inter".into());
    }
}

#[cfg(all(not(target_family = "wasm"), not(test)))]
fn file() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = if cfg!(target_os = "macos") {
        "Library/Application Support/gm-desktop"
    } else {
        ".config/gm-desktop"
    };
    Some(std::path::Path::new(&home).join(dir).join("settings.json"))
}

/// Tests never touch the user's own settings.
#[cfg(test)]
fn file() -> Option<std::path::PathBuf> {
    // One file per test (tests run in parallel, each on a thread named after it).
    let test = std::thread::current()
        .name()
        .unwrap_or("test")
        .replace(':', "_");
    Some(std::env::temp_dir().join(format!("gm-desktop-{}-{test}.json", std::process::id())))
}

#[cfg(not(target_family = "wasm"))]
fn read() -> Option<String> {
    std::fs::read_to_string(file()?).ok()
}

#[cfg(not(target_family = "wasm"))]
fn write(json: &str) {
    if let Some(file) = file() {
        let _ = std::fs::create_dir_all(file.parent().expect("settings dir"));
        let _ = std::fs::write(file, json);
    }
}

#[cfg(target_family = "wasm")]
const KEY: &str = "gm-desktop-settings";

#[cfg(target_family = "wasm")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

#[cfg(target_family = "wasm")]
fn read() -> Option<String> {
    storage()?.get_item(KEY).ok()?
}

#[cfg(target_family = "wasm")]
fn write(json: &str) {
    if let Some(s) = storage() {
        let _ = s.set_item(KEY, json);
    }
}

#[cfg(test)]
pub(crate) fn forget() {
    if let Some(f) = file() {
        let _ = std::fs::remove_file(f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_switch_cycles_through_all_three() {
        let mut t = ThemePref::System;
        let seen: Vec<_> = (0..3)
            .map(|_| {
                t = t.next();
                t
            })
            .collect();
        assert_eq!(seen, [ThemePref::Light, ThemePref::Dark, ThemePref::System]);
    }

    #[test]
    fn settings_from_an_older_build_keep_their_values_and_fill_the_rest() {
        let p: Prefs = serde_json::from_str(r#"{"theme":"Dark","amount":2500}"#).unwrap();
        assert_eq!(p.theme, ThemePref::Dark);
        assert_eq!(p.amount, 2500.0);
        assert_eq!(p.days, Prefs::default().days);
    }
}
