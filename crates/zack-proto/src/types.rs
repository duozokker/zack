use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::{fmt, str::FromStr};
use zeroize::{Zeroize, ZeroizeOnDrop};
pub type Id = uuid::Uuid;
pub type Time = chrono::DateTime<chrono::Utc>;
pub type Date = chrono::NaiveDate;

/// Pinned by the transport, never deserialized from operation input.
#[derive(Clone, Copy)]
pub struct AuthContext {
    pub workspace: Id,
    pub actor: Id,
    pub connection: Id,
    pub private: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidInput,
    Unauthenticated,
    Forbidden,
    NotFound,
    StaleRevision,
    InvalidTransition,
    IdempotencyConflict,
    TargetMismatch,
    KeyChanged,
    Expired,
    Consumed,
    CursorExpired,
    TooLarge,
    RateLimited,
    Unavailable,
}
impl ErrorCode {
    pub const fn http_status(self) -> u16 {
        match self {
            Self::InvalidInput => 400,
            Self::Unauthenticated => 401,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::StaleRevision => 409,
            Self::InvalidTransition => 409,
            Self::IdempotencyConflict => 409,
            Self::TargetMismatch => 409,
            Self::KeyChanged => 409,
            Self::Expired => 410,
            Self::Consumed => 410,
            Self::CursorExpired => 410,
            Self::TooLarge => 413,
            Self::RateLimited => 429,
            Self::Unavailable => 503,
        }
    }
    pub const fn next_step(self) -> &'static str {
        match self {
            Self::InvalidInput => "Read ops with the offending name and correct the named field.",
            Self::Unauthenticated => {
                "Refresh once through the profile lock, then reconnect if revoked."
            }
            Self::Forbidden => "Ask the named owner for the required permission if visible.",
            Self::NotFound => "Search within your workspace for a visible reference.",
            Self::StaleRevision => "Read the current object, rebase and use a new key.",
            Self::InvalidTransition => {
                "Refresh the object and choose one of the returned legal targets."
            }
            Self::IdempotencyConflict => {
                "Retry the original body or choose a fresh key for a new action."
            }
            Self::TargetMismatch => {
                "Choose an enabled connection from directory and request a new grant."
            }
            Self::KeyChanged => "Read key.get and submit its current version for review.",
            Self::Expired => "Open a fresh request with a future deadline.",
            Self::Consumed => "Ask the sender to issue a fresh one-use credential.",
            Self::CursorExpired => {
                "Reload the snapshot or restart the list and reconcile open outcomes."
            }
            Self::TooLarge => "Reduce the named field or split the selection.",
            Self::RateLimited => "Retry the same key after retry_after_ms.",
            Self::Unavailable => "Reconnect and retry the same key after retry_after_ms.",
        }
    }
}
impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.next_step())
    }
}
impl std::error::Error for ErrorCode {}
impl From<ErrorCode> for crate::ApiError {
    fn from(code: ErrorCode) -> Self {
        Self {
            code,
            message: format!("{code:?}"),
            next_step: code.next_step().into(),
            retry_after_ms: None,
            current_rev: None,
        }
    }
}

macro_rules! string_wire{
 ($ty:ty,$pattern:literal)=>{
 impl Serialize for $ty {fn serialize<S:Serializer>(&self,s:S)->Result<S::Ok,S::Error>{s.collect_str(self)}}
 impl<'de> Deserialize<'de> for $ty{fn deserialize<D:Deserializer<'de>>(d:D)->Result<Self,D::Error>{
 String::deserialize(d)?.parse().map_err(D::Error::custom)
 }}
 impl JsonSchema for $ty{
 fn schema_name()->std::borrow::Cow<'static,str>{stringify!($ty).into()}
 fn json_schema(_: &mut schemars::SchemaGenerator)->schemars::Schema{schemars::json_schema!({"type":"string","pattern":$pattern})}
 }
 };
}
macro_rules! counter {
    ($name:ident) => {
        #[derive(Debug, Default, Clone, Copy, Eq, PartialEq, PartialOrd, Ord, Hash)]
        pub struct $name(i64);
        impl $name {
            pub const ZERO: Self = Self(0);
            pub fn new(value: i64) -> Result<Self, ErrorCode> {
                if value >= 0 {
                    Ok(Self(value))
                } else {
                    Err(ErrorCode::InvalidInput)
                }
            }
            pub const fn get(self) -> i64 {
                self.0
            }
        }
        impl From<u32> for $name {
            fn from(v: u32) -> Self {
                Self(v.into())
            }
        }
        impl TryFrom<i64> for $name {
            type Error = ErrorCode;
            fn try_from(v: i64) -> Result<Self, ErrorCode> {
                Self::new(v)
            }
        }
        impl FromStr for $name {
            type Err = ErrorCode;
            fn from_str(s: &str) -> Result<Self, ErrorCode> {
                if !s.bytes().all(|b| b.is_ascii_digit()) || (s.starts_with('0') && s.len() > 1) {
                    return Err(ErrorCode::InvalidInput);
                }
                Self::new(s.parse().map_err(|_| ErrorCode::InvalidInput)?)
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
        string_wire!($name, "^(0|[1-9][0-9]{0,18})$");
    };
}
counter!(Seq);
counter!(Rev);

/// Only a well-formed key can become part of a file name or branch.
pub fn issue_key(number: i64, key: Option<&str>) -> String {
    match key.and_then(|s| s.parse().ok()) {
        Some(Ref::IssueKey(key)) => key,
        _ => format!("Z-{number}"),
    }
}

/// A project prefix after folding to uppercase. Z and ZCK name workspace issues.
pub fn valid_issue_prefix(prefix: &str) -> bool {
    (2..=10).contains(&prefix.len())
        && prefix != "ZCK"
        && prefix.as_bytes()[0].is_ascii_uppercase()
        && prefix
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

#[derive(Debug, Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum Ref {
    Issue(u32),
    IssueKey(String),
    Wiki(String),
    Object { kind: String, id: Id },
}
impl FromStr for Ref {
    type Err = ErrorCode;
    fn from_str(s: &str) -> Result<Self, ErrorCode> {
        let err = ErrorCode::InvalidInput;
        if let Some(n) = s.strip_prefix("Z-").or_else(|| s.strip_prefix("ZCK-")) {
            if n.starts_with('0') || !n.bytes().all(|c| c.is_ascii_digit()) {
                return Err(err);
            }
            return Ok(Self::Issue(n.parse().map_err(|_| err)?));
        }
        if let Some((prefix, n)) = s.split_once('-')
            && valid_issue_prefix(prefix)
            && !n.starts_with('0')
            && n.bytes().all(|b| b.is_ascii_digit())
            && n.parse::<u32>().is_ok()
        {
            return Ok(Self::IssueKey(s.into()));
        }
        let (kind, key) = s.split_once(':').ok_or(err)?;
        if kind == "wiki" {
            if !slug(key, true) || key.len() > 120 {
                return Err(err);
            }
            return Ok(Self::Wiki(key.into()));
        }
        if !kind.starts_with(|c: char| c.is_ascii_lowercase())
            || !kind.bytes().all(|c| c.is_ascii_lowercase() || c == b'_')
            || key.len() != 36
        {
            return Err(err);
        }
        Ok(Self::Object {
            kind: kind.into(),
            id: key.parse().map_err(|_| err)?,
        })
    }
}
impl Ref {
    pub fn is_issue_key(s: &str) -> bool {
        matches!(s.parse(), Ok(Self::Issue(_) | Self::IssueKey(_)))
    }

    /// Lookups accept lowercase input without taking lowercase wiki slugs away.
    pub fn typed_key(text: &str) -> Option<Self> {
        if let Some(n) = Self::typed_issue(text) {
            return Some(Self::Issue(n));
        }
        match text.trim().to_ascii_uppercase().parse().ok()? {
            key @ Self::IssueKey(_) => Some(key),
            _ => None,
        }
    }

    /// The issue somebody means who types `Z-42`, `z42` or `Z 42`. Stored references are strict.
    pub fn typed_issue(text: &str) -> Option<u32> {
        let text = text.trim().to_ascii_lowercase();
        let rest = text
            .strip_prefix("zck")
            .or_else(|| text.strip_prefix('z'))?;
        let digits = rest.trim_start_matches([' ', '-']);
        let plain = !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit());
        digits.parse().ok().filter(|n| plain && *n > 0)
    }
}
/// The page a Markdown link of version 1 leads to: `/wiki/ops/deploy`, also with a place in it.
pub fn wiki_address(url: &str) -> Option<&str> {
    let name = url.strip_prefix("/wiki/")?;
    let name = name.split(['#', '?']).next()?.trim_end_matches('/');
    (slug(name, true) && name.len() <= 120).then_some(name)
}
impl fmt::Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Issue(n) => write!(f, "Z-{n}"),
            Self::IssueKey(s) => f.write_str(s),
            Self::Wiki(s) => write!(f, "wiki:{s}"),
            Self::Object { kind, id } => write!(f, "{kind}:{id}"),
        }
    }
}
string_wire!(
    Ref,
    "^((Z|[A-Z][A-Z0-9]{1,9})-[1-9][0-9]*|wiki:[a-z0-9][a-z0-9/_-]{0,119}|[a-z][a-z_]*:[0-9a-fA-F-]{36})$"
);
pub(crate) fn slug(s: &str, wiki: bool) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes().all(|c| {
            c.is_ascii_lowercase()
                || c.is_ascii_digit()
                || c == b'-'
                || wiki && matches!(c, b'_' | b'/')
        })
}

#[derive(Debug, Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct KeyName(String);
impl KeyName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn parts(&self) -> (&str, &str) {
        self.0.split_once('/').expect("validated key name")
    }
}
impl FromStr for KeyName {
    type Err = ErrorCode;
    fn from_str(s: &str) -> Result<Self, ErrorCode> {
        let (collection, name) = s.split_once('/').ok_or(ErrorCode::InvalidInput)?;
        if !slug(collection, false)
            || !name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
            || !name
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
        {
            return Err(ErrorCode::InvalidInput);
        }
        Ok(Self(s.into()))
    }
}
impl fmt::Display for KeyName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
string_wire!(KeyName, "^[a-z0-9][a-z0-9-]*/[A-Z_][A-Z_0-9]*$");

#[derive(Zeroize, ZeroizeOnDrop, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct Secret(String);
impl Secret {
    pub fn new(value: String) -> Result<Self, ErrorCode> {
        let secret = Self(value);
        if secret.0.len() > 8192 {
            return Err(ErrorCode::TooLarge);
        }
        if secret.0.contains('\0') {
            return Err(ErrorCode::InvalidInput);
        }
        Ok(secret)
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}
impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d).map_err(|_| D::Error::custom("invalid secret"))?;
        Self::new(s).map_err(D::Error::custom)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub enum Minutes {
    Fifteen = 15,
    Thirty = 30,
    Sixty = 60,
    EightHours = 480,
    TwentyFourHours = 1440,
}
impl From<Minutes> for u16 {
    fn from(m: Minutes) -> Self {
        m as u16
    }
}
impl TryFrom<u16> for Minutes {
    type Error = ErrorCode;
    fn try_from(n: u16) -> Result<Self, ErrorCode> {
        match n {
            15 => Ok(Self::Fifteen),
            30 => Ok(Self::Thirty),
            60 => Ok(Self::Sixty),
            480 => Ok(Self::EightHours),
            1440 => Ok(Self::TwentyFourHours),
            _ => Err(ErrorCode::InvalidInput),
        }
    }
}
impl JsonSchema for Minutes {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Minutes".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({"type":"integer","enum":[15,30,60,480,1440]})
    }
}
