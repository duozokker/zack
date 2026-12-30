//! Streamable HTTP MCP. Tools and instruction are the frozen texts from `zack_proto::fixtures`.
use crate::{
    App, AppRef, Problem,
    api::{self, DEADLINE, Reply},
    auth::{self, Caller, allowed_origin},
    calls, folders, help, hub, is_json, json, not_json,
    private::Store,
    problem, read,
    stream::{Feed, sse},
    text, web,
};
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, header, request::Parts},
    response::Response,
    routing,
};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Notify;
use zack_core::{
    Deadline, Output, Tx,
    access::{self, Standing, Viewer},
    rights,
    services::{self, No},
};
use zack_proto::{
    ApiError, ErrorCode, HELP_LOOK, Id, Input, KEY_CALL, Kind, MCP_TOOLS_LIST_JSON, Operation, Ref,
    SCREEN_LIST, SCREEN_USE, WEB_BROWSE, WEB_READ, WEB_SEARCH, WebAccess, instructed, keep_rules,
    offered, parts::Part, tool_content, web_operation,
};

/// Whole tool results above this many UTF-8 bytes are offloaded.
pub const INLINE_LIMIT: usize = 8_000;
const OFFLOAD_LIMIT: usize = 16 * 1024 * 1024;
const OFFLOAD_TTL: Duration = Duration::from_secs(15 * 60);
const CHUNK: usize = 64 * 1024;
const CHUNK_LIMIT: usize = 256 * 1024;
const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const SESSIONS_EACH: usize = 64;
const PROTOCOLS: [&str; 2] = ["2025-03-26", "2024-11-05"];
const RESULTS: &str = "zack://results/";

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/mcp", routing::post(post).get(listen).delete(end))
}

#[derive(Clone, PartialEq, Eq)]
struct Binding {
    workspace: Id,
    actor: Id,
    connection: Id,
    origin: Option<String>,
}
struct Session {
    binding: Binding,
    /// The protocol version that `initialize` settled on.
    version: &'static str,
    /// The program behind it, if it is one that everybody knows.
    client: Option<&'static str>,
    /// The house rules as this session got them at its start.
    rules: String,
    seen: Instant,
}
type Running = HashMap<(Id, Option<Id>, String), Arc<Notify>>;
pub(crate) struct Hub {
    sessions: Mutex<HashMap<Id, Session>>,
    running: Mutex<Running>,
    results: Store<Offload>,
}
/// A stored result with the records it quotes. Each one must still be there and
/// readable whenever a part of the text is served.
struct Offload {
    text: String,
    sources: Vec<Source>,
    /// The parts of Zack it tells something of.
    parts: Vec<Part>,
    basis: Basis,
    /// What the caller was then. An answer to an admin is not read by somebody who is none any more.
    caller: Standards,
}
/// Why the caller got an answer. The same is asked again before a stored one is read.
#[derive(Clone, Debug, PartialEq)]
enum Basis {
    /// The records that it names. They are checked for every answer.
    Records,
    /// Words of the public web. Nobody ends an access to them.
    Web,
    /// The tool of a service.
    Tool(String),
    /// A call with a key, by its idempotency key.
    Key(String),
    /// These conversations about an issue.
    Talks(Id, Vec<Id>),
    Saved(Vec<Id>, zack_proto::Seq),
    /// Nothing can be asked again, so nothing is stored.
    Unknown,
}
impl Basis {
    /// That of every operation whose name says enough. A new one has to say here what its answer rests on.
    fn of(op: &str) -> Self {
        match op {
            "prime" | "ops" | "search" | "directory" | "session.beat" | "inbox.list" => {
                Self::Records
            }
            WEB_SEARCH | WEB_READ | WEB_BROWSE => Self::Web,
            _ => match op.split_once('.').map_or(op, |(kind, _)| kind) {
                "event" | "project" | "milestone" | "cycle" | "label" | "view" | "contact"
                | "company" | "deal" | "crm" | "note" | "time" | "issue" | "proposal" | "page"
                | "fact" | "request" | "feedback" | "connector" | "saved" => Self::Records,
                // The answer of `key.call` is no record of this place.
                "key" if op != KEY_CALL => Self::Records,
                _ => Self::Unknown,
            },
        }
    }
    /// Whether the caller would still get it.
    async fn stands(&self, tx: &mut Tx<'_>, viewer: &Viewer) -> Result<bool, ErrorCode> {
        match self {
            Self::Records | Self::Web => Ok(true),
            Self::Tool(name) => {
                match services::usable(tx, viewer.workspace, viewer.actor, name).await {
                    Err(No::Code(code)) => Err(code),
                    usable => Ok(usable.is_ok()),
                }
            }
            Self::Key(key) => {
                zack_vault::calls::stands(tx, viewer.workspace, viewer.connection, key).await
            }
            Self::Saved(ids, since) => {
                zack_core::saved::still_visible(tx, viewer, ids, *since).await
            }
            Self::Talks(issue, quoted) => {
                let open = zack_core::runner::readable_talks(tx, viewer, *issue).await?;
                Ok(quoted.iter().all(|run| open.contains(run)))
            }
            Self::Unknown => Ok(false),
        }
    }
}
/// What the rights of a caller come from, beside the records.
#[derive(PartialEq)]
struct Standards {
    // Aggregates do not enumerate every record that contributed to them.
    epoch: zack_proto::Seq,
    admin: bool,
    delegated: bool,
    capabilities: Vec<String>,
    policy: Value,
}
impl From<&Viewer> for Standards {
    fn from(viewer: &Viewer) -> Self {
        Self {
            epoch: viewer.epoch,
            admin: viewer.admin,
            delegated: viewer.delegated,
            capabilities: viewer.capabilities.clone(),
            policy: viewer.policy.clone(),
        }
    }
}
/// A record that a stored result rests on, and how much of it was open to the caller then.
type Source = (String, Id, Standing);
impl Default for Hub {
    fn default() -> Self {
        Self {
            sessions: Mutex::default(),
            running: Mutex::default(),
            results: Store::new(OFFLOAD_TTL, OFFLOAD_LIMIT, 16 * OFFLOAD_LIMIT),
        }
    }
}
impl Hub {
    fn open(
        &self,
        binding: Binding,
        version: &'static str,
        client: Option<&'static str>,
        rules: String,
    ) -> Id {
        let mut sessions = crate::lock(&self.sessions);
        sessions.retain(|_, s| s.seen.elapsed() < SESSION_TTL);
        let mut own: Vec<_> = sessions
            .iter()
            .filter(|(_, s)| s.binding.connection == binding.connection)
            .map(|(id, s)| (s.seen, *id))
            .collect();
        own.sort();
        for (_, id) in own.iter().rev().skip(SESSIONS_EACH - 1) {
            sessions.remove(id);
        }
        let id = Id::new_v4();
        sessions.insert(
            id,
            Session {
                binding,
                version,
                client,
                rules,
                seen: Instant::now(),
            },
        );
        id
    }
    /// The protocol version of a live session that belongs to this caller.
    fn check(&self, id: Id, binding: &Binding) -> Option<&'static str> {
        let mut sessions = crate::lock(&self.sessions);
        match sessions.get_mut(&id) {
            Some(s) if s.binding == *binding && s.seen.elapsed() < SESSION_TTL => {
                s.seen = Instant::now();
                Some(s.version)
            }
            _ => None,
        }
    }
    fn rules(&self, id: Id) -> Option<String> {
        crate::lock(&self.sessions)
            .get(&id)
            .map(|s| s.rules.clone())
    }
    fn client(&self, id: Id) -> Option<&'static str> {
        crate::lock(&self.sessions).get(&id)?.client
    }
    fn close(&self, id: Id) {
        crate::lock(&self.sessions).remove(&id);
        self.results.forget_session(id);
    }
    pub fn forget_connection(&self, connection: Id) {
        crate::lock(&self.sessions).retain(|_, s| s.binding.connection != connection);
        self.results.forget_connection(connection);
        for ((whose, ..), stop) in &*crate::lock(&self.running) {
            if *whose == connection {
                stop.notify_one();
            }
        }
    }
}

/// Everything known about one authenticated HTTP request.
struct Peer {
    caller: Caller,
    session: Option<Id>,
    binding: Binding,
}
async fn peer(app: &App, parts: &Parts, body: &[u8]) -> Result<Peer, Problem> {
    let origin = parts
        .headers
        .get(header::ORIGIN)
        .map(|o| o.to_str().unwrap_or("invalid"));
    // Stops a web page from driving a local server through DNS rebinding.
    if origin.is_some_and(|o| !allowed_origin(app, o)) {
        return Err(Problem::new(
            ErrorCode::Forbidden,
            "This origin may not use MCP.",
        ));
    }
    let caller = auth::authenticate(app, parts, body).await?;
    let binding = Binding {
        workspace: caller.principal.workspace,
        actor: caller.principal.actor,
        connection: caller.principal.connection,
        origin: origin.map(str::to_owned),
    };
    // Optional: every request authenticates itself. A wrong one is refused.
    let session = match parts.headers.get("mcp-session-id") {
        None => None,
        Some(value) => Some(
            value
                .to_str()
                .ok()
                .and_then(|v| v.parse().ok())
                .and_then(|id| Some((id, app.mcp.check(id, &binding)?)))
                .ok_or_else(|| {
                    Problem::new(
                        ErrorCode::NotFound,
                        "This MCP session ended. Send initialize again.",
                    )
                })?,
        ),
    };
    if let Some(sent) = parts.headers.get("mcp-protocol-version") {
        let settled = session.map(|(_, version)| version);
        let known = PROTOCOLS
            .into_iter()
            .find(|v| sent.as_bytes() == v.as_bytes());
        if known.is_none() || settled.is_some_and(|v| known != Some(v)) {
            return Err(Problem::new(
                ErrorCode::InvalidInput,
                format!("Use MCP protocol {} here.", settled.unwrap_or(PROTOCOLS[0])),
            ));
        }
    }
    Ok(Peer {
        caller,
        session: session.map(|(id, _)| id),
        binding,
    })
}

async fn end(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let peer = peer(&app, &parts, &body).await?;
    let id = peer
        .session
        .ok_or_else(|| Problem::new(ErrorCode::InvalidInput, "Send the Mcp-Session-Id to end."))?;
    app.mcp.close(id);
    Ok(empty(204))
}
/// The optional server stream. This server sends no requests of its own, so it
/// carries keepalives and closes when access ends.
async fn listen(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let peer = peer(&app, &parts, &body).await?;
    if !text(&parts.headers, "accept").is_some_and(|a| a.contains("text/event-stream")) {
        let mut reply = empty(405);
        reply
            .headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static("POST, GET, DELETE"));
        return Ok(reply);
    }
    Ok(sse(Feed::new(app, peer.caller, None, false)))
}
fn empty(status: u16) -> Response {
    Response::builder()
        .status(status)
        .body(axum::body::Body::empty())
        .expect("static status")
}

#[derive(Deserialize)]
struct Rpc<'a> {
    jsonrpc: String,
    id: Option<Value>,
    method: Option<String>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
}
struct RpcError {
    code: i32,
    message: String,
    data: Option<Value>,
}
impl RpcError {
    fn new(code: i32, message: &str) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}
/// `result` is spliced in verbatim, which keeps the catalog bytes exact.
fn framed(id: &Value, outcome: Result<String, RpcError>) -> String {
    match outcome {
        Ok(result) => format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#),
        Err(e) => {
            let mut error = json!({ "code": e.code, "message": e.message });
            if let Some(data) = e.data {
                error["data"] = data;
            }
            json!({ "jsonrpc": "2.0", "id": id, "error": error }).to_string()
        }
    }
}

async fn post(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    if !is_json(request.headers()) {
        return Ok(not_json());
    }
    let (parts, body) = read(request).await?;
    let peer = peer(&app, &parts, &body).await?;
    let batch = body.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[');
    let messages: Vec<Rpc> = if batch {
        serde_json::from_slice(&body)
    } else {
        serde_json::from_slice(&body).map(|one| vec![one])
    }
    .map_err(|_| {
        Problem::new(
            ErrorCode::InvalidInput,
            "Send one JSON-RPC 2.0 message or a batch.",
        )
    })?;
    if messages.is_empty() || messages.len() > 20 {
        return Err(Problem::new(
            ErrorCode::InvalidInput,
            "A batch holds 1 to 20 messages.",
        ));
    }
    let mut opened = None;
    let mut replies = Vec::new();
    for message in &messages {
        if let Some(reply) = handle(&app, &peer, message, batch, &mut opened).await {
            replies.push(reply);
        }
    }
    let mut reply = if replies.is_empty() {
        empty(202)
    } else {
        let text = if batch {
            format!("[{}]", replies.join(","))
        } else {
            replies.remove(0)
        };
        deliver(&parts.headers, text)
    };
    if let Some(id) = opened {
        let id = id.to_string().parse().expect("UUID header");
        reply.headers_mut().insert("mcp-session-id", id);
    }
    Ok(reply)
}
/// JSON unless the client reads event streams only.
fn deliver(headers: &HeaderMap, body: String) -> Response {
    let accept = text(headers, "accept").unwrap_or("*/*");
    let stream = accept.contains("text/event-stream")
        && !["application/json", "application/*", "*/*"]
            .iter()
            .any(|k| accept.contains(k));
    if !stream {
        return json(200, body);
    }
    let mut reply = json(200, format!("event: message\ndata: {body}\n\n"));
    reply.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    reply
}

async fn handle(
    app: &Arc<App>,
    peer: &Peer,
    message: &Rpc<'_>,
    batch: bool,
    opened: &mut Option<Id>,
) -> Option<String> {
    let valid = message.jsonrpc == "2.0"
        && matches!(message.id, None | Some(Value::String(_) | Value::Number(_)));
    let Some(id) = &message.id else {
        if message.method.as_deref() == Some("notifications/cancelled") {
            cancel(app, peer, message.params);
        }
        return None;
    };
    if !valid {
        let error = RpcError::new(-32600, "This is not a JSON-RPC 2.0 request.");
        return Some(framed(&Value::Null, Err(error)));
    }
    // A message without a method answers a request this server never sends.
    let method = message.method.as_deref()?;
    let params = message.params.map_or("{}", RawValue::get);
    let outcome = match method {
        "initialize" if batch => Err(RpcError::new(-32600, "Send initialize on its own.")),
        "initialize" => initialize(app, peer, params, opened).await,
        "ping" => Ok("{}".into()),
        "tools/list" => Ok(MCP_TOOLS_LIST_JSON.into()),
        "tools/call" => call(app, peer, id, params).await,
        "resources/list" => Ok(r#"{"resources":[]}"#.into()),
        "resources/templates/list" => Ok(r#"{"resourceTemplates":[{"uriTemplate":"zack://results/{id}{?cursor,limit}","name":"result","description":"A large tool result, private to its caller for 15 minutes.","mimeType":"application/json"}]}"#.into()),
        "resources/read" => resource(app, peer, params).await,
        _ => Err(RpcError::new(-32601, "This method is not supported.")),
    };
    Some(framed(id, outcome))
}

/// The house rules as this caller's sessions get them. Empty when there are none to give; a failed
/// read is not that.
async fn house_rules(app: &App, caller: &Caller) -> Result<String, ErrorCode> {
    if !caller.reads() {
        return Ok(String::new());
    }
    let (mut tx, viewer) = viewer(app, caller).await?;
    zack_core::sync::house_rules(&mut tx, &viewer).await
}

async fn initialize(
    app: &App,
    peer: &Peer,
    params: &str,
    opened: &mut Option<Id>,
) -> Result<String, RpcError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Params {
        protocol_version: String,
        #[serde(default)]
        client_info: Value,
    }
    let asked: Params = serde_json::from_str(params)
        .map_err(|_| RpcError::new(-32602, "initialize needs protocolVersion."))?;
    let version = PROTOCOLS
        .into_iter()
        .find(|v| *v == asked.protocol_version)
        .unwrap_or(PROTOCOLS[0]);
    // A session keeps what it starts with, so it does not start without having read them.
    let rules = house_rules(app, &peer.caller)
        .await
        .map_err(|code| RpcError {
            code: -32603,
            message: "The house rules could not be read. Connect again.".into(),
            data: Some(json!({ "code": code, "next_step": code.next_step() })),
        })?;
    // Nothing wakes a client that speaks HTTP.
    let told = instructed(false, &rules);
    let client = asked.client_info["name"].as_str();
    let client = client.and_then(zack_proto::feedback::client);
    *opened = Some((app.mcp).open(peer.binding.clone(), version, client, rules));
    Ok(json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false }, "resources": { "subscribe": false, "listChanged": false } },
        "serverInfo": { "name": "zack", "version": crate::VERSION },
        "instructions": told,
    })
    .to_string())
}

fn cancel(app: &App, peer: &Peer, params: Option<&RawValue>) {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Params {
        request_id: Value,
    }
    let Some(params) = params.and_then(|p| serde_json::from_str::<Params>(p.get()).ok()) else {
        return;
    };
    let key = (
        peer.binding.connection,
        peer.session,
        params.request_id.to_string(),
    );
    if let Some(running) = crate::lock(&app.mcp.running).get(&key) {
        running.notify_one();
    }
}
/// Registers a call for cancellation and removes it on every way out.
struct Guard<'a> {
    app: &'a App,
    key: (Id, Option<Id>, String),
    stop: Arc<Notify>,
}
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        let mut running = crate::lock(&self.app.mcp.running);
        if running
            .get(&self.key)
            .is_some_and(|stop| Arc::ptr_eq(stop, &self.stop))
        {
            running.remove(&self.key);
        }
    }
}

async fn call(app: &Arc<App>, peer: &Peer, id: &Value, params: &str) -> Result<String, RpcError> {
    #[derive(Deserialize)]
    struct Params<'a> {
        name: String,
        #[serde(borrow)]
        arguments: Option<&'a RawValue>,
    }
    #[derive(Deserialize)]
    struct Called {
        op: String,
    }
    let params: Params = serde_json::from_str(params)
        .map_err(|_| RpcError::new(-32602, "tools/call needs name and arguments."))?;
    let arguments = params.arguments.map_or("{}", RawValue::get);
    let guard = Guard {
        app,
        key: (peer.binding.connection, peer.session, id.to_string()),
        stop: Arc::new(Notify::new()),
    };
    crate::lock(&app.mcp.running).insert(guard.key.clone(), guard.stop.clone());
    let work = async {
        match params.name.as_str() {
            tool @ ("zack_read" | "zack_write") => {
                let client = peer.session.and_then(|id| app.mcp.client(id));
                let at = chrono::Utc::now();
                let outcome = run(app, &peer.caller, client, tool, arguments).await;
                if let Ok(Called { op }) = serde_json::from_str(arguments) {
                    let connection = peer.binding.connection;
                    let outcome = outcome.as_ref().map(|_| ()).map_err(|e| e.code);
                    app.core.recent.note(connection, &op, outcome, at);
                }
                Some(outcome)
            }
            _ => None,
        }
    };
    let outcome = tokio::select! {
        outcome = work => outcome,
        // Dropping the work rolls an open transaction back.
        _ = guard.stop.notified() => return Err(RpcError::new(-32800, "Request cancelled.")),
    };
    let outcome = outcome.ok_or_else(|| {
        let old = zack_proto::is_old_tool(&params.name);
        let unknown = "This server has no such tool.";
        RpcError::new(-32602, if old { zack_proto::OLD_TOOL } else { unknown })
    })?;
    let started = peer.session.and_then(|id| app.mcp.rules(id));
    let outcome = outcome.map(|mut answer| {
        if let Some(rules) = started.as_ref().filter(|_| answer.op == "prime") {
            keep_rules(&mut answer.value["data"], rules);
        }
        answer
    });
    Ok(wrap(app, peer, outcome).await)
}

/// A tool result with the operation behind it.
struct Answer {
    value: Value,
    op: &'static str,
    basis: Basis,
}

// Offloads

/// References to the records in a result. The result quotes the content of its
/// `rows`, while the others are only mentioned.
#[derive(Default)]
struct Named {
    chats: BTreeSet<Id>,
    rows: BTreeSet<Ref>,
    others: BTreeSet<Ref>,
}
impl Named {
    fn from(answer: &Answer) -> Self {
        let mut named = Self::default();
        let row = match answer.op {
            "saved.get" | "saved.list" => {
                named.walk(&answer.value["data"]["pages"], "", None);
                return named;
            }
            // The words of another service, a page or a file name no records of this one.
            KEY_CALL | "tool.find" | "tool.call" | "file.find" | "file.read" | WEB_SEARCH
            | WEB_READ | WEB_BROWSE => return named,
            "issue.list" | "issue.get" | "issue.create" | "issue.update" | "issue.transition" => {
                Some("issue")
            }
            "issue.comment" => Some("comment"),
            "contact.list" | "contact.save" => Some("contact"),
            "note.save" | "note.list" => Some("contact_note"),
            "company.list" | "company.save" => Some("company"),
            "deal.list" | "deal.save" => Some("deal"),
            "time.list" | "time.save" => Some("time_entry"),
            "proposal.list" | "proposal.resolve" => Some("proposal"),
            "page.get" | "page.save" => Some("page"),
            "fact.list" | "fact.record" => Some("fact"),
            "key.list" | "key.collection" => Some("key_collection"),
            "feedback.send" => Some("request"),
            name if name.starts_with("request.") => Some("request"),
            _ => None,
        };
        named.walk(&answer.value["data"], "", row);
        named
    }
    /// Results come from typed records, so a field name tells what its ID means.
    fn walk(&mut self, value: &Value, field: &str, row: Option<&'static str>) {
        match value {
            Value::String(text) => {
                if let Ok(id) = text.parse::<Id>() {
                    match (field, row) {
                        ("id", Some(kind)) => self.rows.insert(access::object(kind, id)),
                        // Facts and page versions quote their page.
                        ("page", _) => self.rows.insert(access::object("page", id)),
                        // A note quotes what was said to its contact.
                        ("contact" | "contacts", _) => {
                            self.rows.insert(access::object("contact", id))
                        }
                        ("companies", _) | ("parent", Some("company")) => {
                            self.rows.insert(access::object("company", id))
                        }
                        ("deals", _) => self.rows.insert(access::object("deal", id)),
                        ("pipeline", _) => self.rows.insert(access::object("crm_pipeline", id)),
                        // Relations carry bare issue IDs, and so does the next step of a contact.
                        ("issue" | "next" | "children" | "parent" | "from" | "to", _) => {
                            self.others.insert(access::object("issue", id))
                        }
                        _ => false,
                    };
                } else if let Ok(found) = text.parse() {
                    if field == "source_ref"
                        && let Ref::Object { kind, id } = &found
                        && kind == "saved"
                    {
                        self.chats.insert(*id);
                    } else {
                        self.others.insert(found);
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.walk(item, field, row);
                }
            }
            Value::Object(map) => {
                // Only cards name a recipient. They stand for what they decide.
                let row = match (map.get("recipient"), map.get("kind")) {
                    (Some(_), Some(kind)) => match kind.as_str() {
                        Some("proposal") => Some("proposal"),
                        Some("decay") => None,
                        _ => Some("request"),
                    },
                    _ => row,
                };
                // A search hit quotes its source.
                if let Some(Ok(source)) = map
                    .get("source")
                    .and_then(|s| s["ref"].as_str())
                    .map(str::parse)
                {
                    self.rows.insert(source);
                }
                let proposal = map.get("type").is_some_and(|t| t == "proposal");
                for (name, value) in map {
                    let row = match name.as_str() {
                        "items" | "id" | "current" | "outcome" | "parent" => row,
                        // `issue.create` and `page.save` answer with either kind.
                        "value" if proposal => Some("proposal"),
                        "value" | "proposal" | "entry" => row,
                        "contact" => Some("contact"),
                        "company" => Some("company"),
                        "deal" => Some("deal"),
                        "settings" => Some("crm_settings"),
                        "pipeline" | "pipelines" => Some("crm_pipeline"),
                        "field" | "fields" if row.is_none() => Some("crm_field"),
                        "notes" => Some("contact_note"),
                        "comments" => Some("comment"),
                        _ => None,
                    };
                    self.walk(value, name, row);
                }
            }
            _ => {}
        }
    }
    /// The records to check on every read. `None` when an issue or page left while
    /// its content was on the way here, since nothing would guard the copy.
    async fn sources(
        self,
        tx: &mut Tx<'_>,
        viewer: &Viewer,
    ) -> Result<Option<Vec<Source>>, ErrorCode> {
        access::result_sources(tx, viewer, &self.rows, &self.others).await
    }
}
/// The caller as core sees them, and a transaction to ask with.
async fn viewer(app: &App, caller: &Caller) -> Result<(Tx<'static>, Viewer), ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let viewer = Viewer::load(&mut tx, p).await?;
    Ok((tx, viewer))
}
/// Whether the caller may still read everything a stored result quotes.
async fn readable(app: &App, caller: &Caller, offload: &Offload) -> Result<bool, ErrorCode> {
    let (mut tx, viewer) = viewer(app, caller).await?;
    let still = offload.caller == Standards::from(&viewer)
        && offload.basis.stands(&mut tx, &viewer).await?;
    if !still {
        return Ok(false);
    }
    let (open, gone): (Vec<_>, Vec<_>) = offload
        .sources
        .iter()
        .partition(|(.., then)| *then == Standing::Open);
    let references = open
        .into_iter()
        .map(|(kind, id, _)| Ref::Object {
            kind: kind.clone(),
            id: *id,
        })
        .collect();
    let gone: Vec<_> = gone
        .into_iter()
        .map(|(k, id, _)| (k.clone(), *id))
        .collect();
    let now = access::standings(&mut tx, &viewer, &gone).await?;
    Ok(!now.contains(&Standing::Hidden)
        && access::resolve_many(&mut tx, &viewer, &references)
            .await?
            .len()
            == references.len())
}
async fn store(app: &App, peer: &Peer, answer: &Answer) -> Result<Id, ApiError> {
    if answer.basis == Basis::Unknown {
        let mut error = problem(
            ErrorCode::TooLarge,
            Some("The result is too long to send at once.".into()),
        );
        error.next_step = "Ask for less of it.".into();
        return Err(error);
    }
    let (mut tx, viewer) = viewer(app, &peer.caller).await?;
    let chat_id = |chat: &Value| {
        chat["id"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or(ErrorCode::NotFound)
    };
    let mut named = Named::from(answer);
    let saved_ids = match answer.op {
        "saved.get" => vec![chat_id(&answer.value["data"]["chat"])?],
        "saved.list" => answer.value["data"]["items"]
            .as_array()
            .ok_or(ErrorCode::NotFound)?
            .iter()
            .map(chat_id)
            .collect::<Result<_, _>>()?,
        _ => std::mem::take(&mut named.chats).into_iter().collect(),
    };
    let sources = named.sources(&mut tx, &viewer).await?;
    let basis = if saved_ids.is_empty() {
        answer.basis.clone()
    } else {
        Basis::Saved(
            saved_ids,
            serde_json::from_value(answer.value["seq"].clone()).unwrap_or(zack_proto::Seq::ZERO),
        )
    };
    let off = zack_core::parts::off(&mut tx, viewer.workspace).await?;
    drop(tx);
    let sources = sources.ok_or_else(|| {
        let mut error = problem(
            ErrorCode::NotFound,
            Some("Something in this result was removed while it was read.".into()),
        );
        error.next_step = "Repeat the read.".into();
        error
    })?;
    // What was off already is not in it.
    let parts = Part::ALL.into_iter().filter(|part| !off.contains(part));
    let parts = parts.filter(|part| {
        let one = std::slice::from_ref(part);
        !zack_proto::parts::has(answer.op, one)
            || answer.op == "project.list" && *part == Part::Cycles
            || sources
                .iter()
                .any(|(kind, ..)| !zack_proto::parts::has_kind(kind, one))
    });
    let parts = parts.collect();
    let text = answer.value.to_string();
    let bytes = text.len();
    app.mcp
        .results
        .put(
            peer.caller.owner(),
            peer.session,
            Offload {
                text,
                sources,
                parts,
                basis,
                caller: (&viewer).into(),
            },
            bytes,
        )
        .map_err(|code| {
            let mut error = problem(code, Some("The result exceeds 16 MiB.".into()));
            error.next_step = "Repeat the read with a smaller limit and follow the cursor.".into();
            error
        })
}

/// The tool result object. Size is judged on these bytes, before framing.
async fn wrap(app: &App, peer: &Peer, outcome: Result<Answer, ApiError>) -> String {
    let result = |value: &Value, error: bool| {
        json!({ "content": tool_content(value).0, "isError": error }).to_string()
    };
    let mut answer = match outcome {
        Err(error) => return result(&json!({ "error": error }), true),
        Ok(answer) => answer,
    };
    // A file is read as often as it is asked for. Nothing of it stays here, where nobody could end it.
    let fits = |value: &Value| result(value, false).len() <= INLINE_LIMIT;
    if zack_proto::shared::cut(answer.op, &mut answer.value, fits) {
        return result(&answer.value, false);
    }
    let (content, pictured) = tool_content(&answer.value);
    let inline = json!({ "content": content, "isError": false }).to_string();
    // A picture goes to the agent and is stored nowhere, however large.
    if pictured || inline.len() <= INLINE_LIMIT {
        return inline;
    }
    match store(app, peer, &answer).await {
        Ok(id) => {
            let rows = rows(&answer.value);
            let mut shown: Vec<Value> = rows.iter().take(20).map(|row| preview(row, 2)).collect();
            loop {
                let compact = result(
                    &json!({
                        "file": format!("{RESULTS}{id}"), "count": rows.len(),
                        "fields": columns(&rows), "preview_rows": shown,
                    }),
                    false,
                );
                if compact.len() <= INLINE_LIMIT || shown.pop().is_none() {
                    return compact;
                }
            }
        }
        Err(error) => result(&json!({ "error": error }), true),
    }
}
/// What a reader would call the rows of a result.
fn rows(value: &Value) -> Vec<&Value> {
    let data = &value["data"];
    match data["items"].as_array() {
        Some(items) => items.iter().collect(),
        None => vec![data],
    }
}
fn columns(rows: &[&Value]) -> Vec<String> {
    let names: BTreeSet<&String> = rows
        .iter()
        .filter_map(|row| row.as_object())
        .flat_map(|row| row.keys())
        .collect();
    names.into_iter().take(40).cloned().collect()
}
/// A shortened copy. Omissions are always marked.
fn preview(value: &Value, depth: usize) -> Value {
    match value {
        Value::String(s) if s.chars().count() > 160 => {
            Value::String(s.chars().take(160).chain(['…']).collect())
        }
        Value::Array(items) if depth == 0 && !items.is_empty() => {
            Value::String(format!("[{} items]", items.len()))
        }
        Value::Object(map) if depth == 0 && !map.is_empty() => {
            Value::String(format!("{{{} fields}}", map.len()))
        }
        Value::Array(items) => {
            let mut out: Vec<Value> = items
                .iter()
                .take(3)
                .map(|v| preview(v, depth - 1))
                .collect();
            if items.len() > 3 {
                out.push(Value::String(format!("… {} more", items.len() - 3)));
            }
            Value::Array(out)
        }
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| (key.clone(), preview(value, depth - 1)))
            .collect(),
        other => other.clone(),
    }
}

async fn resource(app: &App, peer: &Peer, params: &str) -> Result<String, RpcError> {
    #[derive(Deserialize)]
    struct Params {
        uri: String,
    }
    let uri = serde_json::from_str::<Params>(params)
        .map_err(|_| RpcError::new(-32602, "resources/read needs uri."))?
        .uri;
    // One answer for unknown, expired, foreign and withdrawn results.
    let missing = || {
        let mut data = json!(problem(
            ErrorCode::NotFound,
            Some("This result expired or is not yours.".into())
        ));
        data["next_step"] = "Repeat the read that produced it.".into();
        data["status"] = 404.into();
        RpcError {
            code: -32002,
            message: "Resource not found".into(),
            data: Some(data),
        }
    };
    let (id, query) = uri
        .strip_prefix(RESULTS)
        .map(|rest| rest.split_once('?').unwrap_or((rest, "")))
        .ok_or_else(missing)?;
    let id: Id = id.parse().map_err(|_| missing())?;
    let (mut start, mut limit) = (0usize, CHUNK);
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let number = pair
            .split_once('=')
            .and_then(|(k, v)| Some((k, v.parse().ok()?)));
        match number {
            Some(("cursor", n)) => start = n,
            Some(("limit", n)) if (4..=CHUNK_LIMIT).contains(&n) => limit = n,
            _ => {
                return Err(RpcError::new(
                    -32602,
                    "Use cursor and limit from the last page.",
                ));
            }
        }
    }
    let stored = app
        .mcp
        .results
        .get(id, peer.caller.owner(), peer.session)
        .ok_or_else(missing)?;
    let shut = api::hidden(app, &peer.caller).await;
    let shut = shut.map(|off| stored.parts.iter().find(|part| off.contains(part)));
    if let Ok(Some(part)) = shut {
        // It stays, because the part may come back.
        let text = part.switched_off();
        return Err(RpcError {
            code: -32002,
            message: text.clone(),
            data: Some(json!(problem(ErrorCode::Forbidden, Some(text)))),
        });
    }
    match shut.and(readable(app, &peer.caller, &stored).await) {
        Ok(true) => {}
        Ok(false) => {
            app.mcp.results.forget(id);
            return Err(missing());
        }
        Err(code) => {
            return Err(RpcError {
                code: -32603,
                message: "The result could not be checked.".into(),
                data: Some(json!(problem(code, None))),
            });
        }
    }
    let full = &stored.text;
    if !full.is_char_boundary(start) {
        return Err(RpcError::new(-32602, "This cursor is outside the result."));
    }
    let end = (start.saturating_add(limit)).min(full.len());
    let end = (start..=end)
        .rev()
        .find(|i| full.is_char_boundary(*i))
        .unwrap_or(start);
    let mut content = json!({
        "uri": uri, "mimeType": "application/json", "text": full[start..end],
        "_meta": { "total_bytes": full.len() },
    });
    if end < full.len() {
        content["_meta"]["next"] = format!("{RESULTS}{id}?cursor={end}&limit={limit}").into();
    }
    Ok(json!({ "contents": [content] }).to_string())
}

// Tools

fn invalid(message: impl Into<String>) -> ApiError {
    problem(ErrorCode::InvalidInput, Some(message.into()))
}
/// The typed input, or an error that names the way out.
fn typed(
    name: &str,
    input: &str,
    tool: &str,
    web: WebAccess,
) -> Result<(&'static Operation, Input), ApiError> {
    let op = offered(web)
        .find(|op| op.name == name)
        .ok_or_else(|| api::unknown_op(name))?;
    let Some(own) = op.tool() else {
        let mut error = problem(
            ErrorCode::Forbidden,
            Some(format!("{name} is not available over MCP.")),
        );
        error.next_step = "Use the connected zack CLI on this device for private values.".into();
        return Err(error);
    };
    if tool != own {
        let mut error = invalid(format!("{name} does not belong to {tool}."));
        error.next_step = format!("Call {own} with op {name}.");
        return Err(error);
    }
    let mut input = op
        .parse(input.as_bytes(), false)
        .map_err(|code| match code {
            ErrorCode::InvalidInput => api::explain(op, input.as_bytes(), true),
            ErrorCode::Forbidden => {
                let mut error = problem(
                    code,
                    Some("A credential cannot be delivered over MCP.".into()),
                );
                error.next_step =
                    "Deliver text here, or the credential with the connected zack CLI.".into();
                error
            }
            code => problem(code, None),
        })?;
    // A model reads this one, not a program.
    if let Input::Prime(prime) = &mut input {
        prime.rules.get_or_insert(true);
        prime.lines.get_or_insert(true);
    }
    Ok((op, input))
}
fn entry(reply: Reply) -> Result<Value, ErrorCode> {
    // Private outputs cannot reach this point. If one did, it stays here.
    let Output::Public(data) = reply.data else {
        return Err(ErrorCode::Forbidden);
    };
    let mut out = json!({ "data": data, "seq": reply.seq });
    if let Some(event) = reply.event {
        out["event_id"] = json!(event);
    }
    Ok(out)
}

async fn run(
    app: &Arc<App>,
    caller: &Caller,
    client: Option<&'static str>,
    tool: &str,
    arguments: &str,
) -> Result<Answer, ApiError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Arguments<'a> {
        op: String,
        #[serde(borrow)]
        input: Option<&'a RawValue>,
        idempotency_key: Option<String>,
    }
    let args: Arguments = serde_json::from_str(arguments)
        .map_err(|_| invalid("Send op, input and for writes idempotency_key."))?;
    let raw = args.input.map_or("{}", RawValue::get);
    if (tool, args.op.as_str()) == ("zack_write", KEY_CALL) {
        let key = args.idempotency_key.as_deref();
        check_key(key)?;
        let data = calls::whole(app, caller, raw, key.unwrap_or_default()).await?;
        return Ok(Answer {
            value: json!({ "data": data }),
            op: KEY_CALL,
            basis: Basis::Key(key.unwrap_or_default().into()),
        });
    }
    if (tool, args.op.as_str()) == ("zack_read", HELP_LOOK) {
        let input =
            serde_json::from_str(raw).map_err(|_| invalid("help.look takes visit, or nothing."))?;
        let data = help::seen(app, caller, input).await.map_err(|p| p.0)?;
        return Ok(Answer {
            value: json!({ "data": data }),
            op: HELP_LOOK,
            basis: Basis::Unknown,
        });
    }
    if let Some(op) = web_operation(&args.op).filter(|op| op.tool() == Some(tool)) {
        let key = args.idempotency_key.as_deref();
        let data = web::answer(app, caller, op, raw.as_bytes(), key).await?;
        return Ok(Answer {
            value: json!({ "data": data }),
            op: op.name,
            basis: Basis::of(op.name),
        });
    }
    if [SCREEN_LIST, SCREEN_USE].contains(&&*args.op) {
        return Err(invalid(
            "Screens belong to the computers of a person. Only an agent on one of them reaches them, through Zack there: zack connect.",
        ));
    }
    let named = api::with_me(app, caller, &args.op, raw.as_bytes()).await?;
    let raw = match &named {
        Some(named) => std::str::from_utf8(named).map_err(|_| ErrorCode::InvalidInput)?,
        None => raw,
    };
    let (op, mut input) = typed(&args.op, raw, tool, web::Web::access(app.web.as_ref()))?;
    crate::feedback::over_mcp(&mut input, client);
    if op.kind != Kind::Read {
        check_key(args.idempotency_key.as_deref())?;
    }
    if let Input::ToolCall(input) = input {
        let key = args.idempotency_key.unwrap_or_default();
        let name = input.name.clone();
        let answer = hub::call(app, caller, *input, &key).await?;
        return Ok(Answer {
            value: json!({ "data": answer }),
            op: op.name,
            basis: Basis::Tool(name),
        });
    }
    let looked = match &input {
        Input::FileFind(input) => json!(folders::find(app, caller, *input.clone()).await?),
        Input::FileRead(input) => json!(folders::read(app, caller, *input.clone()).await?),
        _ => Value::Null,
    };
    if !looked.is_null() {
        return Ok(Answer {
            value: json!({ "data": looked }),
            op: op.name,
            basis: Basis::of(op.name),
        });
    }
    let basis = match &input {
        // Asked before the answer: what is taken away in between is missing afterwards.
        Input::TalkRead(input) => {
            let (mut tx, viewer) = viewer(app, caller).await?;
            let open = zack_core::runner::readable_talks(&mut tx, &viewer, input.issue).await?;
            Basis::Talks(input.issue, open)
        }
        Input::ToolFind(input) => match &input.name {
            Some(name) => Basis::Tool(name.clone()),
            None => Basis::Unknown,
        },
        _ => Basis::of(op.name),
    };
    let deadline = Deadline::now() + DEADLINE;
    let id = api::object_id(raw.as_bytes());
    let wanted = rights::outline(&input);
    let needs = auth::needs(&input);
    match api::run(
        app,
        caller,
        op,
        input,
        args.idempotency_key,
        deadline,
        api::Source::Mcp,
    )
    .await
    {
        Ok(reply) => Ok(Answer {
            value: entry(reply)?,
            op: op.name,
            basis,
        }),
        Err(code) => Err(api::failure(app, caller, (op, needs), code, id, wanted.as_ref()).await),
    }
}
pub(crate) fn check_key(key: Option<&str>) -> Result<(), ApiError> {
    let valid = key.is_some_and(|k| {
        (16..=128).contains(&k.len()) && k.bytes().all(|b| (32..=126).contains(&b))
    });
    valid
        .then_some(())
        .ok_or_else(|| invalid("Writes need an idempotency key of 16 to 128 ASCII characters."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_bytes_survive_framing() {
        assert_eq!(
            framed(&json!(7), Ok(MCP_TOOLS_LIST_JSON.into())),
            format!(r#"{{"jsonrpc":"2.0","id":7,"result":{MCP_TOOLS_LIST_JSON}}}"#)
        );
    }
    #[test]
    fn an_answer_is_stored_only_if_its_right_can_be_asked_again() {
        // These say themselves what they rest on, or are never stored.
        let own = [
            "talk.read",
            "tool.find",
            "tool.call",
            "file.find",
            "file.read",
            KEY_CALL,
            HELP_LOOK,
            SCREEN_LIST,
            SCREEN_USE,
        ];
        for op in zack_proto::offered(WebAccess::Browses) {
            let own = own.contains(&op.name);
            assert_eq!(Basis::of(op.name) == Basis::Unknown, own, "{}", op.name);
        }
        assert_eq!(Basis::of("something.new"), Basis::Unknown);
    }
    #[test]
    fn every_record_in_a_result_is_named() {
        let id = |n: u128| Id::from_u128(n);
        let named = |kind: &str, n| format!("{kind}:{}", id(n));
        let list = |op: &'static str, data: Value| {
            let named = Named::from(&Answer {
                value: json!({ "data": data }),
                op,
                basis: Basis::of(op),
            });
            [named.rows, named.others]
                .map(|set| set.iter().map(ToString::to_string).collect::<Vec<_>>())
        };
        let [rows, others] = list(
            "issue.get",
            json!({ "id": id(1), "creator": id(9), "children": [id(2)], "body": "Z-7",
                "comments": { "items": [{ "id": id(3), "issue": id(1), "author": id(9) }] } }),
        );
        assert_eq!(rows, [named("comment", 3), named("issue", 1)]);
        for other in ["Z-7".into(), named("issue", 2)] {
            assert!(others.contains(&other), "{other}");
        }
        assert!(!format!("{rows:?}{others:?}").contains(&id(9).to_string()));
        let [rows, _] = list(
            "search",
            json!({ "items": [{ "source": { "ref": format!("page:{}", id(4)), "rev": "1" } }] }),
        );
        assert_eq!(rows, [named("page", 4)]);
        let [rows, _] = list(
            "note.list",
            json!({"items":[{"id":id(1),
            "about":{"contacts":[id(2)],"companies":[id(3)],"deals":[id(4)]}}]}),
        );
        for (kind, n) in [
            ("contact_note", 1),
            ("contact", 2),
            ("company", 3),
            ("deal", 4),
        ] {
            assert!(rows.contains(&named(kind, n)), "{rows:?}");
        }
        let [rows, _] = list(
            "crm.setup",
            json!({"pipelines":[{"id":id(1)}],"fields":[{"id":id(2)}],
            "settings":{"id":id(4)}}),
        );
        for (kind, n) in [("crm_pipeline", 1), ("crm_field", 2), ("crm_settings", 4)] {
            assert!(rows.contains(&named(kind, n)), "{rows:?}");
        }
        // A staged page has no page yet, only its proposal.
        let [rows, _] = list(
            "page.save",
            json!({ "id": id(6), "kind": "proposal", "recipient": id(9),
                "subject": format!("page:{}", id(8)) }),
        );
        assert_eq!(rows, [named("proposal", 6)]);
    }
    #[test]
    fn previews_mark_every_omission() {
        let long = "é".repeat(500);
        let shown = preview(
            &json!({"text": long, "list": [1,2,3,4,5], "deep": {"a": {"b": 1}}}),
            2,
        );
        assert_eq!(shown["text"].as_str().unwrap().chars().count(), 161);
        assert_eq!(shown["list"], json!([1, 2, 3, "… 2 more"]));
        assert_eq!(shown["deep"]["a"], "{1 fields}");
    }
}
