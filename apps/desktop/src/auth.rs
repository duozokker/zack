use crate::{
    State,
    api::client_builder,
    config::{Config, server_url},
    state::Model,
};
use reqwest::blocking::{Client, Response};
use rune::{TextEdit, Tx};
use serde::Deserialize;
use serde_json::json;
use std::{
    sync::mpsc::{self, Receiver},
    time::Duration,
};

fn offline() -> &'static str {
    crate::i18n::messages::login_unreachable()
}

#[derive(Default)]
pub struct SignIn {
    pub email: TextEdit,
    pub code: TextEdit,
    pub sent_to: Option<String>,
    pub local_sign_out_available: bool,
    job: Option<Receiver<Result<Outcome, String>>>,
}

enum Outcome {
    Loaded(Option<Config>),
    CodeSent(String),
    SignedIn(Config),
    RevocationUnconfirmed,
    SignedOut { local_only: bool, cleanup_error: Option<String>, expired: bool },
}

fn client() -> Result<Client, String> {
    client_builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| offline().into())
}

fn auth_ok(response: reqwest::Result<Response>, message: &str) -> Result<Response, String> {
    let response = response.map_err(|_| offline())?;
    let status = response.status();
    if status.is_success() {
        Ok(response)
    } else {
        Err(match status.as_u16() {
            403 => crate::i18n::messages::login_not_allowed(),
            429 => crate::i18n::messages::login_too_many(),
            _ => message,
        }
        .into())
    }
}

fn send_code(url: &str, email: &str) -> Result<(), String> {
    auth_ok(
        client()?
            .post(format!("{url}/api/auth/email-otp/send-verification-otp"))
            // The sign-in e-mail is worded in the language this screen shows.
            .header("accept-language", crate::i18n::lang().code()) // i18n-ignore
            .json(&json!({"email": email, "type": "sign-in"}))
            .send(),
        crate::i18n::messages::login_send_failed(),
    )
    .map(drop)
}

fn device_name() -> String {
    // i18n-ignore: an environment variable
    let name = std::env::var("COMPUTERNAME").ok().or_else(|| {
        std::process::Command::new("hostname")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
    });
    // The server names the token "Desktop-App · <device>".
    let device: String = name.as_deref().unwrap_or("").trim().chars().take(40).collect();
    if device.is_empty() {
        std::env::consts::OS.into()
    } else {
        device
    }
}

/// The header by which the server knows its own desktop app's sign-in: the code's
/// verification then returns the app session instead of a browser cookie.
const APP_DEVICE: &str = "x-zack-app-device";

/// A header value carries only visible ASCII: the device name goes percent-encoded.
fn header_value(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn sign_in(url: String, email: String, otp: String) -> Result<Config, String> {
    #[derive(Deserialize)]
    struct Minted {
        id: String,
        token: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Reply {
        app_session: Minted,
    }
    let response = auth_ok(
        client()?
            .post(format!("{url}/api/auth/sign-in/email-otp"))
            .header(APP_DEVICE, header_value(&device_name()))
            .json(&json!({"email": email, "otp": otp}))
            .send(),
        crate::i18n::messages::login_code_wrong(),
    )?;
    let Reply {
        app_session: Minted { id, token },
    } = response
        .json()
        .map_err(|_| crate::i18n::messages::login_device_failed())?;
    let config = Config { id, token, url, app: true };
    if let Err(message) = config.save() {
        let _ = revoke(&config);
        return Err(message);
    }
    Ok(config)
}

fn revoke(config: &Config) -> Result<(), String> {
    let status = client()?
        .post(format!("{}/api/v1/op/token.revoke", config.url))
        .bearer_auth(&config.token)
        .json(&json!({"id": config.id}))
        .send()
        .map_err(|_| offline())?
        .status();
    if status.is_success() || status.as_u16() == 401 {
        Ok(())
    } else {
        Err(crate::i18n::messages::login_device_revoke_failed().into())
    }
}

impl State {
    pub fn auth_busy(&self) -> bool {
        self.sign_in.job.is_some()
    }

    fn auth_job(&mut self, work: impl FnOnce() -> Result<Outcome, String> + Send + 'static) {
        if self.auth_busy() {
            return;
        }
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        self.sign_in.job = Some(receiver);
        self.error = None;
        std::thread::spawn(move || {
            let _ = sender.send(work());
            waker();
        });
    }

    pub fn load_login(&mut self) {
        if self.onboarding() {
            self.auth_job(|| Config::load().map(Outcome::Loaded));
        }
    }

    pub fn send_login_code(&mut self, _: &mut Tx) {
        if self.auth_busy() {
            return;
        }
        let url = match server_url(&self.url.text) {
            Ok(url) => url,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let email = self.sign_in.email.text.trim().to_owned();
        if !email.contains('@') {
            self.error = Some(crate::i18n::messages::login_enter_email().into());
            return;
        }
        self.auth_job(move || {
            send_code(&url, &email)?;
            Ok(Outcome::CodeSent(email))
        });
    }

    pub fn verify_login_code(&mut self, _: &mut Tx) {
        if self.auth_busy() {
            return;
        }
        let Some(email) = self.sign_in.sent_to.clone() else {
            return;
        };
        let code = self.sign_in.code.text.trim().to_owned();
        if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            self.error = Some(crate::i18n::messages::login_enter_code().into());
            return;
        }
        let Ok(url) = server_url(&self.url.text) else {
            return;
        };
        self.auth_job(move || sign_in(url, email, code).map(Outcome::SignedIn));
    }

    pub fn reset_login_code(&mut self, tx: &mut Tx) {
        if !self.auth_busy() {
            self.sign_in.sent_to = None;
            self.sign_in.code = TextEdit::default();
            self.error = None;
            tx.focus("login-email", true);
        }
    }

    pub fn sign_out(&mut self, _: &mut Tx) {
        if self.wiki.revoked {
            self.end_revoked_session(true, false);
            return;
        }
        // Wiki text still on its way is saved (or kept on disk) while the token still works;
        // the wiki takes no new edits until the session ends or stays.
        if !self.wiki_sign_out() {
            return;
        }
        if let Some(config) = self.config.clone() {
            self.auth_job(move || {
                if revoke(&config).is_err() {
                    return Ok(Outcome::RevocationUnconfirmed);
                }
                Ok(Outcome::SignedOut { local_only: false, cleanup_error: config.remove().err(), expired: false })
            });
        }
        if self.sign_in.job.is_none() {
            self.wiki_unlock();
        }
    }

    pub fn finish_device_revocation(&mut self) {
        self.end_revoked_session(false, false);
    }

    /// The server no longer takes the app's sign-in (revoked, or 30 days unused): the
    /// sign-in sheet opens with the sentence that asks to sign in again.
    pub fn end_expired_session(&mut self) {
        self.end_revoked_session(false, true);
    }

    /// The token is gone: wiki text the server can no longer take is kept on disk first.
    /// Text that can be kept nowhere holds the session until the user signs out again.
    fn end_revoked_session(&mut self, confirmed: bool, expired: bool) {
        if !self.wiki_revoked(confirmed) {
            return;
        }
        if let Some(config) = self.config.clone() {
            self.auth_job(move || {
                Ok(Outcome::SignedOut { local_only: false, cleanup_error: config.remove().err(), expired })
            });
        }
        if self.sign_in.job.is_none() {
            self.wiki_unlock();
        }
    }

    pub fn sign_out_locally(&mut self, _: &mut Tx) {
        if self.wiki.revoked {
            self.end_revoked_session(true, false);
            return;
        }
        if let Some(config) = self
            .config
            .clone()
            .filter(|_| self.sign_in.local_sign_out_available)
        {
            if !self.wiki_sign_out() {
                return;
            }
            self.auth_job(move || {
                config.remove()?;
                Ok(Outcome::SignedOut { local_only: true, cleanup_error: None, expired: false })
            });
            if self.sign_in.job.is_none() {
                self.wiki_unlock();
            }
        }
    }

    pub fn poll_auth(&mut self, tx: &mut Tx) -> bool {
        let Some(job) = &self.sign_in.job else {
            return false;
        };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(crate::i18n::messages::login_interrupted().into())
            }
        };
        self.sign_in.job = None;
        match result {
            Ok(Outcome::Loaded(Some(config)) | Outcome::SignedIn(config)) => {
                self.sign_in = SignIn::default();
                self.config = Some(config);
                self.connect();
                tx.blur();
            }
            Ok(Outcome::CodeSent(email)) => {
                self.sign_in.sent_to = Some(email);
                tx.focus("login-code", true);
            }
            Ok(Outcome::RevocationUnconfirmed) => {
                self.wiki_unlock();
                self.sign_in.local_sign_out_available = true;
                self.error = Some(crate::i18n::messages::login_sign_out_needs_server().into());
            }
            Ok(Outcome::SignedOut { local_only, cleanup_error, expired }) => {
                self.sign_in = SignIn::default();
                self.config = None;
                self.worker = None;
                self.capture = crate::transcripts::Capture::default();
                self.voice = crate::voice::Voice::default();
                self.compose = crate::composer::Form::default();
                self.model = Model::default();
                crate::i18n::reset();
                self.context = None;
                self.panel = None;
                self.composer = false;
                self.title = TextEdit::default();
                self.pending = None;
                self.undo = None;
                self.activity = crate::activity::Activity::default();
                self.lists = crate::list_tools::Lists::default();
                self.active_runs = None;
                self.run_target = None;
                self.flight = None;
                self.palette = None;
                self.picker = None;
                self.history = crate::views::history::History::default();
                tx.clear_secret_clipboard();
                self.agents = crate::views::agents::Agents::default();
                self.keys = crate::views::keys::Keys::default();
                self.dictate.active = None;
                self.settings = None;
                self.projects = crate::views::projects::Projects::default();
                self.timeline = crate::views::timeline::Timeline::default();
                self.graph = crate::views::graph::Graph::default();
                self.wiki = crate::wiki::Wiki::default();
                self.ideas = crate::ideas::Ideas::default();
                self.asse = crate::views::asse::Asse::default();
                self.time = crate::time::TimeState::default();
                tx.set_title("Zack");
                self.finishing.clear();
                self.sync_error = None;
                crate::desktop::badge(0);
                self.error = cleanup_error.map(|error| crate::i18n::messages::login_signed_out_with_error(error))
                    .or_else(|| local_only.then(|| crate::i18n::messages::login_revoke_token().into()))
                    .or_else(|| expired.then(|| crate::i18n::messages::login_device_expired().into()));
                self.focus_login(tx);
            }
            Ok(Outcome::Loaded(None)) => self.focus_login(tx),
            Err(error) => {
                self.wiki_unlock();
                self.error = Some(error);
                if self.onboarding() && self.sign_in.sent_to.is_none() {
                    self.focus_login(tx);
                }
            }
        }
        true
    }

    fn focus_login(&self, tx: &mut Tx) {
        tx.focus(
            if self.url_fixed {
                "login-email"
            } else {
                "server-url"
            },
            true,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_name_travels_as_a_visible_header() {
        assert_eq!(header_value("Studio Mac Pro"), "Studio%20Mac%20Pro");
        assert_eq!(header_value("büro-1"), "b%C3%BCro-1");
    }
}
