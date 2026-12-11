//! The wiki's connection to Zack: every write and read the wiki makes, on a thread of its own
//! (`zack-wiki`) so autosave never waits for a task refresh, and file transfers on another
//! (`zack-files`) with a longer timeout. The mock backend answers the same calls in memory.

use crate::i18n::messages;
use crate::api::{ApiError, Result};
use crate::config::Config;
use serde::Deserialize;
use serde_json::Value;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

/// The answer to one call: the op's data and the audit event ids of its write.
pub type Answer = Result<(Value, Vec<String>)>;

/// What the wiki needs from a backend: named operations and file transfers.
pub trait Backend {
    fn call(&mut self, op: &str, body: Value) -> Answer;
    fn upload(&mut self, name: &str, mime: &str, bytes: Vec<u8>) -> Result<Uploaded>;
    /// The file's name and bytes.
    fn download(&mut self, id: &str) -> Result<(String, Vec<u8>)>;
}

#[derive(Clone, Debug, Deserialize)]
pub struct Uploaded {
    pub id: String,
    #[serde(default)]
    pub mime: String,
}

/// One unit of work for a backend, run on its thread (or inline on the mock).
pub type Job<R> = Box<dyn FnOnce(&mut dyn Backend) -> R + Send>;

/// A typed op call: `data` decoded as `T`.
pub fn call<T: serde::de::DeserializeOwned>(api: &mut dyn Backend, op: &str, body: Value) -> Result<T> {
    let (data, _) = api.call(op, body)?;
    serde_json::from_value(data).map_err(|_| ApiError::local(messages::desktop_wiki_core_invalid_response(op)))
}

/// A typed op call and the ids of the audit events it wrote.
pub fn audited<T: serde::de::DeserializeOwned>(api: &mut dyn Backend, op: &str, body: Value) -> Result<(T, Vec<String>)> {
    let (data, events) = api.call(op, body)?;
    let data = serde_json::from_value(data).map_err(|_| ApiError::local(messages::desktop_wiki_core_invalid_response(op)))?;
    Ok((data, events))
}

/// The downloader's gate: the id goes into an authenticated URL, so only a single valid
/// segment passes (no `../`, no encoded separator, no whole address).
pub fn checked_file_id(id: &str) -> Result<&str> {
    if super::doc::valid_file_id(id) { Ok(id) } else { Err(ApiError::local(messages::desktop_wiki_core_invalid_file_url())) }
}

pub struct Http {
    client: reqwest::blocking::Client,
    config: Config,
}

impl Http {
    pub fn new(config: Config, timeout: Duration) -> Result<Self> {
        let client = crate::api::client_builder()
            .timeout(timeout)
            .build()
            .map_err(|_| ApiError::local(messages::desktop_wiki_core_http_client()))?;
        Ok(Self { client, config })
    }
}

fn offline() -> ApiError {
    ApiError::offline()
}

impl Backend for Http {
    fn call(&mut self, op: &str, body: Value) -> Answer {
        #[derive(Deserialize)]
        struct Reply {
            ok: bool,
            data: Option<Value>,
            error: Option<ApiError>,
            #[serde(default)]
            events: Option<Vec<String>>,
        }
        let response = self
            .client
            .post(format!("{}/api/v1/op/{op}", self.config.url))
            .bearer_auth(&self.config.token)
            .json(&body)
            .send()
            .map_err(|_| offline())?;
        let status = response.status();
        let reply = response
            .json::<Reply>()
            .map_err(|_| ApiError::local(messages::desktop_wiki_core_invalid_http_response(op, status)))?;
        if reply.ok {
            Ok((reply.data.unwrap_or(Value::Null), reply.events.unwrap_or_default()))
        } else {
            Err(reply.error.unwrap_or_else(|| ApiError::local(messages::desktop_wiki_core_http_status(status))))
        }
    }

    fn upload(&mut self, name: &str, mime: &str, bytes: Vec<u8>) -> Result<Uploaded> {
        #[derive(Deserialize)]
        struct Reply {
            ok: bool,
            data: Option<Uploaded>,
            error: Option<ApiError>,
        }
        let (boundary, body) = multipart(name, mime, &bytes);
        let response = self
            .client
            .post(format!("{}/api/v1/files", self.config.url))
            .bearer_auth(&self.config.token)
            .header("content-type", format!("multipart/form-data; boundary={boundary}")) // i18n-ignore: multipart request syntax
            .body(body)
            .send()
            .map_err(|_| offline())?;
        let reply = response.json::<Reply>().map_err(|_| ApiError::local(messages::desktop_wiki_core_upload_failed()))?;
        match reply {
            Reply { ok: true, data: Some(data), .. } => Ok(data),
            Reply { error, .. } => Err(error.unwrap_or_else(|| ApiError::local(messages::desktop_wiki_core_upload_failed()))),
        }
    }

    fn download(&mut self, id: &str) -> Result<(String, Vec<u8>)> {
        let id = checked_file_id(id)?;
        let response = self
            .client
            .get(format!("{}/api/v1/files/{id}", self.config.url))
            .bearer_auth(&self.config.token)
            .send()
            .map_err(|_| offline())?;
        if !response.status().is_success() {
            return Err(ApiError::local(if response.status() == reqwest::StatusCode::NOT_FOUND {
                messages::desktop_wiki_core_file_gone()
            } else {
                messages::desktop_wiki_core_download_failed()
            }));
        }
        let name = response
            .headers()
            .get("content-disposition")
            .and_then(|v| v.to_str().ok())
            .and_then(disposition_name)
            .unwrap_or_else(|| messages::desktop_wiki_core_file().into());
        let bytes = response.bytes().map_err(|_| ApiError::local(messages::desktop_wiki_core_download_failed()))?;
        Ok((name, bytes.to_vec()))
    }
}

/// A `multipart/form-data` body with one field `file`, as a browser sends it.
pub fn multipart(name: &str, mime: &str, bytes: &[u8]) -> (String, Vec<u8>) {
    let boundary = format!("zack-{:016x}", {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (name, bytes.len(), std::time::SystemTime::now()).hash(&mut hasher);
        hasher.finish()
    });
    let safe: String = name.chars().map(|c| match c {
        '"' => '\'',
        '\r' | '\n' | '\\' => '_',
        c => c,
    }).collect();
    let mut body = Vec::with_capacity(bytes.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{safe}\"\r\nContent-Type: {mime}\r\n\r\n" // i18n-ignore: multipart request syntax
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (boundary, body)
}

/// The file name in `attachment; filename*=UTF-8''Plan%20v2.pdf`.
pub fn disposition_name(header: &str) -> Option<String> {
    let encoded = header.split(';').map(str::trim).find_map(|part| part.strip_prefix("filename*=UTF-8''"))?;
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&encoded[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok().filter(|name| !name.is_empty())
}

/// A backend thread: jobs in, results out, the UI woken for each.
pub struct Worker<R: Send + 'static> {
    jobs: Sender<Job<R>>,
    pub results: Receiver<R>,
}

impl<R: Send + 'static> Worker<R> {
    pub fn start(name: &'static str, config: Config, timeout: Duration, waker: rune::Waker) -> Self {
        let (jobs, inbox) = mpsc::channel::<Job<R>>();
        let (results, outbox) = mpsc::channel();
        let _ = rune::task::spawn(name, move || {
            let mut http = match Http::new(config, timeout) {
                Ok(http) => http,
                Err(_) => return,
            };
            for job in inbox {
                let result = job(&mut http);
                if results.send(result).is_err() {
                    break;
                }
                waker();
            }
        });
        Self { jobs, results: outbox }
    }

    pub fn send(&self, job: Job<R>) -> bool {
        self.jobs.send(job).is_ok()
    }
}

/// Saves one document right now on the calling thread: the last chance before the window
/// closes, when the worker's answer would arrive too late.
pub fn save_blocking<T: serde::de::DeserializeOwned>(config: &Config, body: Value, timeout: Duration) -> Result<T> {
    let mut http = Http::new(config.clone(), timeout)?;
    call(&mut http, "doc.update", body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_download_name() {
        assert_eq!(disposition_name("attachment; filename*=UTF-8''Plan%20f%C3%BCr%20Q4.pdf").as_deref(), Some("Plan für Q4.pdf"));
        assert_eq!(disposition_name("attachment"), None);
    }

    #[test]
    fn builds_a_browser_style_multipart_body() {
        let (boundary, body) = multipart("Bild \"1\".png", "image/png", b"PNG");
        let text = String::from_utf8_lossy(&body);
        assert!(text.starts_with(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"Bild '1'.png\"\r\nContent-Type: image/png\r\n\r\nPNG\r\n"))); // i18n-ignore: multipart request syntax
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
    }
}

#[cfg(test)]
mod file_gate {
    use super::*;

    #[test]
    fn the_downloader_sends_no_request_for_an_id_that_is_not_one_segment() {
        // Port 9 answers nothing: an id that got through would come back as "offline".
        let config = Config { url: "http://127.0.0.1:9".into(), token: "t".into(), id: "i".into(), app: false };
        let mut http = Http::new(config, Duration::from_millis(200)).unwrap();
        for bad in ["../users/me", "..", "a/b", "a%2Fb", "%2e%2e%2fx", "https://example.com/x", "a?b", "", "a b"] {
            let error = http.download(bad).unwrap_err();
            assert_eq!(error.message, "Diese Datei-Adresse ist ungültig.", "{bad}");
        }
        assert_ne!(http.download("a1-b_2").unwrap_err().message, "Diese Datei-Adresse ist ungültig.");
    }
}
