//! The two mails of Zack, the code and the invitation, in one frame.
use crate::{App, html::esc};
use std::time::Duration;
use zack_proto::Id;

/// One sentence and one button. The plain text beside it says the same.
pub(crate) struct Mail<'a> {
    pub subject: &'a str,
    pub title: &'a str,
    pub line: &'a str,
    pub button: &'a str,
    pub link: &'a str,
}
pub(crate) fn ready(app: &App) -> bool {
    app.config.resend_api_key.is_some() && app.config.mail_from.is_some()
}
/// Sends in the background. Waiting here would reveal who is a member.
pub(crate) fn send(app: &App, id: Id, to: &str, mail: &Mail<'_>) {
    let Some(key) = app.config.resend_api_key.clone() else {
        return;
    };
    let body = serde_json::json!({
        "from": app.config.mail_from, "to": [to], "subject": mail.subject,
        "text": format!("{}\n\n{}\n\n{}:\n{}", mail.title, mail.line, mail.button, mail.link),
        "html": html(&app.core.public_origin, mail),
    });
    tokio::spawn(async move {
        let sent = async {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .build()?
                .post("https://api.resend.com/emails")
                .bearer_auth(key)
                .header("Idempotency-Key", id.to_string())
                .json(&body)
                .send()
                .await?
                .error_for_status()
        };
        if let Err(error) = sent.await {
            let error = error.without_url();
            tracing::error!(%error, mail = %id, "mail failed");
        }
    });
}
/// Without a colour for text and paper a mail program picks both, so it reads well in the dark.
fn html(origin: &str, mail: &Mail<'_>) -> String {
    format!(
        include_str!("mail.html"),
        origin = esc(origin),
        title = esc(mail.title),
        line = esc(mail.line),
        button = esc(mail.button),
        link = esc(mail.link)
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_name_in_a_mail_is_only_text() {
        let mail = super::Mail {
            subject: "",
            title: "<b>Mara</b> invited you",
            line: "It works once.",
            button: "Join Zack",
            link: "https://zack.example/join/\"x",
        };
        let html = super::html("https://zack.example", &mail);
        assert!(html.contains("&lt;b&gt;Mara&lt;/b&gt; invited you"));
        assert!(html.contains("href=\"https://zack.example/join/&quot;x\""));
        assert!(!html.contains("<b>") && !html.contains('{'));
    }
}
