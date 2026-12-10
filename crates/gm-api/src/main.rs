use std::{net::SocketAddr, path::PathBuf};

use clap::Parser;
use gm_api::{ApiConfig, build_app};
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

#[derive(Debug, Parser)]
struct Args {
    #[arg(long, env = "GM_HOST", default_value = "127.0.0.1")]
    host: String,
    #[arg(long, env = "GM_PORT", default_value_t = 8000)]
    port: u16,
    #[arg(long, env = "WEB_ASSETS_DIR")]
    web_assets: Option<PathBuf>,
    /// Shared private-beta token. Unset = open (local dev).
    #[arg(long, env = "GM_ACCESS_TOKEN", hide_env_values = true)]
    access_token: Option<String>,
    /// Comma-separated origins allowed cross-origin. None by default: the web app is served by
    /// this server (same origin) and the desktop app is not a browser.
    #[arg(long, env = "GM_CORS_ORIGINS", default_value = "none")]
    cors_origins: String,
    /// Directory for the news recorder's `news.jsonl` (a Railway volume). Unset = not recording.
    #[arg(long, env = "GM_DATA_DIR")]
    data_dir: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();
    let args = Args::parse();
    let app = build_app(ApiConfig {
        web_assets: args.web_assets,
        access_token: args.access_token,
        cors_origins: args
            .cors_origins
            .split(',')
            .map(str::trim)
            .filter(|o| !o.is_empty() && *o != "none")
            .map(String::from)
            .collect(),
        llm: gm_integrations::llm::LlmConfig::from_env(),
        data_dir: args.data_dir,
        warm_today: true,
        openfigi_url: Some(
            std::env::var("GM_OPENFIGI_URL")
                .unwrap_or_else(|_| gm_integrations::openfigi::BASE.to_string()),
        ),
        ..ApiConfig::default()
    })
    .await?;

    // Railway (and most PaaS) inject PORT; it wins over GM_PORT.
    let port = match std::env::var("PORT") {
        Ok(port) => port.parse()?,
        Err(_) => args.port,
    };
    let addr: SocketAddr = format!("{}:{}", args.host, port).parse()?;
    tracing::info!(%addr, "starting gm-api");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("gm_api=info,tower_http=info"));
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer())
        .init();
}
