//! Run only inside the disposable Secret Service created by scripts/test-keyring.sh.
use super::*;

fn isolated() -> Bench {
    assert_eq!(
        std::env::var("ZACK_TEST_PRIVATE_KEYRING").as_deref(),
        Ok("1")
    );
    assert!(!zack_credentials::file_requested());
    let mut bench = Bench::new();
    bench.store.file_store = false;
    bench
}

fn metadata(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap();
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(v["credential_store"]["keyring"].is_string());
    for k in ["access_token", "refresh_token", "proof_private_key_b64"] {
        assert!(v.get(k).is_none(), "{k} on disk");
    }
    v
}

fn legacy(bench: &Bench, origin: &str) -> PathBuf {
    // Explicit file fixture, as written before the store field existed.
    bench.sign_in(origin, 0);
    let path = bench.store.dir(PROFILE).unwrap().join("profile.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    v.as_object_mut().unwrap().remove("credential_store");
    fs::write(&path, v.to_string()).unwrap();
    path
}

#[tokio::test]
async fn legacy_prime_refreshes_without_a_bus_and_saves_the_cursor() {
    let bench = Bench::new();
    let mock = bench.mock(rotating()).await;
    let path = legacy(&bench, &mock.origin);
    let result = bench
        .command(&["prime", "--since", "last"])
        .env_remove("ZACK_CREDENTIAL_STORE")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/no-such-test-bus")
        .output()
        .await
        .unwrap();
    assert!(result.status.success(), "{}", err(&result));
    assert_eq!(mock.to("/oauth/token").len(), 1);
    let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["refresh_token"], "rt-1");
    assert_eq!(saved["briefing_seq"], "1");
    assert!(saved.get("credential_store").is_none());
}

#[tokio::test]
async fn legacy_listener_refreshes_without_a_bus() {
    let bench = Bench::new();
    let mock = bench
        .mock(|call| match &*call.target {
            "/oauth/token" => tokens(1),
            _ => silent_stream(call),
        })
        .await;
    legacy(&bench, &mock.origin);
    let _child = bench
        .command(&["daemon", "--foreground"])
        .env_remove("ZACK_CREDENTIAL_STORE")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/no-such-test-bus")
        .spawn()
        .unwrap();
    let socket = bench.store.socket(PROFILE);
    listening(&socket).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        let status = json!({"type":"status"});
        while daemon::ask(&socket, &status).await.unwrap()["online"] != true {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    daemon::stop(&bench.store, PROFILE).await.unwrap();
    assert_eq!(mock.to("/oauth/token").len(), 1);
    assert_eq!(mock.to("/api/v1/stream")[0].bearer(), "at-1");
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn legacy_lingering_listener_stays_on_file_even_with_a_bus() {
    use zack_cli::road::trust::{Own, new_secret};
    let bench = isolated();
    let mock = bench.mock(rotating()).await;
    legacy(&bench, &mock.origin);
    let mut own = Own::new(&new_secret(), Id::from_u128(2), mock.origin.clone());
    own.lingers = true;
    own.save(&bench.store.profile_dir(PROFILE).unwrap())
        .unwrap();
    let result = bench.zack(&["prime"], "").await;
    assert!(result.status.success(), "{}", err(&result));
    let saved = bench.store.load(PROFILE).unwrap();
    assert!(saved.credential_store == Some(zack_credentials::Storage::File));
    assert_eq!(saved.refresh_token, "rt-1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "scripts/test-keyring.sh"]
async fn migrate_once_across_processes() {
    let bench = isolated();
    let mock = bench.mock(rotating()).await;
    let path = legacy(&bench, &mock.origin);
    check_rotation(&bench, &mock).await;
    let mut altered = metadata(&path);
    altered["origin"] = "https://other.example".into();
    fs::write(&path, altered.to_string()).unwrap();
    assert!(bench.store.load(PROFILE).is_err());
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn interrupted_file_replace_preserves_the_successor() {
    let bench = isolated();
    let dir = bench.store.dir(PROFILE).unwrap();
    let path = dir.join("profile.json");
    let freeze = dir.clone();
    let rotate = rotating();
    let mock = bench
        .mock(move |call| {
            if call.target == "/oauth/token" {
                // Migration is complete before the request. Deny the subsequent atomic rename.
                metadata(&freeze.join("profile.json"));
                chmod(&freeze, 0o500);
            }
            rotate(call)
        })
        .await;
    legacy(&bench, &mock.origin);
    let result = bench.client().call_op("prime", &json!({}), None).await;
    chmod(&dir, 0o700);
    assert!(result.is_err());
    let old = metadata(&path);
    let recovered = bench.store.load(PROFILE).unwrap();
    assert_ne!(old["token_expires_at"], json!(recovered.token_expires_at));
    assert_eq!(recovered.refresh_token, "rt-1");
    assert!(recovered.refresh_unknown_since.is_none());
    bench
        .client()
        .call_op("prime", &json!({}), None)
        .await
        .unwrap();
    assert_eq!(mock.to("/oauth/token").len(), 1);
}

async fn server() -> Mock {
    Mock::start(None, |call| match &*call.target {
        "/api/v1/whoami" if call.bearer() == OLD_TOKEN => Answer::Json(
            200,
            json!({
                "workspace": Id::from_u128(1), "actor": Id::from_u128(2),
                "connection": Id::from_u128(4), "via":"api_token"
            }),
        ),
        "/oauth/device/code" => device(&format!("http://{}", call.headers["host"])),
        "/oauth/token" => tokens(1),
        "/oauth/revoke" => Answer::Json(200, json!({})),
        "/api/v1/op/prime" => ok(brief(41)),
        "/api/v1/op/directory" => ok(json!({"items":[{"name":"test laptop"}]})),
        _ => refused(404, "not_found"),
    })
    .await
}

#[tokio::test]
async fn connect_remembers_file_without_a_refresh_or_cursor_change() {
    let bench = Bench::new();
    let mock = server().await;
    bench.sign_in(&mock.origin, 900);
    let path = bench.store.dir(PROFILE).unwrap().join("profile.json");
    let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("credential_store");
    old["briefing_seq"] = json!(Seq::from(41));
    fs::write(path, old.to_string()).unwrap();
    let result = bench
        .command(&["connect", "--store", "file", "--no-daemon"])
        .env_remove("ZACK_CREDENTIAL_STORE")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/no-such-test-bus")
        .output()
        .await
        .unwrap();
    assert!(result.status.success(), "{}", err(&result));
    assert!(mock.to("/oauth/token").is_empty());
    assert!(
        bench.store.load(PROFILE).unwrap().credential_store
            == Some(zack_credentials::Storage::File)
    );
}

#[tokio::test]
async fn check_the_store_before_spending_a_computer_line() {
    let bench = Bench::new();
    let mock = server().await;
    let line = format!("{} {}", "a".repeat(20), "b".repeat(26));
    let failed = bench
        .command(&["connect", "--url", &mock.origin, "--no-daemon"])
        .env_remove("ZACK_CREDENTIAL_STORE")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/no-such-test-bus")
        .env("ZACK_COMPUTER_LINE", line)
        .env("ZACK_COMPUTER_SSH", "1")
        .output()
        .await
        .unwrap();
    assert!(err(&failed).contains("--store file"), "{}", err(&failed));
    assert!(mock.to("/oauth/token").is_empty());
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn a_detached_listener_uses_the_same_session_bus() {
    let bench = isolated();
    let mock = server().await;
    let sign_in = bench
        .zack(&["connect", "--url", &mock.origin, "--no-daemon"], "")
        .await;
    assert!(sign_in.status.success(), "{}", err(&sign_in));
    let id = bench.store.select(None).unwrap();
    let status = daemon::start_detached(&bench.store, &id, Path::new(BIN), None)
        .await
        .unwrap();
    daemon::stop(&bench.store, &id).await.unwrap();
    assert_eq!(status["profile_id"], id);
    metadata(&bench.store.dir(&id).unwrap().join("profile.json"));
}

#[tokio::test]
async fn absent_bus_requires_explicit_file_storage() {
    let bench = Bench::new();
    let mock = server().await;
    let args = ["connect", "--url", &mock.origin, "--no-daemon"];
    let run = async |args: &[&str]| {
        bench
            .command(args)
            .env_remove("ZACK_CREDENTIAL_STORE")
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/no-such-test-bus")
            .output()
            .await
            .unwrap()
    };
    let failed = run(&args).await;
    assert!(!failed.status.success());
    assert!(err(&failed).contains("--store file"));
    assert!(err(&failed).contains("ZACK_CREDENTIAL_STORE=file"));
    assert!(bench.store.list().unwrap().is_empty());
    assert!(mock.to("/oauth/device/code").is_empty());
    let result = run(&[&args[..], &["--store", "file"]].concat()).await;
    assert!(result.status.success(), "{}", err(&result));
    let id = bench.store.select(None).unwrap();
    assert!(
        bench.store.load(&id).unwrap().credential_store == Some(zack_credentials::Storage::File)
    );
    assert!(run(&["prime"]).await.status.success());
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn missing_entry_allows_reconnect_and_disconnect() {
    let bench = isolated();
    let mock = server().await;
    let result = bench
        .zack(&["connect", "--url", &mock.origin, "--no-daemon"], "")
        .await;
    assert!(result.status.success(), "{}", err(&result));
    let id = bench.store.select(None).unwrap();
    let path = bench.store.dir(&id).unwrap().join("profile.json");
    let remove = || zack_credentials::retire(&metadata(&path), &Value::Null).unwrap();
    remove();
    let failed = bench.zack(&["prime"], "").await;
    assert!(err(&failed).contains("zack connect"), "{}", err(&failed));
    for args in [
        &["connect", "--no-daemon"][..],
        &["connect", "--switch", "--no-daemon"],
    ] {
        let result = bench.zack(args, "").await;
        assert!(result.status.success(), "{}", err(&result));
        assert_eq!(bench.store.list().unwrap(), std::slice::from_ref(&id));
        assert!(bench.store.load(&id).unwrap().signed_in());
        remove();
    }
    let gone = bench.zack(&["disconnect"], "").await;
    assert!(gone.status.success(), "{}{}", out(&gone), err(&gone));
    assert!(!path.exists());
    assert!(mock.to("/oauth/revoke").is_empty());
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn interrupted_disconnect_can_finish_without_revoking_twice() {
    let bench = isolated();
    let dir = bench.store.dir(PROFILE).unwrap();
    let freeze = dir.clone();
    let mock = Mock::start(None, move |_| {
        chmod(&freeze, 0o500);
        Answer::Json(200, json!({}))
    })
    .await;
    bench.sign_in(&mock.origin, 900);
    let mut profile = bench.store.load(PROFILE).unwrap();
    profile.credential_store = None;
    bench.store.save(&profile).unwrap();
    let failed = bench.zack(&["disconnect"], "").await;
    chmod(&dir, 0o700);
    assert!(!failed.status.success());
    let path = dir.join("profile.json");
    assert!(zack_credentials::open(&mut metadata(&path)).is_err());
    let gone = bench.zack(&["disconnect"], "").await;
    assert!(gone.status.success(), "{}{}", out(&gone), err(&gone));
    assert!(!path.exists());
    assert_eq!(mock.to("/oauth/revoke").len(), 1);
}

#[tokio::test]
async fn disconnect_can_retry_a_failed_revocation_while_the_listener_stays() {
    let bench = Bench::new();
    let attempts = AtomicUsize::new(0);
    let mock = bench
        .mock(move |_| {
            if attempts.fetch_add(1, Ordering::Relaxed) == 0 {
                Answer::Hangup
            } else {
                Answer::Json(200, json!({}))
            }
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let lock = bench.store.dir(PROFILE).unwrap().join("daemon.lock");
    fs::create_dir(&lock).unwrap();
    let failed = bench.zack(&["disconnect"], "").await;
    assert!(!failed.status.success());
    assert_eq!(mock.to("/oauth/revoke").len(), 1);
    fs::remove_dir(lock).unwrap();
    let gone = bench.zack(&["disconnect"], "").await;
    assert!(gone.status.success(), "{}{}", out(&gone), err(&gone));
    assert_eq!(mock.to("/oauth/revoke").len(), 2);
}

#[tokio::test]
async fn disconnect_skips_a_damaged_profile() {
    let bench = Bench::new();
    let mock = server().await;
    bench.sign_in(&mock.origin, 900);
    let broken = bench.store.lock("aa-00000000").await.unwrap();
    door::own::write(broken.dir(), "profile.json", b"{}").unwrap();
    drop(broken);
    let gone = bench.zack(&["disconnect"], "").await;
    assert!(gone.status.success(), "{}{}", out(&gone), err(&gone));
    assert_eq!(mock.to("/oauth/revoke").len(), 1);
    assert_eq!(bench.store.list().unwrap(), ["aa-00000000"]);
}

/// Stop only the daemon that owns the name on the throwaway test bus.
struct Stopped(String);

impl Stopped {
    fn new() -> Self {
        let owner = std::process::Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.freedesktop.DBus",
                "--object-path",
                "/org/freedesktop/DBus",
                "--method",
                "org.freedesktop.DBus.GetConnectionUnixProcessID",
                "org.freedesktop.secrets",
            ])
            .output()
            .unwrap();
        let pid: u32 = out(&owner)
            .split_whitespace()
            .nth(1)
            .unwrap()
            .trim_end_matches(",)")
            .parse()
            .unwrap();
        let stopped = Self(pid.to_string());
        stopped.signal("-STOP");
        stopped
    }

    fn signal(&self, signal: &str) {
        assert!(
            std::process::Command::new("kill")
                .args([signal, &self.0])
                .status()
                .unwrap()
                .success()
        );
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        self.signal("-CONT");
    }
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn stalled_keyring_times_out_and_the_server_replays_the_successor() {
    let bench = isolated();
    let stopped = Arc::new(Mutex::new(None));
    let pause = stopped.clone();
    let mock = bench
        .mock(move |call| match (&*call.target, call.bearer()) {
            ("/oauth/token", _) => {
                // The server repeats its answer for the same old token for a short time.
                assert_eq!(call.form()["refresh_token"], "rt-0");
                pause
                    .lock()
                    .unwrap()
                    .get_or_insert_with(|| Some(Stopped::new()));
                tokens(1)
            }
            (_, "at-1") => ok(brief(1)),
            _ => refused(401, "unauthenticated"),
        })
        .await;
    legacy(&bench, &mock.origin);
    let run = || tokio::time::timeout(Duration::from_secs(12), bench.zack(&["prime"], ""));
    for call in ["refresh save", "profile read"] {
        let failed = run().await.unwrap_or_else(|_| panic!("{call} hung"));
        assert!(!failed.status.success());
        assert!(err(&failed).contains("keyring"), "{}", err(&failed));
    }
    drop(stopped.lock().unwrap().as_mut().unwrap().take());
    let next = bench.zack(&["prime"], "").await;
    assert!(next.status.success(), "{}", err(&next));
    assert_eq!(bench.store.load(PROFILE).unwrap().refresh_token, "rt-1");
    assert_eq!(mock.to("/oauth/token").len(), 2);
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn locked_keyring_keeps_the_reference_and_fails_closed() {
    let bench = isolated();
    let mock = server().await;
    let args = ["connect", "--url", &mock.origin, "--no-daemon"];
    let result = bench.zack(&args, "").await;
    assert!(result.status.success(), "{}", err(&result));
    let id = bench.store.select(None).unwrap();
    let path = bench.store.dir(&id).unwrap().join("profile.json");
    let before = metadata(&path);
    let locked = std::process::Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.secrets",
            "--object-path",
            "/org/freedesktop/secrets",
            "--method",
            "org.freedesktop.Secret.Service.Lock",
            "['/org/freedesktop/secrets/collection/login']",
        ])
        .output()
        .unwrap();
    assert!(locked.status.success(), "{}", err(&locked));
    let switch = bench
        .zack(&[&args[..], &["--switch", "--store", "file"]].concat(), "")
        .await;
    assert!(err(&switch).contains("keyring"));
    assert_eq!(mock.to("/oauth/device/code").len(), 1);
    let result = bench
        .command(&["prime"])
        .env("ZACK_CREDENTIAL_STORE", "file")
        .output()
        .await
        .unwrap();
    assert!(err(&result).contains("keyring"), "{}", err(&result));
    assert_ne!(result.status.code(), Some(77));
    bench.sign_in(&mock.origin, 900);
    let gone = bench.zack(&["disconnect"], "").await;
    assert!(!gone.status.success());
    assert!(err(&gone).contains("keyring"));
    assert_eq!(mock.to("/oauth/revoke").len(), 1);
    assert!(
        !bench
            .store
            .dir(PROFILE)
            .unwrap()
            .join("profile.json")
            .exists()
    );
    assert!(!out(&gone).contains("This computer is signed out"));
    assert_eq!(
        fs::read_to_string(bench.store.root().join("default-profile")).unwrap(),
        id
    );
    let new = isolated().zack(&args, "").await;
    assert!(err(&new).contains("--store file"));
    assert_eq!(before, metadata(&path));
    let other = server().await;
    let result = bench
        .zack(
            &[
                "connect",
                "--url",
                &other.origin,
                "--store",
                "file",
                "--no-daemon",
            ],
            "",
        )
        .await;
    assert!(result.status.success(), "{}", err(&result));
    assert_eq!(before, metadata(&path));
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn doctor_names_each_store_and_disconnect_removes_the_entry() {
    let bench = isolated();
    let mock = server().await;
    let result = bench
        .zack(&["connect", "--url", &mock.origin, "--no-daemon"], "")
        .await;
    assert!(result.status.success(), "{}", err(&result));
    let id = bench.store.select(None).unwrap();
    let path = bench.store.dir(&id).unwrap().join("profile.json");
    let mut saved = metadata(&path);
    let kept = bench
        .zack(&["connect", "--store", "file", "--no-daemon"], "")
        .await;
    assert!(kept.status.success(), "{}", err(&kept));
    assert!(out(&kept).contains("stays in the system keyring"));
    assert_eq!(saved, metadata(&path));
    let mut person = json!(bench.store.load(&id).unwrap());
    person["profile_id"] = "app".into();
    person.as_object_mut().unwrap().remove("credential_store");
    let mut desktop = zack_credentials::seal(person, false).unwrap();
    let app = bench.store.home().private_child("app").unwrap();
    door::own::write(&app, "profile.json", desktop.to_string().as_bytes()).unwrap();
    assert_ne!(saved["credential_store"], desktop["credential_store"]);
    bench.sign_in(&mock.origin, 900);
    let doctor = bench.zack(&["doctor"], "").await;
    assert!(out(&doctor).contains(&format!("{id} sign-in: system keyring")));
    assert!(out(&doctor).contains(&format!("{PROFILE} sign-in: file")));
    assert!(out(&doctor).contains("app sign-in: system keyring"));
    let gone = bench.zack(&["disconnect"], "").await;
    assert!(gone.status.success(), "{} {}", out(&gone), err(&gone));
    assert!(!path.exists());
    assert!(zack_credentials::open(&mut saved).is_err());
    assert!(zack_credentials::open(&mut desktop).is_err());
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn an_api_token_stays_in_the_keyring_until_disconnect() {
    let bench = isolated();
    let mock = token_server().await;
    let args = ["login", "--url", &mock.origin, "--token-stdin"];
    for _ in 0..2 {
        let result = bench.zack(&args, OLD_TOKEN).await;
        assert!(result.status.success(), "{}", err(&result));
    }
    assert_eq!(bench.store.list().unwrap().len(), 1);
    let id = bench.store.select(None).unwrap();
    let path = bench.store.dir(&id).unwrap().join("profile.json");
    let mut saved = metadata(&path);
    let result = bench.zack(&["op", "contact.save"], "{}").await;
    assert!(result.status.success(), "{}", err(&result));
    let gone = bench.zack(&["disconnect"], "").await;
    assert!(gone.status.success(), "{}", err(&gone));
    assert!(!path.exists());
    assert!(zack_credentials::open(&mut saved).is_err());
    assert!(mock.to("/oauth/revoke").is_empty());
    assert!(mock.to("/oauth/token").is_empty());
}

#[tokio::test]
async fn a_browser_sign_in_leaves_the_api_token_of_the_same_person_alone() {
    let bench = Bench::new();
    let mock = server().await;
    let login = bench
        .zack(
            &["login", "--url", &mock.origin, "--token-stdin"],
            OLD_TOKEN,
        )
        .await;
    assert!(login.status.success(), "{}", err(&login));
    let id = bench.store.select(None).unwrap();
    let result = bench
        .zack(&["connect", "--url", &mock.origin, "--no-daemon"], "")
        .await;
    assert!(result.status.success(), "{}", err(&result));
    assert_ne!(bench.store.select(None).unwrap(), id);
    assert!(bench.store.load(&id).unwrap().api_token());
    assert!(mock.to("/oauth/revoke").is_empty());
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn login_restores_a_missing_api_token_in_place() {
    let bench = isolated();
    let mock = server().await;
    let args = ["login", "--url", &mock.origin, "--token-stdin"];
    let first = bench.zack(&args, OLD_TOKEN).await;
    assert!(first.status.success(), "{}", err(&first));
    let id = bench.store.select(None).unwrap();
    let path = bench.store.dir(&id).unwrap().join("profile.json");
    zack_credentials::retire(&metadata(&path), &Value::Null).unwrap();

    let next = bench.zack(&args, OLD_TOKEN).await;
    assert!(next.status.success(), "{}", err(&next));
    assert_eq!(bench.store.list().unwrap(), std::slice::from_ref(&id));
    metadata(&path);
    assert!(bench.store.load(&id).unwrap().api_token());
}

async fn login_beside_browser_profile(stalled: bool) {
    let mut bench = isolated();
    let mock = token_server().await;
    bench.sign_in(&mock.origin, 900);
    let mut browser = bench.store.load(PROFILE).unwrap();
    browser.credential_store = None;
    bench.store.save(&browser).unwrap();
    let path = bench.store.dir(PROFILE).unwrap().join("profile.json");
    let saved = metadata(&path);
    let pause = if stalled {
        bench.store.file_store = true;
        Some(Stopped::new())
    } else {
        zack_credentials::retire(&saved, &Value::Null).unwrap();
        None
    };
    let result = bench
        .zack(
            &["login", "--url", &mock.origin, "--token-stdin"],
            OLD_TOKEN,
        )
        .await;
    drop(pause);
    assert!(result.status.success(), "{}", err(&result));
    assert_eq!(metadata(&path), saved);
    assert_eq!(bench.store.list().unwrap().len(), 2);
    let id = bench.store.select(None).unwrap();
    assert_ne!(id, PROFILE);
    let token = bench.store.load(&id).unwrap();
    assert!(token.api_token());
    assert_eq!(
        token.credential_store == Some(zack_credentials::Storage::File),
        stalled
    );
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn login_skips_a_missing_browser_sign_in() {
    login_beside_browser_profile(false).await;
}

#[tokio::test]
#[ignore = "scripts/test-keyring.sh"]
async fn stalled_browser_keyring_allows_file_login() {
    login_beside_browser_profile(true).await;
}
