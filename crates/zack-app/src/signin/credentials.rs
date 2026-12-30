//! The desktop owns only app/profile.json. Agent profiles are read by Login, never renewed here.
use super::*;

fn metadata(path: &Path) -> Option<Value> {
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if v["credential_store"]["keyring"].is_string() && v["profile_id"] != "app" {
        return None;
    }
    Some(v)
}

pub(super) fn read(path: &Path) -> Option<Value> {
    let mut v = metadata(path)?;
    zack_credentials::open(&mut v).ok()?;
    Some(v)
}

pub(super) fn install(path: &Path, profile: Value, file: bool) -> Result<(), String> {
    let dir = path.parent().ok_or(zack_i18n::t!("credentials.folder"))?;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir).map_err(|e| e.to_string())?;
    let lock = private(&path.with_file_name("profile.lock"))
        .map(fork::Held::new)
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let old = if path.exists() {
        let mut old = metadata(path).ok_or(zack_i18n::t!("credentials.invalid_app"))?;
        zack_credentials::open_for_setup(&mut old)?;
        Some(old)
    } else {
        None
    };
    let metadata = zack_credentials::seal(profile, file)?;
    save(path, &metadata).map_err(|e| e.to_string())?;
    if let Some(old) = old {
        zack_credentials::retire(&old, &metadata)?;
    }
    Ok(())
}

/// Caller holds profile.lock. Try to upgrade a legacy file before spending its refresh token.
pub(super) fn persist(path: &Path, profile: &mut Value) -> Result<(), String> {
    let old_id = profile["profile_id"].clone();
    if profile["credential_store"].is_null() {
        profile["profile_id"] = "app".into();
    }
    let metadata = zack_credentials::seal_rotated(profile)?;
    if metadata["credential_store"].is_null() {
        profile["profile_id"] = old_id;
        return save(path, profile).map_err(|e| e.to_string());
    }
    save(path, &metadata).map_err(|e| e.to_string())?;
    profile["credential_store"] = metadata["credential_store"].clone();
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "scripts/test-keyring.sh"]
fn keyring_keeps_person_and_agent_separate() {
    assert_eq!(
        std::env::var("ZACK_TEST_PRIVATE_KEYRING").as_deref(),
        Ok("1")
    );
    assert!(!zack_credentials::file_requested());
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let app = file(&root);
    let id = uuid::Uuid::new_v4();
    let profile = json!({
        "profile_id":"app", "origin":"https://example.test", "actor_id":id,
        "connection_id":id, "workspace_id":id, "access_token":"person", "refresh_token":"first",
        "proof_private_key_b64":URL_SAFE_NO_PAD.encode([7;32]), "proof_public_key_b64":"public",
        "token_expires_at":"2020-01-01T00:00:00Z"
    });
    install(&app, profile.clone(), false).unwrap();
    let mut agent = profile;
    agent["profile_id"] = "test-01234567".into();
    agent["access_token"] = "agent".into();
    let path = root.join("profiles/test-01234567/profile.json");
    save(&path, &zack_credentials::seal(agent, false).unwrap()).unwrap();
    let mut person = read(&app).unwrap();
    person["access_token"] = "renewed".into();
    persist(&app, &mut person).unwrap();
    assert_eq!(Login::from_profile(&app).unwrap().token, "renewed");
    assert_eq!(Login::from_profile(&path).unwrap().token, "agent");
    let own = std::fs::read(&app).unwrap();
    std::fs::copy(&path, &app).unwrap();
    assert!(Login::from_profile(&app).is_err());
    std::fs::write(&app, own).unwrap();
    zack_credentials::retire(&person, &Value::Null).unwrap();
    assert!(Login::from_profile(&app).is_err());
    person.as_object_mut().unwrap().remove("credential_store");
    person["connection_id"] = json!(uuid::Uuid::new_v4());
    install(&app, person, false).unwrap();
    assert_eq!(Login::from_profile(&app).unwrap().token, "renewed");
    for file in [app, path] {
        let value: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert!(value["credential_store"]["keyring"].is_string());
        for key in ["access_token", "refresh_token", "proof_private_key_b64"] {
            assert!(value.get(key).is_none());
        }
    }
    std::fs::remove_dir_all(&root).unwrap();
}
