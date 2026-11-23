#![forbid(unsafe_code)]

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::{middleware::auth, models::payloads::DeviceResetPayload, state::AppState};

/// Device locking is intentionally disabled per school policy so students who
/// do not bring their own phone can still log in and scan using Face ID.
/// This endpoint stays alive for backwards compatibility with older APK builds
/// without reading or modifying `users.device_id`.
pub async fn get_device(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth::extract_user_id(&headers, &state.config.jwt_secret)?;

    let exists = sqlx::query_scalar::<_, u64>("SELECT id FROM users WHERE id = ?")
        .bind(user_id)
        .fetch_optional(&state.pool)
        .await
        .map_err(|_| db_err())?;

    if exists.is_none() {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({"success": false, "message": "Akun tidak ditemukan."})),
        ));
    }

    Ok(Json(json!({
        "success": true,
        "bound": false,
        "locked": false,
        "device_id": Value::Null
    })))
}

pub async fn reset_device(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(_payload): Json<DeviceResetPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth::extract_user_id(&headers, &state.config.jwt_secret)?;

    let exists = sqlx::query_scalar::<_, u64>("SELECT id FROM users WHERE id = ?")
        .bind(user_id)
        .fetch_optional(&state.pool)
        .await
        .map_err(|_| db_err())?;

    if exists.is_none() {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({"success": false, "message": "Akun tidak ditemukan."})),
        ));
    }

    Ok(Json(json!({
        "success": true,
        "message": "Kunci perangkat tidak diaktifkan. Akun dapat digunakan di perangkat mana saja."
    })))
}

fn db_err() -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"success": false, "message": "Terjadi kesalahan database."})),
    )
}
