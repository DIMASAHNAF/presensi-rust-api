#![forbid(unsafe_code)]

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::{
    core::{face_math, policy, storage},
    middleware::auth,
    models::payloads::EnrollWajahPayload,
    services::media_service,
    state::AppState,
};

const ENROLL_MIN_IMAGES: usize = 3;
const ENROLL_MAX_IMAGES: usize = 8;

pub async fn enroll_wajah(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<EnrollWajahPayload>,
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
            Json(json!({"success": false, "message": "Pendaftaran biometrik wajah khusus untuk akun siswa."})),
        ));
    }

    // Password onboarding lock (parity with Web SiswaController.php)
    if !user.has_changed_password() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "success": false,
                "needs_password": true,
                "message": "Pendaftaran wajah ditolak: Anda wajib membuat password baru terlebih dahulu."
            })),
        ));
    }

    // Permanently locked once both primary and multi-reference descriptors exist
    let has_primary = user
        .face_descriptor
        .as_deref()
        .map(str::trim)
        .map(|s| !s.is_empty() && s != "[]" && s != "null")
        .unwrap_or(false);
    let has_multi = user
        .face_descriptors
        .as_deref()
        .map(str::trim)
        .map(|s| !s.is_empty() && s != "[]" && s != "null")
        .unwrap_or(false);

    if has_primary && has_multi {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "success": false,
                "message": "Biometrik wajah Anda sudah terdaftar dan dikunci permanen demi keamanan. Hubungi Admin atau Guru Piket jika memerlukan reset wajah."
            })),
        ));
    }

    let images = payload
        .face_images
        .filter(|v| !v.is_empty())
        .or(payload.images)
        .unwrap_or_default();

    if images.len() < ENROLL_MIN_IMAGES {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "message": "Minimal 3 foto wajah dari sudut berbeda diperlukan untuk pendaftaran biometrik."
            })),
        ));
    }
    if images.len() > ENROLL_MAX_IMAGES {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "message": format!("Maksimal {ENROLL_MAX_IMAGES} foto wajah dapat didaftarkan sekaligus.")
            })),
        ));
    }

    let mut normalized_jpegs = Vec::with_capacity(images.len());
    for encoded in &images {
        let jpeg = media_service::decode_and_normalize_enrollment_jpeg(encoded).map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"success": false, "message": format!("Foto wajah tidak valid: {e}")})),
            )
        })?;
        normalized_jpegs.push(jpeg);
    }

    // If upgrading legacy single-descriptor account to multi-ref, verify identity against existing face
    if let Some(existing_primary) = user.primary_descriptor_json() {
        let mut verified = false;
        let mut last_err = String::new();
        for encoded in &images {
            match state
                .face_service
                .compare(&existing_primary, None, encoded)
                .await
            {
                Ok(res) if res.success && res.match_result == Some(true) => {
                    verified = true;
                    break;
                }
                Ok(res) => {
                    if let Some(r) = res.reason.or(res.error) {
                        last_err = r;
                    }
                }
                Err(e) => {
                    last_err = e;
                }
            }
        }
        if !verified {
            let msg = if last_err.is_empty() {
                "Verifikasi gagal: wajah tidak cocok dengan biometrik lama yang terdaftar. Upgrade hanya untuk pemilik akun.".to_string()
            } else {
                last_err
            };
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"success": false, "message": msg})),
            ));
        }
    }

    // Extract multi-angle 512-D descriptors via FastAPI
    let enrolled = state.face_service.enroll(&images).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "success": false,
                "message": format!("Gagal memproses pendaftaran biometrik: {e}")
            })),
        )
    })?;
    if !enrolled.success {
        let msg = enrolled.error.unwrap_or_else(|| {
            "Gagal memproses wajah. Coba lagi dengan pencahayaan lebih baik.".to_string()
        });
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"success": false, "message": msg})),
        ));
    }

    let raw_desc = enrolled
        .descriptor_512
        .or(enrolled.descriptor)
        .ok_or_else(|| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"success": false, "message": "Gagal mengekstrak fitur 512-D wajah."})),
            )
        })?;
    let descriptor = face_math::normalize(&raw_desc).map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": "Gagal mengekstrak fitur 512-D wajah."})),
        )
    })?;

    let mut multi: Vec<Vec<f64>> = enrolled
        .descriptors
        .unwrap_or_default()
        .iter()
        .filter_map(|v| face_math::normalize(v).ok())
        .collect();
    if multi.is_empty() {
        multi.push(descriptor.clone());
    }

    // Anti-joki check via face-api /check-duplicate (threshold 0.85, DB fallback)
    if let Some(owner) = state
        .find_duplicate_face_owner(&descriptor, Some(user_id))
        .await
        .map_err(|_| db_err())?
    {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "success": false,
                "message": format!("Pendaftaran Ditolak: Wajah ini sudah terdaftar dalam sistem atas nama siswa lain ({owner}). Satu biometrik wajah hanya boleh digunakan untuk satu akun!")
            })),
        ));
    }

    let descriptor_json = serde_json::to_string(&descriptor).map_err(|_| db_err())?;
    let multi_json = serde_json::to_string(&multi).map_err(|_| db_err())?;

    // Archive photos to NFS under accounts/{identity}_{slug}/face_enrollments/
    let folder = policy::storage_account_path(&user.enrollment_identity(), &user.enrollment_slug());
    let stamp = chrono::Utc::now().timestamp();
    let mut saved_paths: Vec<String> = Vec::with_capacity(normalized_jpegs.len());
    for (idx, jpeg_bytes) in normalized_jpegs.iter().enumerate() {
        let filename = format!("photo_{}_{stamp}.jpg", idx + 1);
        match storage::write_enrollment_jpeg(
            &state.config.nfs_root,
            &format!("{folder}/face_enrollments"),
            &filename,
            jpeg_bytes,
        ) {
            Ok(target) => saved_paths.push(target),
            Err(e) => {
                for p in &saved_paths {
                    let _ = std::fs::remove_file(p);
                }
                return Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(
                        json!({"success": false, "message": format!("Gagal menyimpan foto wajah ke NFS: {e}")}),
                    ),
                ));
            }
        }
    }

    if sqlx::query(
        r#"
        UPDATE users
        SET face_descriptor = ?,
            face_descriptors = ?,
            face_enrolled_at = NOW(),
            updated_at = NOW()
        WHERE id = ?
        "#,
    )
    .bind(&descriptor_json)
    .bind(&multi_json)
    .bind(user_id)
    .execute(&state.pool)
    .await
    .is_err()
    {
        for p in &saved_paths {
            let _ = std::fs::remove_file(p);
        }
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": "Gagal menyimpan biometrik ke database."})),
        ));
    }

    // Immediate incremental sync to face-api so Kiosk Gate recognizes the student without admin re-sync
    state.face_service.upsert_candidate(user_id, &multi).await;

    Ok(Json(json!({
        "success": true,
        "message": "Wajah berhasil didaftarkan dengan model AI biometrik tinggi! Anda sekarang bisa melakukan presensi."
    })))
}

fn db_err() -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"success": false, "message": "Terjadi kesalahan database."})),
    )
}
