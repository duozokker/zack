use zack_proto::{ApiError, ErrorCode};

/// Exit status when only `zack connect` can help. The service unit uses it to stop restarting.
pub const EXIT_RECONNECT: u8 = 77;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("{what}: {source}")]
    Io {
        what: String,
        source: std::io::Error,
    },
    #[error("{}: {}\nNext step: {}", code_name(.0.code), .0.message, .0.next_step)]
    Api(Box<ApiError>),
    #[error("Sign-in has ended for this profile. Run:\nzack connect --url {0}")]
    Reconnect(String),
    #[error(
        "This profile was signed in again and has a new connection. Restart this process to use it."
    )]
    Replaced,
    #[error("{0}")]
    Network(String),
}
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// The code as it appears on the wire.
fn code_name(code: ErrorCode) -> String {
    serde_json::json!(code)
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

impl Error {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Reconnect(_) => EXIT_RECONNECT,
            Self::Invalid(_) => 2,
            _ => 1,
        }
    }
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound)
    }
    /// Something already has this name.
    pub fn is_taken(&self) -> bool {
        matches!(self, Self::Io { source, .. } if source.kind() == std::io::ErrorKind::AlreadyExists)
    }
    /// Nothing this process repeats can succeed any more.
    pub fn is_final(&self) -> bool {
        matches!(self, Self::Reconnect(_) | Self::Replaced)
    }
    pub fn api_code(&self) -> Option<ErrorCode> {
        match self {
            Self::Api(e) => Some(e.code),
            _ => None,
        }
    }
    /// The wire shape for hosts that expect a typed error object.
    pub fn to_api(&self) -> ApiError {
        let (code, next_step) = match self {
            Self::Api(e) => return (**e).clone(),
            Self::Reconnect(origin) => (
                ErrorCode::Unauthenticated,
                format!("Run zack connect --url {origin}"),
            ),
            Self::Replaced => (
                ErrorCode::Unauthenticated,
                "Restart the agent client, then repeat the call.".into(),
            ),
            Self::Invalid(_) => (
                ErrorCode::InvalidInput,
                ErrorCode::InvalidInput.next_step().into(),
            ),
            Self::Io { .. } | Self::Network(_) => (
                ErrorCode::Unavailable,
                ErrorCode::Unavailable.next_step().into(),
            ),
        };
        ApiError {
            code,
            message: self.to_string(),
            next_step,
            retry_after_ms: None,
            current_rev: None,
        }
    }
}

pub trait Context<T> {
    fn at(self, what: impl std::fmt::Display) -> Result<T>;
}
impl<T> Context<T> for std::io::Result<T> {
    fn at(self, what: impl std::fmt::Display) -> Result<T> {
        self.map_err(|source| Error::Io {
            what: what.to_string(),
            source,
        })
    }
}
