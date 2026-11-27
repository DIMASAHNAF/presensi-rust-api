#![forbid(unsafe_code)]

use reqwest::Client;
use serde_json::json;
use std::time::Duration;
use tokio::sync::mpsc;

use crate::config::AppConfig;

#[derive(Debug, Clone)]
pub struct LateNotification {
    pub phone: String,
    pub parent_name: String,
    pub student_name: String,
    pub class_name: String,
    pub scan_time: String,
    pub late_minutes: u32,
    pub idempotency_key: Option<String>,
}

#[derive(Clone)]
enum WaBackend {
    OpenWa {
        base_url: String,
        api_key: String,
        session_id: String,
    },
    Fonnte {
        endpoint: String,
        token: String,
    },
}

#[derive(Clone)]
pub struct WhatsAppService {
    tx: Option<mpsc::Sender<LateNotification>>,
}

impl WhatsAppService {
    pub fn from_config(config: &AppConfig) -> Self {
        let backend = if config.wa_driver.eq_ignore_ascii_case("openwa")
            && !config.openwa_api_key.trim().is_empty()
            && !config.openwa_session_id.trim().is_empty()
        {
            Some(WaBackend::OpenWa {
                base_url: config.openwa_url.trim_end_matches('/').to_string(),
                api_key: config.openwa_api_key.clone(),
                session_id: config.openwa_session_id.clone(),
            })
        } else if !config.fonnte_token.trim().is_empty() {
            Some(WaBackend::Fonnte {
                endpoint: config.fonnte_endpoint.clone(),
                token: config.fonnte_token.clone(),
            })
        } else {
            None
        };

        Self::with_backend(backend)
    }

    pub fn new(token: String, endpoint: String) -> Self {
        let backend = if token.trim().is_empty() {
            None
        } else {
            Some(WaBackend::Fonnte { endpoint, token })
        };
        Self::with_backend(backend)
    }

    fn with_backend(backend: Option<WaBackend>) -> Self {
        let Some(backend) = backend else {
            return Self { tx: None };
        };

        let (tx, rx) = mpsc::channel::<LateNotification>(256);
        let shared_rx = std::sync::Arc::new(tokio::sync::Mutex::new(rx));
        let client = Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| Client::new());

        for _ in 0..2 {
            let rx_clone = shared_rx.clone();
            let client_clone = client.clone();
            let backend_clone = backend.clone();
            tokio::spawn(async move {
                loop {
                    let next_job = {
                        let mut guard = rx_clone.lock().await;
                        guard.recv().await
                    };
                    let Some(job) = next_job else {
                        break;
                    };
                    dispatch_notification(&client_clone, &backend_clone, &job).await;
                }
            });
        }

        Self { tx: Some(tx) }
    }

    /// Fire-and-forget bounded enqueue; never blocks attendance.
    pub fn enqueue(&self, job: LateNotification) -> bool {
        if job.phone.trim().is_empty() {
            return false;
        }
        match &self.tx {
            Some(tx) => tx.try_send(job).is_ok(),
            None => false,
        }
    }
}

async fn dispatch_notification(client: &Client, backend: &WaBackend, job: &LateNotification) {
    let message = build_late_message(job);
    match backend {
        WaBackend::OpenWa {
            base_url,
            api_key,
            session_id,
        } => {
            let Some(chat_id) = normalize_indo_chat_id(&job.phone) else {
                return;
            };
            let url = format!("{base_url}/api/sessions/{session_id}/messages/send-text");
            let mut req = client
                .post(&url)
                .header("X-API-Key", api_key)
                .json(&json!({
                    "chatId": chat_id,
                    "text": message,
                }));
            if let Some(key) = job.idempotency_key.as_deref().filter(|k| !k.is_empty()) {
                req = req.header("Idempotency-Key", key);
            }
            match req.send().await {
                Ok(resp) if !resp.status().is_success() => {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    tracing::warn!(
                        status = %status,
                        chat_id = %chat_id,
                        body = %body,
                        "OpenWA send-text returned non-success status"
                    );
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        chat_id = %chat_id,
                        "OpenWA send-text request failed"
                    );
                }
                Ok(_) => {}
            }
        }
        WaBackend::Fonnte { endpoint, token } => {
            let target: String = job.phone.chars().filter(|c| c.is_ascii_digit()).collect();
            if target.is_empty() {
                return;
            }
            let _ = client
                .post(endpoint)
                .header("Authorization", token)
                .form(&[("target", target.as_str()), ("message", message.as_str())])
                .send()
                .await;
        }
    }
}

pub fn normalize_indo_chat_id(phone: &str) -> Option<String> {
    let trimmed = phone.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains('@') {
        return Some(trimmed.to_string());
    }
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let normalized = if let Some(rest) = digits.strip_prefix('0') {
        format!("62{rest}")
    } else if digits.starts_with('8') {
        format!("62{digits}")
    } else {
        digits
    };
    Some(format!("{normalized}@c.us"))
}

fn build_late_message(job: &LateNotification) -> String {
    let parent = if job.parent_name.trim().is_empty() {
        "Bapak/Ibu Wali Murid"
    } else {
        job.parent_name.trim()
    };
    format!(
        "Assalamu'alaikum Warahmatullahi Wabarakatuh / Selamat Pagi,\nYth. {parent},\n\n\
         Diberitahukan bahwa ananda:\n\
         • *{}*\n\
         • Kelas: *{}*\n\
         • Waktu Tiba: *{} WIB*\n\
         • Status: *Hadir (Terlambat {})*\n\n\
         Ananda telah sampai di *SMKN 1 Beringin* dan tercatat hadir terlambat pada sistem presensi biometrik.\n\n\
         Mohon bantuan Bapak/Ibu untuk turut mengingatkan ananda agar dapat berangkat lebih awal demi kedisiplinan belajar di sekolah.\n\n\
         _Pesan otomatis resmi dari Sistem Presensi SMKN 1 Beringin_",
        job.student_name,
        job.class_name,
        job.scan_time,
        late_label(job.late_minutes),
    )
}

fn late_label(minutes: u32) -> String {
    if minutes >= 60 {
        let hours = minutes / 60;
        let rest = minutes % 60;
        if rest > 0 {
            format!("{hours} Jam {rest} Menit")
        } else {
            format!("{hours} Jam")
        }
    } else {
        format!("{minutes} Menit")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_indonesian_phone_numbers_to_openwa_chat_id() {
        assert_eq!(
            normalize_indo_chat_id("0858-3472-6210"),
            Some("6285834726210@c.us".to_string())
        );
        assert_eq!(
            normalize_indo_chat_id("+62 812 3456 7890"),
            Some("6281234567890@c.us".to_string())
        );
        assert_eq!(
            normalize_indo_chat_id("81234567890"),
            Some("6281234567890@c.us".to_string())
        );
        assert_eq!(
            normalize_indo_chat_id("6285834726210@c.us"),
            Some("6285834726210@c.us".to_string())
        );
        assert_eq!(normalize_indo_chat_id("   "), None);
        assert_eq!(normalize_indo_chat_id("---"), None);
    }
}
