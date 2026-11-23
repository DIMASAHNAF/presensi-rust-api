#![forbid(unsafe_code)]

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use serde_json::{json, Value};
use sqlx::Row;
use std::sync::Arc;

use crate::{
    core::policy,
    middleware::{auth, client_ip::ClientIp},
    models::{
        payloads::{AttendanceInfoDto, SessionDetailDto},
        settings::{default_geofence_dto, NetworkDto},
    },
    state::AppState,
};

#[derive(serde::Serialize)]
pub struct SessionPayloadResponse {
    pub success: bool,
    pub has_sesi: bool,
    pub sudah_hadir: bool,
    pub sesi: Option<SessionDetailDto>,
    pub presensi_info: Option<AttendanceInfoDto>,
    pub geofencing: crate::models::settings::GeofenceDto,
    pub network: NetworkDto,
}

pub async fn get_sesi_aktif(
    State(state): State<Arc<AppState>>,
    ClientIp(client_ip): ClientIp,
    headers: HeaderMap,
) -> Result<Json<SessionPayloadResponse>, (StatusCode, Json<Value>)> {
    let user_id = auth::extract_user_id(&headers, &state.config.jwt_secret)?;

    let kelas_id: Option<u64> =
        sqlx::query_scalar::<_, Option<u64>>("SELECT kelas_id FROM users WHERE id = ?")
            .bind(user_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(|_| db_err())?
            .flatten();

    let settings_opt = state
        .settings_cache
        .get_or_load(&state.pool)
        .await
        .map_err(|_| db_err())?;

    let (geofencing, network) = match settings_opt {
        Some(s) => (s.geofence_dto(), s.network_dto(&client_ip)),
        None => (
            default_geofence_dto(),
            NetworkDto {
                active: false,
                is_allowed: true,
            },
        ),
    };

    let Some(kid) = kelas_id else {
        return Ok(Json(SessionPayloadResponse {
            success: true,
            has_sesi: false,
            sudah_hadir: false,
            sesi: None,
            presensi_info: None,
            geofencing,
            network,
        }));
    };

    let today = chrono::Utc::now()
        .with_timezone(&policy::wib_offset())
        .format("%Y-%m-%d")
        .to_string();

    let mut active_sesi: Option<SessionDetailDto> = None;
    let mut attendance_info: Option<AttendanceInfoDto> = None;

    if let Some(s) = sqlx::query(
        r#"
        SELECT s.id, s.kelas_id, s.jam_pelajaran,
               DATE_FORMAT(s.tanggal, '%Y-%m-%d') AS tanggal_str,
               COALESCE(s.tipe, 'kelas') AS tipe,
               k.nama_kelas AS kelas_nama,
               u.name AS guru_nama
        FROM sesi_presensi s
        JOIN kelas k ON s.kelas_id = k.id
        JOIN users u ON s.guru_id = u.id
        WHERE s.kelas_id = ? AND s.is_active = 1 AND s.tanggal = ? AND s.tipe = 'kelas'
        ORDER BY s.id DESC
        LIMIT 1
        "#,
    )
    .bind(kid)
    .bind(&today)
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| db_err())?
    {
        active_sesi = Some(SessionDetailDto {
            id: s.get("id"),
            kelas_id: s.get("kelas_id"),
            kelas_nama: s.get("kelas_nama"),
            jam_pelajaran: s
                .try_get::<Option<String>, _>("jam_pelajaran")
                .ok()
                .flatten()
                .unwrap_or_default(),
            guru_nama: s.get("guru_nama"),
            tanggal: s
                .try_get::<Option<String>, _>("tanggal_str")
                .ok()
                .flatten()
                .unwrap_or_else(|| today.clone()),
            tipe: s.get("tipe"),
        });

        if let Some(p) = sqlx::query(
            r#"
            SELECT p.status, p.check_in_status, p.late_minutes,
                   TIME_FORMAT(p.waktu_scan, '%H:%i:%s') AS waktu_scan
            FROM presensi p
            JOIN sesi_presensi sp ON sp.id = p.sesi_presensi_id
            WHERE sp.tanggal = ? AND sp.tipe = 'kelas' AND p.siswa_id = ? AND LOWER(p.status) = 'hadir'
            ORDER BY p.id DESC
            LIMIT 1
            "#,
        )
        .bind(&today)
        .bind(user_id)
        .fetch_optional(&state.pool)
        .await
        .map_err(|_| db_err())?
        {
            attendance_info = Some(AttendanceInfoDto {
                status: p.get("status"),
                check_in_status: p.try_get::<Option<String>, _>("check_in_status").ok().flatten(),
                late_minutes: p.try_get::<u32, _>("late_minutes").unwrap_or(0),
                waktu_scan: p.try_get::<Option<String>, _>("waktu_scan").ok().flatten(),
            });
        }
    }

    Ok(Json(SessionPayloadResponse {
        success: true,
        has_sesi: active_sesi.is_some(),
        sudah_hadir: attendance_info.is_some(),
        sesi: active_sesi,
        presensi_info: attendance_info,
        geofencing,
        network,
    }))
}

fn db_err() -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"success": false, "message": "Terjadi kesalahan database."})),
    )
}
