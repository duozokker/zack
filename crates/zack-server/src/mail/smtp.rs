//! One address per mail. The relay must prove its name before it gets a login or a message.
use lettre::{
    Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Mailbox, MultiPart},
    transport::smtp::{Error, authentication::Credentials, extension::ClientId},
};
use std::{error::Error as _, io, time::Duration};
use zack_proto::Id;

pub(super) struct Relay {
    client: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

pub(super) fn settings(
    get: impl Fn(&str) -> Option<String>,
) -> Result<Option<Relay>, &'static str> {
    let Some(host) = get("SMTP_HOST") else {
        for name in [
            "SMTP_PORT",
            "SMTP_SECURITY",
            "SMTP_FROM",
            "SMTP_USER",
            "SMTP_PASSWORD",
        ] {
            if get(name).is_some() {
                return Err(t!("mail.host"));
            }
        }
        return Ok(None);
    };
    let name = host.strip_suffix('.').unwrap_or(&host);
    if host.parse::<std::net::IpAddr>().is_err()
        && (name.len() > 253
            || name.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            }))
    {
        return Err(t!("mail.host_invalid"));
    }
    let from = get("SMTP_FROM")
        .ok_or(t!("mail.from"))?
        .parse()
        .map_err(|_| t!("mail.sender"))?;
    let port = get("SMTP_PORT")
        .map_or(Ok(587), |p| p.parse::<u16>())
        .ok()
        .filter(|p| *p > 0)
        .ok_or(t!("mail.port"))?;
    let security = get("SMTP_SECURITY");
    let default = if port == 465 { "tls" } else { "starttls" };
    let mut client = match security.as_deref().unwrap_or(default) {
        "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&host),
        "starttls" => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&host),
        _ => return Err(t!("mail.security")),
    }
    .map_err(|_| t!("mail.setup"))?
    .port(port);
    if let Some(origin) = get("ZACK_PUBLIC_ORIGIN").and_then(|s| reqwest::Url::parse(&s).ok())
        && let Some(domain) = origin.domain()
        && domain.contains('.')
    {
        client = client.hello_name(ClientId::Domain(domain.to_owned()));
    }
    match (get("SMTP_USER"), get("SMTP_PASSWORD")) {
        (None, None) => {}
        (Some(user), Some(password)) => {
            client = client.credentials(Credentials::new(user, password));
        }
        _ => return Err(t!("mail.credentials")),
    }
    Ok(Some(Relay {
        client: client.build(),
        from,
    }))
}

impl Relay {
    pub(super) async fn send(&self, id: Id, ready: super::Ready) -> Result<(), &'static str> {
        let super::Ready {
            to,
            subject,
            text,
            html,
        } = ready;
        // A login names a bare address. Never interpret a display name as another destination.
        let address: Address = to.parse().map_err(|_| t!("mail.recipient"))?;
        let mail = Message::builder()
            .from(self.from.clone())
            .to(Mailbox::new(None, address))
            .message_id(Some(format!("<{id}@{}>", self.from.email.domain())))
            .subject(subject.replace(['\r', '\n'], " "))
            .multipart(MultiPart::alternative_plain_html(text, html))
            .map_err(|_| t!("mail.prepare"))?;
        tokio::time::timeout(Duration::from_secs(15), self.client.send(mail))
            .await
            .map_err(|_| t!("mail.timeout"))?
            .map_err(reason)?;
        Ok(())
    }
}

// A relay can echo a password, a code or a private link in its answer. Never print it.
fn reason(error: Error) -> &'static str {
    // The async TLS handshake reports a bad certificate as an I/O error.
    let invalid = std::iter::successors(error.source(), |&cause| cause.source())
        .filter_map(|cause| cause.downcast_ref::<io::Error>())
        .any(|cause| cause.kind() == io::ErrorKind::InvalidData);
    if error.is_tls() || invalid {
        t!("mail.tls")
    } else if let Some(code) = error.status() {
        match u16::from(code) {
            530 | 534 | 535 => t!("mail.login"),
            400..=499 => t!("mail.busy"),
            _ => t!("mail.refused"),
        }
    } else if error.is_response() {
        t!("mail.response")
    } else if error.is_client() {
        t!("mail.starttls")
    } else {
        t!("mail.reach")
    }
}
