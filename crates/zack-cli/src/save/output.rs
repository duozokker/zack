use super::{Error, Scrub, flat};
use zack_i18n::t;
use zack_proto::ErrorCode;

pub(super) fn failure(error: Error) -> Error {
    let reason = match error {
        Error::Api(ref api) if api.code == ErrorCode::Forbidden => t!("saved.forbidden").into(),
        Error::Api(ref api) if api.code == ErrorCode::NotFound => t!("saved.missing").into(),
        Error::Network(message) => format!(
            "{} {}",
            message
                .split(" The change may have been saved.")
                .next()
                .unwrap_or_default(),
            t!("saved.retry")
        ),
        other => other.to_string(),
    };
    let reason: String = flat(&Scrub::new().clean(&reason))
        .chars()
        .take(400)
        .collect();
    Error::invalid(t!("saved.failure", why = reason))
}
