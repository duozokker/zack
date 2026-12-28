// `door.rs` is for what runs on the computers of people.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod adapters;
pub mod argv;
pub mod asks;
pub mod bridge;
pub mod client;
pub mod commands;
pub mod connect;
pub mod daemon;
pub mod document;
pub mod door;
pub mod error;
pub mod export;
pub mod jsonc;
pub mod keys;
pub mod legacy;
pub mod loopback;
pub mod mcp_stdio;
#[cfg(feature = "migration")]
mod migrate;
pub mod os;
pub mod profile;
pub mod proof;
pub mod receipt;
pub mod seat;
pub mod setup;
pub mod terms;
pub mod toml_section;
pub mod wake;
pub mod yaml_entry;

pub use door::dir;

use clap::{Args, Parser, Subcommand, ValueEnum};
use client::Client;
use commands::Since;
use error::{Context, Error, Result};
use profile::Store;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use zack_proto::{Id, KeyName, KeyRef, Kind, Minutes, Rev, Seq, Target, Time};

pub(crate) fn now() -> Time {
    std::time::SystemTime::now().into()
}

#[derive(Parser)]
#[command(
    name = "zack",
    version,
    about = "Start with zack connect",
    after_help = "Every operation also works as words, for example: zack proposal list --state pending\nEvery operation by name: zack ops --names\nFields of one operation: zack issue update --help"
)]
pub struct Cli {
    /// Profile to use. Default: the last connected one.
    #[arg(long, global = true)]
    pub profile: Option<String>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Sign in and set up every agent client on this machine.
    Connect {
        /// Server to use. Default: the one this computer is connected to.
        #[arg(long)]
        url: Option<String>,
        /// Sign in with another account.
        #[arg(long)]
        switch: bool,
        /// Report progress as one JSON object per line.
        #[arg(long)]
        json: bool,
        /// Install the two-tool MCP surface.
        #[arg(long)]
        code: bool,
        /// Skip the background listener.
        #[arg(long)]
        no_daemon: bool,
        /// Name shown for this machine. Default: its host name.
        #[arg(long)]
        label: Option<String>,
    },
    /// Check the setup on this computer and repair it.
    Doctor,
    /// Sign this computer out and remove Zack from every agent client.
    Disconnect,
    /// For `install.sh`, which checked the release before.
    #[command(hide = true)]
    Setup {
        #[command(subcommand)]
        action: setup::Setup,
    },
    /// Wake registered local agent sessions when an outcome arrives.
    Daemon {
        #[arg(long)]
        foreground: bool,
        /// A sign-in that has ended is a success, or launchd would start this again and again.
        #[arg(long, hide = true, requires = "foreground")]
        launchd: bool,
        /// Runs the listener of this folder as a process of its own and starts it again after a
        /// crash, for systems whose service manager does not.
        #[arg(long, hide = true, requires = "foreground", conflicts_with = "socket")]
        keep: Option<PathBuf>,
        /// Starts what `keep` is and ends at once.
        #[arg(long, hide = true, requires = "keep")]
        apart: bool,
        #[arg(long)]
        socket: Option<PathBuf>,
        /// Install and start the listener as a service of this user.
        #[arg(long, conflicts_with_all = ["foreground", "socket"])]
        install_service: bool,
    },
    /// Compact briefing.
    Prime {
        /// "last" or a sequence number.
        #[arg(long)]
        since: Option<String>,
        #[arg(long)]
        project: Option<Id>,
    },
    /// Wait for signals after a cursor.
    Wait {
        #[arg(long)]
        cursor: Seq,
        /// 0 to 12. Default: 8.
        #[arg(long)]
        seconds: Option<u32>,
        /// Only this request or key batch.
        #[arg(long)]
        id: Option<Id>,
    },
    /// Find issues, pages and facts with their sources.
    Search {
        query: String,
        #[arg(long)]
        project: Option<Id>,
        /// issue, project, page, fact, actor or comment. Repeatable.
        #[arg(long = "kind")]
        kinds: Vec<String>,
        #[arg(long)]
        as_of: Option<Time>,
        #[arg(long)]
        limit: Option<u32>,
        #[arg(long)]
        cursor: Option<String>,
    },
    /// Operations with their exact schemas.
    Ops {
        /// Only this operation, for example issue.update.
        #[arg(long)]
        name: Option<String>,
        /// One line per operation with name, kind and MCP group, without schemas.
        #[arg(long)]
        names: bool,
        #[arg(long, value_enum)]
        kind: Option<OpKind>,
        /// At most this many operations.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        limit: Option<u32>,
        /// Ask the server instead of this binary.
        #[arg(long)]
        remote: bool,
    },
    /// list, get, create, update, transition, relate, comment.
    #[command(override_help = commands::namespace_help("issue"))]
    Issue(OpArgs),
    /// list, save.
    #[command(override_help = commands::namespace_help("project"))]
    Project(OpArgs),
    /// get, save, history.
    #[command(override_help = commands::namespace_help("page"))]
    Page(OpArgs),
    /// list, record.
    #[command(override_help = commands::namespace_help("fact"))]
    Fact(OpArgs),
    /// list, ask, handoff, claim, answer, takeover, deliver, stop, wait, ack.
    #[command(override_help = commands::namespace_help("request"))]
    Request(OpArgs),
    /// Stored keys. Values never appear in arguments or results.
    Keys {
        #[command(subcommand)]
        action: Keys,
    },
    /// MCP server on stdin and stdout.
    Mcp {
        #[arg(long)]
        code: bool,
    },
    /// Import a v1 database into the one named by DATABASE_URL.
    #[command(
        after_help = "Environment:\n  DATABASE_URL                      v2 database, required by --apply\n  ZACK_REQUEST_SECRET_KEY           v1 key encryption key, 32 bytes in base64\n  ZACK_PREVIOUS_REQUEST_SECRET_KEY  the key before it, if v1 still had one"
    )]
    MigrateV1 {
        /// Connection string of a restored v1 copy. Take the password from PGPASSWORD or ~/.pgpass.
        #[arg(long)]
        from: String,
        /// Report what would happen and write nothing.
        #[arg(long, conflicts_with = "apply", required_unless_present = "apply")]
        dry_run: bool,
        /// Write everything in one transaction, unless something blocks it.
        #[arg(long)]
        apply: bool,
        /// Only contacts and their notes, into a workspace that was imported before.
        #[arg(long)]
        contacts: bool,
    },
    /// Add what an earlier import left behind to the workspace in DATABASE_URL.
    ///
    /// Without --apply it does the whole work, prints the report and takes everything back.
    #[command(
        after_help = "Environment:\n  DATABASE_URL  v2 database, signed in as the owner of its tables\n\nNothing written in v2 is overwritten, and a second run changes nothing. Stored keys are not touched."
    )]
    MigrateV1Rest {
        /// Connection string of the v1 copy the workspace was imported from.
        #[arg(long)]
        from: String,
        /// The database that is meant. Nothing happens in another one.
        ///
        /// SELECT current_database()||'@'||system_identifier FROM pg_control_system()
        #[arg(long, value_name = "NAME@NUMBER")]
        target: String,
        /// Keep the result. Takes `apply_with` from the dry run on the same database.
        #[arg(long, value_name = "DIGEST")]
        apply: Option<String>,
        /// Dry run on a copy of a v2 database that does not have the migrations yet. Locks it.
        #[arg(long, conflicts_with = "apply")]
        before_deploy: bool,
    },
    /// Dispatch a named operation with JSON on stdin.
    Op {
        name: String,
        #[arg(long)]
        idempotency_key: Option<String>,
        /// Only for skill.export: write the files below this directory after checking them.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
    #[command(external_subcommand)]
    Other(Vec<String>),
}

#[derive(Args)]
#[command(disable_help_flag = true)]
pub struct OpArgs {
    /// Clap's own flag would describe the noun even when an operation is named.
    #[arg(long, short)]
    help: bool,
    /// Second part of the operation name, for example "list" or "update".
    pub action: Option<String>,
    /// A reference, --field value pairs, or --json with an object or "-".
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub args: Vec<String>,
}
#[derive(Clone, Copy, ValueEnum)]
pub enum OpKind {
    Read,
    Write,
    Destructive,
}
impl From<OpKind> for Kind {
    fn from(kind: OpKind) -> Self {
        match kind {
            OpKind::Read => Self::Read,
            OpKind::Write => Self::Write,
            OpKind::Destructive => Self::Destructive,
        }
    }
}

/// The installation that gets access. Default: this one.
#[derive(Args)]
pub struct TargetArgs {
    #[arg(long, requires = "connection")]
    actor: Option<Id>,
    #[arg(long, requires = "actor")]
    connection: Option<Id>,
}
impl TargetArgs {
    fn resolve(&self, client: &Client) -> Target {
        let profile = client.profile();
        Target {
            actor: self.actor.unwrap_or(profile.actor_id),
            connection: self.connection.unwrap_or(profile.connection_id),
        }
    }
}

#[derive(Subcommand)]
pub enum Keys {
    /// Store a value from a hidden prompt or stdin.
    Set {
        key: KeyName,
        /// Version to replace. Leave out for a new key.
        #[arg(long, default_value = "0")]
        expected: Rev,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Run a command with keys in its environment. Its output is scrubbed.
    Run {
        #[arg(required=true,num_args=1..)]
        keys: Vec<KeyName>,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Collections, versions and active access. Never values.
    List {
        #[arg(long)]
        collection: Option<String>,
        #[arg(long)]
        query: Option<String>,
        #[arg(long)]
        limit: Option<u32>,
        #[arg(long)]
        cursor: Option<String>,
    },
    /// Current version of one key.
    Get { key: KeyName },
    /// Ask for timed access to the current versions.
    Request {
        #[arg(required = true)]
        keys: Vec<KeyName>,
        #[arg(long)]
        reason: String,
        #[arg(long, default_value = "30", value_parser = parse_minutes)]
        minutes: Minutes,
        #[arg(long)]
        issue: Option<Id>,
        #[command(flatten)]
        target: TargetArgs,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Decide on a request.
    Grant {
        batch: Id,
        #[arg(long)]
        expected: Rev,
        #[arg(long, conflicts_with = "reject", required_unless_present = "reject")]
        approve: bool,
        #[arg(long)]
        reject: bool,
        #[arg(long)]
        actor: Id,
        #[arg(long)]
        connection: Id,
        #[arg(long, value_parser = parse_minutes)]
        minutes: Minutes,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Prolong access, or add another installation.
    Extend {
        lease: Id,
        #[arg(long)]
        expected: Rev,
        #[arg(long, value_parser = parse_minutes)]
        minutes: Option<Minutes>,
        #[command(flatten)]
        target: TargetArgs,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// End access now.
    Revoke {
        lease: Id,
        #[arg(long)]
        expected: Rev,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Consume a one-use credential. It can be read exactly once.
    Receive {
        id: Id,
        #[arg(long)]
        expected: Rev,
        /// Variable that carries the value into the command after --
        #[arg(long, requires = "command", value_parser = parse_env_name)]
        env: Option<String>,
        /// Without a command the value goes to stdout.
        #[arg(last = true, requires = "env")]
        command: Vec<String>,
    },
}
fn parse_minutes(text: &str) -> Result<Minutes, String> {
    text.parse::<u16>()
        .ok()
        .and_then(|n| Minutes::try_from(n).ok())
        .ok_or_else(|| "use 15, 30, 60, 480 or 1440".into())
}
fn parse_env_name(text: &str) -> Result<String, String> {
    let valid = format!("one-use/{text}").parse::<KeyName>().is_ok();
    if !valid || keys::dangerous_env(text) {
        return Err("use an uppercase name that does not change how programs run".into());
    }
    Ok(text.into())
}

/// Returns the process exit status.
pub async fn run(cli: Cli) -> Result<u8> {
    let profile = cli.profile;
    let open = || {
        let store = Store::from_env()?;
        let id = store.select(profile.as_deref())?;
        Client::open(store, &id)
    };
    let word_args = |noun: &str, op: OpArgs| {
        let mut args = op.args;
        if op.help {
            args.push("--help".into());
        }
        commands::Words {
            name: format!("{noun}.{}", op.action.unwrap_or_default()),
            args,
        }
    };
    // A Mac names the link that started this. Linux names the file in the app behind it.
    let exe = |store: &Store| -> Result<PathBuf> {
        let file = std::env::current_exe().at("zack binary")?;
        let link = receipt::Receipt::of(store)?.link_to(&file);
        Ok(link.unwrap_or(file))
    };
    match cli.command {
        Command::Connect {
            url,
            switch,
            json,
            code,
            no_daemon,
            label,
        } => {
            let homes = adapters::Homes::from_env()?;
            let store = Store::from_env_for_setup(&homes.home)?;
            let options = connect::Options {
                url,
                mode: if switch {
                    connect::Mode::Switch
                } else {
                    connect::Mode::Connect
                },
                code,
                daemon: !no_daemon,
                label,
                exe: exe(&store)?,
                homes,
                json,
                second: Duration::from_secs(1),
            };
            connect::run(&store, options).await?;
        }
        Command::Doctor => {
            let homes = adapters::Homes::from_env()?;
            let store = Store::from_env_for_setup(&homes.home)?;
            let id = store.select(profile.as_deref())?;
            let options = connect::Options {
                url: Some(store.load(&id)?.origin.clone()),
                mode: connect::Mode::Repair,
                code: adapters::uses_code(&receipt::Receipt::of(&store)?, &id),
                daemon: true,
                label: None,
                exe: exe(&store)?,
                homes,
                json: false,
                second: Duration::from_secs(1),
            };
            connect::run(&store, options).await?;
        }
        Command::Disconnect => {
            connect::disconnect(&Store::from_env()?, &adapters::Homes::from_env()?).await?;
        }
        Command::Setup { action } => {
            setup::run(&adapters::Homes::from_env()?, action).await?;
        }
        Command::Daemon {
            foreground,
            launchd,
            keep,
            apart,
            socket,
            install_service,
        } => {
            if let (Some(root), Some(id)) = (keep, &profile) {
                match apart {
                    true => os::service::apart(&root, id)?,
                    false => os::service::keep(&root, id).await?,
                }
                return Ok(0);
            }
            let store = Store::from_env()?;
            let id = store.select(profile.as_deref())?;
            if install_service {
                let homes = adapters::Homes::from_env()?;
                let path = connect::install_listener(&store, &id, &exe(&store)?, &homes).await?;
                commands::print_line(&format!("Installed {}", path.display()))?;
            } else if foreground {
                match daemon::run(&store, &id, socket).await {
                    Err(Error::Reconnect(_)) if launchd => {}
                    result => result?,
                }
            } else {
                let status = daemon::start_detached(&store, &id, &exe(&store)?, socket).await?;
                commands::print_line(&status.to_string())?;
            }
        }
        Command::Prime { since, project } => {
            let since =
                match since.as_deref() {
                    None => Since::Start,
                    Some("last") => Since::Last,
                    Some(seq) => Since::At(seq.parse().map_err(|_| {
                        Error::invalid("--since takes \"last\" or a sequence number.")
                    })?),
                };
            commands::prime(&open()?, since, project, None).await?;
        }
        Command::Wait {
            cursor,
            seconds,
            id,
        } => commands::wait(&open()?, cursor, seconds, id).await?,
        Command::Search {
            query,
            project,
            kinds,
            as_of,
            limit,
            cursor,
        } => {
            let kinds = (!kinds.is_empty()).then_some(kinds);
            let input = json!({"query":query,"project":project,"kinds":kinds,"as_of":as_of,
                "limit":limit,"cursor":cursor});
            call(&open()?, "search", input, None).await?;
        }
        Command::Ops {
            name,
            names,
            kind,
            limit,
            remote,
        } => {
            let kind = kind.map(Kind::from);
            let name = name.as_deref();
            match (remote, names) {
                (true, true) => commands::remote_op_names(&open()?, name, kind, limit).await?,
                (true, false) => {
                    commands::print_reply(&open()?.get_ops(name, kind, limit, None).await?)?;
                }
                (false, _) => commands::local_ops(name, kind, limit, names)?,
            }
        }
        Command::Issue(op) => commands::words(open, &word_args("issue", op)).await?,
        Command::Project(op) => commands::words(open, &word_args("project", op)).await?,
        Command::Page(op) => commands::words(open, &word_args("page", op)).await?,
        Command::Fact(op) => commands::words(open, &word_args("fact", op)).await?,
        Command::Request(op) => commands::words(open, &word_args("request", op)).await?,
        Command::Other(words) => {
            let mut words = words.into_iter();
            let noun = words.next().unwrap_or_default();
            if noun == "key" {
                return Err(Error::invalid("Use zack keys. Run zack keys --help."));
            }
            let mut args: Vec<String> = words.collect();
            let name = if zack_proto::operation(&noun).is_some() {
                noun
            } else if args.first().is_none_or(|a| commands::asks_help(a)) {
                format!("{noun}.")
            } else {
                format!("{noun}.{}", args.remove(0))
            };
            commands::words(open, &commands::Words { name, args }).await?;
        }
        Command::Keys { action } => return run_keys(&open()?, action).await,
        Command::Mcp { code } => {
            let server = mcp_stdio::Server::new(Store::from_env()?, profile, code);
            let input = tokio::io::BufReader::new(tokio::io::stdin());
            Arc::new(server)
                .serve(input, tokio::io::stdout())
                .await
                .at("MCP transport")?;
        }
        Command::MigrateV1 {
            from,
            apply,
            contacts,
            ..
        } => return migrate_v1(&from, apply, contacts).await,
        Command::MigrateV1Rest {
            from,
            target,
            apply,
            before_deploy,
        } => return migrate_v1_rest(&from, &target, apply.as_deref(), before_deploy).await,
        Command::Op {
            name,
            idempotency_key,
            out,
        } => commands::op(open, &name, idempotency_key.as_deref(), out.as_deref()).await?,
    }
    Ok(0)
}

/// Drops absent options, because the wire rejects null for a field that is only optional.
async fn call(client: &Client, name: &str, mut input: Value, key: Option<&str>) -> Result<()> {
    if let Some(map) = input.as_object_mut() {
        map.retain(|_, v| !v.is_null());
    }
    commands::print_reply(&client.call_op(name, &input, key).await?)
}
async fn run_keys(client: &Client, action: Keys) -> Result<u8> {
    match action {
        Keys::Set {
            key,
            expected,
            idempotency_key,
        } => {
            let stored = keys::set(client, key, expected, idempotency_key.as_deref()).await?;
            commands::print_line(&stored.to_string())?;
        }
        Keys::Run { keys, command } => return keys::run(client, &keys, &command).await,
        Keys::List {
            collection,
            query,
            limit,
            cursor,
        } => {
            let input =
                json!({"collection":collection,"query":query,"limit":limit,"cursor":cursor});
            call(client, "key.list", input, None).await?;
        }
        Keys::Get { key } => call(client, "key.get", json!({"ref":key}), None).await?,
        Keys::Request {
            keys,
            reason,
            minutes,
            issue,
            target,
            idempotency_key,
        } => {
            let mut refs: Vec<KeyRef> = vec![];
            for key in keys {
                let reply = client.call_op("key.get", &json!({"ref":key}), None).await?;
                refs.push(reply.parse::<zack_proto::KeyMeta>()?.key_ref);
            }
            let input = json!({"refs":refs,"target":target.resolve(client),"minutes":minutes,
                "reason":reason,"issue":issue});
            call(client, "key.request", input, idempotency_key.as_deref()).await?;
        }
        Keys::Grant {
            batch,
            expected,
            approve,
            reject: _,
            actor,
            connection,
            minutes,
            idempotency_key,
        } => {
            let decision = if approve { "approve" } else { "reject" };
            let input = json!({"id":batch,"expected":expected,"decision":decision,
                "target":{"actor":actor,"connection":connection},"minutes":minutes});
            call(client, "key.grant", input, idempotency_key.as_deref()).await?;
        }
        Keys::Extend {
            lease,
            expected,
            minutes,
            target,
            idempotency_key,
        } => {
            let input = json!({"id":lease,"expected":expected,"target":target.resolve(client),
                "minutes":minutes});
            call(client, "key.extend", input, idempotency_key.as_deref()).await?;
        }
        Keys::Revoke {
            lease,
            expected,
            idempotency_key,
        } => {
            let input = json!({"id":lease,"expected":expected});
            call(client, "key.revoke", input, idempotency_key.as_deref()).await?;
        }
        Keys::Receive {
            id,
            expected,
            env,
            command,
        } => return keys::receive(client, id, expected, env, &command).await,
    }
    Ok(0)
}

#[cfg(feature = "migration")]
use migrate::{migrate_v1, migrate_v1_rest};
#[cfg(not(feature = "migration"))]
async fn migrate_v1_rest(
    from: &str,
    _target: &str,
    apply: Option<&str>,
    _before_deploy: bool,
) -> Result<u8> {
    migrate_v1(from, apply.is_some(), false).await
}
#[cfg(not(feature = "migration"))]
async fn migrate_v1(_from: &str, _apply: bool, _contacts: bool) -> Result<u8> {
    Err(Error::invalid(
        "This build has no database access. Build the importer with:\ncargo run -p zack-cli --features migration -- migrate-v1 --from <dsn> --dry-run",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_shapes() {
        for args in [
            "connect",
            "connect --switch --json",
            "doctor",
            "disconnect",
            "connect --url https://example.org",
            "connect --url https://example.org --code --no-daemon --label laptop",
            "daemon --foreground --socket /tmp/z.sock",
            "daemon --install-service",
            "prime --since last",
            "wait --cursor 0",
            "mcp --code --profile p",
            "--profile p daemon --foreground",
            "ops --name issue.update",
            "issue update Z-1 --expected 2 --title x",
            "proposal list --state pending",
            "keys set mail/KEY",
            "keys set mail/KEY --expected 2",
            "keys run mail/KEY mail/OTHER -- ./verify --flag",
            "keys receive 320ef76a-f682-42ec-b075-1f391ba74d90 --expected 1",
            "keys receive 320ef76a-f682-42ec-b075-1f391ba74d90 --expected 1 --env A -- cmd",
            "migrate-v1 --from local --dry-run",
            "migrate-v1-rest --from local --target zack@7",
            "migrate-v1-rest --from local --target zack@7 --apply 5d41",
            "migrate-v1-rest --from local --target zack@7 --before-deploy",
            "op cycle.save",
        ] {
            Cli::try_parse_from(std::iter::once("zack").chain(args.split_whitespace())).unwrap();
        }
        for args in [
            "keys set mail/KEY plaintext",
            "keys run mail/KEY",
            "keys receive 320ef76a-f682-42ec-b075-1f391ba74d90 --expected 1 --env PATH -- cmd",
            "keys request mail/KEY --reason r --minutes 20",
            "daemon --install-service --foreground",
            "migrate-v1 --from local",
            "migrate-v1 --from local --dry-run --apply",
            "migrate-v1-rest --from local",
            "migrate-v1-rest --from local --apply 5d41",
            "migrate-v1-rest --from local --before-deploy",
            "migrate-v1-rest --from local --target zack@7 --apply",
        ] {
            let args = std::iter::once("zack").chain(args.split_whitespace());
            assert!(Cli::try_parse_from(args).is_err());
        }
    }
}
