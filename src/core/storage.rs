//! Verified by `rust-anything gate` against `presensi-go-api/pkg/storage` (159/159 cases).

#![forbid(unsafe_code)]

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_IMAGE_BYTES: usize = 5 << 20;
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn clean_path(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    let rooted = path.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(&last) = out.last() {
                    if last != ".." {
                        out.pop();
                    } else if !rooted {
                        out.push("..");
                    }
                } else if !rooted {
                    out.push("..");
                }
            }
            normal => out.push(normal),
        }
    }
    if out.is_empty() {
        if rooted {
            "/".to_string()
        } else {
            ".".to_string()
        }
    } else if rooted {
        format!("/{}", out.join("/"))
    } else {
        out.join("/")
    }
}

fn base_name(path: &str) -> &str {
    if path.is_empty() {
        return ".";
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/";
    }
    match trimmed.rsplit_once('/') {
        Some((_, base)) => base,
        None => trimmed,
    }
}

fn join_clean(a: &str, b: &str) -> String {
    let mut parts = Vec::new();
    if !a.is_empty() {
        parts.push(a);
    }
    if !b.is_empty() {
        parts.push(b);
    }
    if parts.is_empty() {
        return String::new();
    }
    clean_path(&parts.join("/"))
}

pub fn detect_image_kind(buf: &[u8], max_bytes: usize) -> Result<&'static str, String> {
    if buf.is_empty() || buf.len() > max_bytes {
        return Err("ukuran gambar melebihi batas".to_string());
    }
    let is_jpeg = buf.len() >= 3 && buf[0] == 0xff && buf[1] == 0xd8 && buf[2] == 0xff;
    let is_png = buf.len() >= 8 && &buf[..8] == b"\x89PNG\r\n\x1a\n";
    let is_webp = buf.len() >= 12 && &buf[..4] == b"RIFF" && &buf[8..12] == b"WEBP";

    if is_jpeg {
        if !buf.ends_with(&[0xff, 0xd9]) {
            return Err("data JPEG tidak lengkap".to_string());
        }
        return Ok("image/jpeg");
    }
    if is_png {
        if !buf.windows(4).any(|w| w == b"IEND") {
            return Err("data PNG tidak lengkap".to_string());
        }
        return Ok("image/png");
    }
    if is_webp {
        return Ok("image/webp");
    }
    Err("format gambar harus JPEG, PNG, atau WebP".to_string())
}

pub fn atomic_write_under_root(
    root: &str,
    relative_dir: &str,
    filename: &str,
    bytes: &[u8],
) -> Result<String, String> {
    if base_name(filename) != filename || filename == "." || filename.contains("..") {
        return Err("nama file tidak valid".to_string());
    }
    let clean_root = clean_path(root);
    let dir = clean_path(&join_clean(&clean_root, relative_dir));
    let base = format!("{clean_root}/");
    if dir != clean_root && !dir.starts_with(&base) {
        return Err("jalur penyimpanan di luar root".to_string());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o750);
    builder.create(&dir).map_err(|e| e.to_string())?;

    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".presensi-{}-{seq}.tmp", std::process::id());
    let tmp_path = Path::new(&dir).join(tmp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .map_err(|e| e.to_string())?;
    let write_res = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }
    let target = join_clean(&dir, filename);
    if let Err(err) = fs::rename(&tmp_path, &target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }
    Ok(target)
}

pub fn write_enrollment_jpeg(
    root: &str,
    relative_dir: &str,
    filename: &str,
    bytes: &[u8],
) -> Result<String, String> {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return Err("ukuran foto tidak valid".to_string());
    }
    let kind = detect_image_kind(bytes, MAX_IMAGE_BYTES)?;
    if kind != "image/jpeg" {
        return Err("foto enrollment harus JPEG".to_string());
    }
    atomic_write_under_root(root, relative_dir, filename, bytes)
}

pub fn remove_relative_under_root(root: &str, relative: &str) {
    let trimmed = relative.trim().trim_start_matches('/');
    if trimmed.is_empty() || trimmed == "0" || trimmed.contains("..") {
        return;
    }
    let clean_root = clean_path(root);
    let target = clean_path(&join_clean(&clean_root, trimmed));
    let base = format!("{clean_root}/");
    if target.starts_with(&base) {
        let _ = fs::remove_file(target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_and_writes_jpeg() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().to_str().unwrap();
        let jpg = [
            0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0xff, 0xd9,
        ];
        assert!(write_enrollment_jpeg(root, "a", "../evil.jpg", &jpg).is_err());
        assert!(write_enrollment_jpeg(root, "../etc", "ok.jpg", &jpg).is_err());
        let saved = write_enrollment_jpeg(root, "accounts/1", "p.jpg", &jpg).expect("save");
        assert!(Path::new(&saved).exists());
        remove_relative_under_root(root, "accounts/1/p.jpg");
        assert!(!Path::new(&saved).exists());
    }
}
