#![forbid(unsafe_code)]

use base64::{engine::general_purpose::STANDARD, Engine as _};
use image::ImageReader;
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::process::Command;

use crate::core::storage::{atomic_write_under_root, detect_image_kind, MAX_IMAGE_BYTES};

pub const MAX_SCAN_IMAGE_BYTES: usize = 10 << 20;
pub const MAX_AVATAR_BYTES: usize = 2 << 20;
pub const MAX_BANNER_BYTES: usize = 4 << 20;
const ENROLL_MAX_PIXELS: u64 = 40_000_000;
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn decode_scan_image(encoded: &str) -> Result<(Vec<u8>, &'static str), String> {
    let clean = crate::services::face_service::strip_data_uri(encoded);
    let max_b64 = (MAX_SCAN_IMAGE_BYTES / 3 + 1) * 4 + 8;
    if clean.is_empty() || clean.len() > max_b64 {
        return Err("ukuran foto presensi tidak valid".to_string());
    }
    let data = STANDARD
        .decode(clean)
        .map_err(|_| "format base64 foto presensi tidak valid".to_string())?;
    if data.is_empty() || data.len() > MAX_SCAN_IMAGE_BYTES {
        return Err("ukuran foto presensi tidak valid".to_string());
    }
    let kind = detect_image_kind(&data, MAX_SCAN_IMAGE_BYTES)?;
    if kind != "image/jpeg" && kind != "image/png" {
        return Err("foto presensi harus JPEG atau PNG".to_string());
    }
    Ok((data, kind))
}

pub fn decode_and_normalize_enrollment_jpeg(encoded: &str) -> Result<Vec<u8>, String> {
    let clean = crate::services::face_service::strip_data_uri(encoded);
    let max_b64 = (MAX_IMAGE_BYTES / 3 + 1) * 4 + 8;
    if clean.is_empty() || clean.len() > max_b64 {
        return Err("ukuran foto melebihi batas".to_string());
    }
    let data = STANDARD
        .decode(clean)
        .map_err(|_| "format base64 tidak valid".to_string())?;
    let kind = detect_image_kind(&data, MAX_IMAGE_BYTES)?;
    if kind != "image/jpeg" && kind != "image/png" {
        return Err("format gambar harus JPEG atau PNG".to_string());
    }
    let dims = ImageReader::new(Cursor::new(&data))
        .with_guessed_format()
        .map_err(|_| "gambar tidak dapat dibaca".to_string())?
        .into_dimensions()
        .map_err(|_| "gambar tidak dapat dibaca".to_string())?;
    if dims.0 == 0 || dims.1 == 0 || u64::from(dims.0) * u64::from(dims.1) > ENROLL_MAX_PIXELS {
        return Err("dimensi gambar tidak valid".to_string());
    }
    if kind == "image/jpeg" {
        return Ok(data);
    }
    let img =
        image::load_from_memory(&data).map_err(|_| "gambar tidak dapat dibaca".to_string())?;
    let mut out = Cursor::new(Vec::new());
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
    encoder
        .encode_image(&img)
        .map_err(|_| "gagal mengonversi gambar ke JPEG".to_string())?;
    Ok(out.into_inner())
}

/// Converts a validated JPEG/PNG scan image to resized (<=640w) WebP and writes it atomically
/// under `nfs_root/{relative_path}`. Uses `/usr/bin/cwebp` when present (matching Go/Laravel),
/// with pure-Rust `image` fallback if `cwebp` is absent.
pub async fn persist_scan_photo_webp(
    nfs_root: &str,
    relative_dir: &str,
    filename: &str,
    source_bytes: &[u8],
    kind: &str,
) -> Result<String, String> {
    let ext = mime_to_ext(kind)?;
    let webp_bytes = transcode_to_webp(source_bytes, ext, 640, 75, "gagal membaca gambar presensi").await?;
    atomic_write_under_root(nfs_root, relative_dir, filename, &webp_bytes)
}

/// Validates, resizes, and encodes profile media (`avatar` max 512w q80, `banner` max 1280w q78)
/// into WebP under `nfs_root/{account_folder}/{subdir}/{subdir}_{stamp}_{seq}.webp`.
pub async fn persist_profile_image(
    nfs_root: &str,
    account_folder: &str,
    subdir: &str,
    bytes: &[u8],
    max_bytes: usize,
) -> Result<String, String> {
    let kind = detect_image_kind(bytes, max_bytes)?;
    let ext = mime_to_ext(kind)?;
    let (max_width, quality) = if subdir == "banner" { (1280, 78) } else { (512, 80) };

    let webp_bytes = transcode_to_webp(bytes, ext, max_width, quality, "gagal membaca gambar profil").await?;
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stamp = chrono::Utc::now().timestamp_millis();
    let filename = format!("{subdir}_{stamp}_{seq}.webp");
    let rel_dir = format!("{account_folder}/{subdir}");
    atomic_write_under_root(nfs_root, &rel_dir, &filename, &webp_bytes)?;
    Ok(format!("{rel_dir}/{filename}"))
}

fn mime_to_ext(kind: &str) -> Result<&'static str, String> {
    match kind {
        "image/jpeg" => Ok("jpg"),
        "image/png" => Ok("png"),
        "image/webp" => Ok("webp"),
        _ => Err("Format gambar tidak didukung (gunakan JPG, PNG, atau WebP).".to_string()),
    }
}

async fn transcode_to_webp(
    source_bytes: &[u8],
    ext: &str,
    max_width: u32,
    quality: u8,
    decode_err: &'static str,
) -> Result<Vec<u8>, String> {
    let dims = ImageReader::new(Cursor::new(source_bytes))
        .with_guessed_format()
        .map_err(|_| decode_err.to_string())?
        .into_dimensions()
        .map_err(|_| decode_err.to_string())?;
    if dims.0 == 0 || dims.1 == 0 || u64::from(dims.0) * u64::from(dims.1) > ENROLL_MAX_PIXELS {
        return Err("dimensi gambar tidak valid".to_string());
    }

    if Path::new("/usr/bin/cwebp").exists() {
        let needs_resize = dims.0 > max_width;
        if let Ok(webp_bytes) = encode_via_cwebp(source_bytes, ext, quality, needs_resize.then_some(max_width)).await {
            return Ok(webp_bytes);
        }
    }

    let owned = source_bytes.to_vec();
    tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let decoded = image::load_from_memory(&owned).map_err(|_| decode_err.to_string())?;
        let resized = if decoded.width() > max_width {
            let target_h = ((f64::from(max_width) / f64::from(decoded.width()))
                * f64::from(decoded.height()))
            .round()
            .max(1.0) as u32;
            decoded.resize(max_width, target_h, image::imageops::FilterType::Triangle)
        } else {
            decoded
        };
        let mut buf = Cursor::new(Vec::new());
        resized
            .write_to(&mut buf, image::ImageFormat::WebP)
            .map_err(|e| format!("gagal mengonversi foto WebP: {e}"))?;
        Ok(buf.into_inner())
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn encode_via_cwebp(
    source_bytes: &[u8],
    ext: &str,
    quality: u8,
    resize_width: Option<u32>,
) -> Result<Vec<u8>, String> {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_dir = std::env::temp_dir();
    let in_path = tmp_dir.join(format!("presensi-img-in-{pid}-{seq}.{ext}"));
    let out_path = tmp_dir.join(format!("presensi-img-out-{pid}-{seq}.webp"));

    tokio::fs::write(&in_path, source_bytes)
        .await
        .map_err(|e| e.to_string())?;

    let mut cmd = Command::new("/usr/bin/cwebp");
    cmd.args(["-quiet", "-q", &quality.to_string(), "-metadata", "exif"]);
    if let Some(w) = resize_width {
        cmd.args(["-resize", &w.to_string(), "0"]);
    }
    let status = cmd
        .arg(&in_path)
        .arg("-o")
        .arg(&out_path)
        .output()
        .await;

    let _ = tokio::fs::remove_file(&in_path).await;
    let output = status.map_err(|e| e.to_string())?;
    if !output.status.success() {
        let _ = tokio::fs::remove_file(&out_path).await;
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let bytes = tokio::fs::read(&out_path)
        .await
        .map_err(|e| e.to_string())?;
    let _ = tokio::fs::remove_file(&out_path).await;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb, Rgba};

    #[tokio::test]
    async fn profile_images_always_transcode_and_resize_to_webp() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_str().unwrap();

        let big_avatar: ImageBuffer<Rgb<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(900, 900, Rgb([40, 120, 210]));
        let mut av_buf = Cursor::new(Vec::new());
        big_avatar
            .write_to(&mut av_buf, image::ImageFormat::Jpeg)
            .unwrap();

        let rel_av = persist_profile_image(
            root,
            "accounts/001_test",
            "avatar",
            &av_buf.into_inner(),
            MAX_AVATAR_BYTES,
        )
        .await
        .expect("persist avatar");
        assert!(rel_av.ends_with(".webp"), "expected .webp path: {rel_av}");
        let av_bytes = std::fs::read(dir.path().join(&rel_av)).unwrap();
        assert_eq!(detect_image_kind(&av_bytes, MAX_AVATAR_BYTES).unwrap(), "image/webp");
        let av_dims = ImageReader::new(Cursor::new(&av_bytes))
            .with_guessed_format()
            .unwrap()
            .into_dimensions()
            .unwrap();
        assert_eq!(av_dims, (512, 512));

        let big_banner: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(1920, 960, Rgba([20, 60, 140, 255]));
        let mut bn_buf = Cursor::new(Vec::new());
        big_banner
            .write_to(&mut bn_buf, image::ImageFormat::Png)
            .unwrap();

        let rel_bn = persist_profile_image(
            root,
            "accounts/001_test",
            "banner",
            &bn_buf.into_inner(),
            MAX_BANNER_BYTES,
        )
        .await
        .expect("persist banner");
        assert!(rel_bn.ends_with(".webp"), "expected .webp path: {rel_bn}");
        let bn_bytes = std::fs::read(dir.path().join(&rel_bn)).unwrap();
        assert_eq!(detect_image_kind(&bn_bytes, MAX_BANNER_BYTES).unwrap(), "image/webp");
        let bn_dims = ImageReader::new(Cursor::new(&bn_bytes))
            .with_guessed_format()
            .unwrap()
            .into_dimensions()
            .unwrap();
        assert_eq!(bn_dims, (1280, 640));
    }
}
