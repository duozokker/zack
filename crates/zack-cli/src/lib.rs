// `door.rs` is for what runs on the computers of people.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod adapters;
pub mod agent;
pub mod argv;
pub mod asks;
pub mod bridge;
pub mod client;
pub mod commands;
pub mod connect;
pub mod course;
pub mod crm;
pub mod daemon;
pub mod document;
pub mod door;
pub mod ending;
pub mod error;
pub mod export_workspace;
pub mod feedback;
mod git;
pub mod handover;
pub mod jsonc;
pub mod keep;
pub mod keys;
pub mod legacy;
pub mod lestack;
mod login;
pub mod loopback;
pub mod mcp_stdio;
#[cfg(feature = "migration")]
mod migrate;
pub mod os;
pub mod profile;
pub mod proof;
pub mod receipt;
pub mod report;
pub mod road;
pub mod runner;
pub mod screen;
pub mod seat;
pub mod setup;
pub mod share;
pub mod t3;
mod talk;
pub mod terms;
pub mod tidy;
pub mod time;
pub mod toml_section;
pub mod wake;
pub mod window;
pub mod yaml_entry;

pub use door::dir;

use clap::{Args, Parser, Subcommand, ValueEnum};
use client::Client;
use commands::Since;
use error::{Context, Error, Result};
use profile::Store;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use zack_proto::{Host, Id, KeyName, KeyRef, KeyUse, Kind, Minutes, Place, Rev, Seq, Target, Time};

pub(crate) fn now() -> Time {
    std::time::SystemTime::now().into()
}

#[derive(Parser)]
#[command(
    name = "zack",
    version,
    about = "Start with zack connect",
    after_help = "Every operation also works as words, for example: zack proposal list --state pending\nEvery operation by name: zack ops\nFields of one operation: zack issue update --help\nA customer is a company or a person without one. Its stage is on its deal, its next step is an issue."
)]
pub struct Cli {
    /// Profile to use. Default: the last connected one.
    #[arg(long, global = true)]
    pub profile: Option<String>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Clone)]
pub struct FileId {
    id: Id,
    original: bool,
}

/// A link to an original names its page. Only the profile says which server to ask.
fn file_id(text: &str) -> std::result::Result<FileId, String> {
    let path = text.split(['?', '#']).next().unwrap_or_default();
    let url = reqwest::Url::parse(path).ok();
    let path = url.as_ref().map_or(path, reqwest::Url::path);
    let id = path.rsplit('/').next().unwrap_or_default();
    Ok(FileId {
        id: id.parse().map_err(|_| "This is no id of a file.")?,
        original: zack_proto::original::page(path).is_some(),
    })
}

#[derive(Subcommand)]
pub enum Command {
    /// Save a Zack API token for CLI use. Defaults to ZACK_URL + ZACK_TOKEN or a v1 profile.
    Login {
        /// Zack server. Must match the server of a saved credential.
        #[arg(long)]
        url: Option<String>,
        /// Read the token from standard input instead of the environment or a v1 profile.
        #[arg(long)]
        token_stdin: bool,
    },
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
        /// Skip the background listener.
        #[arg(long)]
        no_daemon: bool,
        /// Name shown for this machine. Default: its host name.
        #[arg(long)]
        label: Option<String>,
        /// Put Zack into every thread of T3 Code.
        #[arg(long, conflicts_with = "no_t3")]
        t3: bool,
        /// Keep Zack out of the threads of T3 Code.
        #[arg(long)]
        no_t3: bool,
    },
    /// Your own agent, on this computer or with its hands on another one.
    Agent(agent::Args),
    /// The other end of `zack agent --on`: one session over stdin and stdout.
    #[command(hide = true)]
    Hands(Hands),
    /// Check the setup on this computer and repair it.
    Doctor,
    /// Sign this computer out and remove Zack from every agent client.
    Disconnect,
    /// Skills that make your agents better, from github.com/duozokker/lestack.
    Lestack {
        #[arg(value_enum, default_value = "status")]
        act: lestack::Act,
        /// Answer with one JSON object.
        #[arg(long)]
        json: bool,
    },
    /// Show what a bug report needs. Nothing is sent, and no name, address or key is in it.
    Report,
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
    /// Let issues that you give to the agent start by themselves on this computer.
    Runner {
        #[command(subcommand)]
        action: RunnerAction,
    },
    /// What you may answer from Zack that Claude Code asks in its own window.
    Answers {
        /// off, questions (also plans), or all (also whether a command may run).
        #[arg(value_enum)]
        which: Option<window::Which>,
        /// How long `all` lasts, at most 24.
        #[arg(long, default_value_t = 12, value_name = "HOURS")]
        hours: u32,
    },
    /// Claude Code runs this when it asks its person something.
    #[command(hide = true)]
    Hook,
    /// Your computers reach each other: ssh web-2.zack
    Computer {
        #[command(subcommand)]
        action: ComputerAction,
    },
    /// Let your agents see and use the screen of this computer, one job at a time.
    Screen {
        #[command(subcommand)]
        action: ScreenAction,
    },
    /// Run a command on another one of your computers. Without a command it opens a shell.
    On {
        name: String,
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// For `ssh`, which speaks to another computer through this.
    #[command(hide = true)]
    Road {
        #[command(subcommand)]
        action: RoadAction,
    },
    /// Let others read a folder of this computer. You share it in the browser and say with whom.
    Share {
        /// Without it, the folders that are shared from here.
        folder: Option<PathBuf>,
        /// The name that others see. Default: the name of the folder.
        #[arg(long, requires = "folder")]
        name: Option<String>,
        /// For how many days this computer hands it out.
        #[arg(long, default_value_t = 7, value_parser = clap::value_parser!(u32).range(1..=90))]
        days: u32,
        /// Stop sharing it from here. Without a folder it stops all of them.
        #[arg(long, conflicts_with_all = ["name", "days"])]
        stop: bool,
    },
    /// Write everything you may see into a folder that reads without Zack.
    Export(export_workspace::Args),
    /// Take messages out of your own T3 Code threads into the wiki, as a suggestion only you see.
    Keep {
        /// Where the page belongs: a project's name, short name or id.
        #[arg(long)]
        project: String,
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
    /// Hang pictures, films or other files on an issue or a request.
    Attach {
        /// Z-12, or request:<id>.
        on: String,
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Save a file that issue get or request list names, or that a page links to.
    File {
        #[arg(value_parser = file_id)]
        id: FileId,
        /// Where to. Default: its id, here.
        #[arg(long)]
        to: Option<PathBuf>,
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
    /// The names of all operations, or the input of one.
    Ops {
        /// Only this operation, for example issue.update.
        #[arg(long)]
        name: Option<String>,
        /// Also what it answers.
        #[arg(long, requires = "name")]
        output: bool,
        /// What it does without a name anyway.
        #[arg(long, hide = true)]
        names: bool,
        #[arg(long, value_enum)]
        kind: Option<OpKind>,
        /// Ask the server instead of this binary.
        #[arg(long)]
        remote: bool,
    },
    /// list, today, next, get, create, update, transition, relate, comment.
    #[command(override_help = commands::namespace_help("issue"))]
    Issue(OpArgs),
    /// Edit a comment you wrote.
    #[command(override_help = commands::namespace_help("comment"))]
    Comment(OpArgs),
    /// list, save.
    #[command(override_help = commands::namespace_help("project"))]
    Project(OpArgs),
    /// get, save, history.
    #[command(override_help = commands::namespace_help("page"))]
    Page(OpArgs),
    /// list, record.
    #[command(override_help = commands::namespace_help("fact"))]
    Fact(OpArgs),
    /// list, ask, handoff, claim, answer, deliver, stop, wait, ack.
    #[command(override_help = commands::namespace_help("request"))]
    Request(OpArgs),
    /// start, stop, add, clockify, list, save.
    #[command(override_help = format!("{}{}", time::HELP, commands::namespace_help("time")))]
    Time(OpArgs),
    /// list, save. The firms among your customers.
    #[command(override_help = commands::namespace_help("company"))]
    Company(OpArgs),
    /// list, save. The people.
    #[command(override_help = commands::namespace_help("contact"))]
    Contact(OpArgs),
    /// list, save. In which stage a customer is, and what it is worth.
    #[command(override_help = commands::namespace_help("deal"))]
    Deal(OpArgs),
    /// list, save. Calls, mails, meetings and notes about a customer.
    #[command(override_help = commands::namespace_help("note"))]
    Note(OpArgs),
    /// send. Tell whoever looks after your Zack server about a bug or an idea.
    #[command(override_help = feedback::HELP)]
    Feedback(OpArgs),
    /// import, setup, save, merge. Bring customers over, and what they all share.
    #[command(override_help = format!("{}{}", crm::HELP, commands::namespace_help("crm")))]
    Crm(OpArgs),
    /// Stored keys. Values never appear in arguments or results.
    Keys {
        #[command(subcommand)]
        action: Keys,
    },
    /// MCP server on stdin and stdout.
    Mcp {
        /// Entries of older versions carry it. There is one set of tools.
        #[arg(long, hide = true)]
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
    /// Make entries of the hours that an import left in the archive.
    ///
    /// Without --apply it does the whole work, prints the counts and takes everything back.
    #[command(
        after_help = "Environment:\n  DATABASE_URL  v2 database, signed in as the owner of its tables\n\nA second run changes nothing, and an entry that somebody changed since stays as it is."
    )]
    MigrateV1Time {
        /// The workspace, as the report of migrate-v1-rest names it.
        #[arg(long)]
        workspace: Id,
        /// The time zone in which the days began, like Europe/Berlin.
        #[arg(long)]
        zone: String,
        /// Keep the result.
        #[arg(long)]
        apply: bool,
    },
    /// Dispatch a named operation with JSON on stdin.
    Op {
        name: String,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    #[command(external_subcommand)]
    Other(Vec<String>),
}

#[derive(Args)]
pub struct Hands {
    /// look or work
    level: zack_hands::Level,
    /// At most 8 hours.
    #[arg(value_parser = clap::value_parser!(u64).range(1..=8 * 3600))]
    seconds: u64,
}
impl Hands {
    /// Only for whoever came through `road`, because that asked this computer and can be stopped here.
    pub fn serve(&self) -> Result<u8> {
        if profile::var(road::host::VISIT).is_none() {
            return Err(Error::invalid(
                "This works only for an agent on another computer: zack agent --on NAME",
            ));
        }
        let time = Duration::from_secs(self.seconds);
        zack_hands::stdio(zack_hands::Session::new(self.level, Some(time)))
    }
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

#[derive(Subcommand)]
pub enum RunnerAction {
    /// Ask to start work in this git repository. You allow it in the browser.
    On {
        /// Its name, short name or id.
        #[arg(long)]
        project: String,
        /// What starts here. Default: the first one that is installed.
        #[arg(long)]
        client: Option<seat::Host>,
    },
    /// End what runs and switch this computer off, for every profile.
    Stop,
    /// What runs and what may start next.
    Status,
    /// Holds a client while its listener gives no sign.
    #[command(hide = true)]
    Guard {
        client: String,
        mark: String,
        lease: PathBuf,
        socket: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum ComputerAction {
    /// Add one. It prints a line for the new computer and waits for your yes.
    Add {
        /// Run that line there over ssh, for example root@web-2.example.com.
        to: Option<String>,
        /// What it is called from now on. Default: its own name.
        #[arg(long)]
        name: Option<String>,
    },
    /// Your computers, and who is on this one now.
    List,
    /// The agents that work here now, for the app.
    #[command(hide = true)]
    Here,
    /// Who came to this computer and where it went.
    Log,
    /// Let nobody in any more, here or on the named one.
    Close { name: Option<String> },
    /// Let the others in again. Only on this computer itself.
    Open,
    /// Let one in that cannot come here yet.
    Allow { name: String },
    /// Whether your agents may work on this computer, from your other ones. They may not at first.
    Agents { allowed: OnOff },
    /// Take one out and sign it out.
    Remove { name: String },
    /// Get the newest version, here or on the named one. If it finds no way back, the old one returns.
    Update { name: Option<String> },
}
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum OnOff {
    On,
    Off,
}
#[derive(Subcommand)]
pub enum ScreenAction {
    /// Your agents may ask for this screen. Every job still needs your yes.
    On,
    /// No agent gets to this screen any more.
    Off,
    /// Your computers, and what agents do at their screens.
    List,
    /// See what an agent asks for, and say yes or no.
    Allow {
        /// The computer whose screen it is. Not needed for a single question.
        name: Option<String>,
        /// How long it may.
        #[arg(long, default_value = "1", value_parser = clap::value_parser!(u8).range(screen::HOURS))]
        hours: u8,
    },
    /// Say no.
    No { name: Option<String> },
    /// End what an agent does at a screen.
    Stop { name: Option<String> },
    #[command(hide = true)]
    Say,
}
#[derive(Subcommand)]
pub enum RoadAction {
    To {
        name: String,
        /// For an agent, also when a person started it.
        #[arg(long)]
        agent: bool,
    },
    /// The second half of `computer update`, in a process of its own.
    Renew {
        #[arg(long, default_value_t = road::renew::PATIENCE)]
        seconds: u64,
    },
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
        /// The one host this key is for. Zack then sends requests there itself.
        #[arg(long)]
        host: Option<Host>,
        /// Where the key goes: bearer, basic_user, basic_password:USER or header:NAME.
        #[arg(
            long = "as",
            value_name = "PLACE",
            default_value = "bearer",
            requires = "host"
        )]
        place: Place,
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
    /// Send one request with a key. Zack adds the key, so this computer never has it.
    #[command(
        after_help = "Example:\n  zack keys call payments/STRIPE_KEY POST /v1/refunds -d charge=ch_1"
    )]
    Call {
        key: KeyName,
        method: String,
        /// A path, or an https address at the host of the key.
        url: String,
        /// Form data. Repeat it for more fields, or use @file or @- for stdin.
        #[arg(short, long)]
        data: Vec<String>,
        /// A JSON body, @file or @- for stdin.
        #[arg(long, conflicts_with = "data")]
        json: Option<String>,
        /// Another header, as 'Name: value'.
        #[arg(short = 'H', long = "header")]
        headers: Vec<String>,
        /// Print the status and headers first.
        #[arg(short, long)]
        include: bool,
        /// The same key never sends a second request.
        #[arg(long)]
        idempotency_key: Option<String>,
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
        /// Ask to see keys that Zack could use for you. The approver is told so.
        #[arg(long)]
        show: bool,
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

/// This program, as the system finds it again. A Mac names the link that started this. Linux names the file in the app
/// behind it.
pub(crate) fn exe(store: &Store) -> Result<PathBuf> {
    let file = std::env::current_exe().at("zack binary")?;
    let link = receipt::Receipt::of(store)?.link_to(&file);
    Ok(link.unwrap_or(file))
}
/// Returns the process exit status.
pub async fn run(cli: Cli) -> Result<u8> {
    let profile = cli.profile;
    let open = || {
        let store = Store::from_env()?;
        let id = store.select(profile.as_deref())?;
        Client::open(store, &id)
    };
    let operation = async || login::open(profile.as_deref()).await;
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
    match cli.command {
        Command::Login { url, token_stdin } => {
            login::run(Store::from_env()?, profile.as_deref(), url, token_stdin).await?;
        }
        Command::Connect {
            url,
            switch,
            json,
            no_daemon,
            label,
            t3,
            no_t3,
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
                daemon: !no_daemon,
                label,
                t3: (t3 || no_t3).then_some(t3),
                exe: exe(&store)?,
                homes,
                json,
                second: Duration::from_secs(1),
            };
            connect::run(&store, options).await?;
        }
        Command::Agent(args) => {
            let store = Store::from_env()?;
            let exe = exe(&store)?;
            return agent::run(store, profile.as_deref(), &exe, args).await;
        }
        Command::Hands(hands) => return hands.serve(),
        Command::Doctor => {
            let homes = adapters::Homes::from_env()?;
            let store = Store::from_env_for_setup(&homes.home)?;
            let id = store.select(profile.as_deref())?;
            let home = homes.home.clone();
            let options = connect::Options {
                url: Some(store.load(&id)?.origin.clone()),
                mode: connect::Mode::Repair,
                daemon: true,
                label: None,
                t3: None,
                exe: exe(&store)?,
                homes,
                json: false,
                second: Duration::from_secs(1),
            };
            let done = connect::run(&store, options).await;
            tidy::doctor(&home, &store).await?;
            done?;
        }
        Command::Disconnect => {
            connect::disconnect(&Store::from_env()?, &adapters::Homes::from_env()?).await?;
        }
        Command::Lestack { act, json } => {
            let homes = adapters::Homes::from_env()?;
            let store = Store::from_env_for_setup(&homes.home)?;
            let (value, text) = lestack::run(&store, &homes, act).await?;
            commands::print_line(&if json { value.to_string() } else { text })?;
        }
        Command::Report => {
            let homes = adapters::Homes::from_env()?;
            let store = Store::from_env()?;
            commands::print_line(&report::text(&store, &homes, profile.as_deref()).await?)?;
            if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
                eprintln!(
                    "\nNothing was sent. Copy it to {} and write above it what happened.",
                    report::ISSUES
                );
            }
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
                daemon::lasting(&status)?;
            }
        }
        Command::Runner { .. } if cfg!(windows) => {
            return Err(Error::invalid("The runner works on Mac and Linux for now."));
        }
        Command::Runner {
            action:
                RunnerAction::Guard {
                    client,
                    mark,
                    lease,
                    socket,
                },
        } => runner::guard(&client, &mark, &lease, &socket).await,
        Command::Runner { action } => {
            let runner = || runner::Runner::open(open()?);
            commands::print_line(&match action {
                RunnerAction::On { project, client } => runner()?.on(&project, client).await?,
                RunnerAction::Stop => runner::Runner::stop(&Store::from_env()?).await?,
                RunnerAction::Status => runner()?.status().await?,
                RunnerAction::Guard { .. } => return Ok(0),
            })?;
        }
        Command::Answers { which, hours } => {
            let store = Store::from_env()?;
            let profile = store.select(profile.as_deref())?;
            let said = window::answers(&store, &profile, which, hours)?;
            commands::print_line(&said)?;
        }
        Command::Hook => {
            let store = Store::from_env()?;
            let profile = store.select(profile.as_deref())?;
            window::hook(store, &profile).await;
        }
        Command::Computer { action } => {
            let store = Store::from_env()?;
            if matches!(action, ComputerAction::Here) {
                return commands::print_line(&road::here::agents(&store)?.to_string()).map(|()| 0);
            }
            let id = store.select(profile.as_deref())?;
            let what = match action {
                ComputerAction::Here => return Ok(0),
                ComputerAction::Add { to, name } => road::Do::Add { to, name },
                ComputerAction::List => road::Do::List,
                ComputerAction::Log => road::Do::Log,
                ComputerAction::Close { name } => road::Do::Close(name),
                ComputerAction::Open => road::Do::Open,
                ComputerAction::Allow { name } => road::Do::Allow(name),
                ComputerAction::Agents { allowed } => road::Do::Agents(allowed == OnOff::On),
                ComputerAction::Remove { name } => road::Do::Remove(name),
                ComputerAction::Update { name } => road::Do::Update(name),
            };
            road::run(&store, &id, &exe(&store)?, what).await?;
        }
        Command::Screen { action } => {
            let store = Store::from_env()?;
            let id = store.select(profile.as_deref())?;
            let what = match action {
                ScreenAction::On => screen::Do::On,
                ScreenAction::Off => screen::Do::Off,
                ScreenAction::List => screen::Do::List,
                ScreenAction::Allow { name, hours } => screen::Do::Allow { on: name, hours },
                ScreenAction::No { name } => screen::Do::No(name),
                ScreenAction::Stop { name } => screen::Do::Stop(name),
                ScreenAction::Say => screen::Do::Say,
            };
            screen::run(&store, &id, &exe(&store)?, what).await?;
        }
        Command::On { name, command } => {
            let store = Store::from_env()?;
            let id = store.select(profile.as_deref())?;
            return road::on(&store, &id, &exe(&store)?, &name, &command).await;
        }
        Command::Road { action } => {
            let store = Store::from_env()?;
            let id = store.select(profile.as_deref())?;
            let exe = exe(&store)?;
            match action {
                RoadAction::To { name, agent } => {
                    match road::to(&store, &id, &exe, &name, agent).await? {}
                }
                RoadAction::Renew { seconds } => {
                    let homes = adapters::Homes::from_env()?;
                    road::renew::run(&store, &id, &exe, &homes, seconds).await?;
                }
            }
        }
        Command::Share {
            folder,
            name,
            days,
            stop,
        } => {
            let client = open()?;
            commands::print_line(&match folder {
                folder if stop => share::stop(&client, folder.as_deref())?,
                None => share::list(&client)?,
                Some(folder) => share::add(&client, &folder, name.as_deref(), days).await?,
            })?;
        }
        Command::Export(args) => export_workspace::run(&open()?, args).await?,
        Command::Keep { project } => {
            commands::print_line(&keep::run(&open()?, &project).await?)?;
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
            let client = if matches!(since, Since::Last) {
                open()?
            } else {
                operation().await?
            };
            commands::prime(&client, since, project, None).await?;
        }
        Command::Wait {
            cursor,
            seconds,
            id,
        } => commands::wait(&open()?, cursor, seconds, id).await?,
        Command::Attach { on, files } => commands::attach(&open()?, &on, &files).await?,
        Command::File { id, to } => commands::file(&open()?, id, to).await?,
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
            call(&operation().await?, "search", input, None).await?;
        }
        Command::Ops {
            name,
            output,
            kind,
            remote,
            ..
        } => {
            let kind = kind.map(Kind::from);
            let name = name.as_deref();
            match remote {
                true => {
                    commands::print_reply(&operation().await?.get_ops(name, kind, output).await?)?
                }
                false => {
                    let asked = name.is_none_or(|n| zack_proto::web_operation(n).is_some());
                    // It works without a sign-in, which then has nothing to leave out.
                    let (web, off) = match open() {
                        Ok(client) if asked => tokio::join!(client.web(), client.hidden()),
                        Ok(client) => (None, client.hidden().await),
                        Err(_) => (None, vec![]),
                    };
                    let web = web.unwrap_or(zack_proto::WebAccess::None);
                    commands::local_ops(name, kind, output, web, &off)?
                }
            }
        }
        Command::Comment(op) => commands::words(operation, &word_args("comment", op)).await?,
        Command::Issue(op) => commands::words(operation, &word_args("issue", op)).await?,
        Command::Project(op) => commands::words(operation, &word_args("project", op)).await?,
        Command::Page(op) => commands::words(operation, &word_args("page", op)).await?,
        Command::Fact(op) => commands::words(operation, &word_args("fact", op)).await?,
        Command::Request(op) => commands::words(operation, &word_args("request", op)).await?,
        Command::Company(op) => commands::words(operation, &word_args("company", op)).await?,
        Command::Contact(op) => commands::words(operation, &word_args("contact", op)).await?,
        Command::Deal(op) => commands::words(operation, &word_args("deal", op)).await?,
        Command::Note(op) => commands::words(operation, &word_args("note", op)).await?,
        Command::Time(op) => match op.action.as_deref() {
            Some(verb) if time::knows(verb) => {
                let mut args = op.args;
                if op.help {
                    args.push("--help".into());
                }
                time::run(&open()?, verb, &args).await?;
            }
            None => {
                let all = commands::namespace_help("time");
                commands::print_line(&format!("{}{all}", time::HELP))?;
            }
            _ => commands::words(operation, &word_args("time", op)).await?,
        },
        Command::Feedback(op) => match op.action.as_deref() {
            Some("send") if !op.help => feedback::run(operation, &op.args).await?,
            None | Some("send" | "help") => commands::print_line(feedback::HELP)?,
            Some(_) => commands::words(operation, &word_args("feedback", op)).await?,
        },
        Command::Crm(op) => match op.action.as_deref() {
            Some(verb) if crm::knows(verb, &op.args) || op.help && verb == "import" => {
                let mut args = op.args;
                if op.help {
                    args.push("--help".into());
                }
                crm::run(&open()?, &args).await?;
            }
            None => {
                let all = commands::namespace_help("crm");
                commands::print_line(&format!("{}{all}", crm::HELP))?;
            }
            _ => commands::words(operation, &word_args("crm", op)).await?,
        },
        Command::Other(words) => {
            let mut words = words.into_iter();
            let noun = words.next().unwrap_or_default();
            if noun == "key" {
                return Err(Error::invalid("Use zack keys. Run zack keys --help."));
            }
            let mut args: Vec<String> = words.collect();
            let name = if zack_proto::callable(&noun).is_some() {
                noun
            } else if args.first().is_none_or(|a| commands::asks_help(a)) {
                format!("{noun}.")
            } else {
                format!("{noun}.{}", args.remove(0))
            };
            commands::words(operation, &commands::Words { name, args }).await?;
        }
        Command::Keys { action } => return run_keys(&open()?, action).await,
        Command::Mcp { .. } => {
            let server = mcp_stdio::Server::new(Store::from_env()?, profile);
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
        Command::MigrateV1Time {
            workspace,
            zone,
            apply,
        } => return migrate_v1_hours(workspace, &zone, apply).await,
        Command::Op {
            name,
            idempotency_key,
        } => commands::op(operation, &name, idempotency_key.as_deref()).await?,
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
            host,
            place,
            idempotency_key,
        } => {
            let used = host.map(|host| KeyUse { host, place });
            let stored = keys::set(client, key, expected, used, idempotency_key.as_deref()).await?;
            commands::print_line(&stored.to_string())?;
        }
        Keys::Run { keys, command } => return keys::run(client, &keys, &command).await,
        Keys::Call {
            key,
            method,
            url,
            data,
            json,
            headers,
            include,
            idempotency_key,
        } => {
            let input = keys::request(key, &method, url, &headers, keys::Body { data, json })?;
            return keys::call(client, &input, include, idempotency_key.as_deref()).await;
        }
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
            show,
            target,
            idempotency_key,
        } => {
            let mut refs: Vec<KeyRef> = vec![];
            for key in keys {
                let reply = client.call_op("key.get", &json!({"ref":key}), None).await?;
                refs.push(reply.parse::<zack_proto::KeyMeta>()?.key_ref);
            }
            let input = json!({"refs":refs,"target":target.resolve(client),"minutes":minutes,
                "reason":reason,"issue":issue,"show":show.then_some(true)});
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
use migrate::{migrate_v1, migrate_v1_hours, migrate_v1_rest};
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
async fn migrate_v1_hours(_workspace: Id, _zone: &str, apply: bool) -> Result<u8> {
    migrate_v1("", apply, false).await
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
    use zack_proto::callable;
    /// Whoever reads only this finds the customers, and no word that does not work.
    #[test]
    fn the_help_names_the_operations_that_there_are() {
        let cli = <Cli as clap::CommandFactory>::command();
        let about = |noun: &str| {
            let command = cli.find_subcommand(noun)?;
            Some(command.get_about()?.to_string())
        };
        for noun in ["company", "contact", "deal", "note", "crm", "issue"] {
            let about = about(noun).unwrap_or_else(|| panic!("{noun} is not in the help"));
            let verbs = about.split('.').next().unwrap().split(", ");
            for verb in verbs {
                let op = callable(&format!("{noun}.{verb}"));
                assert!(op.is_some(), "{noun} {verb}");
            }
        }
        let after = cli.get_after_help().unwrap().to_string();
        assert!(after.contains(zack_proto::CUSTOMER), "{after}");
    }
    #[test]
    fn command_shapes() {
        for args in [
            "connect",
            "connect --switch --json",
            "connect --no-t3",
            "connect --t3",
            "agent",
            "agent --on far --hours 8 --look",
            "hands look 3600",
            "doctor",
            "disconnect",
            "connect --url https://example.org",
            "connect --url https://example.org --no-daemon --label laptop",
            "daemon --foreground --socket /tmp/z.sock",
            "daemon --install-service",
            "export ./backup",
            "prime --since last",
            "wait --cursor 0",
            "mcp --code --profile p",
            "--profile p daemon --foreground",
            "computer add",
            "computer add root@web-2.example.com --name web-2",
            "computer close",
            "computer close web-2",
            "computer update web-2",
            "screen on",
            "screen allow",
            "screen allow web-2 --hours 8",
            "screen stop web-2",
            "on web-2 -- ls -la",
            "on web-2",
            "road to web-2.zack",
            "road to --agent web-2.zack",
            "road renew --seconds 5",
            "ops --names",
            "ops --name issue.update --output",
            "issue update Z-1 --expected 2 --title x",
            "proposal list --state pending",
            "time start Z-12 Review",
            "time add 1:30 yesterday Z-12 call",
            "time clockify --key clockify/API_KEY",
            "time list --from 2026-12-21",
            "keys set mail/KEY",
            "keys set mail/KEY --expected 2",
            "keys run mail/KEY mail/OTHER -- ./verify --flag",
            "keys receive 320ef76a-f682-42ec-b075-1f391ba74d90 --expected 1",
            "keys receive 320ef76a-f682-42ec-b075-1f391ba74d90 --expected 1 --env A -- cmd",
            "migrate-v1 --from local --dry-run",
            "migrate-v1-rest --from local --target zack@7",
            "migrate-v1-rest --from local --target zack@7 --apply 5d41",
            "migrate-v1-rest --from local --target zack@7 --before-deploy",
            "migrate-v1-time --workspace 320ef76a-f682-42ec-b075-1f391ba74d90 --zone Europe/Berlin --apply",
            "op cycle.save",
        ] {
            Cli::try_parse_from(std::iter::once("zack").chain(args.split_whitespace())).unwrap();
        }
        for args in [
            "screen allow --hours 9",
            "agent --hours 2",
            "agent --on far --hours 9",
            "hands all 3600",
            "hands work",
            "hands work 0",
            "hands work 28801",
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
