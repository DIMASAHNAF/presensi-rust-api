#![forbid(unsafe_code)]

use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::{
    core::{face_math, policy, storage},
    middleware::{auth, client_ip::ClientIp},
    models::{
        payloads::{LoginPayload, RegisterPayload},
        user::UserRow,
    },
    services::{auth_service, media_service},
    state::{AppState, USER_SELECT_COLUMNS},
};

const ENROLL_MIN_IMAGES: usize = 3;
const ENROLL_MAX_IMAGES: usize = 8;

pub async fn login(
    State(state): State<Arc<AppState>>,
    ClientIp(client_ip): ClientIp,
    Json(payload): Json<LoginPayload>,
) -> Response {
    let identifier = payload.nisn.trim();
    if identifier.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "message": "NISN atau Username wajib diisi."
            })),
        )
            .into_response();
    }

    if !state.login_limiter.allow(&client_ip, identifier) {
        let mut headers = HeaderMap::new();
        headers.insert(header::RETRY_AFTER, header::HeaderValue::from_static("60"));
        return (
            StatusCode::TOO_MANY_REQUESTS,
            headers,
            Json(json!({
                "success": false,
                "message": "Terlalu banyak percobaan login. Coba lagi dalam satu menit."
            })),
        )
            .into_response();
    }

    let clean_lower = identifier.to_lowercase();
    let clean_no_spaces = clean_lower.replace(' ', "");

    let query = format!(
        r#"
        SELECT {USER_SELECT_COLUMNS}
        FROM users
        WHERE role IN ('siswa', 'guru', 'walikelas', 'admin', 'superadmin')
          AND (
              nisn = ?
              OR username = ?
              OR LOWER(TRIM(name)) = ?
              OR REPLACE(LOWER(name), ' ', '') = ?
              OR email = ?
          )
        ORDER BY nisn = ? DESC, username = ? DESC
        LIMIT 1
        "#
    );

    let user = match sqlx::query_as::<_, UserRow>(&query)
        .bind(identifier)
        .bind(identifier)
        .bind(&clean_lower)
        .bind(&clean_no_spaces)
        .bind(identifier)
        .bind(identifier)
        .bind(identifier)
        .fetch_optional(&state.pool)
        .await
    {
        Ok(Some(u)) => u,
        Ok(None) => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "success": false,
                    "message": "Akun tidak ditemukan. Periksa NISN atau Username Anda."
                })),
            )
                .into_response();
        }
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "success": false,
                    "message": "Gagal memuat akun. Coba lagi."
                })),
            )
                .into_response();
        }
    };

    let input_pwd = payload.password.as_deref().unwrap_or("");
    let has_changed = user.has_changed_password();
    if !auth_service::login_password_allowed(
        &user.role,
        &user.password,
        user.nisn.as_deref(),
        has_changed,
        identifier,
        input_pwd,
    ) {
        let msg = if has_changed || !user.role.eq_ignore_ascii_case("siswa") {
            "Password yang Anda masukkan salah. Silakan coba lagi."
        } else {
            "Login pertama: isi NISN Anda pada kolom NISN/Username, lalu kosongkan password."
        };
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"success": false, "message": msg})),
        )
            .into_response();
    }

    let token = match auth::sign_token(
        user.id,
        &user.name,
        &user.role,
        &state.config.jwt_secret,
        30 * 24 * 3600,
    ) {
        Ok(t) => t,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"success": false, "message": "Gagal membuat token."})),
            )
                .into_response();
        }
    };

    let kelas_nama = state.fetch_class_name(user.kelas_id).await;
    let user_dto = user.to_dto(kelas_nama);

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "message": format!("Login berhasil. Selamat datang, {}!", user_dto.name),
            "token": token,
            "user": user_dto
        })),
    )
        .into_response()
}

pub async fn register(
    State(state): State<Arc<AppState>>,
    ClientIp(client_ip): ClientIp,
    Json(payload): Json<RegisterPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !state.register_limiter.allow(&client_ip, "register") {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "success": false,
                "message": "Terlalu banyak percobaan pendaftaran. Silakan coba lagi dalam 1 menit."
            })),
        ));
    }

    let bad = |msg: &str| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"success": false, "message": msg})),
        )
    };

    let name = payload.name.unwrap_or_default().trim().to_string();
    let username = payload.username.unwrap_or_default().trim().to_string();
    let nisn = payload.nisn.unwrap_or_default().trim().to_string();
    let password = payload.password.unwrap_or_default();
    let password_conf = payload.password_confirmation.unwrap_or_default();
    let email = payload
        .email
        .map(|e| e.trim().to_string())
        .filter(|e| !e.is_empty());
    let nama_ortu = payload
        .nama_ortu
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let no_hp_ortu = payload
        .no_hp_ortu
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if name.is_empty() {
        return Err(bad("Nama lengkap wajib diisi."));
    }
    if username.is_empty()
        || username.len() > 50
        || !username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(bad(
            "Username hanya boleh huruf, angka, titik, strip, dan underscore.",
        ));
    }
    if nisn.len() != 10 || !nisn.chars().all(|c| c.is_ascii_digit()) {
        return Err(bad("NISN harus terdiri dari 10 digit angka."));
    }
    let kelas_id = payload
        .kelas_id
        .ok_or_else(|| bad("Kelas wajib dipilih."))?;
    if auth_service::validate_new_password(&password).is_err() {
        return Err(bad("Password minimal 6 karakter."));
    }
    if password.trim() != password_conf.trim() {
        return Err(bad("Konfirmasi password tidak cocok."));
    }

    let images = payload.face_images.unwrap_or_default();
    if images.len() < ENROLL_MIN_IMAGES {
        return Err(bad(
            "Minimal 3 foto wajah dari sudut berbeda diperlukan untuk pendaftaran biometrik.",
        ));
    }
    if images.len() > ENROLL_MAX_IMAGES {
        return Err(bad("Maksimal 8 foto wajah dapat didaftarkan sekaligus."));
    }

    let mut normalized_jpegs = Vec::with_capacity(images.len());
    for encoded in &images {
        let jpeg = media_service::decode_and_normalize_enrollment_jpeg(encoded)
            .map_err(|e| bad(&format!("Foto wajah tidak valid: {e}")))?;
        normalized_jpegs.push(jpeg);
    }

    // Uniqueness checks
    let exists: Option<u64> =
        sqlx::query_scalar("SELECT id FROM users WHERE nisn IN (?, ?) OR username IN (?, ?) LIMIT 1")
            .bind(&nisn)
            .bind(&username)
            .bind(&nisn)
            .bind(&username)
            .fetch_optional(&state.pool)
            .await
            .map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({"success": false, "message": "Gagal memeriksa data akun."})),
                )
            })?;
    if exists.is_some() {
        return Err(bad(
            "NISN atau Username sudah terdaftar. Gunakan data lain.",
        ));
    }

    if let Some(ref em) = email {
        let em_exists: Option<u64> =
            sqlx::query_scalar("SELECT id FROM users WHERE email = ? LIMIT 1")
                .bind(em)
                .fetch_optional(&state.pool)
                .await
                .map_err(|_| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({"success": false, "message": "Gagal memeriksa email."})),
                    )
                })?;
        if em_exists.is_some() {
            return Err(bad("Email sudah terdaftar."));
        }
    }

    let kelas_nama: String =
        sqlx::query_scalar::<_, String>("SELECT nama_kelas FROM kelas WHERE id = ? LIMIT 1")
            .bind(kelas_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({"success": false, "message": "Gagal memeriksa kelas."})),
                )
            })?
            .ok_or_else(|| bad("Kelas tidak ditemukan."))?;

    // Enroll face via FastAPI
    let enroll_res = state.face_service.enroll(&images).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": format!("Gagal memproses wajah: {e}")})),
        )
    })?;
    if !enroll_res.success {
        let msg = enroll_res.error.unwrap_or_else(|| {
            "Gagal memproses wajah. Coba lagi dengan pencahayaan lebih baik.".to_string()
        });
        return Err(bad(&msg));
    }

    let raw_desc = enroll_res
        .descriptor_512
        .or(enroll_res.descriptor)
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

    let mut multi: Vec<Vec<f64>> = enroll_res
        .descriptors
        .unwrap_or_default()
        .iter()
        .filter_map(|v| face_math::normalize(v).ok())
        .collect();
    if multi.is_empty() {
        multi.push(descriptor.clone());
    }

    // Anti-joki duplicate face check (threshold 0.85, synced with Web)
    if let Some(owner) = state
        .find_duplicate_face_owner(&descriptor, None)
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"success": false, "message": "Gagal memeriksa duplikasi wajah."})),
            )
        })?
    {
        return Err(bad(&format!(
            "Pendaftaran Ditolak: Wajah ini sudah terdaftar dalam sistem atas nama siswa lain ({owner}). Satu biometrik wajah hanya boleh digunakan untuk satu akun!"
        )));
    }

    let password_hash = bcrypt::hash(password.trim(), 10).map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": "Gagal mengamankan password."})),
        )
    })?;
    let descriptor_json = serde_json::to_string(&descriptor).unwrap_or_default();
    let multi_json = serde_json::to_string(&multi).unwrap_or_default();

    // Archive enrollment photos atomically to NFS
    let folder = policy::storage_account_path(&nisn, &username);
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

    // Insert new student (without device_id lock so DB schema remains 100% untouched)
    let insert_res = sqlx::query(
        r#"
        INSERT INTO users (
            name, username, nisn, email, kelas_id, role, password,
            no_hp_ortu, nama_ortu, face_descriptor, face_descriptors,
            face_enrolled_at, password_changed_at, created_at, updated_at
        )
        VALUES (?, ?, ?, ?, ?, 'siswa', ?, ?, ?, ?, ?, NOW(), NOW(), NOW(), NOW())
        "#,
    )
    .bind(&name)
    .bind(&username)
    .bind(&nisn)
    .bind(&email)
    .bind(kelas_id)
    .bind(&password_hash)
    .bind(&no_hp_ortu)
    .bind(&nama_ortu)
    .bind(&descriptor_json)
    .bind(&multi_json)
    .execute(&state.pool)
    .await
    .map_err(|_| {
        for p in &saved_paths {
            let _ = std::fs::remove_file(p);
        }
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": "Gagal membuat akun."})),
        )
    })?;

    let new_user_id = insert_res.last_insert_id();

    // Sync new student into today's sessions for this class (status alpa) using INSERT IGNORE
    let today_wib = chrono::Utc::now()
        .with_timezone(&policy::wib_offset())
        .format("%Y-%m-%d")
        .to_string();
    let sesi_ids: Vec<u64> =
        sqlx::query_scalar("SELECT id FROM sesi_presensi WHERE kelas_id = ? AND tanggal = ?")
            .bind(kelas_id)
            .bind(&today_wib)
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default();
    for sid in sesi_ids {
        let _ = sqlx::query(
            r#"
            INSERT IGNORE INTO presensi (sesi_presensi_id, siswa_id, status, keterangan, created_at, updated_at)
            VALUES (?, ?, 'alpa', 'Siswa baru terdaftar', NOW(), NOW())
            "#,
        )
        .bind(sid)
        .bind(new_user_id)
        .execute(&state.pool)
        .await;
    }

    // Incremental biometric upsert to face-api so Kiosk Gate recognizes student immediately
    state
        .face_service
        .upsert_candidate(new_user_id, &multi)
        .await;

    let token = auth::sign_token(
        new_user_id,
        &name,
        "siswa",
        &state.config.jwt_secret,
        30 * 24 * 3600,
    )
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"success": false, "message": "Gagal membuat token."})),
        )
    })?;

    Ok(Json(json!({
        "success": true,
        "message": format!("Registrasi berhasil. Selamat datang, {name}!"),
        "token": token,
        "user": {
            "id": new_user_id,
            "name": name,
            "username": username,
            "nisn": nisn,
            "kelas_id": kelas_id,
            "kelas_nama": kelas_nama,
            "avatar": null,
            "banner": null,
            "bio": null,
            "website": null,
            "nama_ortu": nama_ortu,
            "no_hp_ortu": no_hp_ortu,
            "is_face_enrolled": true,
            "has_changed_password": true
        }
    })))
}
