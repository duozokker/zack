//! Mail is set up and tested on the machine of the server.
use tokio::process::Command;

pub(super) fn server() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zack-server"));
    cmd.env_clear().kill_on_drop(true);
    cmd
}

pub(super) const TEST: [&str; 2] = ["--test-mail", "ben@example.test"];

#[tokio::test]
async fn startup_and_the_test_command_explain_incomplete_settings_without_a_database() {
    for (args, expected) in [
        (&[][..], "set both SMTP_USER and SMTP_PASSWORD"),
        (&TEST[..], "SMTP_USER und SMTP_PASSWORD"),
    ] {
        let output = server()
            .args(args)
            .env("LANG", "de_DE")
            .env("SMTP_HOST", "smtp.example.test")
            .env("SMTP_FROM", "team@example.test")
            .env("SMTP_PASSWORD", "never-print-this")
            .env("NO_COLOR", "1")
            .output()
            .await
            .unwrap();
        assert!(!output.status.success());
        let all = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
        assert!(all.contains(expected), "{all}");
        assert!(!all.contains("never-print-this"));
    }
    let output = server().args(TEST).output().await.unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("SMTP or Resend"));
    let bad = server()
        .args(["--test-mail", "a@example.test,b@example.test"])
        .env("SMTP_FROM", "team@example.test")
        .env("SMTP_HOST", "127.0.0.1")
        .env("SMTP_PORT", "1")
        .output()
        .await
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("one email address"));
}

#[tokio::test]
async fn startup_rejects_a_port_url_or_space_in_the_smtp_host() {
    for host in [
        "smtp.example.com:587",
        "smtp://smtp.example.com",
        "smtp host",
    ] {
        let output = server()
            .env("SMTP_HOST", host)
            .env("SMTP_FROM", "team@example.test")
            .output()
            .await
            .unwrap();
        assert!(!output.status.success());
        let all = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
        assert!(
            all.contains("SMTP_HOST") && all.contains("SMTP_PORT"),
            "{all}"
        );
    }
}

#[tokio::test]
async fn the_usage_line_names_the_test_command_in_both_languages() {
    for (lang, address) in [("en_US", "ADDRESS"), ("de_DE", "ADRESSE")] {
        let output = server()
            .env("LANG", lang)
            .arg("--test-mail")
            .output()
            .await
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(&format!("--test-mail {address}"))
        );
    }
}
