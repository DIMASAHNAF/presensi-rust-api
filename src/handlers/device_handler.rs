#![forbid(unsafe_code)]

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::{
    middleware::auth, models::payloads::DeviceResetPayload, services::auth_service, state::AppState,
};

pub async fn get_device(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth::extract_user_id(&headers, &state.config.jwt_secret)?;

    let row = sqlx::query_scalar::<_, Option<String>>("SELECT device_id FROM users WHERE id = ?")
        .bind(user_id)
        .fetch_optional(&state.pool)
        .await
        .map_err(|_| db_err())?;

    let Some(device_opt) = row else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({"success": false, "message": "Akun tidak ditemukan."})),
        ));
    };

    let clean = device_opt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let bound = clean.is_some();
    let masked = clean.map(mask_device_id);

    Ok(Json(json!({
        "success": true,
        "bound": bound,
        "device_id": masked
    })))
}

pub async fn reset_device(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<DeviceResetPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth::extract_user_id(&headers, &state.config.jwt_secret)?;

    let password = payload.password.as_deref().map(str::trim).unwrap_or("");
    let device_id = payload.device_id.as_deref().map(str::trim).unwrap_or("");
    if password.is_empty() || device_id.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"success": false, "message": "Password dan device_id wajib diisi."})),
        ));
    }

    let user = state
        .fetch_user_by_id(user_id)
        .await
        .map_err(|_| db_err())?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({"success": false, "message": "Akun tidak ditemukan."})),
            )
        })?;

    // Security fix: never allow plaintext NISN bypass once password has been changed!
    if !auth_service::device_reset_password_allowed(
        &user.password,
        user.nisn.as_deref(),
        user.has_changed_password(),
        password,
    ) {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "success": false,
                "message": "Password tidak sesuai. Pelepasan perangkat dibatalkan."
            })),
        ));
    }

    if let Some(bound) = user
        .device_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if bound != device_id {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({
                    "success": false,
                    "message": "Pelepasan perangkat hanya bisa dilakukan dari perangkat yang saat ini terdaftar."
                })),
            ));
        }
    }

    sqlx::query("UPDATE users SET device_id = NULL, updated_at = NOW() WHERE id = ?")
        .bind(user_id)
        .execute(&state.pool)
        .await
        .map_err(|_| db_err())?;

    Ok(Json(json!({
        "success": true,
        "message": "Perangkat berhasil dilepas. Scan berikutnya akan mengikat perangkat baru."
    })))
}

fn mask_device_id(id: &str) -> String {
    let chars: Vec<char> = id.trim().chars().collect();
    if chars.len() <= 4 {
        return "****".to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("**** {tail}")
}

fn db_err() -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"success": false, "message": "Terjadi kesalahan database."})),
    )
}
