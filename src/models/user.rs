#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, FromRow)]
pub struct UserRow {
    pub id: u64,
    pub name: String,
    pub username: Option<String>,
    pub nisn: Option<String>,
    pub nik: Option<String>,
    pub role: String,
    pub kelas_id: Option<u64>,
    pub face_descriptor: Option<String>,
    pub face_descriptors: Option<String>,
    pub email: Option<String>,
    pub no_hp_ortu: Option<String>,
    pub nama_ortu: Option<String>,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    pub bio: Option<String>,
    pub website: Option<String>,
    pub password: String,
    pub has_changed_password: i64,
}

impl UserRow {
    pub fn has_changed_password(&self) -> bool {
        self.has_changed_password != 0
    }

    /// Mirrors Laravel `User::isFaceEnrolled()`: enrolled if EITHER `face_descriptor`
    /// OR `face_descriptors` contains a non-empty vector.
    pub fn is_face_enrolled(&self) -> bool {
        let primary_ok = self
            .face_descriptor
            .as_deref()
            .map(str::trim)
            .map(|s| !s.is_empty() && s != "[]" && s != "null")
            .unwrap_or(false);
        if primary_ok {
            return true;
        }
        self.face_descriptors
            .as_deref()
            .map(str::trim)
            .map(|s| !s.is_empty() && s != "[]" && s != "null")
            .unwrap_or(false)
    }

    /// Returns the primary stored JSON descriptor string, falling back to the first
    /// element of `face_descriptors` if `face_descriptor` is null/empty.
    pub fn primary_descriptor_json(&self) -> Option<String> {
        if let Some(raw) = self
            .face_descriptor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "[]" && *s != "null")
        {
            return Some(raw.to_string());
        }
        let multi = self.face_descriptors.as_deref()?.trim();
        let parsed: Vec<Vec<f64>> = serde_json::from_str(multi).ok()?;
        let first = parsed.into_iter().find(|v| !v.is_empty())?;
        serde_json::to_string(&first).ok()
    }

    pub fn enrollment_identity(&self) -> String {
        if let Some(nisn) = self
            .nisn
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return nisn.to_string();
        }
        if let Some(nik) = self.nik.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return nik.to_string();
        }
        format!("user_{}", self.id)
    }

    pub fn enrollment_slug(&self) -> String {
        if let Some(u) = self
            .username
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return u.to_string();
        }
        self.name.clone()
    }

    pub fn to_dto(&self, kelas_nama: String) -> UserDto {
        UserDto {
            id: self.id,
            name: self.name.clone(),
            username: self.username.clone().unwrap_or_default(),
            nisn: self.nisn.clone().unwrap_or_default(),
            kelas_id: self.kelas_id,
            kelas_nama,
            avatar: clean_media_path(self.avatar.as_deref()),
            banner: clean_media_path(self.banner.as_deref()),
            bio: self.bio.clone(),
            website: self.website.clone(),
            nama_ortu: self.nama_ortu.clone(),
            no_hp_ortu: self.no_hp_ortu.clone(),
            is_face_enrolled: self.is_face_enrolled(),
            has_changed_password: self.has_changed_password(),
        }
    }
}

/// Normalizes stored avatar/banner relative paths (mirrors Laravel `User::getBannerUrlAttribute`
/// which treats empty string and `"0"` as unset).
pub fn clean_media_path(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty() && *s != "0" && !s.eq_ignore_ascii_case("null"))
        .map(ToString::to_string)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserDto {
    pub id: u64,
    pub name: String,
    pub username: String,
    pub nisn: String,
    pub kelas_id: Option<u64>,
    pub kelas_nama: String,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    pub bio: Option<String>,
    pub website: Option<String>,
    pub nama_ortu: Option<String>,
    pub no_hp_ortu: Option<String>,
    pub is_face_enrolled: bool,
    pub has_changed_password: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_user() -> UserRow {
        UserRow {
            id: 1,
            name: "Budi".into(),
            username: Some("budi".into()),
            nisn: Some("0012345678".into()),
            nik: None,
            role: "siswa".into(),
            kelas_id: Some(1),
            face_descriptor: None,
            face_descriptors: None,
            email: None,
            no_hp_ortu: None,
            nama_ortu: None,
            avatar: None,
            banner: None,
            bio: None,
            website: None,
            password: String::new(),
            has_changed_password: 0,
        }
    }

    #[test]
    fn multi_reference_only_counts_as_enrolled() {
        let mut user = sample_user();
        assert!(!user.is_face_enrolled());
        user.face_descriptors = Some("[[0.1, 0.2, 0.3]]".to_string());
        assert!(user.is_face_enrolled());
        assert_eq!(
            user.primary_descriptor_json().as_deref(),
            Some("[0.1,0.2,0.3]")
        );
    }
}
