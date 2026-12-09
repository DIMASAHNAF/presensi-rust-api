#![forbid(unsafe_code)]

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::{
    middleware::{auth, client_ip::ClientIp},
    models::payloads::TelemetryPayload,
    state::AppState,
};

fn normalize_kind(raw: Option<&str>) -> &'static str {
    if raw
        .map(str::trim)
        .map(|s| s.eq_ignore_ascii_case("error"))
        .unwrap_or(false)
    {
        "error"
    } else {
        "event"
    }
}

fn truncate_chars(raw: Option<&str>, max: usize) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(max).collect())
}

pub async fn post_telemetry(
    State(state): State<Arc<AppState>>,
    ClientIp(client_ip): ClientIp,
    headers: HeaderMap,
    Json(payload): Json<TelemetryPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !state.telemetry_limiter.allow(&client_ip, "telemetry") {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"success": false, "message": "Terlalu banyak permintaan telemetri."})),
        ));
    }
    let kind = normalize_kind(payload.kind.as_deref());
    let category =
        truncate_chars(payload.category.as_deref(), 64).unwrap_or_else(|| "unknown".to_string());
    let message = truncate_chars(payload.message.as_deref(), 4000);
    let stack = truncate_chars(payload.stack.as_deref(), 8000);
    let platform = truncate_chars(payload.platform.as_deref(), 32);
    let app_version = truncate_chars(payload.app_version.as_deref(), 32);
    let user_id = auth::extract_user_id_optional(&headers, &state.config.jwt_secret);

    sqlx::query(
        r#"
        INSERT INTO app_events (
            user_id, kind, category, message, stack_trace,
            app_build, platform, app_version, created_at, updated_at
        )
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, NOW(), NOW())
        "#,
    )
    .bind(user_id)
    .bind(kind)
    .bind(&category)
    .bind(&message)
    .bind(&stack)
    .bind(payload.app_build)
    .bind(&platform)
    .bind(&app_version)
    .execute(&state.pool)
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": "Terjadi kesalahan database."})),
        )
    })?;

    Ok(Json(json!({"success": true})))
}
