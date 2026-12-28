//! What an installation signs to prove that it holds its key. The only place that fixes the bytes.
use sha2::{Digest, Sha256};

/// Method, path with query, body digest, token digest, Unix seconds and nonce, joined by LF.
/// Digests are lowercase hex SHA-256. The token is the bearer token, the posted refresh token on
/// `/oauth/token`, or the empty string.
pub fn message(
    method: &str,
    target: &str,
    body: &[u8],
    token: &str,
    timestamp: &str,
    nonce: &str,
) -> String {
    let (body, token) = (Sha256::digest(body), Sha256::digest(token));
    format!("{method}\n{target}\n{body:x}\n{token:x}\n{timestamp}\n{nonce}")
}

#[cfg(test)]
mod tests {
    /// Changing these bytes locks out every installation, so they are pinned here.
    #[test]
    fn signed_bytes_are_pinned() {
        assert_eq!(
            super::message("POST", "/a?b=1", b"{}", "", "1700000000", "n"),
            "POST\n/a?b=1\n44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n1700000000\nn"
        );
    }
}
