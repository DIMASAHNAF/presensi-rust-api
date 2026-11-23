#![forbid(unsafe_code)]

use reqwest::Client;
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct LateNotification {
    pub phone: String,
    pub parent_name: String,
    pub student_name: String,
    pub class_name: String,
    pub scan_time: String,
    pub late_minutes: u32,
}

#[derive(Clone)]
pub struct WhatsAppService {
    tx: Option<mpsc::Sender<LateNotification>>,
}

impl WhatsAppService {
    pub fn new(token: String, endpoint: String) -> Self {
        if token.trim().is_empty() {
            return Self { tx: None };
        }
        let (tx, rx) = mpsc::channel::<LateNotification>(256);
        let shared_rx = std::sync::Arc::new(tokio::sync::Mutex::new(rx));
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_else(|_| Client::new());

        for _ in 0..2 {
            let rx_clone = shared_rx.clone();
            let client_clone = client.clone();
            let token_clone = token.clone();
            let endpoint_clone = endpoint.clone();
            tokio::spawn(async move {
                loop {
                    let next_job = {
                        let mut guard = rx_clone.lock().await;
                        guard.recv().await
                    };
                    let Some(job) = next_job else {
                        break;
                    };
                    send_fonnte(&client_clone, &endpoint_clone, &token_clone, &job).await;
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

async fn send_fonnte(client: &Client, endpoint: &str, token: &str, job: &LateNotification) {
    let target: String = job.phone.chars().filter(|c| c.is_ascii_digit()).collect();
    if target.is_empty() {
        return;
    }
    let parent = if job.parent_name.trim().is_empty() {
        "Bapak/Ibu Wali Murid"
    } else {
        job.parent_name.trim()
    };
    let message = format!(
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
    );
    let _ = client
        .post(endpoint)
        .header("Authorization", token)
        .form(&[("target", target.as_str()), ("message", message.as_str())])
        .send()
        .await;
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
