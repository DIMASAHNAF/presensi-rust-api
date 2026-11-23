#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct LoginPayload {
    pub nisn: String,
    pub password: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RegisterPayload {
    pub name: Option<String>,
    pub username: Option<String>,
    pub nisn: Option<String>,
    pub kelas_id: Option<u64>,
    pub password: Option<String>,
    pub password_confirmation: Option<String>,
    pub email: Option<String>,
    pub no_hp_ortu: Option<String>,
    pub nama_ortu: Option<String>,
    pub face_images: Option<Vec<String>>,
    pub device_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ScanWajahPayload {
    pub sesi_id: Option<u64>,
    pub face_image: Option<String>,
    pub image: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub accuracy: Option<f64>,
    pub is_mock: Option<bool>,
    pub is_mocked: Option<bool>,
    pub gps_timestamp: Option<f64>,
    pub device_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct EnrollWajahPayload {
    pub face_images: Option<Vec<String>>,
    pub images: Option<Vec<String>>,
    pub device_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateProfileJsonPayload {
    pub username: Option<String>,
    pub bio: Option<String>,
    pub website: Option<String>,
    pub nama_ortu: Option<String>,
    pub no_hp_ortu: Option<String>,
    pub remove_avatar: Option<serde_json::Value>,
    pub remove_banner: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct UpdatePasswordPayload {
    pub password: String,
    pub password_confirmation: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DeviceResetPayload {
    pub password: Option<String>,
    pub device_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RiwayatQuery {
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct TelemetryPayload {
    pub kind: Option<String>,
    pub category: Option<String>,
    pub message: Option<String>,
    pub stack: Option<String>,
    pub app_build: Option<i64>,
    pub platform: Option<String>,
    pub app_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionDetailDto {
    pub id: u64,
    pub kelas_id: u64,
    pub kelas_nama: String,
    pub jam_pelajaran: String,
    pub guru_nama: String,
    pub tanggal: String,
    pub tipe: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttendanceInfoDto {
    pub status: String,
    pub check_in_status: Option<String>,
    pub late_minutes: u32,
    pub waktu_scan: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DashboardStatsDto {
    pub persentase: u32,
    pub hadir: u32,
    pub izin: u32,
    pub sakit: u32,
    pub alpa: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalendarDayDto {
    pub day: u32,
    pub status: Option<String>,
    pub is_today: bool,
}
