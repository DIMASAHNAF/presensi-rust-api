#![forbid(unsafe_code)]

use sqlx::{MySqlPool, Row};
use std::time::Duration;

use crate::{
    config::AppConfig,
    core::face_math,
    middleware::login_limit::LoginLimiter,
    models::{settings::SettingsCache, user::UserRow},
    services::{
        face_service::FaceService, redis_service::RedisCacheService,
        whatsapp_service::WhatsAppService,
    },
};

pub const DUPLICATE_FACE_THRESHOLD: f64 = 0.85;

pub const USER_SELECT_COLUMNS: &str = r#"
    id, name, username, nisn, nik, role, kelas_id,
    face_descriptor, face_descriptors,
    email, no_hp_ortu, nama_ortu, avatar, banner, bio, website, password,
    IF(password_changed_at IS NOT NULL, 1, 0) AS has_changed_password
"#;

pub struct AppState {
    pub pool: MySqlPool,
    pub config: AppConfig,
    pub face_service: FaceService,
    pub wa_service: WhatsAppService,
    pub redis_service: RedisCacheService,
    pub settings_cache: SettingsCache,
    pub login_limiter: LoginLimiter,
    pub register_limiter: LoginLimiter,
    pub telemetry_limiter: LoginLimiter,
}

impl AppState {
    pub fn new(pool: MySqlPool, config: AppConfig) -> Self {
        let face_service = FaceService::new(config.fastapi_url.clone());
        let wa_service = WhatsAppService::from_config(&config);
        let redis_service =
            RedisCacheService::new(config.redis_url.as_deref(), config.redis_prefix.clone());
        Self {
            pool,
            config,
            face_service,
            wa_service,
            redis_service,
            settings_cache: SettingsCache::new(Duration::from_secs(5)),
            login_limiter: LoginLimiter::new(5, Duration::from_secs(60)),
            register_limiter: LoginLimiter::new(5, Duration::from_secs(60)),
            telemetry_limiter: LoginLimiter::new(30, Duration::from_secs(60)),
        }
    }

    pub async fn fetch_user_by_id(&self, user_id: u64) -> Result<Option<UserRow>, sqlx::Error> {
        let query = format!("SELECT {USER_SELECT_COLUMNS} FROM users WHERE id = ?");
        sqlx::query_as::<_, UserRow>(&query)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
    }

    pub async fn fetch_class_name(&self, kelas_id: Option<u64>) -> String {
        let Some(kid) = kelas_id else {
            return "Siswa".to_string();
        };
        sqlx::query_scalar::<_, String>("SELECT nama_kelas FROM kelas WHERE id = ?")
            .bind(kid)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Siswa".to_string())
    }

    /// Checks whether `descriptor` duplicates another student's face (anti-joki).
    /// Primary path: O(1) RAM matrix lookup on `face-api` `POST /check-duplicate` (threshold 0.85).
    /// Fallback path: MySQL comparison at the exact same threshold `0.85` if `face-api` returns `need_sync` or error.
    pub async fn find_duplicate_face_owner(
        &self,
        descriptor: &[f64],
        exclude_user_id: Option<u64>,
    ) -> Result<Option<String>, sqlx::Error> {
        if let Ok(res) = self
            .face_service
            .check_duplicate(descriptor, exclude_user_id, DUPLICATE_FACE_THRESHOLD)
            .await
        {
            if res.success && !res.need_sync {
                if res.duplicate {
                    if let Some(owner_id) = res.matched_user_id {
                        let row = sqlx::query(
                            r#"
                            SELECT u.name, k.nama_kelas
                            FROM users u
                            LEFT JOIN kelas k ON u.kelas_id = k.id
                            WHERE u.id = ?
                            LIMIT 1
                            "#,
                        )
                        .bind(owner_id)
                        .fetch_optional(&self.pool)
                        .await?;
                        if let Some(r) = row {
                            let name: String = r.get("name");
                            let kelas: String = r
                                .try_get::<Option<String>, _>("nama_kelas")
                                .ok()
                                .flatten()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| "Siswa".to_string());
                            return Ok(Some(format!("{name} - {kelas}")));
                        }
                        return Ok(Some(format!("Siswa #{owner_id}")));
                    }
                }
                return Ok(None);
            }
        }

        // Graceful DB fallback using the exact same threshold 0.85
        let exclude = exclude_user_id.unwrap_or(0);
        let rows = sqlx::query(
            r#"
            SELECT u.id, u.name, u.face_descriptor, u.face_descriptors, k.nama_kelas
            FROM users u
            LEFT JOIN kelas k ON u.kelas_id = k.id
            WHERE (u.face_descriptor IS NOT NULL OR u.face_descriptors IS NOT NULL)
              AND u.id != ?
              AND u.role = 'siswa'
            "#,
        )
        .bind(exclude)
        .fetch_all(&self.pool)
        .await?;

        for row in rows {
            let name: String = row.get("name");
            let kelas: String = row
                .try_get::<Option<String>, _>("nama_kelas")
                .ok()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Siswa".to_string());

            let mut references: Vec<Vec<f64>> = Vec::new();
            if let Ok(Some(primary_str)) = row.try_get::<Option<String>, _>("face_descriptor") {
                if let Ok(vec) = serde_json::from_str::<Vec<f64>>(&primary_str) {
                    if !vec.is_empty() {
                        references.push(vec);
                    }
                }
            }
            if let Ok(Some(multi_str)) = row.try_get::<Option<String>, _>("face_descriptors") {
                if let Ok(vecs) = serde_json::from_str::<Vec<Vec<f64>>>(&multi_str) {
                    references.extend(vecs);
                }
            }

            for reference in references {
                if face_math::euclidean_distance(descriptor, &reference) < DUPLICATE_FACE_THRESHOLD
                {
                    return Ok(Some(format!("{name} - {kelas}")));
                }
            }
        }

        Ok(None)
    }
}
