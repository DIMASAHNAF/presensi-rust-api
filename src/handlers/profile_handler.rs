#![forbid(unsafe_code)]

use axum::{
    extract::{rejection::QueryRejection, FromRequest, Multipart, Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    Json,
};
use serde_json::{json, Value};
use sqlx::Row;
use std::sync::Arc;

use crate::{
    core::{policy, storage},
    middleware::auth,
    models::payloads::{RiwayatQuery, UpdatePasswordPayload, UpdateProfileJsonPayload},
    services::{auth_service, media_service},
    state::AppState,
};

pub async fn get_app_config(State(state): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({
        "success": true,
        "min_build": state.config.min_app_build,
        "latest_build": state.config.latest_app_build
    }))
}

#[derive(serde::Serialize)]
struct KelasRowDto {
    id: u64,
    nama_kelas: String,
    tingkat: Option<String>,
    jurusan: Option<String>,
}

#[derive(serde::Serialize)]
pub struct KelasResponse {
    kelas: Vec<KelasRowDto>,
    success: bool,
}

pub async fn get_kelas(
    State(state): State<Arc<AppState>>,
) -> Result<Json<KelasResponse>, (StatusCode, Json<Value>)> {
    let rows = sqlx::query(
        "SELECT id, nama_kelas, tingkat, jurusan FROM kelas ORDER BY tingkat ASC, nama_kelas ASC",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": "Gagal memuat data kelas."})),
        )
    })?;

    let kelas: Vec<KelasRowDto> = rows
        .into_iter()
        .map(|r| KelasRowDto {
            id: r.get::<u64, _>("id"),
            nama_kelas: r.get::<String, _>("nama_kelas"),
            tingkat: r.try_get::<Option<String>, _>("tingkat").ok().flatten(),
            jurusan: r.try_get::<Option<String>, _>("jurusan").ok().flatten(),
        })
        .collect();

    Ok(Json(KelasResponse {
        kelas,
        success: true,
    }))
}

#[derive(serde::Serialize)]
pub struct MeResponse {
    success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    user: crate::models::user::UserDto,
}

pub async fn get_me(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<MeResponse>, (StatusCode, Json<Value>)> {
    let user_id = auth::extract_user_id(&headers, &state.config.jwt_secret)?;
    build_me_response(&state, user_id, None).await
}

async fn build_me_response(
    state: &AppState,
    user_id: u64,
    message: Option<&str>,
) -> Result<Json<MeResponse>, (StatusCode, Json<Value>)> {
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

    if !user.role.trim().eq_ignore_ascii_case("siswa") {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"success": false, "message": "Endpoint ini khusus untuk akun siswa."})),
        ));
    }
    let kelas_nama = state.fetch_class_name(user.kelas_id).await;
    let dto = user.to_dto(kelas_nama);
    Ok(Json(MeResponse {
        success: true,
        message: message.map(str::to_string),
        user: dto,
    }))
}

#[derive(Default)]
struct ProfileUpdateInput {
    username: Option<String>,
    bio: Option<String>,
    website: Option<String>,
    nama_ortu: Option<String>,
    no_hp_ortu: Option<String>,
    remove_avatar: bool,
    remove_banner: bool,
    avatar_bytes: Option<Vec<u8>>,
    banner_bytes: Option<Vec<u8>>,
}

fn value_is_truthy(val: &Value) -> bool {
    match val {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64() == Some(1),
        Value::String(s) => matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"),
        _ => false,
    }
}

fn str_is_truthy(s: &str) -> bool {
    matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
}

/// Supports BOTH `multipart/form-data` (avatar + banner upload/removal from Flutter APK)
/// and `application/json` (backward compatibility). Mirrors Laravel `SiswaController::updateProfile`.
pub async fn update_profile(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    request: Request,
) -> Result<Json<MeResponse>, (StatusCode, Json<Value>)> {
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

    if !user.role.trim().eq_ignore_ascii_case("siswa") {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"success": false, "message": "Endpoint ini khusus untuk akun siswa."})),
        ));
    }

    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut input = ProfileUpdateInput::default();

    if content_type.starts_with("multipart/form-data") {
        let mut multipart = Multipart::from_request(request, &state)
            .await
            .map_err(|_| bad_req("Permintaan multipart tidak valid."))?;

        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|_| bad_req("Gagal membaca data formulir profil."))?
        {
            let name = field.name().unwrap_or("").to_string();
            match name.as_str() {
                "username" => {
                    input.username = Some(field.text().await.unwrap_or_default());
                }
                "bio" => {
                    input.bio = Some(field.text().await.unwrap_or_default());
                }
                "website" => {
                    input.website = Some(field.text().await.unwrap_or_default());
                }
                "nama_ortu" => {
                    input.nama_ortu = Some(field.text().await.unwrap_or_default());
                }
                "no_hp_ortu" => {
                    input.no_hp_ortu = Some(field.text().await.unwrap_or_default());
                }
                "remove_avatar" => {
                    let v = field.text().await.unwrap_or_default();
                    input.remove_avatar = str_is_truthy(&v);
                }
                "remove_banner" => {
                    let v = field.text().await.unwrap_or_default();
                    input.remove_banner = str_is_truthy(&v);
                }
                "avatar" => {
                    let bytes = field
                        .bytes()
                        .await
                        .map_err(|_| bad_req("Gagal membaca file avatar."))?;
                    if !bytes.is_empty() {
                        if bytes.len() > media_service::MAX_AVATAR_BYTES {
                            return Err((
                                StatusCode::UNPROCESSABLE_ENTITY,
                                Json(
                                    json!({"success": false, "message": "Ukuran foto profil maksimal 2MB."}),
                                ),
                            ));
                        }
                        input.avatar_bytes = Some(bytes.to_vec());
                    }
                }
                "banner" => {
                    let bytes = field
                        .bytes()
                        .await
                        .map_err(|_| bad_req("Gagal membaca file banner."))?;
                    if !bytes.is_empty() {
                        if bytes.len() > media_service::MAX_BANNER_BYTES {
                            return Err((
                                StatusCode::UNPROCESSABLE_ENTITY,
                                Json(
                                    json!({"success": false, "message": "Ukuran banner cover maksimal 4MB."}),
                                ),
                            ));
                        }
                        input.banner_bytes = Some(bytes.to_vec());
                    }
                }
                _ => {}
            }
        }
    } else {
        let Json(payload) = Json::<UpdateProfileJsonPayload>::from_request(request, &state)
            .await
            .map_err(|_| bad_req("Permintaan tidak valid."))?;
        input.username = payload.username;
        input.bio = payload.bio;
        input.website = payload.website;
        input.nama_ortu = payload.nama_ortu;
        input.no_hp_ortu = payload.no_hp_ortu;
        input.remove_avatar = payload
            .remove_avatar
            .as_ref()
            .map(value_is_truthy)
            .unwrap_or(false);
        input.remove_banner = payload
            .remove_banner
            .as_ref()
            .map(value_is_truthy)
            .unwrap_or(false);
    }

    // Validate fields (mirrors Laravel SiswaController::updateProfile)
    let next_username = match input.username {
        Some(raw) => {
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"success": false, "message": "Username wajib diisi."})),
                ));
            }
            if trimmed.chars().count() > 50 {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"success": false, "message": "Username maksimal 50 karakter."})),
                ));
            }
            if !trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
            {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"success": false, "message": "Username hanya boleh huruf, angka, titik, strip, dan underscore."})),
                ));
            }
            let dup: Option<u64> =
                sqlx::query_scalar("SELECT id FROM users WHERE (username = ? OR nisn = ?) AND id != ? LIMIT 1")
                    .bind(&trimmed)
                    .bind(&trimmed)
                    .bind(user_id)
                    .fetch_optional(&state.pool)
                    .await
                    .map_err(|_| db_err())?;
            if dup.is_some() {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(
                        json!({"success": false, "message": "Username ini sudah dipakai oleh akun lain."}),
                    ),
                ));
            }
            Some(trimmed)
        }
        None => user.username.clone(),
    };

    let next_bio = match input.bio {
        Some(raw) => {
            let t = raw.trim().to_string();
            if t.chars().count() > 180 {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"success": false, "message": "Bio maksimal 180 karakter."})),
                ));
            }
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        }
        None => user.bio.clone(),
    };

    let next_website = match input.website {
        Some(raw) => {
            let t = raw.trim().to_string();
            if t.chars().count() > 255 {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"success": false, "message": "Website maksimal 255 karakter."})),
                ));
            }
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        }
        None => user.website.clone(),
    };

    let next_nama_ortu = match input.nama_ortu {
        Some(raw) => {
            let t = raw.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t.chars().take(100).collect())
            }
        }
        None => user.nama_ortu.clone(),
    };

    let next_no_hp_ortu = match input.no_hp_ortu {
        Some(raw) => {
            let t = raw.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t.chars().take(30).collect())
            }
        }
        None => user.no_hp_ortu.clone(),
    };

    let account_folder =
        policy::storage_account_path(&user.enrollment_identity(), &user.enrollment_slug());

    let mut next_avatar = user.avatar.clone();
    let mut old_avatar_to_delete: Option<String> = None;
    let mut newly_written_files: Vec<String> = Vec::new();

    if let Some(ref bytes) = input.avatar_bytes {
        let saved = media_service::persist_profile_image(
            &state.config.nfs_root,
            &account_folder,
            "avatar",
            bytes,
            media_service::MAX_AVATAR_BYTES,
        )
        .await
        .map_err(|e| {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"success": false, "message": format!("Foto profil tidak valid: {e}")})),
            )
        })?;
        old_avatar_to_delete = user.avatar.clone();
        newly_written_files.push(saved.clone());
        next_avatar = Some(saved);
    } else if input.remove_avatar {
        old_avatar_to_delete = user.avatar.clone();
        next_avatar = None;
    }

    let mut next_banner = user.banner.clone();
    let mut old_banner_to_delete: Option<String> = None;

    if let Some(ref bytes) = input.banner_bytes {
        let saved = media_service::persist_profile_image(
            &state.config.nfs_root,
            &account_folder,
            "banner",
            bytes,
            media_service::MAX_BANNER_BYTES,
        )
        .await
        .map_err(|e| {
            for rel in &newly_written_files {
                storage::remove_relative_under_root(&state.config.nfs_root, rel);
            }
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(
                    json!({"success": false, "message": format!("Banner cover tidak valid: {e}")}),
                ),
            )
        })?;
        old_banner_to_delete = user.banner.clone();
        newly_written_files.push(saved.clone());
        next_banner = Some(saved);
    } else if input.remove_banner {
        old_banner_to_delete = user.banner.clone();
        next_banner = None;
    }

    if sqlx::query(
        r#"
        UPDATE users
        SET username = ?, bio = ?, website = ?, nama_ortu = ?, no_hp_ortu = ?,
            avatar = ?, banner = ?, updated_at = NOW()
        WHERE id = ?
        "#,
    )
    .bind(&next_username)
    .bind(&next_bio)
    .bind(&next_website)
    .bind(&next_nama_ortu)
    .bind(&next_no_hp_ortu)
    .bind(&next_avatar)
    .bind(&next_banner)
    .bind(user_id)
    .execute(&state.pool)
    .await
    .is_err()
    {
        for rel in &newly_written_files {
            storage::remove_relative_under_root(&state.config.nfs_root, rel);
        }
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": "Gagal menyimpan profil."})),
        ));
    }

    if let Some(old_av) = old_avatar_to_delete {
        storage::remove_relative_under_root(&state.config.nfs_root, &old_av);
    }
    if let Some(old_bn) = old_banner_to_delete {
        storage::remove_relative_under_root(&state.config.nfs_root, &old_bn);
    }

    build_me_response(&state, user_id, Some("Profil berhasil diperbarui!")).await
}

pub async fn update_password(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<UpdatePasswordPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth::extract_user_id(&headers, &state.config.jwt_secret)?;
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
    if !user.role.trim().eq_ignore_ascii_case("siswa") {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "success": false,
                "message": "Perubahan password guru/staf wajib melalui portal dashboard dengan konfirmasi password lama."
            })),
        ));
    }
    let password = payload.password.trim();
    if let Err(msg) = auth_service::validate_new_password(password) {
        return Err(bad_req(msg));
    }
    if let Some(ref conf) = payload.password_confirmation {
        if password != conf.trim() {
            return Err(bad_req("Konfirmasi password tidak cocok."));
        }
    }

    let hash = bcrypt::hash(password, 10).map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": "Gagal mengamankan password."})),
        )
    })?;

    sqlx::query(
        "UPDATE users SET password = ?, password_changed_at = NOW(), updated_at = NOW() WHERE id = ?",
    )
    .bind(&hash)
    .bind(user_id)
    .execute(&state.pool)
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": "Gagal menyimpan password."})),
        )
    })?;

    Ok(Json(json!({
        "success": true,
        "message": "Password berhasil disimpan! Akun Anda kini terlindungi."
    })))
}

pub async fn get_riwayat(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<RiwayatQuery>, QueryRejection>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth::extract_user_id(&headers, &state.config.jwt_secret)?;
    let Query(query) = query.map_err(|_| bad_req("Parameter riwayat tidak valid."))?;
    let limit = query.limit.unwrap_or(30).clamp(1, 100);

    let rows = sqlx::query(
        r#"
        SELECT p.id, p.status, p.check_in_status, p.late_minutes,
               DATE_FORMAT(sp.tanggal, '%d %b %Y') AS tgl,
               TIME_FORMAT(p.waktu_scan, '%H:%i') AS jam,
               COALESCE(mp.nama_mapel, sp.jam_pelajaran, 'Presensi Pembelajaran') AS mapel,
               COALESCE(u.name, 'Guru Pengampu') AS guru,
               CAST(p.check_in_distance AS DOUBLE) AS distance,
               p.keterangan,
               p.check_in_photo,
               CAST(p.check_in_lat AS DOUBLE) AS lat,
               CAST(p.check_in_lng AS DOUBLE) AS lng
        FROM presensi p
        JOIN sesi_presensi sp ON p.sesi_presensi_id = sp.id
        LEFT JOIN mata_pelajarans mp ON sp.mapel_id = mp.id
        LEFT JOIN users u ON sp.guru_id = u.id
        WHERE p.siswa_id = ?
        ORDER BY p.id DESC
        LIMIT ?
        "#,
    )
    .bind(user_id)
    .bind(limit)
    .fetch_all(&state.pool)
    .await
    .map_err(|_| db_err())?;

    let items: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            let status: String = row.get("status");
            let jam = if status.eq_ignore_ascii_case("hadir") {
                row.try_get::<Option<String>, _>("jam")
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "-".to_string())
            } else {
                "-".to_string()
            };
            json!({
                "id": row.get::<u64, _>("id"),
                "status": status,
                "check_in_status": row.try_get::<Option<String>, _>("check_in_status").ok().flatten().unwrap_or_else(|| "ONTIME".to_string()),
                "late_minutes": row.try_get::<u32, _>("late_minutes").unwrap_or(0),
                "tanggal": row.try_get::<Option<String>, _>("tgl").ok().flatten().unwrap_or_default(),
                "jam": jam,
                "mapel": row.get::<String, _>("mapel"),
                "guru": row.get::<String, _>("guru"),
                "distance": row.try_get::<Option<f64>, _>("distance").ok().flatten(),
                "keterangan": row.try_get::<Option<String>, _>("keterangan").ok().flatten().unwrap_or_else(|| "-".to_string()),
                "photo": row.try_get::<Option<String>, _>("check_in_photo").ok().flatten(),
                "latitude": row.try_get::<Option<f64>, _>("lat").ok().flatten(),
                "longitude": row.try_get::<Option<f64>, _>("lng").ok().flatten()
            })
        })
        .collect();

    Ok(Json(json!({
        "success": true,
        "riwayat": items
    })))
}

/// Student self-submission of izin/sakit is intentionally disabled per school SOP:
/// izin/sakit is strictly recorded by parents via homeroom teacher (wali kelas).
pub async fn submit_izin_disabled(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    if let Err(err) = auth::extract_user_id(&headers, &state.config.jwt_secret) {
        return err;
    }
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "success": false,
            "message": "Pengajuan izin atau sakit hanya dapat dilakukan oleh orang tua melalui wali kelas."
        })),
    )
}

fn bad_req(msg: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"success": false, "message": msg})),
    )
}

fn db_err() -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"success": false, "message": "Terjadi kesalahan database."})),
    )
}
