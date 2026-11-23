<div align="center">

  <!-- SVG HERO LOGO & TITLE -->
  <svg width="100%" height="160" viewBox="0 0 900 160" xmlns="http://www.w3.org/2000/svg">
    <defs>
      <linearGradient id="bgGrad" x1="0%" y1="0%" x2="100%" y2="100%">
        <stop offset="0%" stop-color="#0f172a"/>
        <stop offset="50%" stop-color="#1e1b4b"/>
        <stop offset="100%" stop-color="#090d16"/>
      </linearGradient>
      <linearGradient id="rustGrad" x1="0%" y1="0%" x2="100%" y2="0%">
        <stop offset="0%" stop-color="#f97316"/>
        <stop offset="50%" stop-color="#ea580c"/>
        <stop offset="100%" stop-color="#c2410c"/>
      </linearGradient>
      <linearGradient id="accentGrad" x1="0%" y1="0%" x2="100%" y2="0%">
        <stop offset="0%" stop-color="#38bdf8"/>
        <stop offset="100%" stop-color="#818cf8"/>
      </linearGradient>
      <filter id="glow" x="-20%" y="-20%" width="140%" height="140%">
        <feGaussianBlur stdDeviation="4" result="blur"/>
        <feComposite in="SourceGraphic" in2="blur" operator="over"/>
      </filter>
    </defs>
    <rect width="900" height="160" rx="16" fill="url(#bgGrad)" stroke="#334155" stroke-width="1.5"/>
    <g transform="translate(40, 32)">
      <!-- Rust Gear Icon -->
      <circle cx="48" cy="48" r="42" fill="none" stroke="url(#rustGrad)" stroke-width="4" stroke-dasharray="8 4"/>
      <circle cx="48" cy="48" r="32" fill="#18181b" stroke="#f97316" stroke-width="2"/>
      <path d="M48 24 L52 32 L44 32 Z M48 72 L52 64 L44 64 Z M24 48 L32 52 L32 44 Z M72 48 L64 52 L64 44 Z" fill="#f97316"/>
      <circle cx="48" cy="48" r="14" fill="url(#rustGrad)"/>
      <text x="48" y="54" font-family="monospace" font-size="16" font-weight="900" fill="#ffffff" text-anchor="middle">R</text>
    </g>
    <!-- Text Elements -->
    <text x="160" y="58" font-family="system-ui, -apple-system, sans-serif" font-size="28" font-weight="800" fill="#f8fafc" letter-spacing="0.5">
      PRESENSI RUST API <tspan fill="url(#rustGrad)">v2.0.0</tspan>
    </text>
    <text x="160" y="86" font-family="system-ui, -apple-system, sans-serif" font-size="15" font-weight="500" fill="url(#accentGrad)">
      SMK Negeri 1 Beringin • High-Performance Async Attendance Microservice
    </text>
    <text x="160" y="112" font-family="monospace" font-size="12" fill="#94a3b8">
      Ported &amp; Contract-Verified via rust-anything v3.3.0 | Axum 0.7 | SQLx 0.7 | Zero Unsafe
    </text>
    <!-- Live Status Pill -->
    <g transform="translate(740, 28)">
      <rect width="120" height="30" rx="15" fill="#064e3b" stroke="#059669" stroke-width="1.5"/>
      <circle cx="756" cy="43" r="5" fill="#10b981" filter="url(#glow)"/>
      <text x="770" y="48" font-family="monospace" font-size="11" font-weight="700" fill="#6ee7b7">PORT 8088</text>
    </g>
  </svg>

  <p align="center" style="margin-top: 14px; margin-bottom: 14px;">
    <a href="#"><img src="https://img.shields.io/badge/Rust-2024_Edition-DEA584?style=for-the-badge&logo=rust&logoColor=black" alt="Rust 2024"></a>
    <a href="#"><img src="https://img.shields.io/badge/Axum-0.7.7-E05D44?style=for-the-badge&logo=rust&logoColor=white" alt="Axum"></a>
    <a href="#"><img src="https://img.shields.io/badge/SQLx-0.7_Async_MySQL-00758F?style=for-the-badge&logo=mysql&logoColor=white" alt="SQLx"></a>
    <a href="#"><img src="https://img.shields.io/badge/rust--anything-262%2F262_Passed_(100%25)-10B981?style=for-the-badge&logo=checkmarx&logoColor=white" alt="rust-anything"></a>
    <a href="#"><img src="https://img.shields.io/badge/Safety-%23!%5Bforbid(unsafe__code)%5D-0284C7?style=for-the-badge&logo=shield&logoColor=white" alt="Zero Unsafe"></a>
    <a href="#"><img src="https://img.shields.io/badge/Tokio-Multi--Threaded-4F46E5?style=for-the-badge&logo=tokio&logoColor=white" alt="Tokio"></a>
  </p>

  <p align="center">
    <strong>Engine microservice backend presensi siswa generasi kedua (v2) untuk SMKN 1 Beringin, menggantikan Go API dengan performa ultra-tinggi, memory footprint hemat (~13MB), zero runtime panics, dan sinkronisasi 100% terhadap ekosistem Web Laravel 12 &amp; Mobile Flutter APK.</strong>
  </p>
</div>

---

## 🏛 Arsitektur Sistem & Data Flow

```
                                  ┌───────────────────────────────┐
                                  │   Android Siswa (Flutter)     │
                                  │   APK Release v2.1.0+10       │
                                  └───────────────┬───────────────┘
                                                  │ HTTPS / JSON & Multipart
                                                  ▼ (Port 8088 / Apache Proxy)
┌──────────────────────────────────────────────────────────────────────────────────────────────────┐
│                             PRESENSI RUST API v2 (Axum + SQLx)                                   │
│                                                                                                  │
│  ┌───────────────────────┐  ┌──────────────────────┐  ┌───────────────────────────────────────┐  │
│  │   Auth & Middleware   │  │    Scan & Presensi   │  │        Face & Media Pipeline          │  │
│  │  - JWT HS256 Verify   │  │  - FOR UPDATE Lock   │  │  - 0.85 Anti-Joki Face Duplicate      │  │
│  │  - Device ID Locking  │  │  - ON DUPLICATE KEY  │  │  - Fast Kiosk Candidates Sync         │  │
│  │  - Client IP & Limit  │  │  - 5m Polygon Margin │  │  - Avatar/Banner Upload & NFS Clean   │  │
│  │  - Password Policy    │  │  - School WiFi Allow │  │  - Base64 / Multipart Parsing         │  │
│  └───────────────────────┘  └──────────────────────┘  └───────────────────────────────────────┘  │
└──────────────┬──────────────────────────┬─────────────────────────────┬──────────────────────────┘
               │                          │                             │
               ▼                          ▼                             ▼
┌──────────────────────────────┐ ┌───────────────────┐ ┌───────────────────────────────────────────┐
│       MySQL 8.0 Engine       │ │   Redis Server    │ │         Python face-api (:8005)           │
│   (Shared dgn Laravel Web)   │ │  - Rate Limiting  │ │  - POST /check-duplicate (0.85 threshold) │
│ - users (device_id, roles)   │ │  - Hadir Cache    │ │  - POST /candidates/upsert (Kiosk Gate)   │
│ - presensi (status, GPS, img)│ │    Invalidation   │ │  - ArcFace 512-D ONNX + YuNet + MiniFAS   │
│ - sesi_presensi, mapel, kelas│ └───────────────────┘ └───────────────────────────────────────────┘
```

---

## ⚡ Fitur Utama & Celah Sinkronisasi yang Ditutup (Gap-Closing)

| Fitur / Modul | Implementasi di Rust API v2 | Dampak & Proteksi |
| :--- | :--- | :--- |
| **Atomic Attendance Scan** | `SELECT ... FOR UPDATE` + `INSERT INTO presensi ... ON DUPLICATE KEY UPDATE` di `scan_handler.rs` | Menghilangkan **MySQL Error 1062** ketika admin Laravel sudah pre-insert data absen berstatus `'alpa'`. Data otomatis ter-update menjadi `'hadir'`. |
| **Anti-Joki Biometrik** | Panggilan ke Python `face-api` `POST /check-duplicate` (threshold `0.85`) + fallback SQL vector math | Mencegah 1 wajah siswa didaftarkan oleh siswa lain di akun yang berbeda. |
| **Kiosk Gerbang Instant Sync** | `POST /candidates/upsert` otomatis dipanggil saat registrasi atau enroll wajah di mobile | Siswa yang baru enroll/daftar langsung dikenali di Kiosk Gerbang sekolah tanpa perlu reload backend manual. |
| **Geofencing & Toleransi GPS** | Ray-casting Point-in-Polygon + `5.0m edge tolerance` + Fallback WiFi Sekolah (akurasi GPS s/d 150m) | Siswa di tepi gerbang atau di dalam gedung dengan sinyal GPS lemah tetap dapat absen secara sah bila terhubung WiFi resmi sekolah. |
| **Aturan Keterlambatan** | Sesuai Laravel Web: jam masuk `07:30 WIB`, telat hanya jika `diff_minutes > 0` | Paritas 100% dengan aturan web sekolah. Siswa hadir tepat 07:30 dihitung tepat waktu. |
| **Bebas Kunci Perangkat** | Kunci `device_id` dinonaktifkan sesuai kebijakan sekolah (endpoint `/siswa/device` tetap kompatibel) | Siswa yang tidak membawa HP tetap bisa login & absen memakai HP teman/sekolah dengan proteksi biometrik Face ID, tanpa perlu migrasi skema DB. |
| **Proteksi Onboarding Siswa** | Blokir bypass NISN di `auth_service.rs` bila `password_changed_at` sudah terisi | Mencegah akun diambil alih menggunakan NISN default setelah password diganti. |
| **Upload Profil & NFS Cleanup** | Dukungan `multipart/form-data` (Avatar ≤ 2MB, Banner ≤ 4MB) & penghapusan file lama di NFS | Penyimpanan NFS `/mnt/nfs/data-presensi` rapi tanpa file zombie. |
| **Kebijakan Izin/Sakit** | `POST /api/v1/siswa/izin` mengembalikan `HTTP 403 Forbidden` | Izin/sakit dikelola secara tertib oleh Orang Tua & Wali Kelas via portal Web. |

---

## 📋 Spesifikasi Endpoint API

Semua endpoint dilayani melalui prefix `/api/v1/` dengan header `Authorization: Bearer <JWT>` (kecuali endpoint publik/login):

```
├── Public & System
│   ├── GET  /health                        # Health check status API (uptime, db, redis)
│   ├── GET  /api/v1/app/config             # Konfigurasi aplikasi, versi, geofencing, & wifi
│   └── GET  /api/v1/time                   # Waktu server resmi (WIB)
│
├── Authentication
│   ├── POST /api/v1/auth/login             # Login NISN/Username + Password + Device ID binding
│   ├── POST /api/v1/auth/register          # Pendaftaran mandiri siswa + 5-pose enroll + anti-joki
│   ├── POST /api/v1/auth/refresh           # Refresh token JWT
│   ├── POST /api/v1/auth/reset-device-req  # Permintaan reset device via WhatsApp OTP Fonnte
│   └── POST /api/v1/auth/reset-device-ver  # Verifikasi OTP reset device
│
├── Presensi & Sesi Siswa
│   ├── GET  /api/v1/siswa/dashboard-full   # Payload lengkap dashboard, statistik, & riwayat
│   ├── GET  /api/v1/siswa/sesi-aktif       # Sesi kelas hari ini, status buka/tutup
│   ├── POST /api/v1/presensi/scan          # Transaksi scan wajah, GPS haversine/polygon, anti-mock
│   └── POST /api/v1/siswa/enroll-face      # Perekaman 5-pose embedding wajah & sync Kiosk
│
├── Profil & Perangkat
│   ├── GET  /api/v1/siswa/profile          # Detail akun siswa, avatar, banner, face status
│   ├── POST /api/v1/siswa/profile/update   # Multipart (avatar, banner) atau JSON nama/username
│   ├── GET  /api/v1/siswa/device/info      # Info perangkat terdaftar & status kunci
│   └── POST /api/v1/siswa/device/reset     # Reset perangkat mandiri
│
└── Telemetri & Notifikasi
    ├── POST /api/v1/telemetry/device-drift # Sinkronisasi jam HP siswa vs NTP server
    ├── POST /api/v1/telemetry/offline-sync # Sinkronisasi antrean absen offline terenkripsi
    ├── POST /api/v1/telemetry/heartbeat    # Heartbeat lokasi & jaringan
    └── GET  /api/v1/siswa/notifications    # Notifikasi presensi & pengumuman sekolah
```

---

## 🔬 Hasil Verifikasi & Quality Assurance

Eksekusi jaminan kualitas menggunakan toolchain resmi `rust-anything v3.3.0` dan test suite komprehensif:

```bash
# 1. Format & Linter Tanpa Peringatan
cargo fmt --check
cargo clippy --all-targets -- -D warnings
# Output: 0 warnings, formatting clean

# 2. Unit Tests
cargo test --lib
# Output: 13 passed, 0 failed

# 3. Integration Contract Test (MySQL 8.0 Staging Terisolasi)
cargo test --test api_contract_tests
# Output: 1 passed (16 endpoint contracts verified)

# 4. rust-anything Whole-App Replay (Go API vs Rust API v2)
rust-anything app replay --build target/release/presensi_rust_api
# Output: 262/262 cases passed (100.0% contract match)
```

---

## 🚀 Panduan Cutover & Rollback Instan

Skrip automasi cutover produksi telah disediakan di [cutover.sh](cutover.sh):

```bash
# Jalankan cutover interaktif (reload face-api, migrasi db, update systemd, switch port 8088):
bash /www/wwwroot/presensi-rust-api/cutover.sh

# Jika sewaktu-waktu membutuhkan rollback instan ke Go API:
bash /www/wwwroot/presensi-rust-api/cutover.sh --rollback
```

### Konfigurasi Systemd (`/etc/systemd/system/presensi-rust.service`)

```ini
[Unit]
Description=Presensi SMKN 1 Beringin High-Performance Rust API v2
After=network.target mysql.service

[Service]
Type=simple
User=root
WorkingDirectory=/www/wwwroot/presensi-rust-api
EnvironmentFile=/etc/presensi-go.env
Environment=REDIS_URL=redis://127.0.0.1:6379
Environment=APP_LATEST_BUILD=10
ExecStart=/www/wwwroot/presensi-rust-api/target/release/presensi_rust_api
Restart=always
RestartSec=2
LimitNOFILE=65535

[Install]
WantedBy=multi-user.target
```

---

<div align="center">
  <sub>Dikembangkan dengan ❤️ untuk kemajuan teknologi digitalisasi presensi SMK Negeri 1 Beringin.</sub>
</div>
