#![forbid(unsafe_code)]

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use serde_json::{json, Value};
use sqlx::Row;
use std::sync::Arc;

use crate::{middleware::auth, state::AppState};

pub async fn get_notifications(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth::extract_user_id(&headers, &state.config.jwt_secret)?;
    let mut items: Vec<Value> = Vec::new();

    // 1. Izin/Sakit records entered by Wali Kelas / Admin
    let izin_rows = sqlx::query(
        r#"
        SELECT i.id, i.jenis, i.status, i.keterangan,
               DATE_FORMAT(i.tanggal_mulai, '%d %b %Y') AS tgl_mulai,
               DATE_FORMAT(i.tanggal_selesai, '%d %b %Y') AS tgl_selesai,
               DATE_FORMAT(COALESCE(i.updated_at, i.created_at), '%d %b %Y %H:%i') AS waktu
        FROM izin_siswa i
        WHERE i.siswa_id = ?
        ORDER BY COALESCE(i.updated_at, i.created_at) DESC
        LIMIT 20
        "#,
    )
    .bind(user_id)
    .fetch_all(&state.pool)
    .await
    .map_err(|_| db_err())?;

    for row in izin_rows {
        let id: u64 = row.get("id");
        let jenis: String = row.get("jenis");
        let status: String = row.get("status");
        let start = row
            .try_get::<Option<String>, _>("tgl_mulai")
            .ok()
            .flatten()
            .unwrap_or_default();
        let end = row
            .try_get::<Option<String>, _>("tgl_selesai")
            .ok()
            .flatten()
            .unwrap_or_default();
        let when = row
            .try_get::<Option<String>, _>("waktu")
            .ok()
            .flatten()
            .unwrap_or_default();

        let (tone, verb, body_status) = match status.as_str() {
            "disetujui" => ("success", "Tercatat", "telah dicatat oleh wali kelas"),
            "ditolak" => ("danger", "Ditolak", "tidak disetujui"),
            _ => ("warning", "Diproses", "sedang diproses wali kelas"),
        };

        items.push(json!({
            "id": format!("izin-{id}"),
            "category": "izin",
            "tone": tone,
            "title": format!("Keterangan {} {}", capitalize(&jenis), verb),
            "body": format!("Keterangan {jenis} untuk {start} s/d {end} {body_status}."),
            "time": when
        }));
    }

    // 2. Late attendance alerts
    let late_rows = sqlx::query(
        r#"
        SELECT p.id, p.late_minutes,
               DATE_FORMAT(p.waktu_scan, '%d %b %Y') AS tanggal,
               TIME_FORMAT(p.waktu_scan, '%H:%i') AS jam
        FROM presensi p
        WHERE p.siswa_id = ? AND p.late_minutes > 0 AND p.status = 'hadir'
        ORDER BY p.id DESC
        LIMIT 20
        "#,
    )
    .bind(user_id)
    .fetch_all(&state.pool)
    .await
    .map_err(|_| db_err())?;

    for row in late_rows {
        let id: u64 = row.get("id");
        let late: u32 = row.try_get::<u32, _>("late_minutes").unwrap_or(0);
        let date = row
            .try_get::<Option<String>, _>("tanggal")
            .ok()
            .flatten()
            .unwrap_or_default();
        let clock = row
            .try_get::<Option<String>, _>("jam")
            .ok()
            .flatten()
            .unwrap_or_default();

        items.push(json!({
            "id": format!("late-{id}"),
            "category": "late",
            "tone": "warning",
            "title": "Terlambat Presensi",
            "body": format!("Anda tercatat terlambat {late} menit pada {date} pukul {clock} WIB."),
            "time": format!("{date} {clock}").trim().to_string()
        }));
    }

    Ok(Json(json!({
        "success": true,
        "notifications": items
    })))
}

fn capitalize(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

fn db_err() -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"success": false, "message": "Terjadi kesalahan database."})),
    )
}
