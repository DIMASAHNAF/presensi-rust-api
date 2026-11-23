#![forbid(unsafe_code)]

use redis::AsyncCommands;

#[derive(Clone)]
pub struct RedisCacheService {
    client: Option<redis::Client>,
    prefix: String,
}

impl RedisCacheService {
    pub fn new(redis_url: Option<&str>, prefix: String) -> Self {
        let client = redis_url.and_then(|u| redis::Client::open(u).ok());
        Self { client, prefix }
    }

    /// Best-effort cache invalidation for Kiosk/Dashboard `hadir_count_YYYY-MM-DD`.
    /// Never blocks or fails the attendance path if Redis is unreachable.
    pub async fn invalidate_hadir_count(&self, today_date: &str) {
        let Some(ref client) = self.client else {
            return;
        };
        let Ok(mut conn) = client.get_multiplexed_async_connection().await else {
            return;
        };
        let base_key = format!("hadir_count_{today_date}");
        let mut keys = vec![base_key.clone()];
        if !self.prefix.is_empty() {
            keys.push(format!("{}{}", self.prefix, base_key));
        }
        keys.push(format!("laravel_cache:{base_key}"));
        keys.push(format!(
            "presensi_smkn1_beringin_database_presensi_cache:{base_key}"
        ));
        for key in keys {
            let _: Result<(), _> = conn.del(key).await;
        }
    }
}
