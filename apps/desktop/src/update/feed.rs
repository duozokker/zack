//! The release signature binds the version and platform to the exact archive served by the bucket.
use crate::i18n::messages;
use reqwest::{
    Url,
    blocking::{Client, Response},
    header::LOCATION,
    redirect::Policy,
};
use ring::{digest, signature};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    path::Path,
    time::Duration,
};

const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_ARCHIVE: u64 = 256 * 1024 * 1024;
/// GitHub serves release files through these hosts after a redirect.
const GITHUB_ASSET_HOSTS: [&str; 2] = [
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];
const MAX_RELEASE_REDIRECTS: usize = 3;

/// `owner/repo` for https://github.com/<owner>/<repo>/releases/(latest/download|download/<tag>)/<file>.
fn github_release_file(url: &Url) -> Option<String> {
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let parts: Vec<&str> = url.path().strip_prefix('/')?.split('/').collect();
    match parts.as_slice() {
        [owner, repo, "releases", "latest", "download", file]
        | [owner, repo, "releases", "download", _, file]
            if !owner.is_empty() && !repo.is_empty() && !file.is_empty() =>
        {
            Some(format!("{owner}/{repo}").to_ascii_lowercase())
        }
        _ => None,
    }
}

/// A GitHub release file redirects to the release it belongs to, then to GitHub's asset storage.
/// Only those hops are followed: HTTPS only, within the same repository's releases, then to
/// GitHub's asset hosts. Any other feed keeps refusing every redirect.
fn release_redirect_allowed(from: &Url, to: &Url) -> bool {
    let Some(repository) = github_release_file(from) else { return false };
    if to.scheme() != "https" || to.port().is_some() || !to.username().is_empty() || to.password().is_some() {
        return false;
    }
    match to.host_str() {
        Some("github.com") => github_release_file(to).as_deref() == Some(repository.as_str()),
        Some(host) => GITHUB_ASSET_HOSTS.contains(&host),
        None => false,
    }
}

#[derive(Clone, Debug)]
pub(super) enum Error {
    Offline,
    Feed,
    Signature,
    Download,
    Install,
}

impl Error {
    pub(super) fn message(&self) -> &'static str {
        match self {
            Self::Offline => messages::desktop_update_offline(),
            Self::Feed => messages::desktop_update_invalid_feed(),
            Self::Signature => messages::desktop_update_invalid_signature(),
            Self::Download => messages::desktop_update_invalid_download(),
            Self::Install => messages::desktop_update_installation_failed(),
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    version: Option<String>,
    platforms: HashMap<String, Artifact>,
}

#[derive(Deserialize)]
struct Artifact {
    #[serde(default)]
    version: Option<String>,
    file: String,
    size: u64,
    sha256: String,
    #[serde(default)]
    signature: String,
}

pub(super) struct Release {
    pub version: String,
    url: Url,
    pub metadata: Vec<u8>,
    size: u64,
    sha256: [u8; 32],
}

fn hex<const N: usize>(value: &str) -> Option<[u8; N]> {
    if value.len() != N * 2
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut result = [0; N];
    for (i, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(result)
}

fn version(value: &str) -> Option<[u64; 3]> {
    let parts: [&str; 3] = value.split('.').collect::<Vec<_>>().try_into().ok()?;
    let numbers = [
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ];
    (value == format!("{}.{}.{}", numbers[0], numbers[1], numbers[2])).then_some(numbers)
}

pub(super) fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux-x64"),
        ("windows", "x86_64") => Some("windows-x64"),
        ("macos", "aarch64" | "x86_64") => Some("macos-universal"),
        _ => None,
    }
}

pub(super) struct Feed {
    base: Url,
    key: [u8; 32],
    client: Client,
    /// Tests deliver every request to a local server instead, keeping the real URLs.
    #[cfg(test)]
    stand_in: Option<Url>,
}

impl Feed {
    pub fn new(base: &str, key: &str) -> Result<Self, Error> {
        Self::with_key(base, hex(key).ok_or(Error::Signature)?)
    }

    fn with_key(base: &str, key: [u8; 32]) -> Result<Self, Error> {
        let mut base = Url::parse(base).map_err(|_| Error::Feed)?;
        let loopback = matches!(base.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if (base.scheme() != "https" && !(base.scheme() == "http" && loopback))
            || base.host().is_none()
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err(Error::Feed);
        }
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        let client = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|_| Error::Feed)?;
        Ok(Self {
            base,
            key,
            client,
            #[cfg(test)]
            stand_in: None,
        })
    }

    fn request(&self, url: &Url, timeout: Duration) -> Result<Response, Error> {
        #[cfg(test)]
        let url = &match &self.stand_in {
            Some(server) => {
                let mut local = server.join(&format!("{}{}", url.host_str().unwrap_or(""), url.path())).map_err(|_| Error::Feed)?;
                local.set_query(url.query());
                local
            }
            None => url.clone(),
        };
        self.client.get(url.clone()).timeout(timeout).send().map_err(|error| {
            if error.is_connect() || error.is_timeout() {
                Error::Offline
            } else {
                Error::Download
            }
        })
    }

    fn get(&self, url: Url, timeout: Duration, error: Error) -> Result<Response, Error> {
        let follow = github_release_file(&url).is_some();
        let mut url = url;
        for hop in 0.. {
            let response = self.request(&url, timeout)?;
            if follow && response.status().is_redirection() {
                let next = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|location| location.to_str().ok())
                    .and_then(|location| url.join(location).ok());
                match next {
                    Some(next) if hop < MAX_RELEASE_REDIRECTS && release_redirect_allowed(&url, &next) => {
                        url = next;
                        continue;
                    }
                    _ => return Err(error),
                }
            }
            return if response.status().is_success() {
                Ok(response)
            } else {
                Err(error)
            };
        }
        unreachable!()
    }

    pub fn check(&self, current: &str, platform: &str) -> Result<Option<Release>, Error> {
        let url = self.base.join("latest.json").map_err(|_| Error::Feed)?;
        let mut bytes = Vec::new();
        self.get(url, Duration::from_secs(8), Error::Feed)?
            .take(MAX_MANIFEST + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Feed)?;
        self.validate(bytes, current, platform)
    }

    pub fn validate(
        &self,
        bytes: Vec<u8>,
        current: &str,
        platform: &str,
    ) -> Result<Option<Release>, Error> {
        if bytes.len() as u64 > MAX_MANIFEST {
            return Err(Error::Feed);
        }
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|_| Error::Feed)?;
        let Some(artifact) = manifest.platforms.get(platform) else { return Ok(None) };
        let build = artifact.version.as_ref().or(manifest.version.as_ref()).ok_or(Error::Feed)?;
        if version(build).ok_or(Error::Feed)? <= version(current).ok_or(Error::Feed)? {
            return Ok(None);
        }
        let suffix = if platform == "linux-x64" {
            ".tar.gz"
        } else {
            ".zip"
        };
        if !artifact.file.starts_with("Zack-") // i18n-ignore: signed archive name prefix
            || !artifact.file.ends_with(suffix)
            || artifact.file.len() > 159
            || !artifact
                .file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || !(1..=MAX_ARCHIVE).contains(&artifact.size)
        {
            return Err(Error::Feed);
        }
        let sha256 = hex(&artifact.sha256).ok_or(Error::Feed)?;
        let signed: [u8; 64] = hex(&artifact.signature).ok_or(Error::Signature)?;
        let message = signed_message(platform, build, artifact);
        signature::UnparsedPublicKey::new(&signature::ED25519, self.key)
            .verify(message.as_bytes(), &signed)
            .map_err(|_| Error::Signature)?;
        Ok(Some(Release {
            version: build.clone(),
            metadata: bytes,
            url: self.base.join(&artifact.file).map_err(|_| Error::Feed)?,
            size: artifact.size,
            sha256,
        }))
    }

    pub fn download(&self, release: &Release, path: &Path) -> Result<(), Error> {
        let response = self.get(
            release.url.clone(),
            Duration::from_secs(120),
            Error::Download,
        )?;
        release.copy_verified(response, path)
    }
}

impl Release {
    pub fn copy_verified(&self, source: impl Read, path: &Path) -> Result<(), Error> {
        let mut bytes = source.take(self.size + 1);
        let mut file = File::create(path).map_err(|_| Error::Install)?;
        let mut buffer = [0; 64 * 1024];
        let mut hash = digest::Context::new(&digest::SHA256);
        let mut total = 0;
        loop {
            let count = bytes.read(&mut buffer).map_err(|_| Error::Download)?;
            if count == 0 {
                break;
            }
            let chunk = &buffer[..count];
            total += count as u64;
            hash.update(chunk);
            file.write_all(chunk).map_err(|_| Error::Install)?;
        }
        if total != self.size || hash.finish().as_ref() != self.sha256 {
            return Err(Error::Download);
        }
        file.sync_all().map_err(|_| Error::Install)
    }
}

pub(super) fn read_metadata(path: &Path) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| Error::Feed)?
        .take(MAX_MANIFEST + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Feed)?;
    Ok(bytes)
}

fn signed_message(platform: &str, version: &str, artifact: &Artifact) -> String {
    format!(
        // i18n-ignore: versioned signature payload
        "Zack desktop update v1\n{platform}\n{version}\n{}\n{}\n{}\n",
        artifact.file, artifact.size, artifact.sha256
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        thread,
    };

    const LATEST: &str = "/latest.json";
    const ARCHIVE: &str = "Zack-test.zip";
    const PAYLOAD: &[u8] = b"updated archive fixture";

    fn hex_string(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn key() -> Ed25519KeyPair {
        let der = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Ed25519KeyPair::from_pkcs8(der.as_ref()).unwrap()
    }

    fn manifest(key: &Ed25519KeyPair, platform: &str, sign_for: &str, file: &str) -> Vec<u8> {
        let artifact = Artifact {
            version: None,
            file: file.into(),
            size: PAYLOAD.len() as u64,
            sha256: hex_string(digest::digest(&digest::SHA256, PAYLOAD).as_ref()),
            signature: String::new(),
        };
        let signed = key.sign(signed_message(sign_for, "0.1.2", &artifact).as_bytes());
        serde_json::to_vec(&serde_json::json!({
            "version": "0.1.2",
            "platforms": {platform: {
                "file": artifact.file, "size": artifact.size, "sha256": artifact.sha256,
                "signature": hex_string(signed.as_ref())
            }}
        }))
        .unwrap()
    }

    fn server(
        files: Vec<(String, Vec<u8>)>,
        key: &Ed25519KeyPair,
    ) -> (Feed, thread::JoinHandle<()>) {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        let job = thread::spawn(move || {
            for (path, body) in files {
                let (mut client, _) = socket.accept().unwrap();
                client
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut header = String::new();
                BufReader::new(&client).read_line(&mut header).unwrap();
                assert_eq!(header.split_ascii_whitespace().nth(1), Some(path.as_str()));
                write!(
                    client,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                )
                .unwrap();
                client.write_all(&body).unwrap();
            }
        });
        (
            Feed::with_key(&base, key.public_key().as_ref().try_into().unwrap()).unwrap(),
            job,
        )
    }

    #[test]
    fn staged_archive_is_reverified_before_extraction() {
        let Some(platform) = platform() else { return };
        let name = if platform == "linux-x64" {
            "Zack-test.tar.gz"
        } else {
            ARCHIVE
        };
        let key = key();
        let (feed, job) = server(
            vec![
                (LATEST.into(), manifest(&key, platform, platform, name)),
                (format!("/{name}"), PAYLOAD.to_vec()),
            ],
            &key,
        );
        let release = feed.check("0.1.1", platform).unwrap().unwrap();
        let stage = tempfile::tempdir().unwrap();
        let download = stage.path().join("download");
        feed.download(&release, &download).unwrap();
        assert_eq!(std::fs::read(&download).unwrap(), PAYLOAD);
        let verified = stage.path().join("verified");
        release
            .copy_verified(File::open(&download).unwrap(), &verified)
            .unwrap();
        std::fs::write(&download, b"tampered").unwrap();
        assert!(matches!(
            release.copy_verified(File::open(&download).unwrap(), &verified),
            Err(Error::Download)
        ));
        job.join().unwrap();
    }

    #[test]
    fn only_offers_an_update_for_the_installed_platform() {
        let good = key();
        let linux = manifest(&good, "linux-x64", "linux-x64", "Zack-test.tar.gz");
        let mut combined: serde_json::Value = serde_json::from_slice(&linux).unwrap();
        combined.as_object_mut().unwrap().remove("version");
        combined["platforms"]["linux-x64"]["version"] = "0.1.2".into();
        let bytes = serde_json::to_vec(&combined).unwrap();
        let (feed, job) = server(Vec::new(), &good);
        assert!(feed.validate(bytes.clone(), "0.1.1", "macos-universal").unwrap().is_none());
        assert!(feed.validate(bytes.clone(), "0.1.3", "linux-x64").unwrap().is_none());
        assert_eq!(feed.validate(bytes, "0.1.1", "linux-x64").unwrap().unwrap().version, "0.1.2");
        job.join().unwrap();
    }

    #[test]
    fn rejects_wrong_key_platform_old_version_and_damaged_payloads() {
        let good = key();
        let untrusted = key();
        for (signer, signed_platform) in [(&untrusted, "windows-x64"), (&good, "macos-universal")] {
            let (feed, job) = server(
                vec![(
                    LATEST.into(),
                    manifest(signer, "windows-x64", signed_platform, ARCHIVE),
                )],
                &good,
            );
            assert!(matches!(
                feed.check("0.1.1", "windows-x64"),
                Err(Error::Signature)
            ));
            job.join().unwrap();
        }
        let current = manifest(&good, "windows-x64", "windows-x64", ARCHIVE);
        let (feed, job) = server(vec![(LATEST.into(), current.clone())], &good);
        assert!(feed.check("0.1.3", "windows-x64").unwrap().is_none());
        job.join().unwrap();
        assert!(matches!(
            feed.check("0.1.1", "windows-x64"),
            Err(Error::Offline)
        ));

        for damaged in [
            PAYLOAD[..PAYLOAD.len() - 1].to_vec(),
            vec![b'x'; PAYLOAD.len()],
        ] {
            let (feed, job) = server(
                vec![
                    (LATEST.into(), current.clone()),
                    (format!("/{ARCHIVE}"), damaged),
                ],
                &good,
            );
            let release = feed.check("0.1.1", "windows-x64").unwrap().unwrap();
            let stage = tempfile::tempdir().unwrap();
            assert!(matches!(
                feed.download(&release, &stage.path().join("download")),
                Err(Error::Download)
            ));
            job.join().unwrap();
        }
    }

    /// One response of the stand-in: the request it expects (by its real URL), then status, Location and body.
    type Step = (String, u16, Option<String>, Vec<u8>);

    /// A local server standing in for github.com and its asset host. It answers the steps in order.
    fn stand_in(steps: Vec<Step>, key: &Ed25519KeyPair, base: &str) -> (Feed, thread::JoinHandle<Vec<String>>) {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let local = Url::parse(&format!("http://{}/", socket.local_addr().unwrap())).unwrap();
        let job = thread::spawn(move || {
            let mut seen = Vec::new();
            for (expected, status, location, body) in steps {
                let (mut client, _) = socket.accept().unwrap();
                client.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut header = String::new();
                BufReader::new(&client).read_line(&mut header).unwrap();
                let path = header.split_ascii_whitespace().nth(1).unwrap().to_string();
                seen.push(format!("https:/{path}"));
                assert_eq!(format!("https:/{path}"), expected);
                let location = location.map(|l| format!("Location: {l}\r\n")).unwrap_or_default();
                write!(
                    client,
                    "HTTP/1.1 {status} X\r\nConnection: close\r\n{location}Content-Length: {}\r\n\r\n",
                    body.len()
                )
                .unwrap();
                client.write_all(&body).unwrap();
            }
            seen
        });
        let mut feed = Feed::with_key(base, key.public_key().as_ref().try_into().unwrap()).unwrap();
        feed.stand_in = Some(local);
        (feed, job)
    }

    const GITHUB: &str = "https://github.com/duozokker/zack/releases/latest/download";
    const ASSET: &str = "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sig=x";

    fn tagged(file: &str) -> String {
        format!("https://github.com/duozokker/zack/releases/download/desktop-v0.1.2/{file}")
    }

    fn redirect(url: &str, to: &str) -> Step {
        (url.into(), 302, Some(to.into()), Vec::new())
    }

    #[test]
    fn follows_github_release_redirects_and_still_verifies_the_archive() {
        let key = key();
        let latest = manifest(&key, "windows-x64", "windows-x64", ARCHIVE);
        let archive_asset = format!("{ASSET}&file=archive");
        let (feed, job) = stand_in(
            vec![
                redirect(&format!("{GITHUB}/latest.json"), &tagged("latest.json")),
                redirect(&tagged("latest.json"), ASSET),
                (ASSET.into(), 200, None, latest),
                redirect(&format!("{GITHUB}/{ARCHIVE}"), &tagged(ARCHIVE)),
                redirect(&tagged(ARCHIVE), &archive_asset),
                (archive_asset.clone(), 200, None, PAYLOAD.to_vec()),
            ],
            &key,
            GITHUB,
        );
        let release = feed.check("0.1.1", "windows-x64").unwrap().unwrap();
        let stage = tempfile::tempdir().unwrap();
        feed.download(&release, &stage.path().join("download")).unwrap();
        assert_eq!(std::fs::read(stage.path().join("download")).unwrap(), PAYLOAD);
        assert_eq!(job.join().unwrap().len(), 6);
    }

    #[test]
    fn a_damaged_archive_behind_github_redirects_is_still_rejected() {
        let key = key();
        let latest = manifest(&key, "windows-x64", "windows-x64", ARCHIVE);
        let (feed, job) = stand_in(
            vec![
                redirect(&format!("{GITHUB}/latest.json"), ASSET),
                (ASSET.into(), 200, None, latest),
                redirect(&format!("{GITHUB}/{ARCHIVE}"), ASSET),
                (ASSET.into(), 200, None, b"x".repeat(PAYLOAD.len())),
            ],
            &key,
            GITHUB,
        );
        let release = feed.check("0.1.1", "windows-x64").unwrap().unwrap();
        let stage = tempfile::tempdir().unwrap();
        assert!(matches!(feed.download(&release, &stage.path().join("download")), Err(Error::Download)));
        job.join().unwrap();
    }

    #[test]
    fn refuses_github_redirects_that_leave_its_release_hosts() {
        let key = key();
        let start = format!("{GITHUB}/latest.json");
        let hop = |n: u8| format!("https://github.com/duozokker/zack/releases/download/v{n}/latest.json");
        // Each case lists the requests the client makes before it refuses.
        let cases = [
            vec![redirect(&start, "https://downloads.evil.example/latest.json")],
            vec![redirect(&start, &ASSET.replace("https:", "http:"))],
            vec![redirect(&start, "https://github.com/other/zack/releases/download/v1/latest.json")],
            vec![redirect(&start, &ASSET.replace(".com/", ".com:8443/"))],
            vec![redirect(&start, ASSET), redirect(ASSET, &format!("{ASSET}&again"))],
            vec![
                redirect(&start, &hop(1)),
                redirect(&hop(1), &hop(2)),
                redirect(&hop(2), &hop(3)),
                redirect(&hop(3), ASSET),
            ],
        ];
        for steps in cases {
            let expected: Vec<String> = steps.iter().map(|step| step.0.clone()).collect();
            let (feed, job) = stand_in(steps, &key, GITHUB);
            assert!(matches!(feed.check("0.1.1", "windows-x64"), Err(Error::Feed)), "{expected:?}");
            assert_eq!(job.join().unwrap(), expected);
        }
    }

    #[test]
    fn any_other_feed_still_refuses_every_redirect() {
        let key = key();
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        let job = thread::spawn(move || {
            let (mut client, _) = socket.accept().unwrap();
            let mut header = String::new();
            BufReader::new(&client).read_line(&mut header).unwrap();
            write!(
                client,
                "HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: /elsewhere/latest.json\r\nContent-Length: 0\r\n\r\n"
            )
            .unwrap();
        });
        let feed = Feed::with_key(&base, key.public_key().as_ref().try_into().unwrap()).unwrap();
        assert!(matches!(feed.check("0.1.1", "windows-x64"), Err(Error::Feed)));
        job.join().unwrap();
    }

    #[test]
    fn only_github_release_files_follow_redirects() {
        let github = |path: &str| Url::parse(&format!("https://github.com{path}")).unwrap();
        assert!(github_release_file(&github("/o/r/releases/latest/download/latest.json")).is_some());
        assert!(github_release_file(&github("/o/r/releases/download/v1/latest.json")).is_some());
        assert!(github_release_file(&github("/o/r/archive/main.zip")).is_none());
        assert!(github_release_file(&Url::parse("http://github.com/o/r/releases/latest/download/x").unwrap()).is_none());
        assert!(github_release_file(&Url::parse("https://downloads.example/o/r/releases/latest/download/x").unwrap()).is_none());
    }

}
