#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, MySqlPool};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

use crate::core::geofence::{self, Point};

#[derive(Debug, Clone, FromRow)]
pub struct SchoolSettingsRow {
    pub school_name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub radius_meters: f64,
    pub polygon_coordinates: Option<String>,
    pub geofence_mode: Option<String>,
    pub is_geofencing_active: i8,
    pub is_ip_whitelist_active: i8,
    pub allowed_ips: Option<String>,
    pub is_wa_notification_active: i8,
    pub wa_jam_masuk: Option<String>,
}

fn serialize_go_float<S>(v: &f64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    if v.is_finite() && v.fract() == 0.0 && *v >= i64::MIN as f64 && *v <= i64::MAX as f64 {
        serializer.serialize_i64(*v as i64)
    } else {
        serializer.serialize_f64(*v)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeofenceDto {
    pub active: bool,
    pub school_name: String,
    pub mode: String,
    #[serde(serialize_with = "serialize_go_float")]
    pub latitude: f64,
    #[serde(serialize_with = "serialize_go_float")]
    pub longitude: f64,
    #[serde(serialize_with = "serialize_go_float")]
    pub radius_meters: f64,
    pub polygon_points: Vec<Point>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkDto {
    pub active: bool,
    pub is_allowed: bool,
}

impl SchoolSettingsRow {
    pub fn geofencing_active(&self) -> bool {
        self.is_geofencing_active != 0
    }

    pub fn ip_whitelist_active(&self) -> bool {
        self.is_ip_whitelist_active != 0
    }

    pub fn wa_notification_active(&self) -> bool {
        self.is_wa_notification_active != 0
    }

    pub fn school_start(&self) -> &str {
        self.wa_jam_masuk
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("07:30")
    }

    pub fn geofence_mode_str(&self) -> String {
        self.geofence_mode
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("polygon")
            .to_string()
    }

    pub fn polygon_points(&self) -> Vec<Point> {
        parse_polygon_points(self.polygon_coordinates.as_deref())
    }

    pub fn geofence_dto(&self) -> GeofenceDto {
        GeofenceDto {
            active: self.geofencing_active(),
            school_name: self.school_name.clone(),
            mode: self.geofence_mode_str(),
            latitude: self.latitude,
            longitude: self.longitude,
            radius_meters: self.radius_meters,
            polygon_points: self.polygon_points(),
        }
    }

    pub fn network_dto(&self, client_ip: &str) -> NetworkDto {
        let allowed = self.allowed_ips.as_deref().unwrap_or("");
        NetworkDto {
            active: self.ip_whitelist_active(),
            is_allowed: geofence::network_allowed(self.ip_whitelist_active(), client_ip, allowed),
        }
    }

    /// Mirrors Laravel `SchoolSetting::isSchoolWifiVerified()`: true ONLY when
    /// IP whitelist is active AND client IP matches the school whitelist.
    pub fn is_school_wifi_verified(&self, client_ip: &str) -> bool {
        if !self.ip_whitelist_active() {
            return false;
        }
        let allowed = self.allowed_ips.as_deref().unwrap_or("");
        if allowed.trim().is_empty() {
            return false;
        }
        geofence::ip_matches_list(client_ip, allowed)
    }
}

pub fn default_geofence_dto() -> GeofenceDto {
    GeofenceDto {
        active: true,
        school_name: "SMK Negeri 1 Beringin".to_string(),
        mode: "polygon".to_string(),
        latitude: 3.586138,
        longitude: 98.881361,
        radius_meters: 110.0,
        polygon_points: Vec::new(),
    }
}

pub fn parse_polygon_points(raw: Option<&str>) -> Vec<Point> {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let Ok(entries) = serde_json::from_str::<Vec<serde_json::Value>>(text) else {
        return Vec::new();
    };
    let mut points = Vec::with_capacity(entries.len());
    for entry in entries {
        let lat = entry
            .get("lat")
            .and_then(serde_json::Value::as_f64)
            .or_else(|| entry.get(0).and_then(serde_json::Value::as_f64));
        let lng = entry
            .get("lng")
            .and_then(serde_json::Value::as_f64)
            .or_else(|| entry.get(1).and_then(serde_json::Value::as_f64));
        if let (Some(lat), Some(lng)) = (lat, lng) {
            if geofence::valid_coordinates(lat, lng) {
                points.push(Point { lat, lng });
            }
        }
    }
    points
}

struct CachedEntry {
    value: SchoolSettingsRow,
    expires: Instant,
}

pub struct SettingsCache {
    ttl: Duration,
    inner: Mutex<Option<CachedEntry>>,
}

impl SettingsCache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            inner: Mutex::new(None),
        }
    }

    pub async fn get_or_load(
        &self,
        pool: &MySqlPool,
    ) -> Result<Option<SchoolSettingsRow>, sqlx::Error> {
        let mut guard = self.inner.lock().await;
        if let Some(ref entry) = *guard {
            if Instant::now() < entry.expires {
                return Ok(Some(entry.value.clone()));
            }
        }
        let loaded = sqlx::query_as::<_, SchoolSettingsRow>(
            r#"
            SELECT school_name,
                   CAST(latitude AS DOUBLE) AS latitude,
                   CAST(longitude AS DOUBLE) AS longitude,
                   CAST(radius_meters AS DOUBLE) AS radius_meters,
                   polygon_coordinates,
                   geofence_mode,
                   CAST(is_geofencing_active AS SIGNED) AS is_geofencing_active,
                   CAST(is_ip_whitelist_active AS SIGNED) AS is_ip_whitelist_active,
                   allowed_ips,
                   CAST(is_wa_notification_active AS SIGNED) AS is_wa_notification_active,
                   wa_jam_masuk
            FROM school_settings
            LIMIT 1
            "#,
        )
        .fetch_optional(pool)
        .await?;

        if let Some(ref row) = loaded {
            *guard = Some(CachedEntry {
                value: row.clone(),
                expires: Instant::now() + self.ttl,
            });
        }
        Ok(loaded)
    }
}
