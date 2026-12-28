//! Which address may be a Zack server, for every program that asks one.
use url::Url;

pub fn is_loopback(url: &Url) -> bool {
    match url.host_str() {
        Some("localhost") => true,
        Some(host) => host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}
/// Scheme, host and port only: HTTPS, or plain HTTP on this machine.
pub fn canonical(url: &str) -> Result<String, String> {
    let url = url.trim();
    let parsed = if url.contains("://") {
        Url::parse(url)
    } else {
        Url::parse(url).or_else(|_| Url::parse(&format!("https://{url}")))
    }
    .ok();
    // Only scheme and host are repeated. Anything else in the input may be a password.
    let shown = parsed
        .as_ref()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map_or_else(|| "this".into(), |u| u.origin().ascii_serialization());
    let bad = |why: &str| format!("Cannot use {shown} as the Zack URL. {why}");
    let example = "Example: https://zack.example.com";
    let parsed = parsed.ok_or_else(|| bad(example))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(bad("Leave out user name and password."));
    }
    match parsed.scheme() {
        "https" if parsed.host_str().is_some() => {}
        "http" if is_loopback(&parsed) => {}
        "http" => return Err(bad("Use https outside this machine.")),
        _ => return Err(bad(example)),
    }
    Ok(parsed.origin().ascii_serialization())
}
