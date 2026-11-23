#!/usr/bin/env bash
# Interactive, rollback-safe cutover script: presensi-go.service -> presensi-rust.service (v2.0.0)
# Usage:
#   bash /www/wwwroot/presensi-rust-api/cutover.sh            # Interactive cutover
#   bash /www/wwwroot/presensi-rust-api/cutover.sh --rollback # Instant 1-command rollback to Go
set -euo pipefail

RUST_BIN="/www/wwwroot/presensi-rust-api/target/release/presensi_rust_api"
GO_BIN="/www/wwwroot/presensi-go-api/bin/presensi-go-api"
ENV_FILE="/etc/presensi-go.env"
RUST_UNIT="/etc/systemd/system/presensi-rust.service"
WEB_DIR="/www/wwwroot/presensi.tiksmkn1beringin.my.id"
APK_PATH="/www/wwwroot/presensi-mobile-app/build/app/outputs/flutter-apk/app-release.apk"

if [[ "${1:-}" == "--rollback" ]]; then
  echo "=== ROLLBACK INSTAN: presensi-rust.service -> presensi-go.service ==="
  systemctl disable --now presensi-rust.service || true
  systemctl enable --now presensi-go.service
  sleep 1
  curl -sf http://127.0.0.1:8088/health && echo ""
  systemctl status presensi-go.service --no-pager -l | head -n 12
  echo "Rollback ke Go API selesai."
  exit 0
fi

pause() {
  echo ""
  read -r -p "Tekan [Enter] untuk melanjutkan (atau Ctrl+C untuk batal)..." _
}

echo "=================================================================="
echo "  CUTOVER PRESENSI MOBILE BACKEND: Go API -> Rust API v2 (Axum)  "
echo "=================================================================="
echo "1. Binary Rust v2 : $RUST_BIN"
echo "2. Fallback Go    : $GO_BIN (TETAP DISIMPAN UTUH)"
echo "3. Env rahasia    : $ENV_FILE (tidak dibaca/dicetak ke log)"
echo "4. Rollback cepat : bash $0 --rollback"

test -x "$RUST_BIN" || { echo "ERROR: Binary Rust belum ada di $RUST_BIN"; exit 1; }
test -x "$GO_BIN" || { echo "WARNING: Binary fallback Go tidak ditemukan di $GO_BIN"; }
test -f "$ENV_FILE" || { echo "ERROR: File env $ENV_FILE tidak ditemukan"; exit 1; }

echo ""
echo "[Langkah 1/5] Reload Python face-api (PM2) agar endpoint /check-duplicate & /candidates/upsert aktif"
pause
if command -v pm2 >/dev/null 2>&1; then
  pm2 reload face-api || pm2 restart face-api
  sleep 2
  curl -sf http://127.0.0.1:8005/candidates-stats && echo ""
else
  echo "PM2 tidak ditemukan di PATH; silakan restart layanan face-api secara manual."
fi

echo ""
echo "[Langkah 2/5] Cek & jalankan migrasi Laravel idempoten (kolom users.device_id)"
pause
(cd "$WEB_DIR" && php artisan migrate --pretend)
read -r -p "Jalankan 'php artisan migrate --force'? [y/N] " ans
if [[ "${ans,,}" == "y" ]]; then
  (cd "$WEB_DIR" && php artisan migrate --force)
fi

echo ""
echo "[Langkah 3/5] Pastikan presensi-rust.service menggunakan EnvironmentFile=$ENV_FILE"
pause
if ! grep -q "^EnvironmentFile=$ENV_FILE" "$RUST_UNIT"; then
  cp -a "$RUST_UNIT" "${RUST_UNIT}.bak.$(date +%s)"
  cat > "$RUST_UNIT" <<UNIT
[Unit]
Description=Presensi SMKN 1 Beringin High-Performance Rust API v2
After=network.target mysql.service

[Service]
Type=simple
User=root
WorkingDirectory=/www/wwwroot/presensi-rust-api
EnvironmentFile=$ENV_FILE
Environment=REDIS_URL=redis://127.0.0.1:6379
Environment=APP_LATEST_BUILD=10
ExecStart=$RUST_BIN
Restart=always
RestartSec=2
LimitNOFILE=65535

[Install]
WantedBy=multi-user.target
UNIT
  systemctl daemon-reload
  echo "Unit systemd presensi-rust.service diperbarui (backup disimpan)."
else
  echo "Unit systemd presensi-rust.service sudah memakai EnvironmentFile=$ENV_FILE."
fi

echo ""
echo "[Langkah 4/5] Switch port 8088: presensi-go.service -> presensi-rust.service"
echo "              (Apache proxy /api/v1 -> 127.0.0.1:8088 tidak perlu diubah)"
pause
systemctl stop presensi-go.service
systemctl disable presensi-go.service || true
systemctl enable --now presensi-rust.service
sleep 1

echo "Memverifikasi endpoint kesehatan & konfigurasi..."
if curl -sf http://127.0.0.1:8088/health && echo "" && curl -sf http://127.0.0.1:8088/api/v1/app/config && echo ""; then
  echo "SUKSES: presensi-rust.service aktif dan merespons sehat di port 8088!"
else
  echo "GAGAL! Melakukan rollback otomatis ke presensi-go.service..."
  systemctl disable --now presensi-rust.service || true
  systemctl enable --now presensi-go.service
  exit 1
fi

echo ""
echo "[Langkah 5/5] Verifikasi APK Android v2.1.0+10 siap distribusi"
if [[ -f "$APK_PATH" ]]; then
  ls -lh "$APK_PATH"
  echo "Anda dapat menyalin APK di atas ke direktori unduhan sekolah saat siap merilis ke siswa Android."
else
  echo "APK release tidak ditemukan di $APK_PATH"
fi

echo ""
echo "=================================================================="
echo "  CUTOVER SELESAI! Jika butuh rollback kapan saja:"
echo "  bash $0 --rollback"
echo "=================================================================="
