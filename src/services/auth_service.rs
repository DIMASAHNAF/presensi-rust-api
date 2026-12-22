#![forbid(unsafe_code)]

/// Mirrors Laravel `AuthController`:
/// - Non-student accounts (`guru`, `walikelas`, `bk`, `admin`, `superadmin`) ALWAYS require
///   a non-empty password verified via bcrypt (never eligible for blank-password onboarding).
/// - For `siswa`: once `has_changed_password` is true, ONLY bcrypt verification against `hash`
///   is permitted (NISN plaintext fallback and empty password are strictly rejected).
/// - For `siswa` before setting a custom password (`has_changed_password == false`), bcrypt match
///   or exact NISN match are accepted. Empty input (onboarding flow) is accepted only when the
///   account was looked up by NISN: names and usernames are visible to classmates.
pub fn login_password_allowed(
    role: &str,
    hash: &str,
    nisn: Option<&str>,
    has_changed_password: bool,
    identifier: &str,
    input: &str,
) -> bool {
    let trimmed = input.trim();
    if !role.trim().eq_ignore_ascii_case("siswa") {
        if trimmed.is_empty() {
            return false;
        }
        return bcrypt::verify(trimmed, hash).unwrap_or(false);
    }

    if has_changed_password {
        if trimmed.is_empty() {
            return false;
        }
        return bcrypt::verify(trimmed, hash).unwrap_or(false);
    }

    let nisn = nisn.map(str::trim).filter(|s| !s.is_empty());
    if trimmed.is_empty() {
        return nisn == Some(identifier.trim());
    }
    if bcrypt::verify(trimmed, hash).unwrap_or(false) {
        return true;
    }
    nisn == Some(trimmed)
}

/// Device reset always requires a non-empty credential and NEVER accepts NISN fallback
/// after `has_changed_password` is true.
pub fn device_reset_password_allowed(
    hash: &str,
    nisn: Option<&str>,
    has_changed_password: bool,
    input: &str,
) -> bool {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return false;
    }
    if bcrypt::verify(trimmed, hash).unwrap_or(false) {
        return true;
    }
    if has_changed_password {
        return false;
    }
    nisn.map(str::trim) == Some(trimmed)
}

pub fn validate_new_password(password: &str) -> Result<(), &'static str> {
    if password.trim().len() < 6 {
        return Err("Password minimal harus 6 karakter.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_nisn_fallback_after_password_changed() {
        let hash = bcrypt::hash("SecretNew123!", 4).expect("hash");
        let nisn = Some("0012345678");

        // After password changed: NISN & empty MUST be rejected
        assert!(!login_password_allowed("siswa", &hash, nisn, true, "0012345678", "0012345678"));
        assert!(!login_password_allowed("siswa", &hash, nisn, true, "0012345678", ""));
        assert!(login_password_allowed("siswa", &hash, nisn, true, "0012345678", "SecretNew123!"));

        assert!(!device_reset_password_allowed(
            &hash,
            nisn,
            true,
            "0012345678"
        ));
        assert!(device_reset_password_allowed(
            &hash,
            nisn,
            true,
            "SecretNew123!"
        ));

        // Before password changed: NISN & empty login allowed ONLY for siswa, NEVER for staff/admin
        assert!(login_password_allowed("siswa", &hash, nisn, false, "0012345678", "0012345678"));
        assert!(login_password_allowed("siswa", &hash, nisn, false, "0012345678", ""));
        // Name/username is public to classmates: blank password must not open the account
        assert!(!login_password_allowed("siswa", &hash, nisn, false, "budi santoso", ""));
        assert!(!login_password_allowed("siswa", &hash, None, false, "", ""));
        assert!(login_password_allowed("siswa", &hash, nisn, false, "budi santoso", "0012345678"));
        assert!(!login_password_allowed("superadmin", &hash, None, false, "0012345678", ""));
        assert!(!login_password_allowed("admin", &hash, None, false, "0012345678", ""));
        assert!(!login_password_allowed("guru", &hash, None, false, "0012345678", ""));
        assert!(login_password_allowed("superadmin", &hash, None, false, "0012345678", "SecretNew123!"));
        assert!(!device_reset_password_allowed(&hash, nisn, false, ""));
        assert!(device_reset_password_allowed(
            &hash,
            nisn,
            false,
            "0012345678"
        ));
    }
}
