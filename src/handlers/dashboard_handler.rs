#![forbid(unsafe_code)]

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use chrono::{Datelike, NaiveDate};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::HashMap;
use std::sync::Arc;

use crate::{
    core::policy,
    middleware::{auth, client_ip::ClientIp},
    models::{
        payloads::{AttendanceInfoDto, CalendarDayDto, DashboardStatsDto, SessionDetailDto},
        settings::{default_geofence_dto, NetworkDto},
    },
    state::AppState,
};

#[derive(serde::Serialize)]
struct DashboardCalendarResponse {
    days: Vec<CalendarDayDto>,
    days_in_month: u32,
    month: u32,
    month_name: String,
    today_day: u32,
    year: i32,
}

#[derive(serde::Serialize)]
pub struct DashboardFullResponse {
    calendar: DashboardCalendarResponse,
    geofencing: crate::models::settings::GeofenceDto,
    has_sesi: bool,
    jadwal: Vec<Value>,
    network: NetworkDto,
    presensi_info: Option<AttendanceInfoDto>,
    riwayat: Vec<Value>,
    sesi: Option<SessionDetailDto>,
    stats: DashboardStatsDto,
    success: bool,
    sudah_hadir: bool,
    teman_sekelas: Vec<Value>,
    total_teman: usize,
    user: crate::models::user::UserDto,
}

pub async fn get_dashboard_full(
    State(state): State<Arc<AppState>>,
    ClientIp(client_ip): ClientIp,
    headers: HeaderMap,
) -> Result<Json<DashboardFullResponse>, (StatusCode, Json<Value>)> {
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

    let kelas_nama = state.fetch_class_name(user.kelas_id).await;

    // 1. Attendance statistics
    let count_rows = sqlx::query(
        "SELECT status, COUNT(*) AS cnt FROM presensi WHERE siswa_id = ? GROUP BY status",
    )
    .bind(user_id)
    .fetch_all(&state.pool)
    .await
    .map_err(|_| db_err())?;

    let mut stats = DashboardStatsDto {
        persentase: 100,
        hadir: 0,
        izin: 0,
        sakit: 0,
        alpa: 0,
        total: 0,
    };
    for row in count_rows {
        let status: String = row.get("status");
        let cnt: i64 = row.get("cnt");
        let count = cnt.max(0) as u32;
        match status.to_lowercase().as_str() {
            "hadir" => stats.hadir = count,
            "izin" => stats.izin = count,
            "sakit" => stats.sakit = count,
            "alpa" | "alpha" => stats.alpa = count,
            _ => {}
        }
    }
    stats.total = stats.hadir + stats.izin + stats.sakit + stats.alpa;
    if stats.total > 0 {
        stats.persentase =
            ((f64::from(stats.hadir) * 100.0) / f64::from(stats.total)).round() as u32;
    }

    // 2. Active session & today's attendance info
    let now_wib = chrono::Utc::now().with_timezone(&policy::wib_offset());
    let today = now_wib.format("%Y-%m-%d").to_string();
    let mut active_sesi: Option<SessionDetailDto> = None;
    let mut attendance_info: Option<AttendanceInfoDto> = None;

    if let Some(kid) = user.kelas_id {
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
    }

    // 3. School settings (geofencing + network)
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

    // 4. Classmates (up to 45)
    let mut classmates: Vec<Value> = Vec::new();
    if let Some(kid) = user.kelas_id {
        let rows = sqlx::query(
            r#"
            SELECT u.id, u.name, u.username, u.avatar, u.banner, u.bio, u.website,
                   (SELECT p.status FROM presensi p JOIN sesi_presensi sp ON sp.id = p.sesi_presensi_id
                    WHERE p.siswa_id = u.id AND sp.tanggal = ? AND sp.tipe = 'kelas'
                    ORDER BY p.id DESC LIMIT 1) AS today_status,
                   (SELECT TIME_FORMAT(p.waktu_scan, '%H:%i') FROM presensi p JOIN sesi_presensi sp ON sp.id = p.sesi_presensi_id
                    WHERE p.siswa_id = u.id AND sp.tanggal = ? AND sp.tipe = 'kelas'
                    ORDER BY p.id DESC LIMIT 1) AS today_jam
            FROM users u
            WHERE u.kelas_id = ? AND u.role = 'siswa' AND u.id != ?
            ORDER BY u.name ASC
            LIMIT 45
            "#,
        )
        .bind(&today)
        .bind(&today)
        .bind(kid)
        .bind(user_id)
        .fetch_all(&state.pool)
        .await
        .map_err(|_| db_err())?;

        for row in rows {
            let today_status = row
                .try_get::<Option<String>, _>("today_status")
                .ok()
                .flatten()
                .unwrap_or_else(|| "belum".to_string());
            let jam_absen = row.try_get::<Option<String>, _>("today_jam").ok().flatten();
            let raw_avatar = row.try_get::<Option<String>, _>("avatar").ok().flatten();
            let raw_banner = row.try_get::<Option<String>, _>("banner").ok().flatten();
            classmates.push(json!({
                "id": row.get::<u64, _>("id"),
                "name": row.get::<String, _>("name"),
                "username": row.try_get::<Option<String>, _>("username").ok().flatten().unwrap_or_default(),
                "avatar": crate::models::user::clean_media_path(raw_avatar.as_deref()),
                "banner": crate::models::user::clean_media_path(raw_banner.as_deref()),
                "bio": row.try_get::<Option<String>, _>("bio").ok().flatten(),
                "website": row.try_get::<Option<String>, _>("website").ok().flatten(),
                "status_hari_ini": today_status,
                "jam_absen": jam_absen
            }));
        }
    }

    // 5. Recent attendance history (20 rows)
    let history_rows = sqlx::query(
        r#"
        SELECT p.id, p.status, p.check_in_status, p.late_minutes,
               DATE_FORMAT(sp.tanggal, '%d %b %Y') AS tgl,
               TIME_FORMAT(p.waktu_scan, '%H:%i') AS jam,
               COALESCE(mp.nama_mapel, sp.jam_pelajaran, 'Presensi Pembelajaran') AS mapel,
               COALESCE(u.name, 'Guru Pengampu') AS guru,
               CAST(p.check_in_distance AS DOUBLE) AS distance,
               p.check_in_photo,
               CAST(p.check_in_lat AS DOUBLE) AS lat,
               CAST(p.check_in_lng AS DOUBLE) AS lng
        FROM presensi p
        JOIN sesi_presensi sp ON p.sesi_presensi_id = sp.id
        LEFT JOIN mata_pelajarans mp ON sp.mapel_id = mp.id
        LEFT JOIN users u ON sp.guru_id = u.id
        WHERE p.siswa_id = ?
        ORDER BY p.id DESC
        LIMIT 20
        "#,
    )
    .bind(user_id)
    .fetch_all(&state.pool)
    .await
    .map_err(|_| db_err())?;

    let mut history: Vec<Value> = Vec::with_capacity(history_rows.len());
    for row in history_rows {
        let status: String = row.get("status");
        let jam = if status.eq_ignore_ascii_case("hadir") {
            row.try_get::<Option<String>, _>("jam")
                .ok()
                .flatten()
                .unwrap_or_else(|| "-".to_string())
        } else {
            "-".to_string()
        };
        history.push(json!({
            "id": row.get::<u64, _>("id"),
            "status": status,
            "check_in_status": row.try_get::<Option<String>, _>("check_in_status").ok().flatten().unwrap_or_else(|| "ONTIME".to_string()),
            "late_minutes": row.try_get::<u32, _>("late_minutes").unwrap_or(0),
            "tanggal": row.try_get::<Option<String>, _>("tgl").ok().flatten().unwrap_or_default(),
            "jam": jam,
            "mapel": row.get::<String, _>("mapel"),
            "guru": row.get::<String, _>("guru"),
            "distance": row.try_get::<Option<f64>, _>("distance").ok().flatten(),
            "photo": row.try_get::<Option<String>, _>("check_in_photo").ok().flatten(),
            "latitude": row.try_get::<Option<f64>, _>("lat").ok().flatten(),
            "longitude": row.try_get::<Option<f64>, _>("lng").ok().flatten()
        }));
    }

    // 6. Weekly schedule (jadwal_pelajarans)
    let mut schedule: Vec<Value> = Vec::new();
    if let Some(kid) = user.kelas_id {
        let sched_rows = sqlx::query(
            r#"
            SELECT hari, jam_ke,
                   TIME_FORMAT(jam_mulai, '%H:%i') AS jam_mulai,
                   TIME_FORMAT(jam_selesai, '%H:%i') AS jam_selesai,
                   nama_guru, nama_mapel, ruang
            FROM jadwal_pelajarans
            WHERE kelas_id = ?
            ORDER BY FIELD(hari, 'senin', 'selasa', 'rabu', 'kamis', 'jumat', 'sabtu'), jam_ke ASC
            "#,
        )
        .bind(kid)
        .fetch_all(&state.pool)
        .await
        .map_err(|_| db_err())?;

        for row in sched_rows {
            let mapel: String = row.get("nama_mapel");
            let lower = mapel.to_lowercase();
            let is_break = lower.contains("istirahat")
                || lower.contains("sholat")
                || lower.contains("ibadah")
                || lower.contains("jumat");
            let jam_ke: u8 = row
                .try_get::<u8, _>("jam_ke")
                .unwrap_or_else(|_| row.try_get::<i32, _>("jam_ke").unwrap_or(0).max(0) as u8);
            schedule.push(json!({
                "hari": row.get::<String, _>("hari"),
                "jam_ke": jam_ke,
                "jam_mulai": row.try_get::<Option<String>, _>("jam_mulai").ok().flatten().unwrap_or_default(),
                "jam_selesai": row.try_get::<Option<String>, _>("jam_selesai").ok().flatten().unwrap_or_default(),
                "mapel": mapel,
                "guru": row.try_get::<Option<String>, _>("nama_guru").ok().flatten().unwrap_or_default(),
                "ruangan": row.try_get::<Option<String>, _>("ruang").ok().flatten().unwrap_or_default(),
                "is_break": is_break
            }));
        }
    }

    // 7. Monthly attendance calendar (priority: hadir > izin > sakit > alpa)
    let year = now_wib.year();
    let month = now_wib.month();
    let month_start =
        NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_else(|| now_wib.date_naive());
    let next_month_start = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    }
    .unwrap_or(month_start);
    let days_in_month = (next_month_start - month_start).num_days().max(28) as u32;

    let cal_rows = sqlx::query(
        r#"
        SELECT DAY(sp.tanggal) AS d, p.status
        FROM presensi p
        JOIN sesi_presensi sp ON sp.id = p.sesi_presensi_id
        WHERE p.siswa_id = ? AND sp.tanggal >= ? AND sp.tanggal < ?
        "#,
    )
    .bind(user_id)
    .bind(month_start.format("%Y-%m-%d").to_string())
    .bind(next_month_start.format("%Y-%m-%d").to_string())
    .fetch_all(&state.pool)
    .await
    .map_err(|_| db_err())?;

    let mut day_status: HashMap<u32, String> = HashMap::new();
    for row in cal_rows {
        let day_val = row
            .try_get::<i32, _>("d")
            .or_else(|_| row.try_get::<u32, _>("d").map(|v| v as i32))
            .unwrap_or(0);
        if day_val > 0 {
            let status: String = row.get("status");
            merge_calendar_status(&mut day_status, day_val as u32, &status);
        }
    }

    let today_day = now_wib.day();
    let days: Vec<CalendarDayDto> = (1..=days_in_month)
        .map(|d| CalendarDayDto {
            day: d,
            status: day_status.get(&d).cloned(),
            is_today: d == today_day,
        })
        .collect();

    let total_teman = classmates.len();
    let user_dto = user.to_dto(kelas_nama);
    let has_sesi = active_sesi.is_some();
    let sudah_hadir = attendance_info.is_some();

    Ok(Json(DashboardFullResponse {
        calendar: DashboardCalendarResponse {
            days,
            days_in_month,
            month,
            month_name: now_wib.format("%B %Y").to_string(),
            today_day,
            year,
        },
        geofencing,
        has_sesi,
        jadwal: schedule,
        network,
        presensi_info: attendance_info,
        riwayat: history,
        sesi: active_sesi,
        stats,
        success: true,
        sudah_hadir,
        teman_sekelas: classmates,
        total_teman,
        user: user_dto,
    }))
}

fn calendar_priority(status: &str) -> u8 {
    match status.to_lowercase().as_str() {
        "hadir" => 4,
        "izin" => 3,
        "sakit" => 2,
        "alpa" | "alpha" => 1,
        _ => 0,
    }
}

fn merge_calendar_status(map: &mut HashMap<u32, String>, day: u32, status: &str) {
    let incoming = calendar_priority(status);
    let current = map.get(&day).map(|s| calendar_priority(s)).unwrap_or(0);
    if incoming > current {
        map.insert(day, status.to_string());
    }
}

fn db_err() -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"success": false, "message": "Terjadi kesalahan database."})),
    )
}
