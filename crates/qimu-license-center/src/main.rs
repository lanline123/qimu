//! qimu-license-center — the standalone authorization & install
//! statistics center for Qimu (contract: qimu-stats/CONTRACT.md).
//!
//! General principle above all (contract, user ruling
//! 2026-12-03): authorization here is bookkeeping and statistics
//! only — never a usage gate. This binary records what clients
//! and servers report; it issues no instruction back to either,
//! and nothing anywhere else depends on it being up.

mod admin;
mod db;
mod geo;
mod ingest;
mod util;

use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post, put};
use axum::Router;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub struct Config {
    pub trust_proxy: bool,
    pub tz_offset_minutes: i64,
    pub geo_online: bool,
}

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<db::Db>,
    pub geo: Arc<RwLock<geo::GeoDb>>,
    pub rate: Arc<ingest::RateLimiter>,
    pub config: Config,
}

fn env_flag(name: &str) -> bool {
    matches!(
        std::env::var(name).as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes")
    )
}

#[tokio::main]
async fn main() {
    // Data directory: --data-dir <dir> wins, then the env var,
    // then ./qimu-license-center-data (contract §8.2).
    let mut args = std::env::args().skip(1);
    let mut data_dir: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => {
                if let Some(v) = args.next() {
                    data_dir = Some(PathBuf::from(v));
                }
            }
            "--help" | "-h" => {
                println!("qimu-license-center [--data-dir <dir>]");
                println!("env: QIMU_LC_DATA_DIR, QIMU_LC_BIND (default 127.0.0.1:3012),");
                println!("     QIMU_LC_TRUST_PROXY, QIMU_LC_TZ_OFFSET_MINUTES,");
                println!("     QIMU_LC_ADMIN_PASSWORD, QIMU_LC_GEO_ONLINE");
                return;
            }
            other => eprintln!("qimu-license-center: ignoring unknown argument {other}"),
        }
    }
    let data_dir = data_dir
        .or_else(|| std::env::var("QIMU_LC_DATA_DIR").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("./qimu-license-center-data"));
    if let Err(e) = std::fs::create_dir_all(data_dir.join("geo")) {
        eprintln!(
            "qimu-license-center: cannot create data dir {}: {e}",
            data_dir.display()
        );
        std::process::exit(1);
    }
    let bind = std::env::var("QIMU_LC_BIND").unwrap_or_else(|_| "127.0.0.1:3012".to_string());
    let config = Config {
        trust_proxy: env_flag("QIMU_LC_TRUST_PROXY"),
        tz_offset_minutes: std::env::var("QIMU_LC_TZ_OFFSET_MINUTES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        geo_online: env_flag("QIMU_LC_GEO_ONLINE"),
    };
    if config.geo_online {
        // Contract §7.1: an online attribution API is an opt-in
        // fallback only. No provider is wired in this build, so
        // resolution stays offline; say so in the log rather than
        // pretending otherwise.
        eprintln!("qimu-license-center: QIMU_LC_GEO_ONLINE=1 but no online provider is configured in this build; using offline libraries only.");
    }

    let db_path = data_dir.join("license-center.db");
    let database = match db::Db::open(&db_path) {
        Ok(db) => Arc::new(db),
        Err(e) => {
            eprintln!(
                "qimu-license-center: cannot open database {}: {e}",
                db_path.display()
            );
            std::process::exit(1);
        }
    };
    let state = AppState {
        db: database,
        geo: Arc::new(RwLock::new(geo::GeoDb::load(data_dir.join("geo")))),
        rate: Arc::new(ingest::RateLimiter::new()),
        config,
    };
    admin::init_admin(&state);
    // Startup housekeeping (contract §5.4): settle aggregates and
    // run the retention policy once, then daily in the background.
    state.db.with(|conn| {
        db::settle_daily_aggregates(conn, util::now_ms(), state.config.tz_offset_minutes);
        db::run_retention(conn, util::now_ms());
    });
    {
        let bg = state.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(24 * 3600));
            tick.tick().await; // consume the immediate first tick
            loop {
                tick.tick().await;
                bg.db.with(|conn| {
                    db::settle_daily_aggregates(conn, util::now_ms(), bg.config.tz_offset_minutes);
                    db::run_retention(conn, util::now_ms());
                });
            }
        });
    }

    let app = Router::new()
        .route("/", get(admin::index))
        // Statistics ingest (public; see contract §8.3 for the
        // per-endpoint authentication story).
        .route(
            "/api/qimu/hello",
            post(ingest::hello).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/qimu/report",
            post(ingest::report).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        // Admin API (cookie session required except login).
        .route("/api/admin/login", post(admin::login))
        .route("/api/admin/logout", post(admin::logout))
        .route("/api/admin/change-password", post(admin::change_password))
        .route("/api/admin/overview", get(admin::overview))
        .route(
            "/api/admin/licenses",
            get(admin::list_licenses).post(admin::create_license),
        )
        .route(
            "/api/admin/licenses/:id",
            put(admin::update_license).delete(admin::delete_license),
        )
        .route(
            "/api/admin/licenses/:id/regenerate-token",
            post(admin::regenerate_token),
        )
        .route(
            "/api/admin/licenses/:id/unbind",
            post(admin::unbind_license),
        )
        .route("/api/admin/servers", get(admin::list_servers))
        .route("/api/admin/servers/:instance_id", get(admin::server_detail))
        .route("/api/admin/clients/:install_id", get(admin::client_detail))
        .route("/api/admin/companies", get(admin::companies))
        .route("/api/admin/billing", get(admin::billing))
        .route("/api/admin/meta", get(admin::meta))
        .with_state(state);

    let listener = match tokio::net::TcpListener::bind(&bind).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("qimu-license-center: cannot bind {bind}: {e}");
            std::process::exit(1);
        }
    };
    println!(
        "qimu-license-center listening on {bind}, data dir {}",
        data_dir.display()
    );
    if let Err(e) = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await
    {
        eprintln!("qimu-license-center: serve error: {e}");
        std::process::exit(1);
    }
}
