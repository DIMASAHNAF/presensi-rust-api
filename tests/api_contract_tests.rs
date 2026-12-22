//! End-to-end integration tests for `presensi-rust-api` v2 against an isolated ephemeral
//! MySQL 8.0 test database (`TEST_DATABASE_URL`) and in-process mock `face-api`.
//! NEVER connects to production MySQL or reads production `.env`.

use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
    routing::post,
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use http_body_util::BodyExt;
use image::{ImageBuffer, Rgb};
use presensi_rust_api::{build_router, config::AppConfig, db, state::AppState};
use serde_json::{json, Value};
use std::io::Cursor;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use tower::ServiceExt;

fn tiny_jpeg_bytes() -> Vec<u8> {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_pixel(16, 16, Rgb([120, 180, 220]));
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Jpeg)
        .expect("encode jpeg");
    buf.into_inner()
}

fn tiny_jpeg_b64() -> String {
    STANDARD.encode(tiny_jpeg_bytes())
}

fn unit_vec_512(seed: f64) -> Vec<f64> {
    let mut v = vec![0.0_f64; 512];
    v[0] = seed.cos();
    v[1] = seed.sin();
    v
}

struct MockFaceState {
    duplicate_owner: AtomicUsize,
    upsert_calls: AtomicUsize,
    compare_match: AtomicBool,
}

async fn start_mock_face_api() -> (String, Arc<MockFaceState>) {
    let mstate = Arc::new(MockFaceState {
        duplicate_owner: AtomicUsize::new(0),
        upsert_calls: AtomicUsize::new(0),
        compare_match: AtomicBool::new(true),
    });

    let app = Router::new()
        .route(
            "/compare",
            post({
                let s = mstate.clone();
                move || async move {
                    let matched = s.compare_match.load(Ordering::SeqCst);
                    Json(json!({
                        "success": true,
                        "match": matched,
                        "distance": if matched { 0.32 } else { 1.25 },
                        "confidence": if matched { "very_high" } else { "low" },
                        "reason": if matched { "Wajah dikenali." } else { "Wajah tidak cocok." }
                    }))
                }
            }),
        )
        .route(
            "/enroll",
            post(|| async {
                let d1 = unit_vec_512(0.1);
                let d2 = unit_vec_512(0.12);
                let d3 = unit_vec_512(0.14);
                Json(json!({
                    "success": true,
                    "descriptor_512": d1,
                    "descriptors": [d1, d2, d3],
                    "processed": 3
                }))
            }),
        )
        .route(
            "/check-duplicate",
            post({
                let s = mstate.clone();
                move || async move {
                    let owner = s.duplicate_owner.load(Ordering::SeqCst);
                    if owner > 0 {
                        Json(json!({
                            "success": true,
                            "duplicate": true,
                            "matched_user_id": owner,
                            "distance": 0.42
                        }))
                    } else {
                        Json(json!({
                            "success": true,
                            "duplicate": false,
                            "matched_user_id": null,
                            "distance": null
                        }))
                    }
                }
            }),
        )
        .route(
            "/candidates/upsert",
            post({
                let s = mstate.clone();
                move || async move {
                    s.upsert_calls.fetch_add(1, Ordering::SeqCst);
                    Json(json!({"success": true}))
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock face-api");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), mstate)
}

async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let req = if let Some(b) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(b.to_string()))
            .expect("req")
    } else {
        builder.body(Body::empty()).expect("req")
    };

    let resp = app.clone().oneshot(req).await.expect("oneshot");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&bytes)
        .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes).to_string()}));
    (status, parsed)
}

#[tokio::test]
async fn full_contract_and_sync_fixes_against_isolated_mysql() {
    let Ok(db_url) = std::env::var("TEST_DATABASE_URL") else {
        eprintln!("Skipping DB integration test: TEST_DATABASE_URL not set");
        return;
    };

    let (mock_face_url, face_state) = start_mock_face_api().await;
    let nfs_dir = tempfile::tempdir().expect("temp nfs dir");

    let cfg = AppConfig {
        port: 0,
        database_url: db_url.clone(),
        jwt_secret: "staging-test-jwt-secret-key-only".to_string(),
        fastapi_url: mock_face_url,
        wa_driver: "fonnte".to_string(),
        openwa_url: "http://127.0.0.1:2785".to_string(),
        openwa_api_key: String::new(),
        openwa_session_id: String::new(),
        fonnte_token: String::new(),
        fonnte_endpoint: "http://127.0.0.1:1/noop".to_string(),
        nfs_root: nfs_dir.path().to_str().unwrap().to_string(),
        redis_url: None,
        redis_prefix: String::new(),
        min_app_build: 9,
        latest_app_build: 10,
        max_open_conns: 10,
        max_idle_conns: 2,
        allowed_origins: vec!["https://presensi.smknegeri1beringin.sch.id".to_string()],
    };

    let pool = db::create_pool(&cfg.database_url, 10, 2)
        .await
        .expect("connect test mysql");
    let state = Arc::new(AppState::new(pool.clone(), cfg));
    let app = build_router(state);

    // 1. Health & Public config & Kelas
    let (st, v) = send_json(&app, Method::GET, "/api/v1/app/config", None, &[], None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["min_build"], 9);
    assert_eq!(v["latest_build"], 10);

    let (st, v) = send_json(&app, Method::GET, "/api/v1/kelas", None, &[], None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!v["kelas"].as_array().unwrap().is_empty());

    // 1b. Passwordless onboarding: only with the exact NISN, never with a public name
    for (identifier, expected) in [
        ("0011223344", StatusCode::OK),
        ("Budi Santoso", StatusCode::UNAUTHORIZED),
        ("budisantoso", StatusCode::UNAUTHORIZED),
    ] {
        let (st, res) = send_json(
            &app,
            Method::POST,
            "/api/v1/auth/login",
            None,
            &[("X-Forwarded-For", "10.0.0.9")],
            Some(json!({"nisn": identifier, "password": ""})),
        )
        .await;
        assert_eq!(st, expected, "{identifier}: {res}");
    }

    // 2. Login before password changed (NISN works) -> then change password -> NISN blocked!
    let (st, login_res) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        &[("X-Forwarded-For", "10.0.0.10")],
        Some(json!({"nisn": "0011223344", "password": "0011223344"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "initial login failed: {login_res}");
    let token = login_res["token"].as_str().unwrap().to_string();
    assert_eq!(login_res["user"]["has_changed_password"], false);

    // Scan BEFORE password change MUST be blocked with 403 needs_password
    let (st, res) = send_json(
        &app,
        Method::POST,
        "/api/v1/siswa/scan-wajah",
        Some(&token),
        &[],
        Some(json!({"face_image": tiny_jpeg_b64()})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(res["needs_password"], true);

    // Update password
    let (st, res) = send_json(
        &app,
        Method::POST,
        "/api/v1/siswa/update-password",
        Some(&token),
        &[],
        Some(
            json!({"password": "NewSafePassword99", "password_confirmation": "NewSafePassword99"}),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "update password: {res}");

    // Gap #5 verification: NISN plaintext login MUST now be rejected!
    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        &[("X-Forwarded-For", "10.0.0.11")],
        Some(json!({"nisn": "0011223344", "password": "0011223344"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // New password login succeeds
    let (st, login2) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        &[("X-Forwarded-For", "10.0.0.12")],
        Some(json!({"nisn": "0011223344", "password": "NewSafePassword99"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(login2["user"]["has_changed_password"], true);

    // 3. Enroll wajah + incremental Kiosk upsert
    let img_b64 = tiny_jpeg_b64();
    let (st, enroll_res) = send_json(
        &app,
        Method::POST,
        "/api/v1/siswa/enroll-wajah",
        Some(&token),
        &[],
        Some(json!({
            "face_images": [img_b64, img_b64, img_b64],
            "device_id": "android-device-001"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "enroll failed: {enroll_res}");
    assert!(face_state.upsert_calls.load(Ordering::SeqCst) >= 1);

    // Second enroll attempt MUST be locked 403
    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/siswa/enroll-wajah",
        Some(&token),
        &[],
        Some(json!({"face_images": [img_b64, img_b64, img_b64]})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 4. Gap #1 verification: Scan over pre-existing 'alpa' row (Laravel DashboardController::storeSesi)
    let now_ms = chrono::Utc::now().timestamp_millis() as f64;

    // Fake GPS -> 403
    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/siswa/scan-wajah",
        Some(&token),
        &[("X-Forwarded-For", "192.168.10.25")],
        Some(json!({
            "face_image": img_b64,
            "latitude": 3.586138,
            "longitude": 98.881361,
            "accuracy": 12.0,
            "is_mock": true,
            "gps_timestamp": now_ms,
            "device_id": "android-device-001"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Valid scan over pre-inserted 'alpa' row from a DIFFERENT device (device lock disabled!)
    // and 3m outside polygon edge -> within 5m tolerance!
    let (st, scan_res) = send_json(
        &app,
        Method::POST,
        "/api/v1/siswa/scan-wajah",
        Some(&token),
        &[("X-Forwarded-For", "192.168.10.25")],
        Some(json!({
            "face_image": img_b64,
            "latitude": 3.58703,
            "longitude": 98.8815,
            "accuracy": 15.0,
            "is_mock": false,
            "gps_timestamp": now_ms,
            "device_id": "different-phone-999"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "scan over alpa row failed: {scan_res}");
    assert_eq!(scan_res["status"], "hadir");

    // Duplicate scan same day -> 409 already_attended
    let (st, dup_res) = send_json(
        &app,
        Method::POST,
        "/api/v1/siswa/scan-wajah",
        Some(&token),
        &[("X-Forwarded-For", "192.168.10.25")],
        Some(json!({
            "face_image": img_b64,
            "latitude": 3.586138,
            "longitude": 98.881361,
            "accuracy": 15.0,
            "is_mock": false,
            "gps_timestamp": now_ms,
            "device_id": "android-device-001"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(dup_res["already_attended"], true);

    // 5. Gap #2 verification: Multipart profile update with avatar upload
    let boundary = "----PresensiBoundary77";
    let mut mp_body: Vec<u8> = Vec::new();
    mp_body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"username\"\r\n\r\nbudi_updated\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"bio\"\r\n\r\nSiswa PPLG SMKN 1\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"avatar\"; filename=\"avatar.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
        )
        .as_bytes(),
    );
    mp_body.extend_from_slice(&tiny_jpeg_bytes());
    mp_body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let mp_req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/siswa/profile")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(mp_body))
        .expect("mp req");
    let mp_resp = app.clone().oneshot(mp_req).await.expect("mp oneshot");
    assert_eq!(mp_resp.status(), StatusCode::OK);
    let mp_bytes = mp_resp.into_body().collect().await.unwrap().to_bytes();
    let mp_json: Value = serde_json::from_slice(&mp_bytes).unwrap();
    assert_eq!(mp_json["user"]["username"], "budi_updated");
    let uploaded_avatar = mp_json["user"]["avatar"].as_str().unwrap();
    assert!(uploaded_avatar.contains("/avatar/"));
    assert!(uploaded_avatar.ends_with(".webp"));

    // 6. Student izin submission MUST be disabled (403) per school SOP
    let (st, izin_res) = send_json(
        &app,
        Method::POST,
        "/api/v1/siswa/izin",
        Some(&token),
        &[],
        Some(json!({"jenis": "sakit", "keterangan": "Demam"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "izin should be disabled: {izin_res}"
    );

    // 7. Device endpoints remain backwards-compatible with device lock disabled
    let (st, dev_info) = send_json(
        &app,
        Method::GET,
        "/api/v1/siswa/device",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "device info: {dev_info}");
    assert_eq!(dev_info["bound"], false);

    let (st, reset_res) = send_json(
        &app,
        Method::POST,
        "/api/v1/siswa/device/reset",
        Some(&token),
        &[],
        Some(json!({"password": "NewSafePassword99", "device_id": "android-device-001"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "device reset: {reset_res}");

    // 8. Gap #3 verification: POST /api/v1/auth/register (anti-joki reject + clean success)
    face_state.duplicate_owner.store(2, Ordering::SeqCst);
    let (st, dup_reg) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/register",
        None,
        &[],
        Some(json!({
            "name": "Siswa Joki",
            "username": "siswajoki",
            "nisn": "9988776655",
            "kelas_id": 1,
            "password": "Password123",
            "password_confirmation": "Password123",
            "face_images": [img_b64, img_b64, img_b64]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::UNPROCESSABLE_ENTITY,
        "anti-joki failed: {dup_reg}"
    );

    face_state.duplicate_owner.store(0, Ordering::SeqCst);
    let (st, reg_ok) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/register",
        None,
        &[],
        Some(json!({
            "name": "Siswa Baru",
            "username": "siswabaru",
            "nisn": "9988776655",
            "kelas_id": 1,
            "password": "Password123",
            "password_confirmation": "Password123",
            "face_images": [img_b64, img_b64, img_b64]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "register failed: {reg_ok}");
    assert!(reg_ok["token"].as_str().is_some());

    // 9. Dashboard full, sesi-aktif, riwayat, notifications, telemetry
    let (st, dash) = send_json(
        &app,
        Method::GET,
        "/api/v1/siswa/dashboard-full",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "dashboard-full: {dash}");
    assert_eq!(dash["sudah_hadir"], true);
    assert_eq!(dash["stats"]["hadir"], 1);

    let (st, sesi) = send_json(
        &app,
        Method::GET,
        "/api/v1/siswa/sesi-aktif",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "sesi-aktif: {sesi}");
    assert_eq!(sesi["sudah_hadir"], true);

    let (st, riw) = send_json(
        &app,
        Method::GET,
        "/api/v1/siswa/riwayat?limit=10",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "riwayat: {riw}");
    assert_eq!(riw["riwayat"].as_array().unwrap().len(), 1);

    let (st, notif) = send_json(
        &app,
        Method::GET,
        "/api/v1/siswa/notifications",
        Some(&token),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "notifications: {notif}");
    assert!(notif["notifications"].is_array());

    let (st, tel) = send_json(
        &app,
        Method::POST,
        "/api/v1/telemetry",
        Some(&token),
        &[],
        Some(json!({"kind": "event", "category": "scan", "message": "ok", "app_build": 10, "platform": "android", "app_version": "2.1.0"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "telemetry: {tel}");
}
