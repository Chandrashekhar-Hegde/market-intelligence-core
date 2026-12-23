//! The app's frame, in the Longbridge Pro layout: a title bar with the theme switch, a sidebar
//! that folds to icons, a dock whose panels open, close, resize and move (the layout is saved),
//! a status bar, and a notification for every failed request.
use std::time::Duration;

use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _, TitleBar, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dock::{
        BasePanel, DockArea, DockEvent, DockLayout, DockPlacement, DockSkin, Panel, PanelEvent,
        PanelId, PanelStyle, panel_handle, register_panel,
    },
    h_flex,
    notification::Notification,
    setting::{NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings},
    sidebar::{Sidebar, SidebarMenu, SidebarMenuItem},
    status_bar::StatusBar,
    v_flex,
};
use gpui_kit::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, WeakEntity, Window,
    div, prelude::FluentBuilder as _,
};

use crate::settings::{self, ThemePref};
use crate::{api, explore, instrument, news, plan, today};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Today,
    Live,
    Instrument,
    Explore,
    Plan,
    DayTrading,
    MyTrades,
    News,
    Experimental,
    Guide,
    Settings,
    /// The right dock's short list of live headlines; not in the sidebar (its button is in the
    /// title bar and Settings).
    Headlines,
}

impl Screen {
    pub const ALL: [Screen; 12] = [
        Screen::Today,
        Screen::Live,
        Screen::Instrument,
        Screen::Explore,
        Screen::Plan,
        Screen::DayTrading,
        Screen::MyTrades,
        Screen::News,
        Screen::Experimental,
        Screen::Guide,
        Screen::Settings,
        Screen::Headlines,
    ];

    /// The sidebar's screens (0.43: ten became six). The rest stay one click away under More,
    /// and every address still opens its screen.
    pub const MAIN: [Screen; 6] = [
        Screen::Today,
        Screen::Live,
        Screen::Instrument,
        Screen::Explore,
        Screen::Experimental,
        Screen::Settings,
    ];
    pub const MORE: [Screen; 5] = [
        Screen::Plan,
        Screen::DayTrading,
        Screen::MyTrades,
        Screen::News,
        Screen::Guide,
    ];

    /// The panel's name in saved layouts: never rename one.
    pub fn name(self) -> &'static str {
        match self {
            Screen::Today => "today",
            Screen::Live => "live",
            Screen::Instrument => "instrument",
            Screen::Explore => "explore",
            Screen::Plan => "plan",
            Screen::DayTrading => "daytrading",
            Screen::MyTrades => "trades",
            Screen::News => "news",
            Screen::Experimental => "experimental",
            Screen::Guide => "guide",
            Screen::Settings => "settings",
            Screen::Headlines => "headlines",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Screen::Today => "Today",
            Screen::Live => "Live",
            Screen::Instrument => "Share",
            Screen::Explore => "Markets",
            Screen::Plan => "Plan",
            Screen::DayTrading => "Day trading",
            Screen::MyTrades => "My trades",
            Screen::News => "News",
            Screen::Experimental => "Experimental",
            Screen::Guide => "How it works",
            Screen::Settings => "Settings",
            Screen::Headlines => "Live headlines",
        }
    }

    fn icon(self) -> gpui_kit::component::Icon {
        match self {
            // From the bundled set: the full set's icons load over HTTP and stay blank on the
            // desktop.
            Screen::Today => IconName::LayoutDashboard.into(),
            Screen::Live => IconName::ChartPie.into(),
            Screen::Instrument => IconName::Search.into(),
            Screen::Explore => IconName::Globe.into(),
            Screen::Plan => IconName::Calendar.into(),
            Screen::DayTrading => IconName::ChartPie.into(),
            Screen::MyTrades => IconName::FolderOpen.into(),
            Screen::News | Screen::Headlines => IconName::Inbox.into(),
            Screen::Guide => IconName::BookOpen.into(),
            Screen::Experimental => IconName::Info.into(),
            Screen::Settings => IconName::Settings.into(),
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// One screen as a dock panel: a tab that can be closed, dragged into another group or dock,
/// resized and zoomed. The sidebar opens it again.
pub struct ScreenPanel {
    screen: Screen,
    view: AnyView,
    focus: FocusHandle,
}

/// A panel came to the front (its tab was chosen, or it was opened).
pub struct Shown(pub Screen);

impl EventEmitter<PanelEvent> for ScreenPanel {}
impl EventEmitter<Shown> for ScreenPanel {}

impl Focusable for ScreenPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for ScreenPanel {
    fn panel_name(&self) -> &'static str {
        self.screen.name()
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        if active {
            cx.emit(Shown(self.screen));
        }
    }
}

impl Panel for ScreenPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.screen.title()
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl Render for ScreenPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(self.screen.name())
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .overflow_scroll()
            .p_5()
            .child(self.view.clone())
    }
}

/// The web address for a screen: `#/plan`, or `#/instrument/RELIANCE.NS` with its symbol.
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
pub fn route(screen: Screen, symbol: Option<&str>) -> String {
    match symbol {
        Some(s) if screen == Screen::Instrument => format!("#/instrument/{s}"),
        _ => format!("#/{}", screen.name()),
    }
}

/// The screen (and symbol) a web address names; None for an address that names no screen.
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
pub fn parse_route(hash: &str) -> Option<(Screen, Option<String>)> {
    let path = hash.trim_start_matches('#').trim_start_matches('/');
    let (name, rest) = path.split_once('/').unwrap_or((path, ""));
    let screen = Screen::from_name(name)?;
    let symbol = (screen == Screen::Instrument && !rest.is_empty()).then(|| percent_decode(rest));
    Some((screen, symbol))
}

/// Undoes a browser's %XX escapes in an address (symbols such as ^NSEI come back as %5ENSEI).
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| s.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub struct Shell {
    area: Entity<DockArea>,
    panels: Vec<Entity<ScreenPanel>>,
    instrument: Entity<instrument::InstrumentView>,
    current: Screen,
    /// The screen shown before the current one, for Instrument's Back button.
    previous: Screen,
    /// Middle screens, most recently opened first: past `MAX_TABS` the oldest tab closes.
    recent: Vec<Screen>,
    /// The web address's #fragment as last read or written (web only).
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
    route: String,
    status: api::Status,
    _tick: Task<()>,
}

/// Tabs in the middle before the oldest closes: four fit beside the news desk at 1,360 px.
pub const MAX_TABS: usize = 4;

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let today = cx.new(today::TodayView::new);
        let instrument = cx.new(|cx| instrument::InstrumentView::new(window, cx));
        let explore = cx.new(|cx| explore::ExploreView::new(window, cx));
        let plan = cx.new(|cx| plan::PlanView::new(window, cx));
        let news = cx.new(news::NewsView::new);
        let headlines = cx.new(news::NewsView::compact);
        // A company named in a headline opens like any other.
        for v in [&news, &headlines] {
            cx.subscribe_in(v, window, |this, _, open: &today::Open, window, cx| {
                this.show_instrument(open.0.clone(), window, cx)
            })
            .detach();
        }
        let guide = cx.new(|_| crate::guide::GuideView);
        let experimental = cx.new(crate::experimental::ExperimentalView::new);
        let shell = cx.weak_entity();
        let prefs = cx.new(|cx| SettingsView::new(shell, cx));
        // Every screen opens an instrument the same way: through here, so the sidebar, the address
        // and Back all follow.
        cx.subscribe_in(&today, window, |this, _, open: &today::Open, window, cx| {
            this.show_instrument(open.0.clone(), window, cx)
        })
        .detach();
        cx.subscribe_in(
            &instrument,
            window,
            |this, _, _: &instrument::Back, window, cx| {
                let to = this.previous;
                this.open(to, window, cx)
            },
        )
        .detach();
        cx.subscribe_in(
            &explore,
            window,
            |this, _, open: &today::Open, window, cx| {
                this.show_instrument(open.0.clone(), window, cx)
            },
        )
        .detach();

        let daytrading = cx.new(crate::daytrading::DayTradingView::new);
        cx.subscribe_in(
            &daytrading,
            window,
            |this, _, _: &crate::daytrading::GoLive, window, cx| {
                this.open(Screen::Live, window, cx)
            },
        )
        .detach();
        let my_trades = cx.new(|cx| crate::trades::MyTradesView::new(window, cx));
        let live = cx.new(crate::live::LiveView::new);
        cx.subscribe_in(&live, window, |this, _, open: &today::Open, window, cx| {
            this.show_instrument(open.0.clone(), window, cx)
        })
        .detach();
        let views: [AnyView; 12] = [
            today.into(),
            live.into(),
            instrument.clone().into(),
            explore.into(),
            plan.into(),
            daytrading.into(),
            my_trades.into(),
            news.into(),
            experimental.into(),
            guide.into(),
            prefs.into(),
            headlines.into(),
        ];
        let panels: Vec<Entity<ScreenPanel>> = Screen::ALL
            .into_iter()
            .zip(views)
            .map(|(screen, view)| {
                let panel = cx.new(|cx| ScreenPanel {
                    screen,
                    view,
                    focus: cx.focus_handle(),
                });
                // The sidebar marks what fills the middle, not what a side dock shows.
                cx.subscribe(&panel, |this, panel, shown: &Shown, cx| {
                    let id = PanelId::from(panel.entity_id());
                    let middle = this
                        .area
                        .read(cx)
                        .layout(DockPlacement::Center)
                        .is_some_and(|t| t.contains_panel(id));
                    if middle {
                        this.current = shown.0;
                        cx.notify();
                    }
                })
                .detach();
                // A saved layout names its panels; these are the ones it gets back.
                let handle = panel.clone();
                register_panel(cx, screen.name(), move |_, _, _| {
                    panel_handle(handle.clone())
                });
                panel
            })
            .collect();

        let (area, skin) = DockSkin::dock_area("main", Some(settings::LAYOUT_VERSION), window, cx);
        skin.set_panel_style(PanelStyle::TabBar, cx);
        skin.set_close_button_visible(true, cx);

        let mut shell = Self {
            area: area.clone(),
            panels,
            instrument,
            current: Screen::Today,
            previous: Screen::Today,
            recent: vec![Screen::Today],
            route: String::new(),
            status: api::Status::default(),
            _tick: Task::ready(()),
        };
        let saved = settings::get(cx)
            .layout
            .clone()
            .filter(|l| l.version == Some(settings::LAYOUT_VERSION));
        let restored = saved.is_some_and(|state| {
            area.update(cx, |a, cx| {
                a.load(state, window, cx).is_ok() && !a.is_empty(DockPlacement::Center, cx)
            })
        });
        if !restored {
            shell.default_layout(window, cx);
        }
        cx.subscribe(&area, |_, area, event: &DockEvent, cx| {
            if matches!(event, DockEvent::LayoutChanged) {
                let state = area.read(cx).dump(cx);
                settings::update(cx, |p| p.layout = Some(state));
            }
        })
        .detach();

        cx.observe_global::<settings::Prefs>(|_, cx| cx.notify())
            .detach();
        cx.observe_window_appearance(window, |_, window, cx| {
            if settings::get(cx).theme == ThemePref::System {
                settings::apply_theme(Some(window), cx);
            }
        })
        .detach();
        settings::apply_theme(Some(window), cx);

        // The status bar reads what the API client last saw; errors also pop up once.
        shell._tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update_in(cx, |this, window, cx| this.poll(window, cx));
                if alive.is_err() {
                    break;
                }
            }
        });

        if let Some(screen) = std::env::var("GM_DESKTOP_SCREEN")
            .ok()
            .and_then(|s| Screen::from_name(&s))
        {
            shell.open(screen, window, cx);
        }
        shell
    }

    fn panel(&self, screen: Screen) -> &Entity<ScreenPanel> {
        &self.panels[Screen::ALL
            .iter()
            .position(|s| *s == screen)
            .expect("listed")]
    }

    /// The starting layout: Today in the middle, the news desk docked right but closed. The
    /// sidebar opens the rest as tabs.
    pub fn default_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let center =
            DockLayout::tabs().panel_view(panel_handle(self.panel(Screen::Today).clone()), cx);
        self.recent = vec![Screen::Today];
        let right =
            DockLayout::tabs().panel_view(panel_handle(self.panel(Screen::Headlines).clone()), cx);
        self.area.update(cx, |a, cx| {
            a.set_center(center, window, cx);
            a.set_dock(DockPlacement::Right, right, window, cx);
            a.set_dock_size(DockPlacement::Right, crate::tokens::NEWS_DOCK_W, window, cx);
            // Closed at the start (0.30 UI walk): open, it took about 40% of the width and cut
            // Explore's table to three columns. Its button in the title bar opens it.
            if a.is_dock_open(DockPlacement::Right) {
                a.toggle_dock(DockPlacement::Right, window, cx);
            }
            for p in [DockPlacement::Left, DockPlacement::Bottom] {
                a.remove_dock(p, window, cx);
            }
        });
        self.current = Screen::Today;
    }

    /// At most `MAX_TABS` screens in the middle: the dock's tab strip scrolls when it overflows
    /// and then clips a label ("nstrument", #249). The sidebar is the way around, so the tab used
    /// longest ago closes; its screen keeps its state and comes back from the sidebar.
    fn keep_tabs(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        let in_middle = |s: &Screen, this: &Self, cx: &App| {
            let id = PanelId::from(this.panel(*s).entity_id());
            this.area
                .read(cx)
                .layout(DockPlacement::Center)
                .is_some_and(|t| t.contains_panel(id))
        };
        if !in_middle(&screen, self, cx) {
            return;
        }
        self.recent.retain(|s| *s != screen);
        self.recent.insert(0, screen);
        let mut open: Vec<Screen> = Screen::ALL
            .into_iter()
            .filter(|s| in_middle(s, self, cx))
            .collect();
        // Oldest last: screens never opened from the sidebar count as oldest.
        let rank = |s: &Screen| {
            self.recent
                .iter()
                .position(|r| r == s)
                .unwrap_or(usize::MAX)
        };
        open.sort_by_key(|s| rank(s));
        for old in open.into_iter().skip(MAX_TABS) {
            let panel = self.panel(old).clone();
            self.area
                .update(cx, |a, cx| a.remove_panel(panel, window, cx));
            self.recent.retain(|s| *s != old);
        }
    }

    /// Brings a screen to the front: re-adds it if it was closed, opens its dock if that was
    /// folded away.
    pub fn open(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.panel(screen).clone();
        let id = PanelId::from(panel.entity_id());
        self.area.update(cx, |a, cx| {
            let place = [
                DockPlacement::Center,
                DockPlacement::Left,
                DockPlacement::Right,
                DockPlacement::Bottom,
            ]
            .into_iter()
            .find(|p| a.layout(*p).is_some_and(|t| t.contains_panel(id)));
            match place {
                None => {
                    a.add_panel_view(panel_handle(panel), DockPlacement::Center, None, window, cx)
                }
                Some(DockPlacement::Center) => {}
                Some(p) => {
                    if !a.is_dock_open(p) {
                        a.toggle_dock(p, window, cx);
                    }
                }
            }
            a.select_panel(id, window, cx);
        });
        self.keep_tabs(screen, window, cx);
        // The sidebar and the address follow the middle only: a side dock opened beside it
        // (the news desk) doesn't change what is "current".
        let middle = self
            .area
            .read(cx)
            .layout(DockPlacement::Center)
            .is_some_and(|t| t.contains_panel(id));
        if middle && screen != self.current {
            self.previous = self.current;
            self.current = screen;
            if screen == Screen::Instrument {
                let back = self.previous.title();
                self.instrument.update(cx, |v, _| v.set_back(Some(back)));
            }
        }
        #[cfg(target_family = "wasm")]
        if screen != Screen::Instrument {
            self.write_route(route(screen, None));
        }
        cx.notify();
    }

    fn show_instrument(&mut self, symbol: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open(Screen::Instrument, window, cx);
        // The address at once (these symbols are already exact), not on the next poll: a Back
        // pressed straight after the click must return to the screen it came from.
        #[cfg(target_family = "wasm")]
        self.write_route(route(Screen::Instrument, Some(&symbol)));
        self.instrument.update(cx, |v, cx| v.load(symbol, cx));
    }

    pub fn toggle_news_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.area.update(cx, |a, cx| {
            if a.has_dock(DockPlacement::Right) {
                a.toggle_dock(DockPlacement::Right, window, cx);
            }
        });
        if !self.area.read(cx).has_dock(DockPlacement::Right) {
            // The headlines were dragged out of their dock: open them wherever they are now.
            self.open(Screen::Headlines, window, cx);
        }
    }

    pub fn is_news_dock_open(&self, cx: &App) -> bool {
        self.area.read(cx).is_dock_open(DockPlacement::Right)
    }

    /// Keeps the web address in step with the screen: a reload reopens what was shown, and Back
    /// and Forward move between screens. Checked once a second with the status.
    #[cfg(target_family = "wasm")]
    fn sync_route(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(location) = web_sys::window().map(|w| w.location()) else {
            return;
        };
        let hash = location.hash().unwrap_or_default();
        if hash != self.route {
            // Changed outside the app: a reload, Back, Forward or a typed address.
            self.route = hash.clone();
            match parse_route(&hash) {
                Some((Screen::Instrument, Some(s))) => {
                    if self.instrument.read(cx).symbol().as_deref() != Some(&s) {
                        self.show_instrument(s, window, cx)
                    } else {
                        self.open(Screen::Instrument, window, cx)
                    }
                }
                // "#/instrument" is the empty Instrument screen (and old links to the markets
                // home, which now has its own address).
                Some((Screen::Instrument, None)) => {
                    self.open(Screen::Instrument, window, cx);
                    self.instrument.update(cx, |v, cx| v.clear(cx));
                }
                Some((screen, _)) => self.open(screen, window, cx),
                None => {}
            }
            return;
        }
        // While a typed name is still being looked up, wait: the address gets the symbol it
        // resolves to (reliance → RELIANCE.NS), as one history entry.
        if self.current == Screen::Instrument && self.instrument.read(cx).is_loading() {
            return;
        }
        let symbol = (self.current == Screen::Instrument)
            .then(|| self.instrument.read(cx).symbol())
            .flatten();
        self.write_route(route(self.current, symbol.as_deref()));
    }

    /// Puts `want` in the address bar (a new history entry) unless it already names it.
    #[cfg(target_family = "wasm")]
    fn write_route(&mut self, want: String) {
        let Some(location) = web_sys::window().map(|w| w.location()) else {
            return;
        };
        let hash = location.hash().unwrap_or_default();
        if parse_route(&want) != parse_route(&hash) {
            let _ = location.set_hash(&want);
            // Read back: the browser may percent-encode it (^ becomes %5E).
            self.route = location.hash().unwrap_or(want);
        }
    }

    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_family = "wasm")]
        self.sync_route(window, cx);
        let now = api::status();
        if now.errors > self.status.errors
            && let Some(e) = &now.error
        {
            window.push_notification(Notification::error(e.clone()), cx);
        }
        if now != self.status {
            self.status = now;
            cx.notify();
        }
    }

    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = settings::get(cx).theme;
        let muted = cx.theme().muted_foreground;
        TitleBar::new().child(
            h_flex()
                .w_full()
                .pr_2()
                .justify_between()
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .child("Market Intelligence"),
                        )
                        .child(div().text_xs().text_color(muted).child("Internal")),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("toggle-sidebar")
                                .icon(IconName::PanelLeft)
                                .ghost()
                                .small()
                                .tooltip("Show or hide the sidebar's labels")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    settings::update(cx, |p| {
                                        p.sidebar_collapsed = !p.sidebar_collapsed
                                    })
                                })),
                        )
                        .child(
                            Button::new("toggle-news")
                                .icon(IconName::PanelRight)
                                .ghost()
                                .small()
                                .tooltip("Show or hide the news desk")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_news_dock(window, cx)
                                })),
                        )
                        .child(
                            Button::new("theme")
                                .icon(match theme {
                                    ThemePref::Dark => IconName::Moon,
                                    ThemePref::Light => IconName::Sun,
                                    ThemePref::System => IconName::Palette,
                                })
                                .label(theme.label())
                                .ghost()
                                .small()
                                .tooltip("Theme: system, light or dark")
                                .on_click(cx.listener(|_, _, window, cx| {
                                    settings::update(cx, |p| p.theme = p.theme.next());
                                    settings::apply_theme(Some(window), cx);
                                })),
                        ),
                ),
        )
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let collapsed = settings::get(cx).sidebar_collapsed;
        let item = |s: Screen, cx: &mut Context<Self>| {
            SidebarMenuItem::new(s.title())
                .icon(s.icon())
                .active(self.current == s)
                .on_click(cx.listener(move |this, _, window, cx| this.open(s, window, cx)))
        };
        let mut screens: Vec<_> = Screen::MAIN.iter().map(|s| item(*s, cx)).collect();
        screens.push(
            SidebarMenuItem::new("More")
                .icon(IconName::BookOpen)
                .click_to_toggle(true)
                .default_open(Screen::MORE.contains(&self.current))
                .children(Screen::MORE.iter().map(|s| item(*s, cx))),
        );
        Sidebar::new("sidebar")
            .collapsed(collapsed)
            .child(SidebarMenu::new().children(screens))
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let s = &self.status;
        let server = if cfg!(target_family = "wasm") {
            "this site".to_string()
        } else {
            api::base()
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .to_string()
        };
        let answered = match &s.answered_at {
            Some(at) => format!("Last answer {at} IST"),
            None => "Waiting for the server".into(),
        };
        let mut bar = StatusBar::new()
            .left(div().child(format!("Server: {server}")))
            .left(div().text_color(t.muted_foreground).child(answered));
        if let Some(e) = &s.error {
            let short: String = e.chars().take(90).collect();
            bar = bar.left(
                div()
                    .text_color(t.red)
                    .child(format!("Last request failed: {short}")),
            );
        }
        bar.right(div().text_color(t.muted_foreground).child(match &s.reader {
            Some(r) => format!("News read by {r}"),
            None => "News reader: not asked yet".into(),
        }))
        .text_xs()
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (bg, fg) = (cx.theme().background, cx.theme().foreground);
        let show_status = settings::get(cx).status_bar;
        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .child(self.title_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.sidebar(cx))
                    .child(div().flex_1().h_full().min_w_0().child(self.area.clone())),
            )
            .when(show_status, |d| d.child(self.status_bar(cx)))
    }
}

/// The Settings page: every choice is saved the moment it changes.
pub struct SettingsView {
    shell: WeakEntity<Shell>,
    health: Option<Result<api::Health, String>>,
    _poll: Task<()>,
}

/// The "Is it working?" page asks the server this often.
const HEALTH_POLL: Duration = Duration::from_secs(30);

impl SettingsView {
    fn new(shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        Self {
            shell,
            health: None,
            _poll: cx.spawn(async move |this, cx| {
                loop {
                    let h = api::health().await;
                    if this
                        .update(cx, |v, cx| {
                            // A failed check keeps the last good answer, with the error noted.
                            if h.is_ok() || v.health.is_none() {
                                v.health = Some(h);
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                    cx.background_executor().timer(HEALTH_POLL).await;
                }
            }),
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ready(window, cx, "settings");
        let themes: Vec<(SharedString, SharedString)> = ThemePref::ALL
            .iter()
            .map(|(t, label)| (format!("{t:?}").into(), (*label).into()))
            .collect();
        let periods: Vec<(SharedString, SharedString)> = plan::PERIODS
            .iter()
            .map(|(label, days)| (days.to_string().into(), (*label).into()))
            .collect();
        let handle = window.window_handle();
        let (shell, shell2) = (self.shell.clone(), self.shell.clone());
        let money = |step| NumberFieldOptions {
            min: 0.,
            step,
            ..Default::default()
        };

        let look = SettingPage::new("Appearance")
            .default_open(true)
            .group(
                SettingGroup::new().title("Theme").item(
                    SettingItem::new(
                        "Theme",
                        SettingField::dropdown(
                            themes,
                            |cx| format!("{:?}", settings::get(cx).theme).into(),
                            move |v, cx| {
                                let t = ThemePref::ALL
                                    .iter()
                                    .find(|(t, _)| format!("{t:?}") == v.as_ref())
                                    .map_or(ThemePref::System, |(t, _)| *t);
                                settings::update(cx, |p| p.theme = t);
                                let _ = handle.update(cx, |_, window, cx| {
                                    settings::apply_theme(Some(window), cx)
                                });
                            },
                        ),
                    )
                    .description("Light, dark, or whatever the computer is set to."),
                ),
            )
            .group(
                SettingGroup::new()
                    .title("Panels")
                    .item(
                        SettingItem::new(
                            "Live headlines on the right",
                            SettingField::switch(
                                move |cx| {
                                    shell
                                        .upgrade()
                                        .is_some_and(|s| s.read(cx).is_news_dock_open(cx))
                                },
                                move |_, cx| {
                                    let shell = shell2.clone();
                                    let _ = handle.update(cx, |_, window, cx| {
                                        shell
                                            .update(cx, |s, cx| s.toggle_news_dock(window, cx))
                                            .ok()
                                    });
                                },
                            ),
                        )
                        .description("Also the button at the top right."),
                    )
                    .item(SettingItem::new(
                        "Sidebar labels",
                        SettingField::switch(
                            |cx| !settings::get(cx).sidebar_collapsed,
                            |on, cx| settings::update(cx, |p| p.sidebar_collapsed = !on),
                        ),
                    ))
                    .item(
                        SettingItem::new(
                            "Status bar",
                            SettingField::switch(
                                |cx| settings::get(cx).status_bar,
                                |on, cx| settings::update(cx, |p| p.status_bar = on),
                            ),
                        )
                        .description("Server, the time of its last answer, and the news reader."),
                    )
                    .item(SettingItem::render({
                        let shell = self.shell.clone();
                        move |_, _, _| {
                            let shell = shell.clone();
                            Button::new("reset-layout")
                                .label("Put the panels back")
                                .small()
                                .on_click(move |_, window, cx| {
                                    shell.update(cx, |s, cx| s.default_layout(window, cx)).ok();
                                })
                        }
                    })),
            );

        let planner = SettingPage::new("Planner").group(
            SettingGroup::new()
                .title("Starting values")
                .description("Filled in on the Plan and Instrument screens when the app opens.")
                .item(SettingItem::new(
                    "Amount (₹)",
                    SettingField::number_input(
                        money(1000.),
                        |cx| settings::get(cx).amount,
                        |v, cx| settings::update(cx, |p| p.amount = v),
                    ),
                ))
                .item(SettingItem::new(
                    "Largest loss you accept (₹)",
                    SettingField::number_input(
                        money(100.),
                        |cx| settings::get(cx).max_loss,
                        |v, cx| settings::update(cx, |p| p.max_loss = v),
                    ),
                ))
                .item(
                    SettingItem::new(
                        "Profit you want (₹)",
                        SettingField::number_input(
                            money(100.),
                            |cx| settings::get(cx).goal,
                            |v, cx| settings::update(cx, |p| p.goal = v),
                        ),
                    )
                    .description("0 for none. With a goal, the Plan picks the choice most likely to reach it, and Instrument shows your odds."),
                )
                .item(SettingItem::new(
                    "For how long",
                    SettingField::dropdown(
                        periods,
                        |cx| settings::get(cx).days.to_string().into(),
                        |v, cx| {
                            if let Ok(d) = v.parse() {
                                settings::update(cx, |p| p.days = d)
                            }
                        },
                    ),
                )),
        );

        let mut working = SettingGroup::new()
            .title("When each part last worked")
            .description(format!(
                "Connected to {}. Checked every 30 seconds. On a Mac, `make app` in the project folder starts this app.",
                api::base()
            ));
        match &self.health {
            None => {
                working = working.item(SettingItem::render(|_, _, _| {
                    div().child("Asking the server…")
                }))
            }
            Some(Err(e)) => {
                let e = e.clone();
                working = working.item(SettingItem::render(move |_, _, _| {
                    div().child(SharedString::from(format!("The server didn't answer: {e}")))
                }))
            }
            Some(Ok(h)) => {
                for row in h.sources.clone() {
                    let when = api::ago(&h.checked_at, row.last_ok.as_deref());
                    working = working.item(SettingItem::render(move |_, _, _| {
                        v_flex()
                            .py_1()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(row.name.clone()),
                                    )
                                    .child(div().child(SharedString::from(format!("· {when}")))),
                            )
                            .child(div().text_sm().child(row.detail.clone()))
                    }));
                }
            }
        }
        let status = SettingPage::new("Is it working?").group(working);
        let levels: Vec<(SharedString, SharedString)> = crate::trades::Level::ALL
            .iter()
            .map(|l| (l.label().into(), l.label().into()))
            .collect();
        let trading = SettingPage::new("Trading").group(
            SettingGroup::new()
                .title("Your level and your money")
                .description("My trades sizes trades and sets the day's limit from these.")
                .item(
                    SettingItem::new(
                        "Level",
                        SettingField::dropdown(
                            levels,
                            |cx| settings::get(cx).level.label().into(),
                            |v, cx| {
                                let l = crate::trades::Level::ALL
                                    .into_iter()
                                    .find(|l| l.label() == v.as_ref())
                                    .unwrap_or_default();
                                settings::update(cx, |p| p.level = l);
                            },
                        ),
                    )
                    .description(SharedString::from(format!(
                        "Safe: {} Medium: {} Aggressive: {}",
                        crate::trades::Level::Safe.explain(),
                        crate::trades::Level::Medium.explain(),
                        crate::trades::Level::Aggressive.explain()
                    ))),
                )
                .item(SettingItem::new(
                    "Your trading money (₹)",
                    SettingField::number_input(
                        money(1000.),
                        |cx| settings::get(cx).money,
                        |v, cx| settings::update(cx, |p| p.money = v),
                    ),
                )),
        );
        let mut pages = vec![look, trading, planner, status];
        if !cfg!(target_family = "wasm") {
            pages.push(
                SettingPage::new("Server").group(
                    SettingGroup::new().title("Where the data comes from").item(
                        SettingItem::new(
                            "Server address",
                            SettingField::input(
                                |cx| settings::get(cx).server.clone().into(),
                                |v, cx| {
                                    api::set_server(&v);
                                    settings::update(cx, |p| p.server = v.to_string());
                                },
                            ),
                        )
                        .description(
                            "Empty means the production server. GM_API_URL, when set, wins.",
                        ),
                    ),
                ),
            );
        }
        v_flex()
            .size_full()
            .min_h(crate::tokens::SETTINGS_MIN_H)
            .child(Settings::new("settings").pages(pages))
    }
}

#[cfg(test)]
mod route_tests {
    use super::*;

    #[test]
    fn every_screen_has_an_address_that_reads_back() {
        for screen in Screen::ALL {
            assert_eq!(parse_route(&route(screen, None)), Some((screen, None)));
        }
        let r = route(Screen::Instrument, Some("^NSEI"));
        assert_eq!(r, "#/instrument/^NSEI");
        // As a browser hands it back, encoded.
        assert_eq!(
            parse_route("#/instrument/%5ENSEI"),
            Some((Screen::Instrument, Some("^NSEI".into())))
        );
        assert_eq!(parse_route(&r), parse_route("#/instrument/%5ENSEI"));
        // A symbol only means something on the Instrument screen; junk names no screen.
        assert_eq!(parse_route("#/plan/x"), Some((Screen::Plan, None)));
        assert_eq!(parse_route("#/nowhere"), None);
        assert_eq!(parse_route(""), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Bounds, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

    /// Every screen opens from the sidebar and draws, even with no server to answer.
    /// Opening an instrument from a screen, and Back to it; the news desk beside the middle
    /// doesn't change what the sidebar marks.
    #[gpui_kit::test]
    async fn back_returns_to_the_screen_an_instrument_was_opened_from(cx: &mut TestAppContext) {
        settings::forget();
        cx.update(|cx| {
            gpui_kit::init(cx);
            settings::init(cx);
        });
        let (window, shell) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1360.), px(900.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Shell::new(window, cx))
            })
            .expect("window")
        });
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |s, cx| {
                s.open(Screen::Explore, window, cx);
                s.open(Screen::Headlines, window, cx);
                assert_eq!(
                    s.current,
                    Screen::Explore,
                    "the live headlines are a side dock"
                );
                s.show_instrument("TCS.NS".into(), window, cx);
                assert_eq!(s.current, Screen::Instrument);
                assert_eq!(s.previous, Screen::Explore);
            });
            window.render_frame(cx);
            window.click("back", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(shell.read(cx).current, Screen::Explore));
        settings::forget();
    }

    /// Seven screens opened from the sidebar leave four tabs, so no label is ever clipped (#249).
    #[gpui_kit::test]
    async fn the_middle_keeps_at_most_four_tabs_the_newest(cx: &mut TestAppContext) {
        settings::forget();
        cx.update(|cx| {
            gpui_kit::init(cx);
            settings::init(cx);
        });
        let (window, shell) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1360.), px(900.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Shell::new(window, cx))
            })
            .expect("window")
        });
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |s, cx| {
                for screen in [
                    Screen::News,
                    Screen::Explore,
                    Screen::Plan,
                    Screen::DayTrading,
                    Screen::Experimental,
                    Screen::Settings,
                ] {
                    s.open(screen, window, cx);
                }
                let middle: Vec<Screen> = Screen::ALL
                    .into_iter()
                    .filter(|sc| {
                        let id = PanelId::from(s.panel(*sc).entity_id());
                        s.area
                            .read(cx)
                            .layout(DockPlacement::Center)
                            .is_some_and(|t| t.contains_panel(id))
                    })
                    .collect();
                assert_eq!(
                    middle,
                    [
                        Screen::Plan,
                        Screen::DayTrading,
                        Screen::Experimental,
                        Screen::Settings
                    ],
                    "the four opened last"
                );
                assert_eq!(s.current, Screen::Settings);
                // A closed screen comes back from the sidebar.
                s.open(Screen::Today, window, cx);
                assert_eq!(s.current, Screen::Today);
                // The sidebar's News is a screen in the middle, beside the right dock's
                // headlines, so the click always shows something (0.23).
                s.open(Screen::News, window, cx);
                assert_eq!(s.current, Screen::News);
                let a = s.area.read(cx);
                let id = |sc: Screen| PanelId::from(s.panel(sc).entity_id());
                assert!(
                    a.layout(DockPlacement::Center)
                        .is_some_and(|t| t.contains_panel(id(Screen::News)))
                );
                assert!(
                    a.layout(DockPlacement::Right)
                        .is_some_and(|t| t.contains_panel(id(Screen::Headlines)))
                );
            });
            window.render_frame(cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    async fn every_screen_opens_and_draws(cx: &mut TestAppContext) {
        settings::forget();
        cx.update(|cx| {
            gpui_kit::init(cx);
            settings::init(cx);
        });
        let (window, shell) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1360.), px(900.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Shell::new(window, cx))
            })
            .expect("window")
        });
        for screen in Screen::ALL {
            cx.update_window(window, |_, window, cx| {
                shell.update(cx, |s, cx| s.open(screen, window, cx));
                window.render_frame(cx);
                assert!(
                    window.find(screen.name()).visible(),
                    "{screen:?} is not on screen"
                );
            })
            .unwrap();
        }
        settings::forget();
    }

    #[gpui_kit::test]
    async fn the_news_dock_toggles_and_the_choices_survive_a_restart(cx: &mut TestAppContext) {
        settings::forget();
        cx.update(|cx| {
            gpui_kit::init(cx);
            settings::init(cx);
        });
        let (window, shell) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1360.), px(900.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Shell::new(window, cx))
            })
            .expect("window")
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // 0.30: the news desk starts closed, so the screens have the width.
            assert!(
                !shell.read(cx).is_news_dock_open(cx),
                "news desk starts closed"
            );
            window.click("toggle-news", cx);
            assert!(shell.read(cx).is_news_dock_open(cx), "the button opens it");
            window.click("toggle-news", cx);
            assert!(
                !shell.read(cx).is_news_dock_open(cx),
                "and folds it away again"
            );
            window.click("theme", cx);
            // The sidebar opens a closed screen in the middle.
            shell.update(cx, |s, cx| s.open(Screen::Settings, window, cx));
            assert_eq!(shell.read(cx).current, Screen::Settings);
        })
        .unwrap();

        // A fresh start reads back what was chosen: theme, and the folded news dock.
        let saved: settings::Prefs = cx.update(|cx| {
            settings::init(cx);
            settings::get(cx).clone()
        });
        assert_eq!(saved.theme, ThemePref::Light);
        let right = saved
            .layout
            .expect("layout saved")
            .right_dock
            .expect("right dock");
        assert!(!right.open());
        settings::forget();
    }
}
