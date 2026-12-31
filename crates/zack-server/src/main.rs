use sqlx::PgPool;
use std::{env, net::SocketAddr, path::PathBuf, process::ExitCode, sync::Arc};
use zack_core::{Core, check_extensions, run_migrations};
use zack_proto::Id;
use zack_server::{
    ServerConfig, bind_addr, build_router_with, is_loopback, keys, people, sweep, vault,
};
use zack_vault::VaultRoot;

fn setting(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn root(dev: bool) -> Result<VaultRoot, String> {
    let previous = setting("ZACK_PREVIOUS_REQUEST_SECRET_KEY");
    let epoch = setting("ZACK_KEY_EPOCH");
    let Some(current) = setting("ZACK_REQUEST_SECRET_KEY") else {
        if !dev || previous.is_some() || epoch.is_some() {
            return Err("missing ZACK_REQUEST_SECRET_KEY (32 bytes, base64)".into());
        }
        tracing::warn!("development root key in use, never store real secrets here");
        return Ok(VaultRoot::new(1, *b"zack-dev-root-is-public-not-safe"));
    };
    keys::vault_root(&current, previous.as_deref(), epoch.as_deref())
}

/// A typo must not read as no workspace, or the vault check would look at nothing.
async fn workspace(pool: &PgPool) -> Result<Id, String> {
    match setting("ZACK_WORKSPACE_ID") {
        Some(id) => id
            .trim()
            .parse()
            .map_err(|_| "ZACK_WORKSPACE_ID must be a UUID".into()),
        None => people::home(pool).await,
    }
}

fn migrations() -> PathBuf {
    if let Some(dir) = setting("MIGRATIONS_DIR") {
        return dir.into();
    }
    let local = PathBuf::from("migrations");
    if local.is_dir() {
        local
    } else {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations"))
    }
}

#[cfg(not(unix))]
async fn stop() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutting down");
}
#[cfg(unix)]
async fn stop() {
    use tokio::signal::{
        ctrl_c,
        unix::{SignalKind, signal},
    };
    match signal(SignalKind::terminate()) {
        Ok(mut term) => tokio::select! {
            _ = ctrl_c() => {}
            _ = term.recv() => {}
        },
        Err(_) => {
            let _ = ctrl_c().await;
        }
    }
    tracing::info!("shutting down");
}

async fn serve() -> Result<(), String> {
    let config = ServerConfig::from_env()?;
    let dev = setting("ZACK_DEV_MODE").is_some_and(|v| v == "1" || v == "true");
    let port: u16 = setting("PORT")
        .map_or(Ok(3000), |p| p.parse())
        .map_err(|_| "PORT must be a number")?;
    let named = setting("ZACK_PUBLIC_ORIGIN");
    let mut origin = named
        .clone()
        .unwrap_or_else(|| format!("http://127.0.0.1:{port}"))
        .trim_end_matches('/')
        .to_owned();
    if !origin.starts_with("https://") && !is_loopback(&origin) {
        return Err("ZACK_PUBLIC_ORIGIN must use https outside loopback".into());
    }
    if dev && !is_loopback(&origin) {
        return Err("ZACK_DEV_MODE needs a loopback ZACK_PUBLIC_ORIGIN".into());
    }
    let address = bind_addr(
        setting("ZACK_BIND_ADDR").as_deref(),
        port,
        is_loopback(&origin),
    )?;
    let root = root(dev)?;
    let url = setting("DATABASE_URL").ok_or("missing DATABASE_URL")?;
    // The runtime role should not own the schema. Without a separate URL the
    // same credentials migrate, which suits local development.
    let admin = setting("MIGRATION_DATABASE_URL").unwrap_or_else(|| url.clone());
    let pool = PgPool::connect(&admin)
        .await
        .map_err(|_| "migration database unavailable")?;
    run_migrations(&pool, &migrations())
        .await
        .map_err(|error| format!("migration failed: {error}"))?;
    let workspace = workspace(&pool).await?;
    vault::check_root(&pool, &root, Some(workspace)).await?;
    pool.close().await;
    let pool = zack_server::pool::runtime()
        .connect(&url)
        .await
        .map_err(|_| "database unavailable")?;
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .map_err(|error| format!("cannot bind {address}: {error}"))?;
    let address = listener.local_addr().map_err(|_| "cannot listen")?;
    // Port 0 lets the system choose, and links have to name what it chose.
    if named.is_none() {
        origin = format!("http://127.0.0.1:{}", address.port());
    }
    let vector = check_extensions(&pool)
        .await
        .map_err(|error| error.to_string())?;
    tracing::info!(?vector, dev, %origin, epoch = root.epoch(), "database ready");
    let mut core = Core::new(pool.clone(), Some(root));
    core.pgvector_enabled = vector.is_some();
    core.public_origin = origin;
    core.dev_mode = dev;
    core.mail_domain = zack_server::mail_in::domain(&config);
    core.commit = config.commit.clone();
    zack_server::help::sweep(&core, workspace)
        .await
        .map_err(|error| error.to_string())?;
    // The settings of the CRM say from the start whether there is an address for mail.
    zack_core::crm::mail::address(&core, workspace)
        .await
        .map_err(|error| format!("{error:?}"))?;
    let (stopping, mut stopped) = tokio::sync::watch::channel(false);
    let config = ServerConfig {
        workspace: Some(workspace),
        stopping: Some(stopped.clone()),
        ..config
    };
    if !address.ip().is_loopback() {
        if dev {
            tracing::warn!("development mode is reachable from other machines without TLS");
        } else if !config.trust_proxy && !(config.local_only && is_loopback(&core.public_origin)) {
            tracing::warn!(
                "requests from other machines get 403 until ZACK_TRUST_PROXY=1 confirms a TLS ingress"
            );
        }
    }
    if !dev
        && let Some(link) = people::start_link(&pool, &core.public_origin, workspace)
            .await
            .map_err(|error| error.to_string())?
    {
        // Not through the log filter: without this line nobody gets in.
        eprintln!(
            "\n[zack] Nobody is here yet. Whoever opens this link becomes the owner. It works once, for one hour:\n[zack] {link}\n"
        );
    }
    let core = Arc::new(core);
    let sweeper = sweep::run(
        core.clone(),
        config.workspace,
        sweep::HOURLY,
        stopped.clone(),
    );
    let reader = tokio::spawn(zack_server::meaning::run(
        core.clone(),
        config.workspace,
        setting("ZACK_SEARCH_MODEL_DIR"),
        stopped.clone(),
    ));
    let visits = config.visits.clone();
    let mut browsers = config.browsers_left.subscribe();
    let app = build_router_with(core, config);
    tracing::info!(%address, "listening");
    let sweeper = tokio::spawn(sweeper);
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        stop().await;
        let _ = stopping.send(true);
    });
    // Streams end at once. A stuck request still cannot hold the process: the
    // limit stays below the ten seconds after which most hosts kill it.
    let mut stops = stopped.clone();
    let serve = async {
        tokio::select! {
            result = async { server.await } => result.map_err(|_| "server failed"),
            _ = async {
                let _ = stopped.wait_for(|stop| *stop).await;
                tokio::time::sleep(std::time::Duration::from_secs(8)).await;
            } => Ok(()),
        }
    };
    // The browsers of agents end with the same signal. Sonde goes on without this process, so it has
    // to hear of it, in time that runs beside the one for requests.
    let close = async {
        let _ = stops.wait_for(|stop| *stop).await;
        let closed = browsers.wait_for(|left| *left == 0);
        if tokio::time::timeout(std::time::Duration::from_secs(5), closed)
            .await
            .is_err()
        {
            tracing::warn!("a browser is still open. The next start closes it");
        }
    };
    let (served, ()) = tokio::join!(serve, close);
    served?;
    // It ends with the same signal, before its connection would hold up the pool.
    let _ = sweeper.await;
    let _ = reader.await;
    // Who showed their screen until now gets the end of it written down.
    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), visits.write()).await;
    pool.close().await;
    Ok(())
}

/// `--rewrap-root`: moves stored values from the previous root key to the current one.
async fn rewrap() -> Result<u64, String> {
    let root = root(false)?;
    let url = setting("DATABASE_URL").ok_or("missing DATABASE_URL")?;
    let pool = PgPool::connect(&url)
        .await
        .map_err(|_| "database unavailable")?;
    let count = vault::rewrap(&pool, &root, Some(workspace(&pool).await?)).await?;
    pool.close().await;
    Ok(count)
}

/// `--sign-in-link ADDRESS`: the way back in for somebody whom no code by mail reaches.
async fn sign_in_link(email: &str) -> Result<String, String> {
    let url = setting("DATABASE_URL").ok_or("missing DATABASE_URL")?;
    let pool = PgPool::connect(&url)
        .await
        .map_err(|_| "database unavailable")?;
    let workspace = workspace(&pool).await?;
    let port = setting("PORT").unwrap_or_else(|| "3000".into());
    let origin =
        setting("ZACK_PUBLIC_ORIGIN").unwrap_or_else(|| format!("http://127.0.0.1:{port}"));
    people::sign_in_link(&pool, origin.trim_end_matches('/'), workspace, email)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "nobody who has joined has this address".into())
}

async fn test_mail(email: &str) -> Result<(), String> {
    let mail = ServerConfig::from_env()?
        .mail
        .ok_or(zack_i18n::t!("mail.missing"))?;
    mail.test(email).await?;
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match &args[..] {
        [] => {}
        [arg] if arg == "--rewrap-root" => {
            return match rewrap().await {
                Ok(count) => {
                    println!("rewrapped rows: {count}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        [arg, email] if arg == "--test-mail" => {
            zack_i18n::follow(zack_i18n::Choice::System);
            return match test_mail(&email.to_string_lossy()).await {
                Ok(()) => {
                    println!("{}", zack_i18n::t!("mail.accepted"));
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        [arg, email] if arg == "--sign-in-link" => {
            return match sign_in_link(&email.to_string_lossy()).await {
                Ok(link) => {
                    println!("{link}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        _ => {
            zack_i18n::follow(zack_i18n::Choice::System);
            eprintln!("{}", zack_i18n::t!("mail.usage"));
            return ExitCode::from(2);
        }
    }
    tracing_subscriber::fmt()
        .with_env_filter(zack_server::logs())
        .init();
    match serve().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "startup");
            ExitCode::FAILURE
        }
    }
}
