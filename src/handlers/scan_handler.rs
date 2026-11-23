#![forbid(unsafe_code)]

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use serde_json::{json, Value};
use sqlx::{FromRow, MySqlPool};
use std::sync::Arc;

use crate::{
    core::{geofence, policy, storage},
    middleware::{auth, client_ip::ClientIp},
    models::payloads::ScanWajahPayload,
    services::{media_service, whatsapp_service::LateNotification},
    state::AppState,
};

#[derive(Debug, FromRow)]
struct ScanSessionRow {
    id: u64,
    guru_id: u64,
    kelas_id: u64,
    is_active: i8,
    tipe: Option<String>,
    jam_pelajaran_id: Option<u64>,
    nama_kelas: String,
}

const ATTENDED_TODAY_QUERY: &str = r#"
    SELECT COUNT(*)
    FROM presensi p
    JOIN sesi_presensi s ON s.id = p.sesi_presensi_id
    WHERE p.siswa_id = ?
      AND s.tanggal = ?
      AND s.tipe = 'kelas'
      AND LOWER(p.status) = 'hadir'
"#;

const ATTENDED_SESSION_QUERY: &str = r#"
    SELECT COUNT(*)
    FROM presensi
    WHERE siswa_id = ?
      AND sesi_presensi_id = ?
      AND LOWER(status) = 'hadir'
"#;

enum PersistError {
    AlreadyAttended,
    Database(sqlx::Error),
}

pub async fn scan_wajah(
    State(state): State<Arc<AppState>>,
    ClientIp(client_ip): ClientIp,
    headers: HeaderMap,
    Json(payload): Json<ScanWajahPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth::extract_user_id(&headers, &state.config.jwt_secret)?;

    let user = state
        .fetch_user_by_id(user_id)
        .await
        .map_err(|_| db_err())?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({"success": false, "message": "User not found"})),
            )
        })?;

    // 1. Password onboarding lock (parity with Web SiswaController.php)
    if !user.has_changed_password() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "success": false,
                "needs_password": true,
                "message": "Presensi ditolak: Anda wajib mengamankan akun dengan membuat password baru terlebih dahulu."
            })),
        ));
    }

    // 2. Device binding trust anchor
    if let Some(device) = payload
        .device_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let existing = user
            .device_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match existing {
            None => {
                sqlx::query("UPDATE users SET device_id = ?, updated_at = NOW() WHERE id = ?")
                    .bind(device)
                    .bind(user_id)
                    .execute(&state.pool)
                    .await
                    .map_err(|_| db_err())?;
            }
            Some(bound) if bound != device => {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({
                        "success": false,
                        "device_mismatch": true,
                        "message": "Presensi ditolak: akun ini terikat pada perangkat lain. Hubungi Admin/Guru Piket untuk reset perangkat."
                    })),
                ));
            }
            Some(_) => {}
        }
    }

    // 3. Biometric enrollment check (supports both face_descriptor AND face_descriptors)
    let Some(primary_descriptor) = user.primary_descriptor_json() else {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "success": false,
                "needs_face": true,
                "message": "Anda belum mendaftarkan wajah. Silakan rekam foto biometrik wajah terlebih dahulu."
            })),
        ));
    };

    // 4. School settings & network check
    let settings = state
        .settings_cache
        .get_or_load(&state.pool)
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"success": false, "message": "Gagal membaca pengaturan lokasi sekolah."})),
            )
        })?
        .ok_or_else(|| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"success": false, "message": "Pengaturan lokasi sekolah belum tersedia."})),
            )
        })?;

    if !settings.network_dto(&client_ip).is_allowed {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "success": false,
                "message": "Presensi ditolak: perangkat harus terhubung ke jaringan WiFi resmi SMKN 1 Beringin."
            })),
        ));
    }

    let now_wib = chrono::Utc::now().with_timezone(&policy::wib_offset());
    let school_wifi_verified = settings.is_school_wifi_verified(&client_ip);

    // 5. Geofencing validation (parity with Web: anti-mock, school WiFi fallback, 150m/80m accuracy, 5m polygon tolerance)
    let mut final_lat = payload.latitude;
    let mut final_lng = payload.longitude;
    let mut distance = 0.0_f64;

    if settings.geofencing_active() {
        let mocked = payload.is_mock.unwrap_or(false) || payload.is_mocked.unwrap_or(false);
        if mocked {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({
                    "success": false,
                    "message": "Presensi DITOLAK: Terdeteksi aplikasi Fake GPS / Mock Location aktif pada perangkat Anda."
                })),
            ));
        }

        let has_coords = payload.latitude.is_some() && payload.longitude.is_some();
        if !has_coords {
            if school_wifi_verified {
                final_lat = Some(settings.latitude);
                final_lng = Some(settings.longitude);
                distance = 0.0;
            } else {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({
                        "success": false,
                        "message": "Koordinat GPS perangkat Anda diperlukan untuk memverifikasi kehadiran (atau sambungkan ke WiFi resmi sekolah)."
                    })),
                ));
            }
        } else {
            let lat = payload.latitude.unwrap_or(0.0);
            let lng = payload.longitude.unwrap_or(0.0);

            if !school_wifi_verified {
                let Some(gps_ts) = payload.gps_timestamp else {
                    return Err((
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(json!({
                            "success": false,
                            "message": "Presensi ditolak: Data waktu GPS tidak tersedia. Silakan refresh lokasi pada aplikasi."
                        })),
                    ));
                };
                if !policy::gps_fresh(now_wib.timestamp_millis(), gps_ts) {
                    return Err((
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(json!({
                            "success": false,
                            "message": "Presensi ditolak: Data koordinat GPS Anda kedaluwarsa atau tidak valid. Silakan refresh lokasi pada aplikasi."
                        })),
                    ));
                }
            } else if let Some(gps_ts) = payload.gps_timestamp {
                if !policy::gps_fresh(now_wib.timestamp_millis(), gps_ts) {
                    return Err((
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(json!({
                            "success": false,
                            "message": "Presensi ditolak: Data koordinat GPS Anda kedaluwarsa atau tidak valid. Silakan refresh lokasi pada aplikasi."
                        })),
                    ));
                }
            }

            if !geofence::indonesia_coordinates_in_range(lat, lng) {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({
                        "success": false,
                        "message": "Presensi ditolak: Titik koordinat GPS tidak valid."
                    })),
                ));
            }

            let max_acc = if school_wifi_verified { 150.0 } else { 80.0 };
            if !policy::gps_accuracy_ok(payload.accuracy, max_acc) {
                let msg = match payload.accuracy {
                    None => "Presensi ditolak: Akurasi sinyal GPS tidak terdeteksi. Aktifkan GPS presisi tinggi lalu coba lagi.".to_string(),
                    Some(acc) => format!(
                        "Presensi ditolak: Akurasi sinyal GPS Anda (±{:.0} meter) belum stabil (batas toleransi {:.0} meter). Bergeser ke area terbuka lalu coba lagi.",
                        acc, max_acc
                    ),
                };
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"success": false, "message": msg})),
                ));
            }

            distance = geofence::haversine(lat, lng, settings.latitude, settings.longitude);
            let mut is_allowed = geofence::allowed(true, false, distance, settings.radius_meters);
            if settings.geofence_mode_str().eq_ignore_ascii_case("polygon") {
                let pts = settings.polygon_points();
                if pts.len() >= 3 {
                    is_allowed = geofence::in_polygon(lat, lng, &pts)
                        || geofence::distance_to_polygon_edge(lat, lng, &pts)
                            <= geofence::POLYGON_EDGE_TOLERANCE_METERS;
                }
            }
            if !is_allowed {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({
                        "success": false,
                        "message": format!(
                            "Anda berada di luar area presensi sekolah (Jarak: {:.0}m, batas radius: {:.0}m).",
                            distance, settings.radius_meters
                        ),
                        "distance": distance
                    })),
                ));
            }
        }
    }

    // 6. Active session lookup
    let Some(user_kelas_id) = user.kelas_id else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({
                "success": false,
                "message": "Tidak ada sesi presensi aktif untuk kelas Anda hari ini."
            })),
        ));
    };

    let today = now_wib.format("%Y-%m-%d").to_string();
    let session_id = match payload.sesi_id.filter(|&id| id > 0) {
        Some(sid) => sid,
        None => sqlx::query_scalar::<_, u64>(
            "SELECT id FROM sesi_presensi WHERE kelas_id = ? AND tipe = 'kelas' AND is_active = 1 AND tanggal = ? ORDER BY id DESC LIMIT 1",
        )
        .bind(user_kelas_id)
        .bind(&today)
        .fetch_optional(&state.pool)
        .await
        .map_err(|_| db_err())?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({
                    "success": false,
                    "message": "Tidak ada sesi presensi aktif untuk kelas Anda hari ini."
                })),
            )
        })?,
    };

    let session = sqlx::query_as::<_, ScanSessionRow>(
        r#"
        SELECT s.id, s.guru_id, s.kelas_id,
               CAST(s.is_active AS SIGNED) AS is_active,
               s.tipe, s.jam_pelajaran_id, k.nama_kelas
        FROM sesi_presensi s
        JOIN kelas k ON s.kelas_id = k.id
        WHERE s.id = ? AND s.tanggal = ?
        LIMIT 1
        "#,
    )
    .bind(session_id)
    .bind(&today)
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| db_err())?
    .ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({"success": false, "message": "Sesi presensi tidak ditemukan."})),
        )
    })?;

    if session.is_active != 1 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(
                json!({"success": false, "message": "Sesi presensi ini telah ditutup oleh guru."}),
            ),
        ));
    }
    if session.kelas_id != user_kelas_id {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"success": false, "message": "Sesi presensi ini bukan untuk kelas Anda."})),
        ));
    }

    let session_type = session
        .tipe
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("kelas");

    // Pre-check duplicate attendance before expensive biometric call
    let attended_today: i64 = sqlx::query_scalar(ATTENDED_TODAY_QUERY)
        .bind(user_id)
        .bind(&today)
        .fetch_one(&state.pool)
        .await
        .map_err(|_| db_err())?;
    let attended_session: i64 = sqlx::query_scalar(ATTENDED_SESSION_QUERY)
        .bind(user_id)
        .bind(session.id)
        .fetch_one(&state.pool)
        .await
        .map_err(|_| db_err())?;
    if !policy::attendance_allowed(session_type, attended_today > 0, attended_session > 0) {
        return Err(already_attended_err(session_type));
    }

    // 7. Decode image & compare biometrics via FastAPI
    let encoded = payload
        .face_image
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            payload
                .image
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                Json(
                    json!({"success": false, "message": "Foto biometrik wajah wajib disertakan."}),
                ),
            )
        })?;

    let (img_bytes, img_kind) = media_service::decode_scan_image(encoded).map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"success": false, "message": format!("Foto presensi tidak valid: {e}")})),
        )
    })?;

    let compare = state
        .face_service
        .compare(
            &primary_descriptor,
            user.face_descriptors.as_deref(),
            encoded,
        )
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "success": false,
                    "message": format!("Gagal memproses verifikasi biometrik wajah: {e}")
                })),
            )
        })?;

    if !compare.success || compare.match_result != Some(true) {
        let msg = compare
            .reason
            .or(compare.error)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                "Wajah tidak cocok dengan data biometrik terdaftar. Pastikan wajah terlihat jelas dan pencahayaan cukup.".to_string()
            });
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "success": false,
                "message": msg,
                "distance": compare.distance,
                "confidence": compare.confidence
            })),
        ));
    }

    // 8. Calculate late status (100% parity with Laravel AttendanceService::calculateLate)
    let lesson_start: Option<String> =
        if session_type.eq_ignore_ascii_case("mapel") && session.jam_pelajaran_id.is_some() {
            sqlx::query_scalar::<_, String>(
                "SELECT TIME_FORMAT(jam_mulai, '%H:%i:%s') FROM jam_pelajarans WHERE id = ?",
            )
            .bind(session.jam_pelajaran_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten()
        } else {
            None
        };

    let check_in = policy::check_in_wib(now_wib, settings.school_start(), lesson_start.as_deref());
    let mut detail = if check_in.status == "LATE" {
        format!("Terlambat ({} menit)", check_in.late_minutes)
    } else {
        "Tepat Waktu".to_string()
    };
    if distance > 0.0 {
        detail = format!("{detail} • Jarak: {:.0}m", distance);
    }

    // 9. Persist scan photo as WebP under NFS
    let rel_dir = format!("face_scans/{today}");
    let filename = format!("{user_id}_{}_{}.webp", session.id, now_wib.timestamp());
    let relative_photo = format!("{rel_dir}/{filename}");

    media_service::persist_scan_photo_webp(
        &state.config.nfs_root,
        &rel_dir,
        &filename,
        &img_bytes,
        img_kind,
    )
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(
                json!({"success": false, "message": format!("Gagal menyimpan foto presensi: {e}")}),
            ),
        )
    })?;

    // 10. Transactional UPSERT (fixes MySQL 1062 when Laravel pre-inserted 'alpa' rows!)
    let (presensi_id, prev_status) = match upsert_attendance_tx(
        &state.pool,
        user_id,
        session.id,
        &today,
        &check_in.status,
        check_in.late_minutes,
        final_lat,
        final_lng,
        (distance * 100.0).round() / 100.0,
        &relative_photo,
        &detail,
    )
    .await
    {
        Ok(res) => res,
        Err(PersistError::AlreadyAttended) => {
            storage::remove_relative_under_root(&state.config.nfs_root, &relative_photo);
            return Err(already_attended_err(session_type));
        }
        Err(PersistError::Database(err)) => {
            tracing::error!("Gagal menyimpan presensi ke MySQL: {err}");
            storage::remove_relative_under_root(&state.config.nfs_root, &relative_photo);
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"success": false, "message": "Gagal menyimpan presensi. Coba lagi."})),
            ));
        }
    };

    // 11. Audit log & Redis cache invalidation (best-effort)
    let log_msg = format!(
        "Siswa scan wajah mobile [{}, late: {}m, distance: {:.2}m]",
        check_in.status, check_in.late_minutes, distance
    );
    let _ = sqlx::query(
        r#"
        INSERT INTO log_presensi (presensi_id, guru_id, status_sebelumnya, status_baru, keterangan, created_at, updated_at)
        VALUES (?, ?, ?, 'hadir', ?, NOW(), NOW())
        "#,
    )
    .bind(presensi_id)
    .bind(session.guru_id)
    .bind(&prev_status)
    .bind(&log_msg)
    .execute(&state.pool)
    .await;

    let redis_clone = state.redis_service.clone();
    let today_clone = today.clone();
    tokio::spawn(async move {
        redis_clone.invalidate_hadir_count(&today_clone).await;
    });

    // 12. Async WhatsApp notification if LATE and active
    if settings.wa_notification_active() && check_in.status == "LATE" && check_in.late_minutes > 0 {
        if let Some(phone) = user
            .no_hp_ortu
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            state.wa_service.enqueue(LateNotification {
                phone: phone.to_string(),
                parent_name: user.nama_ortu.clone().unwrap_or_default(),
                student_name: user.name.clone(),
                class_name: session.nama_kelas.clone(),
                scan_time: check_in.scan_time.clone(),
                late_minutes: check_in.late_minutes,
            });
        }
    }

    Ok(Json(json!({
        "success": true,
        "message": check_in.message,
        "status": "hadir",
        "check_in_status": check_in.status,
        "late_minutes": check_in.late_minutes,
        "waktu_scan": check_in.scan_time,
        "distance": distance,
        "confidence": compare.confidence.unwrap_or_default()
    })))
}

#[allow(clippy::too_many_arguments)]
async fn upsert_attendance_tx(
    pool: &MySqlPool,
    user_id: u64,
    session_id: u64,
    today: &str,
    check_in_status: &str,
    late_minutes: u32,
    lat: Option<f64>,
    lng: Option<f64>,
    distance: f64,
    photo: &str,
    detail: &str,
) -> Result<(u64, String), PersistError> {
    let mut tx = pool.begin().await.map_err(PersistError::Database)?;

    // Serialize concurrent scans for the same student
    let _locked: u64 = sqlx::query_scalar("SELECT id FROM users WHERE id = ? FOR UPDATE")
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(PersistError::Database)?;

    let attended_today: i64 = sqlx::query_scalar(ATTENDED_TODAY_QUERY)
        .bind(user_id)
        .bind(today)
        .fetch_one(&mut *tx)
        .await
        .map_err(PersistError::Database)?;

    let attended_session: i64 = sqlx::query_scalar(ATTENDED_SESSION_QUERY)
        .bind(user_id)
        .bind(session_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(PersistError::Database)?;

    let session_type: String =
        sqlx::query_scalar("SELECT COALESCE(tipe, 'kelas') FROM sesi_presensi WHERE id = ?")
            .bind(session_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(PersistError::Database)?;

    if !policy::attendance_allowed(&session_type, attended_today > 0, attended_session > 0) {
        return Err(PersistError::AlreadyAttended);
    }

    let prev_status: String = sqlx::query_scalar::<_, String>(
        "SELECT status FROM presensi WHERE sesi_presensi_id = ? AND siswa_id = ? LIMIT 1",
    )
    .bind(session_id)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(PersistError::Database)?
    .unwrap_or_else(|| "alpa".to_string());

    // ON DUPLICATE KEY UPDATE guarantees compatibility when Laravel pre-created 'alpa' rows!
    let result = sqlx::query(
        r#"
        INSERT INTO presensi (
            sesi_presensi_id, siswa_id, status, check_in_status, late_minutes,
            check_in_lat, check_in_lng, check_in_distance, check_in_photo,
            waktu_scan, keterangan, created_at, updated_at
        )
        VALUES (?, ?, 'hadir', ?, ?, ?, ?, ?, ?, NOW(), ?, NOW(), NOW())
        ON DUPLICATE KEY UPDATE
            id = LAST_INSERT_ID(id),
            status = 'hadir',
            check_in_status = VALUES(check_in_status),
            late_minutes = VALUES(late_minutes),
            check_in_lat = VALUES(check_in_lat),
            check_in_lng = VALUES(check_in_lng),
            check_in_distance = VALUES(check_in_distance),
            check_in_photo = VALUES(check_in_photo),
            waktu_scan = VALUES(waktu_scan),
            keterangan = VALUES(keterangan),
            updated_at = NOW()
        "#,
    )
    .bind(session_id)
    .bind(user_id)
    .bind(check_in_status)
    .bind(late_minutes)
    .bind(lat)
    .bind(lng)
    .bind(distance)
    .bind(photo)
    .bind(detail)
    .execute(&mut *tx)
    .await
    .map_err(PersistError::Database)?;

    let presensi_id = result.last_insert_id();
    tx.commit().await.map_err(PersistError::Database)?;
    Ok((presensi_id, prev_status))
}

fn already_attended_err(session_type: &str) -> (StatusCode, Json<Value>) {
    let msg = if session_type.eq_ignore_ascii_case("kelas") {
        "Presensi pagi hari ini sudah tercatat. Presensi kelas hanya dapat dilakukan satu kali per hari."
    } else {
        "Presensi mata pelajaran pada sesi ini sudah tercatat."
    };
    (
        StatusCode::CONFLICT,
        Json(json!({
            "success": false,
            "already_attended": true,
            "message": msg
        })),
    )
}

fn db_err() -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"success": false, "message": "Terjadi kesalahan database."})),
    )
}
