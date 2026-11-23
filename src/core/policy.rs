//! Verified by `rust-anything gate` against `presensi-go-api/internal/policy` (831/831 cases),
//! with `check_in_wib` aligned to Web Laravel `AttendanceService::calculateLate` (diffMinutes > 0).

#![forbid(unsafe_code)]

use chrono::{DateTime, FixedOffset, NaiveTime, Timelike};

fn equal_fold_kelas(s: &str) -> bool {
    let mut chars = s.chars();
    for target in ['k', 'e', 'l', 'a', 's'] {
        let Some(c) = chars.next() else {
            return false;
        };
        let folded = match c {
            '\u{212A}' => 'k',
            other => other.to_ascii_lowercase(),
        };
        if folded != target {
            return false;
        }
    }
    chars.next().is_none()
}

pub fn attendance_allowed(
    session_type: &str,
    attended_today: bool,
    attended_session: bool,
) -> bool {
    if equal_fold_kelas(session_type) {
        !attended_today && !attended_session
    } else {
        !attended_session
    }
}

pub fn storage_account_path(identifier: &str, slug: &str) -> String {
    let safe_id = sanitize_path_part(identifier);
    let lower: String = slug
        .trim()
        .chars()
        .map(|c| match c {
            '.' | ' ' | '/' | '\\' => '_',
            '\u{0130}' => 'i',
            '\u{03A3}' => 'σ',
            other => other.to_lowercase().next().unwrap_or(other),
        })
        .collect();
    let clean_slug = if lower.is_empty() {
        "siswa".to_string()
    } else {
        lower
    };
    format!("accounts/{safe_id}_{clean_slug}")
}

pub fn sanitize_path_part(value: &str) -> String {
    value.trim().replace("..", "_").replace(['/', '\\'], "_")
}

pub fn parse_clock_time(value: &str) -> Option<NaiveTime> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    NaiveTime::parse_from_str(trimmed, "%H:%M:%S")
        .or_else(|_| NaiveTime::parse_from_str(trimmed, "%H:%M"))
        .ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckInResult {
    pub status: String,
    pub late_minutes: u32,
    pub message: String,
    pub scan_time: String,
}

/// Evaluates attendance check-in status & lateness in WIB with 100% parity with
/// Laravel `AttendanceService::calculateLate`: `LATE` only when completed minutes
/// past threshold (`diff_minutes > 0`), so `07:30:45` is `ONTIME` and `07:31:00` is `LATE (1 menit)`.
pub fn check_in_wib(
    now_wib: DateTime<FixedOffset>,
    school_start: &str,
    lesson_start: Option<&str>,
) -> CheckInResult {
    let threshold_time = lesson_start
        .and_then(parse_clock_time)
        .or_else(|| parse_clock_time(school_start))
        .unwrap_or_else(|| {
            NaiveTime::from_hms_opt(7, 30, 0).expect("07:30:00 is a valid clock time")
        });

    let now_secs = i64::from(now_wib.num_seconds_from_midnight());
    let threshold_secs = i64::from(threshold_time.num_seconds_from_midnight());
    let diff_minutes = if now_secs > threshold_secs {
        ((now_secs - threshold_secs) / 60) as u32
    } else {
        0
    };

    let scan_time = now_wib.format("%H:%M:%S").to_string();
    if diff_minutes > 0 {
        CheckInResult {
            status: "LATE".to_string(),
            late_minutes: diff_minutes,
            message: format!("Presensi BERHASIL dicatat (Terlambat {diff_minutes} menit)."),
            scan_time,
        }
    } else {
        CheckInResult {
            status: "ONTIME".to_string(),
            late_minutes: 0,
            message: "Presensi BERHASIL dicatat (Tepat Waktu)!".to_string(),
            scan_time,
        }
    }
}

pub fn gps_fresh(now_millis: i64, gps_timestamp_millis: f64) -> bool {
    if !gps_timestamp_millis.is_finite() || gps_timestamp_millis <= 0.0 {
        return false;
    }
    let delta = (now_millis as f64) - gps_timestamp_millis;
    delta.abs() <= 300_000.0 && (gps_timestamp_millis - (now_millis as f64)) <= 30_000.0
}

pub fn gps_accuracy_ok(accuracy: Option<f64>, max_tolerance: f64) -> bool {
    match accuracy {
        Some(a) => a.is_finite() && a > 0.0 && a <= max_tolerance,
        None => false,
    }
}

pub fn wib_offset() -> FixedOffset {
    FixedOffset::east_opt(7 * 3600).expect("UTC+7 offset is valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn check_in_matches_laravel_diff_minutes_gt_zero() {
        let wib = wib_offset();
        let at_0730_45 = wib.with_ymd_and_hms(2026, 11, 23, 7, 30, 45).unwrap();
        let res_ontime = check_in_wib(at_0730_45, "07:30", None);
        assert_eq!(res_ontime.status, "ONTIME");
        assert_eq!(res_ontime.late_minutes, 0);

        let at_0731_00 = wib.with_ymd_and_hms(2026, 11, 23, 7, 31, 0).unwrap();
        let res_late = check_in_wib(at_0731_00, "07:30", None);
        assert_eq!(res_late.status, "LATE");
        assert_eq!(res_late.late_minutes, 1);

        let at_0815_30 = wib.with_ymd_and_hms(2026, 11, 23, 8, 15, 30).unwrap();
        let res_lesson = check_in_wib(at_0815_30, "07:30", Some("08:15:00"));
        assert_eq!(res_lesson.status, "ONTIME");
    }

    #[test]
    fn attendance_allowed_and_account_path() {
        assert!(attendance_allowed("kelas", false, false));
        assert!(!attendance_allowed("KELAS", true, false));
        assert!(attendance_allowed("mapel", true, false));
        assert_eq!(
            storage_account_path("0012345678", "Budi.Santoso Jr"),
            "accounts/0012345678_budi_santoso_jr"
        );
    }
}
