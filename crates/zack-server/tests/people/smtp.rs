//! The real server talks to a relay that accepts exactly one recipient over TLS.
use super::*;
use std::path::PathBuf;
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
    process::Command,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
};

struct Relay {
    listener: TcpListener,
    certificate: PathBuf,
    tls: TlsAcceptor,
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.certificate);
    }
}

impl Relay {
    async fn new() -> Self {
        // Only the public certificate goes to disk. The key comes back through the pipe.
        let certificate = std::env::temp_dir().join(format!("{}.pem", Id::new_v4()));
        let key = Command::new("openssl")
            .args("req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1".split(' '))
            .args([
                "-subj",
                "/CN=localhost",
                "-addext",
                "subjectAltName=IP:127.0.0.1",
            ])
            .args([
                "-addext",
                "basicConstraints=critical,CA:FALSE",
                "-keyout",
                "-",
                "-out",
            ])
            .arg(&certificate)
            .output()
            .await
            .expect("openssl 3");
        assert!(key.status.success());
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from_pem_file(&certificate).unwrap()],
                PrivateKeyDer::from_pem_slice(&key.stdout).unwrap(),
            )
            .unwrap();
        Self {
            listener: TcpListener::bind("127.0.0.1:0").await.unwrap(),
            certificate,
            tls: TlsAcceptor::from(Arc::new(config)),
        }
    }

    fn configure(&self, mut program: Command, security: &str) -> Command {
        program
            .env("SMTP_HOST", "127.0.0.1")
            .env(
                "SMTP_PORT",
                self.listener.local_addr().unwrap().port().to_string(),
            )
            .env("SMTP_SECURITY", security)
            .env("SMTP_FROM", "Zack <sender@example.test>")
            .env("SMTP_USER", "team")
            .env("SMTP_PASSWORD", "never-print-this")
            .env("SSL_CERT_FILE", &self.certificate);
        program
    }

    async fn accept(&self) -> (tokio::net::TcpStream, std::net::SocketAddr) {
        tokio::time::timeout(Duration::from_secs(10), self.listener.accept())
            .await
            .expect("no connection to the relay")
            .unwrap()
    }

    async fn receive(&self, starttls: bool, recipient: &str) -> String {
        self.receive_with_login(starttls, recipient, 235).await
    }

    async fn receive_with_login(&self, starttls: bool, recipient: &str, status: u16) -> String {
        let (mut socket, _) = self.accept().await;
        if starttls {
            expect(&mut socket, "220 ready", "EHLO ").await;
            expect(
                &mut socket,
                "250-relay\r\n250-AUTH PLAIN\r\n250 STARTTLS",
                "STARTTLS",
            )
            .await;
            socket.write_all(b"220 go ahead\r\n").await.unwrap();
        }
        let mut tls = self.tls.accept(socket).await.unwrap();
        if !starttls {
            tls.write_all(b"220 ready\r\n").await.unwrap();
        }
        expect(&mut tls, "", "EHLO ").await;
        let login = expect(&mut tls, "250-relay\r\n250 AUTH PLAIN", "AUTH PLAIN ").await;
        assert_eq!(
            keys::unb64(login.trim_start_matches("AUTH PLAIN ").trim()).unwrap(),
            b"\0team\0never-print-this"
        );
        if status != 235 {
            tls.write_all(format!("{status} refused never-print-this\r\n").as_bytes())
                .await
                .unwrap();
            return String::new();
        }
        expect(&mut tls, "235 yes", "MAIL FROM:<sender@example.test>").await;
        expect(&mut tls, "250 yes", &format!("RCPT TO:<{recipient}>")).await;
        expect(&mut tls, "250 yes", "DATA").await;
        tls.write_all(b"354 send it\r\n").await.unwrap();
        let mut reader = BufReader::new(&mut tls);
        let mut data = String::new();
        while !data.ends_with("\r\n.\r\n") {
            assert!(reader.read_line(&mut data).await.unwrap() > 0);
        }
        tls.write_all(b"250 accepted\r\n").await.unwrap();
        let _ = tls.shutdown().await;
        assert!(data.contains("multipart/alternative"));
        assert!(data.contains("text/plain") && data.contains("text/html"));
        data
    }
}

async fn expect<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut S,
    reply: &str,
    command: &str,
) -> String {
    if !reply.is_empty() {
        socket
            .write_all(format!("{reply}\r\n").as_bytes())
            .await
            .unwrap();
    }
    let mut line = String::new();
    BufReader::new(socket).read_line(&mut line).await.unwrap();
    assert!(line.starts_with(command), "expected {command}");
    line
}

#[tokio::test]
async fn test_mail_checks_the_certificate_and_never_prints_the_relays_reply() {
    let relay = Relay::new().await;
    let send = || {
        let mut cmd = relay.configure(mail::server(), "tls");
        cmd.args(mail::TEST);
        cmd
    };
    let mut untrusted = send();
    untrusted.env_remove("SSL_CERT_FILE");
    let refused = async {
        let (socket, _) = relay.accept().await;
        assert!(relay.tls.accept(socket).await.is_err());
    };
    let (output, ()) = tokio::join!(untrusted.output(), refused);
    let output = output.unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("TLS"));

    for status in [535, 550, 235] {
        let mut cmd = send();
        let (output, data) = tokio::join!(
            cmd.output(),
            relay.receive_with_login(false, "ben@example.test", status)
        );
        let output = output.unwrap();
        let all = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
        assert!(!all.contains("never-print-this"));
        assert_eq!(output.status.success(), status == 235, "{all}");
        if status != 235 {
            assert!(all.contains("SMTP_USER"));
        } else {
            assert!(all.contains("accepted"));
            assert!(data.contains("Subject: Test email from Zack"));
            assert!(!data.contains("/join/"));
        }
    }
}

#[tokio::test]
async fn only_a_member_gets_a_code_and_only_an_owner_can_mail_an_invitation() {
    let relay = Relay::new().await;
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let (_, member) = lab.colleague(&owner, "Noor", "member").await;
    let server = start(relay.configure(program(&lab.admin, &lab.database), "starttls")).await;
    let http = zack_proto::http::client();
    let ask = async |email: &str| {
        let reply = http
            .post(format!("{}/api/auth/email", server.origin))
            .json(&json!({"email": email}))
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), 200);
        reply.json::<Value>().await.unwrap()
    };
    let unknown = ask("stranger@example.test").await;
    let known = ask("mara@example.test").await;
    assert_eq!(unknown["message"], known["message"]);
    assert_eq!(
        lab.count("SELECT count(*) FROM auth_challenges WHERE kind='otp'")
            .await,
        1
    );
    let code = relay.receive(true, "mara@example.test").await;
    assert!(code.contains("is your Zack code"));

    let invite = async |cookie: &str| {
        let csrf = lab.get("/people", &owner).await.hidden("csrf");
        let fields = [
            ("csrf", csrf.as_str()),
            ("action", "invite"),
            ("name", "Ben"),
            ("email", "ben@example.test"),
            ("role", "member"),
        ];
        http.post(format!("{}/people", server.origin))
            .header("origin", &server.origin)
            .header("cookie", cookie)
            .header("content-type", FORM)
            .body(form(&fields))
            .send()
            .await
            .unwrap()
    };
    assert_eq!(invite(&member).await.status(), 403);
    let reply = invite(&owner).await;
    assert_eq!(reply.status(), 200);
    let invitation = relay.receive(true, "ben@example.test").await;
    assert!(invitation.contains("Mara invited you to Zack"));
    assert!(invitation.contains("/join/"));
    drop(server.child);
    lab.done().await;
}

#[tokio::test]
async fn a_relay_without_starttls_gets_neither_login_nor_mail() {
    let relay = Relay::new().await;
    let mut cmd = relay.configure(mail::server(), "starttls");
    cmd.env("ZACK_PUBLIC_ORIGIN", "https://board.example.test:8443")
        .args(mail::TEST);
    let plain = async {
        let (mut socket, _) = relay.accept().await;
        let hello = expect(&mut socket, "220 ready", "EHLO ").await;
        assert_eq!(hello.trim(), "EHLO board.example.test");
        socket
            .write_all(b"250-relay\r\n250 AUTH PLAIN\r\n")
            .await
            .unwrap();
        let mut line = String::new();
        BufReader::new(socket).read_line(&mut line).await.unwrap();
        assert!(line.is_empty() || line.starts_with("QUIT"));
    };
    let (output, ()) = tokio::join!(cmd.output(), plain);
    let output = output.unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("TLS"));
}

#[tokio::test]
async fn extra_data_after_starttls_is_an_unexpected_reply() {
    let relay = Relay::new().await;
    let mut cmd = relay.configure(mail::server(), "starttls");
    cmd.args(mail::TEST);
    let extra = async {
        let (mut socket, _) = relay.accept().await;
        expect(&mut socket, "220 ready", "EHLO ").await;
        expect(&mut socket, "250-relay\r\n250 STARTTLS", "STARTTLS").await;
        socket
            .write_all(b"220 go ahead\r\n250 never-print-this\r\n")
            .await
            .unwrap();
    };
    let (output, ()) = tokio::join!(cmd.output(), extra);
    let output = output.unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("unexpected SMTP reply"), "{error}");
    assert!(!error.contains("never-print-this"));
}

#[tokio::test]
async fn the_morning_mail_goes_to_the_same_relay() {
    let relay = Relay::new().await;
    let lab = Lab::new().await;
    let owner = lab.owner().await;
    let mara = lab.person("Mara").await;
    let issue = json!({"id": Id::new_v4(), "mode": "commit",
        "fields": {"title": "Pay the printer", "assignee": mara, "due_on": "2020-01-01"}});
    lab.own_op(&owner, "issue.create", issue).await.is(200);
    // Pick a UTC offset that makes it a weekday morning even when the test runs on Sunday.
    lab.exec(
        "UPDATE actors SET digest=true, digest_zone=(
        SELECT zone FROM (SELECT 'UTC' || n AS zone FROM generate_series(-48,48) n) offsets
        WHERE extract(isodow FROM now() AT TIME ZONE zone)<6
        AND extract(hour FROM now() AT TIME ZONE zone)=9 LIMIT 1) WHERE name='Mara'",
    )
    .await;
    let server = start(relay.configure(program(&lab.admin, &lab.database), "tls")).await;
    let digest = relay.receive(false, "mara@example.test").await;
    assert!(digest.contains("Subject: 1 issue is due"));
    assert!(digest.contains("Pay the printer"));
    drop(server.child);
    lab.done().await;
}

#[tokio::test]
#[cfg(target_os = "linux")]
async fn the_test_mail_follows_the_language_of_the_machine() {
    let relay = Relay::new().await;
    let mut cmd = relay.configure(mail::server(), "tls");
    cmd.env("LANG", "de_DE.UTF-8").args(mail::TEST);
    let (output, data) = tokio::join!(cmd.output(), relay.receive(false, "ben@example.test"));
    let output = output.unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Posteingang"));
    assert!(data.contains("Subject: Testmail von Zack"));
    assert!(data.contains("Dies ist eine Testmail"));
}
