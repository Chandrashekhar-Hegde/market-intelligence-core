//! Market Intelligence: one GPUI app for desktop (`main.rs`) and the browser (`run`, WebAssembly).
//! Today's actions, one instrument in plain words, the whole exchange, the planner, the news desk.
//! Every word on screen comes from `gm_domain` and the API.
pub mod api;
mod chart;
mod compare;
mod day_trade;
pub mod daytrading;
mod decision;
pub mod experimental;
mod explore;
mod fmt;
mod futures;
mod guide;
mod holdings;
mod home;
mod instrument;
mod mix;
mod news;
mod numbers;
mod plan;
mod settings;
mod shell;
mod today;
mod tokens;
mod ui;

use gpui_kit::{
    AppContext as _, Bounds, FontWeight, ParentElement as _, Styled as _, Window, WindowBounds,
    WindowOptions, div, size,
};

use gm_domain::analysis::plain::Action;

/// A coloured label for an action.
pub fn action_chip(action: Action, cx: &gpui_kit::App) -> gpui_kit::Div {
    let (bg, fg) = tokens::action_colors(action, cx);
    let label = match action {
        Action::Buy => "Buy",
        Action::Sip => "SIP",
        Action::Keep => "Keep",
        Action::Sell => "Sell",
        Action::Trim => "Sell some",
        Action::IndexInstead => "Index fund",
        Action::Fd => "FD as good",
        Action::Watch => "Watch",
    };
    div()
        .px_2()
        .py_0p5()
        .rounded_md()
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .child(label)
}

/// Screenshot mode: once the chosen screen has its data, render it to a PNG and quit. GPUI draws
/// only when something changed, so a timer forces the redraw that the capture reads.
#[cfg(feature = "screenshot")]
pub fn ready(window: &mut Window, cx: &mut gpui_kit::App, screen: &str) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    static DONE: AtomicBool = AtomicBool::new(false);
    let wanted = std::env::var("GM_DESKTOP_SCREEN").unwrap_or_else(|_| "today".into());
    let Ok(path) = std::env::var("GM_DESKTOP_SCREENSHOT") else {
        return;
    };
    if wanted != screen || DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(400))
            .await;
        cx.update(|cx| handle.update(cx, |_, window, _| window.refresh()))
            .ok();
        cx.background_executor()
            .timer(Duration::from_millis(400))
            .await;
        cx.update(|cx| {
            handle
                .update(cx, |_, window, _| match window.render_to_image() {
                    Ok(img) => img
                        .save(&path)
                        .map_or_else(|e| eprintln!("save: {e}"), |_| eprintln!("saved {path}")),
                    Err(e) => eprintln!("render_to_image: {e}"),
                })
                .ok();
            cx.quit();
        });
    })
    .detach();
}

#[cfg(not(feature = "screenshot"))]
pub fn ready(_: &mut Window, _: &mut gpui_kit::App, _: &str) {}

/// Opens the main window (desktop and web share this).
fn open_main(cx: &mut gpui_kit::App) {
    let height = std::env::var("GM_DESKTOP_HEIGHT")
        .ok()
        .and_then(|h| h.parse().ok())
        .unwrap_or(tokens::WINDOW_H);
    let bounds = Bounds::centered(None, size(tokens::WINDOW_W, height.into()), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..gpui_kit::component::TitleBar::window_options()
    };
    settings::init(cx);
    gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| shell::Shell::new(window, cx))
    })
    .expect("failed to open window");
}

/// The desktop app: native window, HTTP over `ureq` on its own threads.
#[cfg(not(target_family = "wasm"))]
pub fn desktop_main() {
    api::init(std::sync::Arc::new(api::Ureq));
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            open_main(cx);
            // Come to the front: a window behind others gets no redraws on macOS.
            cx.activate(true);
        });
}

#[cfg(target_family = "wasm")]
thread_local! {
    static APPLICATION: std::cell::RefCell<Option<gpui_kit::ApplicationHandle>> =
        const { std::cell::RefCell::new(None) };
}

/// The browser console, without the icon loader's retry note: it returns an error on every
/// frame until an icon arrives, which printed about 120 "Wasm assets loading" errors a start
/// (#242). Real errors still show.
#[cfg(target_family = "wasm")]
struct QuietLogger;

#[cfg(target_family = "wasm")]
impl log::Log for QuietLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        let text = record.args().to_string();
        if !self.enabled(record.metadata()) || text.contains("Wasm assets loading") {
            return;
        }
        let line = wasm_bindgen::JsValue::from_str(&format!(
            "[{}] {}: {text}",
            record.level(),
            record.target()
        ));
        match record.level() {
            log::Level::Error => web_sys::console::error_1(&line),
            log::Level::Warn => web_sys::console::warn_1(&line),
            _ => web_sys::console::info_1(&line),
        }
    }

    fn flush(&self) {}
}

/// The web app: the same window painted on a canvas, HTTP over the browser's fetch (same
/// origin, so the sign-in cookie goes with it). Fonts are bundled: a browser has none to lend.
/// `base` is the full address the page was served from (e.g. "https://host/app"), for icons:
/// their loader needs an absolute URL.
#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn run(base: String) -> Result<(), wasm_bindgen::JsValue> {
    use gpui_kit::web::{CanvasFontFallback, WebBackendPreference, WebPlatform};
    use std::borrow::Cow;
    use std::rc::Rc;
    use std::sync::Arc;
    console_error_panic_hook::set_once();
    // Installed first, so GPUI's own console logger (set later, first one wins) stays out.
    log::set_logger(&QuietLogger).ok();
    log::set_max_level(log::LevelFilter::Info);
    gpui_kit::platform::web_init();
    let platform = Rc::new(WebPlatform::new_with_backend_and_font_fallback(
        false,
        WebBackendPreference::Auto,
        CanvasFontFallback::Emoji,
    ));
    api::init(Arc::new(platform.fetch_http_client()));
    let app = gpui_kit::Application::with_platform(platform)
        .with_assets(gpui_kit::assets::Assets::new(base));
    let handle = app.run_embedded(|cx| {
        gpui_kit::init(cx);
        cx.text_system()
            .add_fonts(vec![
                Cow::Borrowed(include_bytes!("../fonts/Inter-Regular.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../fonts/Inter-Bold.ttf").as_slice()),
                // GPUI's system UI font on the web is IBM Plex Sans; text measured before the
                // first frame needs it to exist.
                Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-Regular.ttf").as_slice()),
            ])
            .expect("fonts");
        gpui_kit::component::theme::Theme::update(cx, |t| {
            t.font_family = "Inter".into();
        });
        open_main(cx);
    });
    APPLICATION.with(|a| *a.borrow_mut() = Some(handle));
    Ok(())
}
