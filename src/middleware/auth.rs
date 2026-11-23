#![forbid(unsafe_code)]

use axum::{
    http::{HeaderMap, StatusCode},
    Json,
};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: u64,
    pub name: String,
    pub role: String,
    pub exp: usize,
}

pub fn sign_token(
    user_id: u64,
    name: &str,
    role: &str,
    secret: &str,
    ttl_seconds: i64,
) -> Result<String, jsonwebtoken::errors::Error> {
    let now = chrono::Utc::now().timestamp();
    let exp = (now + ttl_seconds).max(0) as usize;
    let claims = Claims {
        sub: user_id,
        name: name.to_string(),
        role: role.to_string(),
        exp,
    };
    encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
}

pub fn decode_token(token: &str, secret: &str) -> Result<Claims, jsonwebtoken::errors::Error> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.validate_exp = true;
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &validation,
    )?;
    Ok(data.claims)
}

pub fn extract_user_id(
    headers: &HeaderMap,
    secret: &str,
) -> Result<u64, (StatusCode, Json<Value>)> {
    let auth_header = headers
        .get("Authorization")
        .and_then(|h| h.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({"success": false, "message": "Token tidak valid atau kedaluwarsa."})),
            )
        })?;

    let token = auth_header
        .strip_prefix("Bearer ")
        .or_else(|| auth_header.strip_prefix("bearer "))
        .unwrap_or(auth_header)
        .trim();

    if token.is_empty() {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({"success": false, "message": "Token tidak valid atau kedaluwarsa."})),
        ));
    }

    let claims = decode_token(token, secret).map_err(|_| {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"success": false, "message": "Token tidak valid atau kedaluwarsa."})),
        )
    })?;
    if claims.sub == 0 {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({"success": false, "message": "Token tidak valid atau kedaluwarsa."})),
        ));
    }
    Ok(claims.sub)
}

pub fn extract_user_id_optional(headers: &HeaderMap, secret: &str) -> Option<u64> {
    let auth_header = headers.get("Authorization")?.to_str().ok()?.trim();
    let token = auth_header
        .strip_prefix("Bearer ")
        .or_else(|| auth_header.strip_prefix("bearer "))
        .unwrap_or(auth_header)
        .trim();
    let claims = decode_token(token, secret).ok()?;
    (claims.sub > 0).then_some(claims.sub)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn signs_and_validates_hs256_jwt() {
        let token = sign_token(42, "Budi", "siswa", "secret-123", 3600).expect("sign");
        let mut headers = HeaderMap::new();
        headers.insert(
            "Authorization",
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        assert_eq!(extract_user_id(&headers, "secret-123").ok(), Some(42));
        assert!(extract_user_id(&headers, "wrong-secret").is_err());
        assert_eq!(extract_user_id_optional(&headers, "wrong-secret"), None);
    }
}
