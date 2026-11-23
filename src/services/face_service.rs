#![forbid(unsafe_code)]

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone)]
pub struct FaceService {
    base_url: String,
    client: Client,
}

#[derive(Debug, Deserialize)]
pub struct FaceCompareResult {
    pub success: bool,
    pub match_result: Option<bool>,
    pub distance: Option<f64>,
    pub confidence: Option<String>,
    pub reason: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawFaceCompareResult {
    pub success: bool,
    #[serde(rename = "match")]
    pub match_result: Option<bool>,
    pub distance: Option<f64>,
    pub confidence: Option<String>,
    pub reason: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct FaceEnrollResult {
    pub success: bool,
    pub descriptor: Option<Vec<f64>>,
    pub descriptor_512: Option<Vec<f64>>,
    pub descriptors: Option<Vec<Vec<f64>>>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DuplicateCheckResult {
    pub success: bool,
    pub duplicate: bool,
    pub matched_user_id: Option<u64>,
    pub distance: Option<f64>,
    #[serde(default)]
    pub need_sync: bool,
}

#[derive(Serialize)]
struct ComparePayload<'a> {
    stored: Value,
    image_b64: &'a str,
    skip_liveness: bool,
    threshold: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    stored_multi: Option<Value>,
}

impl FaceService {
    pub fn new(base_url: String) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            client,
        }
    }

    pub async fn compare(
        &self,
        stored_json: &str,
        multi_json: Option<&str>,
        image_b64: &str,
    ) -> Result<FaceCompareResult, String> {
        let stored: Value = serde_json::from_str(stored_json)
            .map_err(|_| "descriptor tersimpan tidak valid".to_string())?;
        let stored_multi = match multi_json.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(
                serde_json::from_str::<Value>(raw)
                    .map_err(|_| "referensi wajah tersimpan tidak valid".to_string())?,
            ),
            None => None,
        };

        let clean_image = strip_data_uri(image_b64);
        let payload = ComparePayload {
            stored,
            image_b64: clean_image,
            skip_liveness: false,
            threshold: 0.88,
            stored_multi,
        };

        let resp = self
            .client
            .post(format!("{}/compare", self.base_url))
            .json(&payload)
            .send()
            .await
            .map_err(|_| "layanan biometrik tidak dapat dijangkau".to_string())?;

        if !resp.status().is_success() {
            return Err(format!(
                "layanan biometrik mengembalikan HTTP {}",
                resp.status().as_u16()
            ));
        }

        let raw: RawFaceCompareResult = resp
            .json()
            .await
            .map_err(|_| "respons layanan biometrik tidak valid".to_string())?;
        Ok(FaceCompareResult {
            success: raw.success,
            match_result: raw.match_result,
            distance: raw.distance,
            confidence: raw.confidence,
            reason: raw.reason,
            error: raw.error,
        })
    }

    pub async fn enroll(&self, images: &[String]) -> Result<FaceEnrollResult, String> {
        let clean: Vec<&str> = images.iter().map(|s| strip_data_uri(s)).collect();
        let resp = self
            .client
            .post(format!("{}/enroll", self.base_url))
            .timeout(Duration::from_secs(45))
            .json(&serde_json::json!({ "images_b64": clean }))
            .send()
            .await
            .map_err(|_| "layanan biometrik tidak dapat dijangkau".to_string())?;

        if !resp.status().is_success() {
            return Err(format!(
                "layanan biometrik mengembalikan HTTP {}",
                resp.status().as_u16()
            ));
        }

        let mut out: FaceEnrollResult = resp
            .json()
            .await
            .map_err(|_| "respons layanan biometrik tidak valid".to_string())?;
        if let Some(ref d512) = out.descriptor_512 {
            if !d512.is_empty() {
                out.descriptor = Some(d512.clone());
            }
        }
        Ok(out)
    }

    pub async fn check_duplicate(
        &self,
        descriptor: &[f64],
        exclude_user_id: Option<u64>,
        threshold: f64,
    ) -> Result<DuplicateCheckResult, String> {
        let resp = self
            .client
            .post(format!("{}/check-duplicate", self.base_url))
            .timeout(Duration::from_secs(5))
            .json(&serde_json::json!({
                "descriptor": descriptor,
                "exclude_user_id": exclude_user_id,
                "threshold": threshold,
            }))
            .send()
            .await
            .map_err(|e| e.to_string())?;

        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status().as_u16()));
        }

        resp.json::<DuplicateCheckResult>()
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn upsert_candidate(&self, user_id: u64, vectors: &[Vec<f64>]) {
        if vectors.is_empty() {
            return;
        }
        let limited: Vec<&Vec<f64>> = vectors.iter().take(3).collect();
        let _ = self
            .client
            .post(format!("{}/candidates/upsert", self.base_url))
            .timeout(Duration::from_secs(5))
            .json(&serde_json::json!({
                "user_id": user_id,
                "descriptors": limited,
            }))
            .send()
            .await;
    }
}

pub fn strip_data_uri(value: &str) -> &str {
    let trimmed = value.trim();
    if let Some(idx) = trimmed.find(',') {
        if trimmed[..idx].to_ascii_lowercase().starts_with("data:") {
            return &trimmed[idx + 1..];
        }
    }
    trimmed
}
