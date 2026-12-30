//! Headless login for the API tokens carried over from Zack v1.
//! A browser sign-in, its client hooks and its listener are a separate operation.
use crate::{
    client::{Client, http_client, network, normalize_origin, read_body},
    commands,
    error::{Error, Result},
    keys,
    profile::{Profile, Store, new_profile_id},
};
use serde::Deserialize;
use std::{env, time::Duration};
use zack_proto::{Id, Secret, Seq, Time};

#[derive(Deserialize)]
struct Legacy {
    url: String,
    token: Option<Secret>,
}

fn legacy(store: &Store, name: &str) -> Result<Option<Legacy>> {
    if name.is_empty()
        || name.len() > 64
        || !name.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(Error::invalid("Invalid v1 profile name."));
    }
    let file = if name == "default" {
        "config.json".into()
    } else {
        format!("profile-{name}.json")
    };
    let bytes = match store.home().read_private(file) {
        Err(e) if e.is_not_found() => return Ok(None),
        result => result?,
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|_| {
        Error::invalid("Cannot read the v1 profile. Use zack login --url <server> --token-stdin.")
    })
}

#[derive(Deserialize)]
struct Identity {
    workspace: Id,
    actor: Id,
    connection: Id,
    via: String,
}

async fn verify(origin: String, token: Secret) -> Result<Profile> {
    let value = token.expose();
    if !value.starts_with("zk_") || value.len() < 15 || !value.bytes().all(|c| c.is_ascii_graphic())
    {
        return Err(Error::invalid(
            "Expected a Zack API token starting with zk_. For a browser sign-in run zack connect.",
        ));
    }
    let response = http_client(&origin)?
        .get(format!("{origin}/api/v1/whoami"))
        .bearer_auth(value)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| network(&origin, e))?;
    if response.status() != 200 {
        return Err(Error::invalid(format!(
            "Could not verify the API token at {origin} (HTTP {}).",
            response.status().as_u16()
        )));
    }
    let bad = || Error::invalid("Zack did not confirm an API-token connection.");
    let who: Identity =
        serde_json::from_slice(&read_body(response, &origin).await?).map_err(|_| bad())?;
    if who.via != "api_token"
        || [who.workspace, who.actor, who.connection]
            .iter()
            .any(Id::is_nil)
    {
        return Err(bad());
    }
    Ok(Profile {
        profile_id: new_profile_id(&origin),
        origin,
        label: "API token".into(),
        workspace_id: who.workspace,
        actor_id: who.actor,
        connection_id: who.connection,
        access_token: value.to_owned(),
        refresh_token: String::new(),
        token_expires_at: Time::MAX_UTC,
        proof_private_key_b64: String::new(),
        proof_public_key_b64: String::new(),
        replica_seq: Seq::ZERO,
        briefing_seq: Seq::ZERO,
        signal_seq: Seq::ZERO,
        credential_store: None,
        refresh_unknown_since: None,
    })
}

/// A v1 profile or an environment pair can still run an operation in a clean home.
/// Only an explicit login saves the token. Never override an existing profile on a failed load.
pub async fn open(profile: Option<&str>) -> Result<Client> {
    let store = Store::from_env()?;
    match store.select(profile) {
        Ok(id) => Client::open(store, &id),
        Err(e) if profile.is_none() && store.list()?.is_empty() => {
            let Some(p) = existing(&store, None, None).await? else {
                return Err(e);
            };
            Client::from_profile(store, p)
        }
        Err(e) => Err(e),
    }
}

fn server() -> Result<Option<String>> {
    env::var("ZACK_URL")
        .ok()
        .map(|s| normalize_origin(&s))
        .transpose()
}

async fn existing(
    store: &Store,
    name: Option<&str>,
    requested: Option<String>,
) -> Result<Option<Profile>> {
    let host = server()?;
    let named = env::var("ZACK_PROFILE").ok();
    let name = name.or(named.as_deref()).unwrap_or("default");
    // A named agent must never inherit the account of the person running it.
    if name == "default"
        && let Ok(value) = env::var("ZACK_TOKEN")
    {
        let token = Secret::new(value).map_err(|_| Error::invalid("Invalid ZACK_TOKEN."))?;
        let origin = host.ok_or_else(|| Error::invalid("Set ZACK_URL alongside ZACK_TOKEN."))?;
        if requested.is_some_and(|url| url != origin) {
            return Err(Error::invalid("ZACK_URL does not match --url."));
        }
        return verify(origin, token).await.map(Some);
    }
    let Some(old) = legacy(store, name)? else {
        return Ok(None);
    };
    let origin = normalize_origin(&old.url)?;
    if requested
        .iter()
        .chain(host.iter())
        .any(|url| *url != origin)
    {
        return Err(Error::invalid(
            "The v1 profile belongs to a different server.",
        ));
    }
    let token = old.token.ok_or_else(|| Error::invalid(format!(
        "This v1 profile has no API token. Run zack connect --url {origin} for a new browser sign-in."
    )))?;
    verify(origin, token).await.map(Some)
}

pub async fn run(
    store: Store,
    profile: Option<&str>,
    url: Option<String>,
    stdin: bool,
) -> Result<()> {
    let requested = url.as_deref().map(normalize_origin).transpose()?;
    let mut new = if stdin {
        if profile.is_some() {
            return Err(Error::invalid(
                "Use --profile only to import a named v1 profile.",
            ));
        }
        let origin = requested
            .or(server()?)
            .ok_or_else(|| Error::invalid("Provide the Zack server with --url or ZACK_URL."))?;
        let token = keys::read_secret("Zack API token").await?;
        verify(origin, token).await?
    } else {
        let missing =
            "No v1 profile here. Run zack login --url <server> --token-stdin or zack connect.";
        existing(&store, profile, requested)
            .await?
            .ok_or_else(|| Error::invalid(missing))?
    };
    let _guard = store.lock_clients().await?;
    let id = save(&store, &mut new).await?;
    store.set_default(&id)?;
    commands::print_line(&format!(
        "Signed in to {} with API token. Profile {id}.",
        new.origin
    ))
}

/// Replacing an API token for the same connection keeps its cursors. A browser
/// sign-in, even for the same actor, must stay in its own profile.
async fn save(store: &Store, new: &mut Profile) -> Result<String> {
    let same = |p: &Profile| {
        p.proof_public_key_b64.is_empty()
            && p.origin == new.origin
            && p.connection_id == new.connection_id
            && p.workspace_id == new.workspace_id
            && p.actor_id == new.actor_id
    };
    for id in store.list()? {
        if store.token_at(&id, &new.origin)? && same(&store.load_for_setup(&id)?) {
            let lock = store.lock(&id).await?;
            let mut profile = lock.load_for_setup()?;
            if !same(&profile) {
                return Err(Error::Replaced);
            }
            std::mem::swap(&mut profile.access_token, &mut new.access_token);
            lock.save(&profile)?;
            return Ok(id);
        }
    }
    store.save(new)?;
    Ok(new.profile_id.clone())
}
