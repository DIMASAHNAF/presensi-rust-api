#![forbid(unsafe_code)]

pub mod config;
pub mod core;
pub mod db;
pub mod handlers;
pub mod middleware;
pub mod models;
pub mod services;
pub mod state;

use axum::{
    extract::DefaultBodyLimit,
    http::{header, StatusCode},
    middleware as axum_mw,
    routing::{get, post},
    Router,
};
use std::sync::Arc;

use crate::{
    handlers::{
        auth_handler::{login, register},
        dashboard_handler::get_dashboard_full,
        device_handler::{get_device, reset_device},
        enroll_handler::enroll_wajah,
        notification_handler::get_notifications,
        profile_handler::{
            get_app_config, get_kelas, get_me, get_riwayat, submit_izin_disabled, update_password,
            update_profile,
        },
        scan_handler::scan_wajah,
        session_handler::get_sesi_aktif,
        telemetry_handler::post_telemetry,
    },
    middleware::security::{cors_middleware, security_headers_middleware},
    state::AppState,
};

pub const MAX_BODY_BYTES: usize = 50 * 1024 * 1024;

pub fn build_router(state: Arc<AppState>) -> Router {
    let allowed_origins = Arc::new(state.config.allowed_origins.clone());

    let v1 = Router::new()
        .route("/app/config", get(get_app_config))
        .route("/kelas", get(get_kelas))
        .route("/telemetry", post(post_telemetry))
        .route("/auth/login", post(login))
        .route("/auth/register", post(register))
        .route("/siswa/me", get(get_me))
        .route("/siswa/dashboard-full", get(get_dashboard_full))
        .route("/siswa/sesi-aktif", get(get_sesi_aktif))
        .route("/siswa/scan-wajah", post(scan_wajah))
        .route("/siswa/enroll-wajah", post(enroll_wajah))
        .route("/siswa/profile", post(update_profile))
        .route("/siswa/update-password", post(update_password))
        .route("/siswa/riwayat", get(get_riwayat))
        .route("/siswa/izin", post(submit_izin_disabled))
        .route("/siswa/device", get(get_device))
        .route("/siswa/device/reset", post(reset_device))
        .route("/siswa/notifications", get(get_notifications))
        .layer(axum_mw::from_fn_with_state(
            allowed_origins,
            cors_middleware,
        ));

    Router::new()
        .route(
            "/health",
            get(|| async { "OK - Presensi Rust Service Active" }),
        )
        .nest("/api/v1", v1)
        .fallback(|| async {
            (
                StatusCode::NOT_FOUND,
                [(header::CONTENT_TYPE, "text/plain")],
                "404 page not found",
            )
        })
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(axum_mw::from_fn(security_headers_middleware))
        .with_state(state)
}
