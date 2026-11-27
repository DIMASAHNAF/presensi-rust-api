#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::env;
use url::Url;

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub port: u16,
    pub database_url: String,
    pub jwt_secret: String,
    pub fastapi_url: String,
    pub wa_driver: String,
    pub openwa_url: String,
    pub openwa_api_key: String,
    pub openwa_session_id: String,
    pub fonnte_token: String,
    pub fonnte_endpoint: String,
    pub nfs_root: String,
    pub redis_url: Option<String>,
    pub redis_prefix: String,
    pub min_app_build: i64,
    pub latest_app_build: i64,
    pub max_open_conns: u32,
    pub max_idle_conns: u32,
    pub allowed_origins: Vec<String>,
}

impl AppConfig {
    pub fn from_env() -> Result<Self, String> {
        dotenvy::dotenv().ok();
        Self::from_lookup(|k| env::var(k).ok())
    }

    pub fn from_lookup<F>(get: F) -> Result<Self, String>
    where
        F: Fn(&str) -> Option<String>,
    {
        let raw_db = get("DATABASE_URL")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if raw_db.is_empty() {
            return Err("DATABASE_URL wajib diisi".to_string());
        }
        let database_url = normalize_to_mysql_url(&raw_db)?;

        let jwt_secret = get("JWT_SECRET")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if jwt_secret.is_empty() {
            return Err("JWT_SECRET wajib diisi".to_string());
        }

        let fastapi_url = get("FASTAPI_URL")
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .unwrap_or_default();
        if fastapi_url.is_empty() {
            return Err("FASTAPI_URL wajib diisi".to_string());
        }

        let openwa_url = get("OPENWA_URL")
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "http://127.0.0.1:2785".to_string());

        let openwa_api_key = get("OPENWA_API_KEY")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let openwa_session_id = get("OPENWA_SESSION_ID")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let fonnte_token = get("FONNTE_TOKEN")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let fonnte_endpoint = get("FONNTE_ENDPOINT")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "https://api.fonnte.com/send".to_string());

        let wa_driver = get("WA_DRIVER")
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if !openwa_api_key.is_empty() && !openwa_session_id.is_empty() {
                    "openwa".to_string()
                } else {
                    "fonnte".to_string()
                }
            });

        let port = match get("PORT").map(|s| s.trim().to_string()) {
            Some(v) if !v.is_empty() => v
                .parse::<u16>()
                .map_err(|_| "PORT tidak valid".to_string())?,
            _ => 8088,
        };

        let nfs_root = get("NFS_ROOT")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/mnt/nfs/data-presensi".to_string());

        let redis_url = get("REDIS_URL")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let redis_prefix = get("REDIS_PREFIX")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let min_app_build = parse_i64(&get, "APP_MIN_BUILD", 0)?;
        let latest_app_build = parse_i64(&get, "APP_LATEST_BUILD", 10)?;
        let max_open_conns = parse_u32(&get, "MAX_OPEN_CONNS", 30)?;
        let max_idle_conns = parse_u32(&get, "MAX_IDLE_CONNS", 10)?;

        if max_open_conns < 1 || max_idle_conns > max_open_conns {
            return Err("pool DB tidak valid".to_string());
        }

        let allowed_origins = get("CORS_ALLOWED_ORIGINS")
            .map(|s| {
                s.split([',', ';'])
                    .map(|o| o.trim().to_string())
                    .filter(|o| !o.is_empty())
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec!["https://presensi.smknegeri1beringin.sch.id".to_string()]);

        Ok(Self {
            port,
            database_url,
            jwt_secret,
            fastapi_url,
            wa_driver,
            openwa_url,
            openwa_api_key,
            openwa_session_id,
            fonnte_token,
            fonnte_endpoint,
            nfs_root,
            redis_url,
            redis_prefix,
            min_app_build,
            latest_app_build,
            max_open_conns,
            max_idle_conns,
            allowed_origins,
        })
    }

    pub fn from_map(map: &HashMap<&str, &str>) -> Result<Self, String> {
        Self::from_lookup(|k| map.get(k).map(|v| (*v).to_string()))
    }
}

fn parse_i64<F>(get: &F, key: &str, fallback: i64) -> Result<i64, String>
where
    F: Fn(&str) -> Option<String>,
{
    match get(key).map(|s| s.trim().to_string()) {
        Some(v) if !v.is_empty() => v.parse::<i64>().map_err(|_| format!("{key} tidak valid")),
        _ => Ok(fallback),
    }
}

fn parse_u32<F>(get: &F, key: &str, fallback: u32) -> Result<u32, String>
where
    F: Fn(&str) -> Option<String>,
{
    match get(key).map(|s| s.trim().to_string()) {
        Some(v) if !v.is_empty() => v.parse::<u32>().map_err(|_| format!("{key} tidak valid")),
        _ => Ok(fallback),
    }
}

/// Converts either a standard `mysql://...` URL or a Go `go-sql-driver/mysql` DSN
/// (`user:pass@tcp(host:port)/database?params`) into a SQLx-compatible `mysql://` URL.
pub fn normalize_to_mysql_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("DATABASE_URL wajib diisi".to_string());
    }
    if trimmed.starts_with("mysql://") {
        let parsed =
            Url::parse(trimmed).map_err(|_| "DATABASE_URL mysql URL tidak valid".to_string())?;
        if parsed.host_str().unwrap_or("").is_empty()
            || parsed.path().trim_start_matches('/').is_empty()
        {
            return Err("DATABASE_URL mysql URL tidak valid".to_string());
        }
        return Ok(trimmed.to_string());
    }

    // Parse Go DSN: user[:pass]@tcp(host[:port])/dbname[?query]
    let (creds, rest) = trimmed
        .rsplit_once("@tcp(")
        .ok_or_else(|| "DATABASE_URL format tidak dikenali".to_string())?;
    let (host_port, after_paren) = rest
        .split_once(")/")
        .ok_or_else(|| "DATABASE_URL format tcp(...) tidak valid".to_string())?;
    let (db_name, _query) = match after_paren.split_once('?') {
        Some((d, q)) => (d, Some(q)),
        None => (after_paren, None),
    };
    if host_port.trim().is_empty() || db_name.trim().is_empty() || db_name.contains('/') {
        return Err("DATABASE_URL nama database atau host tidak valid".to_string());
    }
    let (user, pass) = match creds.split_once(':') {
        Some((u, p)) => (u, Some(p)),
        None => (creds, None),
    };
    if user.is_empty() {
        return Err("DATABASE_URL user tidak valid".to_string());
    }
    let mut url = Url::parse(&format!("mysql://{host_port}/{db_name}"))
        .map_err(|_| "DATABASE_URL host tidak valid".to_string())?;
    url.set_username(user)
        .map_err(|_| "DATABASE_URL username tidak valid".to_string())?;
    if let Some(p) = pass {
        url.set_password(Some(p))
            .map_err(|_| "DATABASE_URL password tidak valid".to_string())?;
    }
    Ok(url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_go_dsn_and_mysql_url() {
        let go_dsn = "appuser:s3cr3t!@tcp(127.0.0.1:3306)/presensi_test?charset=utf8mb4&parseTime=true&loc=Local";
        let normalized = normalize_to_mysql_url(go_dsn).expect("valid go dsn");
        assert_eq!(
            normalized,
            "mysql://appuser:s3cr3t!@127.0.0.1:3306/presensi_test"
        );

        let url = "mysql://root@127.0.0.1:13306/presensi_test";
        assert_eq!(normalize_to_mysql_url(url).expect("valid url"), url);
    }

    #[test]
    fn rejects_missing_required_env() {
        let empty: HashMap<&str, &str> = HashMap::new();
        assert!(AppConfig::from_map(&empty).is_err());
    }

    #[test]
    fn parses_valid_config_without_hardcoded_secrets() {
        let mut map = HashMap::new();
        map.insert("DATABASE_URL", "mysql://u:p@127.0.0.1:3306/db");
        map.insert("JWT_SECRET", "test-secret");
        map.insert("FASTAPI_URL", "http://127.0.0.1:8005/");
        map.insert("PORT", "18088");
        map.insert("APP_MIN_BUILD", "9");
        map.insert("APP_LATEST_BUILD", "10");
        let cfg = AppConfig::from_map(&map).expect("valid config");
        assert_eq!(cfg.port, 18088);
        assert_eq!(cfg.fastapi_url, "http://127.0.0.1:8005");
        assert_eq!(cfg.min_app_build, 9);
        assert_eq!(cfg.latest_app_build, 10);
    }
}
