//! `zack migrate-v1` and `zack migrate-v1-rest`. Settings come from the environment and never reach the output.
use crate::{
    commands,
    error::{Error, Result},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD},
};
use serde_json::json;
use sqlx::{ConnectOptions, PgPool, postgres::PgConnectOptions};
use zack_core::migrate_v1::rest::Run;
use zeroize::Zeroizing;

fn setting(name: &str) -> Option<Zeroizing<String>> {
    std::env::var(name)
        .ok()
        .map(Zeroizing::new)
        .filter(|v| !v.trim().is_empty())
}
/// The same formats that the server accepts for its root key.
fn key(name: &str) -> Result<Option<Zeroizing<[u8; 32]>>> {
    let Some(text) = setting(name) else {
        return Ok(None);
    };
    let text = text.trim().trim_end_matches('=');
    let mut bytes = Zeroizing::new([0; 32]);
    let length = STANDARD_NO_PAD
        .decode_slice(text, bytes.as_mut())
        .or_else(|_| URL_SAFE_NO_PAD.decode_slice(text, bytes.as_mut()));
    if length != Ok(32) {
        return Err(Error::invalid(format!(
            "{name} must be 32 bytes in base64."
        )));
    }
    Ok(Some(bytes))
}
/// sqlx errors can quote the address, so none of them is repeated.
async fn target(apply: bool) -> Result<Option<PgPool>> {
    let Some(url) = setting("DATABASE_URL") else {
        if apply {
            return Err(Error::invalid("This needs DATABASE_URL."));
        }
        return Ok(None);
    };
    let options: PgConnectOptions = url
        .parse()
        .map_err(|_| Error::invalid("DATABASE_URL is not a valid connection string."))?;
    let pool = PgPool::connect_with(options.disable_statement_logging())
        .await
        .map_err(|_| Error::Network("The database in DATABASE_URL does not answer.".into()))?;
    Ok(Some(pool))
}

/// Prints the report as one line of JSON. Status 1 means that `--apply` wrote nothing.
pub async fn migrate_v1(from: &str, apply: bool, contacts: bool) -> Result<u8> {
    use zack_core::migrate_v1 as import;
    let current = key("ZACK_REQUEST_SECRET_KEY")?;
    let previous = key("ZACK_PREVIOUS_REQUEST_SECRET_KEY")?;
    let pool = target(apply).await?;
    let (pool, dry) = (pool.as_ref(), !apply);
    let report = if contacts {
        import::migrate_v1_contacts(from, pool, dry).await
    } else {
        let (current, previous) = (current.map(|k| *k), previous.map(|k| *k));
        import::migrate_v1(from, pool, dry, current, previous).await
    }
    .map_err(|why| Error::Network(format!("The import stopped and wrote nothing: {why}.")))?;
    commands::print_line(&json!(report).to_string())?;
    if apply && !report.applied {
        eprintln!(
            "Nothing was imported. Resolve the {} blockers in the report first.",
            report.blockers.len()
        );
        return Ok(1);
    }
    Ok(0)
}

/// Prints the report as one line of JSON. Status 1 means that something blocked the run.
pub async fn migrate_v1_rest(
    from: &str,
    named: &str,
    apply: Option<&str>,
    before_deploy: bool,
) -> Result<u8> {
    let Some(pool) = target(true).await? else {
        return Err(Error::invalid("DATABASE_URL is missing."));
    };
    let run = match apply {
        Some(digest) => Run::Apply(digest),
        None if before_deploy => Run::BeforeDeploy,
        None => Run::Preview,
    };
    let report = zack_core::migrate_v1::rest::migrate_v1_rest(from, &pool, named, run)
        .await
        .map_err(|why| Error::Network(format!("The run stopped and wrote nothing: {why}.")))?;
    commands::print_line(&json!(report).to_string())?;
    if let Some(target) = &report.target {
        let workspace = report.workspace.map(|w| w.to_string());
        eprintln!(
            "Database {} on {}, workspace {}.",
            target.database,
            target.server,
            workspace.as_deref().unwrap_or("unknown")
        );
    }
    if !report.blockers.is_empty() {
        eprintln!("Nothing was written. The report names what blocks the run.");
        return Ok(1);
    }
    if apply.is_none() {
        eprintln!("Dry run, everything was taken back.");
        if let Some(go) = &report.apply_with {
            eprintln!("To keep it, run it again with --apply {go}");
        }
    }
    Ok(0)
}
