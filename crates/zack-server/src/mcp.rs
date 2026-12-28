//! Streamable HTTP MCP. `/mcp` groups operations, `/mcp/code` batches them.
//! The catalogs are the frozen bytes from `zack_proto::fixtures`.
use crate::{
    App, AppRef, Problem,
    api::{self, DEADLINE, Reply},
    auth::{self, Caller, allowed_origin},
    is_json, json,
    keys::sha256,
    not_json,
    private::Store,
    problem, read,
    stream::{Feed, sse},
    text,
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
    collections::{BTreeSet, HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{sync::Notify, task::JoinSet};
use zack_core::{
    Deadline, Output, Tx,
    access::{self, Standing, Viewer, wrong_field},
    rights::{self, Outline},
};
use zack_proto::{
    ApiError, ErrorCode, Id, Input, Kind, MCP_CODE_TOOLS_LIST_JSON, MCP_GROUPED_TOOLS_LIST_JSON,
    Mode as IssueMode, Operation, Ref, operation,
};

/// Whole tool results above this many UTF-8 bytes are offloaded.
pub const INLINE_LIMIT: usize = 8_000;
const OFFLOAD_LIMIT: usize = 16 * 1024 * 1024;
const OFFLOAD_TTL: Duration = Duration::from_secs(15 * 60);
const CHUNK: usize = 64 * 1024;
const CHUNK_LIMIT: usize = 256 * 1024;
const WALL: Duration = Duration::from_secs(10);
const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const SESSIONS_EACH: usize = 64;
const PROTOCOLS: [&str; 2] = ["2025-03-26", "2024-11-05"];
const RESULTS: &str = "zack://results/";

pub fn routes() -> Router<Arc<App>> {
    let surface = |mode: Surface| {
        routing::post(move |state: AppRef, request: Request| post(state, mode, request))
            .get(move |state: AppRef, request: Request| listen(state, mode, request))
            .delete(move |state: AppRef, request: Request| end(state, mode, request))
    };
    Router::new()
        .route("/mcp", surface(Surface::Grouped))
        .route("/mcp/code", surface(Surface::Code))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Surface {
    Grouped,
    Code,
}
#[derive(Clone, PartialEq, Eq)]
struct Binding {
    workspace: Id,
    actor: Id,
    connection: Id,
    origin: Option<String>,
    surface: Surface,
}
struct Session {
    binding: Binding,
    /// The protocol version that `initialize` settled on.
    version: &'static str,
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
    fn open(&self, binding: Binding, version: &'static str) -> Id {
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
    fn close(&self, id: Id) {
        crate::lock(&self.sessions).remove(&id);
        self.results.forget_session(id);
    }
    pub fn forget_connection(&self, connection: Id) {
        crate::lock(&self.sessions).retain(|_, s| s.binding.connection != connection);
        self.results.forget_connection(connection);
    }
}

/// Everything known about one authenticated HTTP request.
struct Peer {
    caller: Caller,
    surface: Surface,
    session: Option<Id>,
    binding: Binding,
}
async fn peer(app: &App, surface: Surface, parts: &Parts, body: &[u8]) -> Result<Peer, Problem> {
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
        surface,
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
        surface,
        session: session.map(|(id, _)| id),
        binding,
    })
}

async fn end(State(app): AppRef, surface: Surface, request: Request) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let peer = peer(&app, surface, &parts, &body).await?;
    let id = peer
        .session
        .ok_or_else(|| Problem::new(ErrorCode::InvalidInput, "Send the Mcp-Session-Id to end."))?;
    app.mcp.close(id);
    Ok(empty(204))
}
/// The optional server stream. This server sends no requests of its own, so it
/// carries keepalives and closes when access ends.
async fn listen(
    State(app): AppRef,
    surface: Surface,
    request: Request,
) -> Result<Response, Problem> {
    let (parts, body) = read(request).await?;
    let peer = peer(&app, surface, &parts, &body).await?;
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

async fn post(State(app): AppRef, surface: Surface, request: Request) -> Result<Response, Problem> {
    if !is_json(request.headers()) {
        return Ok(not_json());
    }
    let (parts, body) = read(request).await?;
    let peer = peer(&app, surface, &parts, &body).await?;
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
        "initialize" => initialize(app, peer, params, opened),
        "ping" => Ok("{}".into()),
        "tools/list" => Ok(match peer.surface {
            Surface::Grouped => MCP_GROUPED_TOOLS_LIST_JSON,
            Surface::Code => MCP_CODE_TOOLS_LIST_JSON,
        }
        .into()),
        "tools/call" => call(app, peer, id, params).await,
        "resources/list" => Ok(r#"{"resources":[]}"#.into()),
        "resources/templates/list" => Ok(r#"{"resourceTemplates":[{"uriTemplate":"zack://results/{id}{?cursor,limit}","name":"result","description":"A large tool result, private to its caller for 15 minutes.","mimeType":"application/json"}]}"#.into()),
        "resources/read" => resource(app, peer, params).await,
        _ => Err(RpcError::new(-32601, "This method is not supported.")),
    };
    Some(framed(id, outcome))
}

fn initialize(
    app: &App,
    peer: &Peer,
    params: &str,
    opened: &mut Option<Id>,
) -> Result<String, RpcError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Params {
        protocol_version: String,
    }
    let asked: Params = serde_json::from_str(params)
        .map_err(|_| RpcError::new(-32602, "initialize needs protocolVersion."))?;
    let version = PROTOCOLS
        .into_iter()
        .find(|v| *v == asked.protocol_version)
        .unwrap_or(PROTOCOLS[0]);
    *opened = Some(app.mcp.open(peer.binding.clone(), version));
    Ok(json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false }, "resources": { "subscribe": false, "listChanged": false } },
        "serverInfo": { "name": "zack", "version": crate::VERSION },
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
        match (peer.surface, params.name.as_str()) {
            (Surface::Code, "execute") => Some(execute(app, &peer.caller, arguments).await),
            (Surface::Code, "apply") => Some(apply(app, &peer.caller, arguments).await),
            (Surface::Grouped, tool)
                if zack_proto::OPERATIONS.iter().any(|o| o.group == Some(tool)) =>
            {
                Some(grouped(app, &peer.caller, tool, arguments).await)
            }
            _ => None,
        }
    };
    let outcome = tokio::select! {
        outcome = work => outcome,
        // Dropping the work rolls an open transaction back.
        _ = guard.stop.notified() => return Err(RpcError::new(-32800, "Request cancelled.")),
    };
    let outcome = outcome.ok_or_else(|| RpcError::new(-32602, "This server has no such tool."))?;
    Ok(wrap(app, peer, outcome).await)
}

/// A tool result with the operation behind each of its parts.
struct Answer {
    value: Value,
    ops: Vec<&'static str>,
}

// Offloads

/// References to the records in a result. The result quotes the content of its
/// `rows`, while the others are only mentioned.
#[derive(Default)]
struct Named {
    rows: BTreeSet<Ref>,
    others: BTreeSet<Ref>,
}
impl Named {
    fn from(answer: &Answer) -> Self {
        let mut named = Self::default();
        let parts: Vec<&Value> = match answer.value["results"].as_array() {
            Some(results) => results.iter().map(|r| &r["data"]).collect(),
            None => vec![answer.value.get("pending").unwrap_or(&answer.value["data"])],
        };
        for (part, op) in parts.into_iter().zip(&answer.ops) {
            let row = match *op {
                "issue.list" | "issue.get" | "issue.create" | "issue.update"
                | "issue.transition" => Some("issue"),
                "issue.comment" => Some("comment"),
                "contact.list" | "contact.save" => Some("contact"),
                "note.save" => Some("contact_note"),
                "proposal.list" | "proposal.resolve" => Some("proposal"),
                "page.get" | "page.save" => Some("page"),
                "fact.list" | "fact.record" => Some("fact"),
                "key.list" | "key.collection" => Some("key_collection"),
                name if name.starts_with("request.") => Some("request"),
                _ => None,
            };
            named.walk(part, "", row);
        }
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
                        ("contact", _) => self.rows.insert(access::object("contact", id)),
                        // Relations carry bare issue IDs, and so does the next step of a contact.
                        ("issue" | "next" | "children" | "parent" | "from" | "to", _) => {
                            self.others.insert(access::object("issue", id))
                        }
                        _ => false,
                    };
                } else if let Ok(found) = text.parse() {
                    self.others.insert(found);
                } else if let Some(page) = text
                    .strip_prefix("references/")
                    .and_then(|file| file.strip_suffix(".md")?.parse().ok())
                {
                    // A skill bundle names its files after the pages in them.
                    self.rows.insert(access::object("page", page));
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
                        "items" | "id" | "current" | "outcome" => row,
                        // `issue.create` and `page.save` answer with either kind.
                        "value" if proposal => Some("proposal"),
                        "value" | "proposal" | "contact" => row,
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
        let references = self.rows.union(&self.others).cloned().collect();
        let resolved = access::resolve_many(tx, viewer, &references).await?;
        if self.rows.iter().any(|r| {
            matches!(r, Ref::Object {kind,..} if matches!(&**kind, "issue" | "page" | "contact"))
                && !resolved.contains_key(r)
        }) {
            return Ok(None);
        }
        // A history names what was taken away. That can still become private.
        let gone: Vec<(String, Id)> = references
            .iter()
            .filter(|r| !resolved.contains_key(r))
            .filter_map(|r| match r {
                Ref::Object { kind, id } => Some((kind.clone(), *id)),
                _ => None,
            })
            .collect();
        let standings = access::standings(tx, viewer, &gone).await?;
        let gone = gone.into_iter().zip(standings);
        let found: HashSet<Source> = gone
            .filter(|(_, standing)| *standing == Standing::Archived)
            .map(|((kind, id), standing)| (kind, id, standing))
            .chain(
                resolved
                    .into_values()
                    .map(|(kind, id)| (kind, id, Standing::Open)),
            )
            .collect();
        Ok(Some(found.into_iter().collect()))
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
    let (mut tx, viewer) = viewer(app, &peer.caller).await?;
    let sources = Named::from(answer).sources(&mut tx, &viewer).await?;
    drop(tx);
    let sources = sources.ok_or_else(|| {
        let mut error = problem(
            ErrorCode::NotFound,
            Some("Something in this result was removed while it was read.".into()),
        );
        error.next_step = "Repeat the read.".into();
        error
    })?;
    let text = answer.value.to_string();
    let bytes = text.len();
    app.mcp
        .results
        .put(
            peer.caller.owner(),
            peer.session,
            Offload { text, sources },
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
        json!({ "content": [{ "type": "text", "text": value.to_string() }], "isError": error })
            .to_string()
    };
    let answer = match outcome {
        Err(error) => return result(&json!({ "error": error }), true),
        Ok(answer) => answer,
    };
    let inline = result(&answer.value, false);
    if inline.len() <= INLINE_LIMIT {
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
/// What a reader would call the rows: one list, or one entry per batch item.
fn rows(value: &Value) -> Vec<&Value> {
    if let Some(results) = value["results"].as_array().filter(|r| r.len() != 1) {
        return results.iter().collect();
    }
    let data = value.pointer("/results/0/data").unwrap_or(&value["data"]);
    ["items", "files"]
        .iter()
        .find_map(|key| data[*key].as_array())
        .map_or_else(|| vec![data], |items| items.iter().collect())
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
    match readable(app, &peer.caller, &stored).await {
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item<'a> {
    op: String,
    #[serde(borrow)]
    input: &'a RawValue,
}
fn invalid(message: impl Into<String>) -> ApiError {
    problem(ErrorCode::InvalidInput, Some(message.into()))
}
/// The typed input, or an error that names the way out.
fn typed(
    name: &str,
    input: &str,
    tool: Option<&str>,
) -> Result<(&'static Operation, Input), ApiError> {
    let op = operation(name).ok_or_else(|| api::unknown_op(name))?;
    let Some(group) = op.group else {
        let mut error = problem(
            ErrorCode::Forbidden,
            Some(format!("{name} is not available over MCP.")),
        );
        error.next_step = "Use the connected zack CLI on this device for private values.".into();
        return Err(error);
    };
    if let Some(tool) = tool.filter(|t| *t != group) {
        let mut error = invalid(format!("{name} does not belong to {tool}."));
        error.next_step = format!("Call {group} with op {name}.");
        return Err(error);
    }
    let mut input = op
        .parse(input.as_bytes(), false)
        .map_err(|code| match code {
            ErrorCode::InvalidInput => api::explain(op, input.as_bytes()),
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

async fn grouped(
    app: &App,
    caller: &Caller,
    tool: &str,
    arguments: &str,
) -> Result<Answer, ApiError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Arguments<'a> {
        op: String,
        #[serde(borrow)]
        input: &'a RawValue,
        idempotency_key: Option<String>,
    }
    let args: Arguments = serde_json::from_str(arguments)
        .map_err(|_| invalid("Send op, input and for writes idempotency_key."))?;
    let raw = args.input.get();
    let (op, input) = typed(&args.op, raw, Some(tool))?;
    if op.kind != Kind::Read {
        check_key(args.idempotency_key.as_deref())?;
    }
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
            ops: vec![op.name],
        }),
        Err(code) => Err(api::failure(app, caller, (op, needs), code, id, wanted.as_ref()).await),
    }
}
fn check_key(key: Option<&str>) -> Result<(), ApiError> {
    let valid = key.is_some_and(|k| {
        (16..=128).contains(&k.len()) && k.bytes().all(|b| (32..=126).contains(&b))
    });
    valid
        .then_some(())
        .ok_or_else(|| invalid("Writes need an idempotency_key of 16 to 128 ASCII characters."))
}

async fn execute(app: &Arc<App>, caller: &Caller, arguments: &str) -> Result<Answer, ApiError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Arguments<'a> {
        #[serde(borrow)]
        reads: Vec<Item<'a>>,
    }
    let deadline = Deadline::now() + WALL;
    let args: Arguments = serde_json::from_str(arguments)
        .map_err(|_| invalid("Send reads as a list of op and input."))?;
    if !(1..=20).contains(&args.reads.len()) {
        return Err(invalid("Send 1 to 20 reads."));
    }
    let mut parsed = Vec::with_capacity(args.reads.len());
    for (n, item) in args.reads.iter().enumerate() {
        let at = |mut error: ApiError| {
            error.message = format!("reads[{n}]: {}", error.message);
            error
        };
        let (op, mut input) = typed(&item.op, item.input.get(), None).map_err(at)?;
        if op.kind != Kind::Read {
            let mut error = at(invalid(format!("{} changes data.", op.name)));
            error.next_step = "Send changes through apply.".into();
            return Err(error);
        }
        // Leaves a second of the wall deadline to serialize an empty wait.
        if let Input::RequestWait(wait) = &mut input {
            wait.seconds = Some(wait.seconds.unwrap_or(8).min(8));
        }
        parsed.push((op, input));
    }
    let total = parsed.len();
    let ops = parsed.iter().map(|(op, _)| op.name).collect();
    // Dropping the set aborts every read that is still running.
    let mut running = JoinSet::new();
    let gate = Arc::new(tokio::sync::Semaphore::new(4));
    for (n, (op, input)) in parsed.into_iter().enumerate() {
        let (app, caller) = (app.clone(), caller.clone());
        running.spawn(zack_core::READ_BATCH.scope(gate.clone(), async move {
            let reply = api::run(&app, &caller, op, input, None, deadline, api::Source::Mcp).await;
            (n, reply.and_then(entry))
        }));
    }
    let mut results: Vec<Value> = (0..total)
        .map(|_| json!({ "error": problem(ErrorCode::Unavailable, Some("This read hit the 10 s limit.".into())) }))
        .collect();
    let _ = tokio::time::timeout_at(deadline, async {
        while let Some(done) = running.join_next().await {
            if let Ok((n, outcome)) = done {
                results[n] = outcome.unwrap_or_else(|code| json!({ "error": problem(code, None) }));
            }
        }
    })
    .await;
    Ok(Answer {
        value: json!({ "results": results }),
        ops,
    })
}

/// A decision, a key request or a draft gets exactly one card, so it is sent alone.
fn alone(op: &Operation, input: &Input) -> bool {
    matches!(input, Input::IssueCreate(v) if v.mode == IssueMode::Draft)
        || matches!(
            op.name,
            "key.request"
                | "key.grant"
                | "key.extend"
                | "key.revoke"
                | "proposal.resolve"
                | "request.answer"
                | "request.ask"
                | "request.handoff"
                | "request.takeover"
                | "request.stop"
                | "event.undo"
        )
}

/// One transaction: either every write commits or none does.
async fn apply(app: &App, caller: &Caller, arguments: &str) -> Result<Answer, ApiError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Arguments<'a> {
        #[serde(borrow)]
        writes: Vec<Item<'a>>,
        idempotency_key: String,
    }
    let args: Arguments = serde_json::from_str(arguments)
        .map_err(|_| invalid("Send writes as a list of op and input, and idempotency_key."))?;
    let total = args.writes.len();
    if !(1..=20).contains(&total) {
        return Err(invalid("Send 1 to 20 writes."));
    }
    check_key(Some(&args.idempotency_key))?;
    let mut parsed = Vec::with_capacity(total);
    let mut touched = BTreeSet::new();
    for (n, item) in args.writes.iter().enumerate() {
        let at = |mut error: ApiError| {
            error.message = format!("writes[{n}]: {} Nothing was applied.", error.message);
            error
        };
        let (op, input) = typed(&item.op, item.input.get(), None).map_err(at)?;
        if op.kind == Kind::Read {
            let mut error = at(invalid(format!("{} only reads.", op.name)));
            error.next_step = "Send reads through execute.".into();
            return Err(error);
        }
        let id = api::object_id(item.input.get().as_bytes());
        let needs = auth::needs(&input);
        if !caller.permits(op) || !caller.meets(needs) {
            let code = ErrorCode::Forbidden;
            return Err(at(
                api::failure(app, caller, (op, needs), code, id, None).await
            ));
        }
        if total > 1 && alone(op, &input) {
            let mut error = at(invalid(format!("{} needs its own call.", op.name)));
            error.next_step = "Send this item alone with its own idempotency_key.".into();
            return Err(error);
        }
        if id.is_some_and(|id| !touched.insert(id)) {
            return Err(at(invalid("Two items change the same object.")));
        }
        let about = (id, rights::outline(&input));
        parsed.push(((op, needs), input, about));
    }
    let ops: Vec<_> = parsed.iter().map(|(op, ..)| *op).collect();
    // A single item keeps the outer key, so it is the same write on every transport.
    let key = |n| {
        if total == 1 {
            args.idempotency_key.clone()
        } else {
            item_key(&args.idempotency_key, n)
        }
    };
    let (mut items, mut about) = (vec![], vec![]);
    for (n, (_, input, what)) in parsed.into_iter().enumerate() {
        items.push((input, key(n)));
        about.push(what);
    }
    let mut principal = caller.principal;
    principal.private = false;
    let deadline = Deadline::now() + DEADLINE;
    let done = app
        .core
        .dispatch_batch(principal, &args.idempotency_key, items, deadline)
        .await;
    let outputs = match done {
        Ok(outputs) => outputs,
        Err((n, code)) => {
            return Err(rejected(app, caller, (n, total), ops[n], code, &about[n]).await);
        }
    };
    let names = ops.iter().map(|(op, _)| op.name).collect();
    let mut results = Vec::with_capacity(total);
    for (n, output) in outputs.into_iter().enumerate() {
        let reply = api::written(app, caller, output, &key(n)).await?;
        if total == 1 && reply.staged() {
            let Output::Public(card) = reply.data else {
                return Err(ErrorCode::Forbidden.into());
            };
            return Ok(Answer {
                value: json!({ "pending": card }),
                ops: names,
            });
        }
        results.push(entry(reply)?);
    }
    Ok(Answer {
        value: json!({ "results": results }),
        ops: names,
    })
}
/// The item that stopped a batch. Core rolled the whole transaction back.
async fn rejected(
    app: &App,
    caller: &Caller,
    (n, total): (usize, usize),
    (op, needs): (&Operation, auth::Needs),
    code: ErrorCode,
    (id, wanted): &(Option<Id>, Option<Outline>),
) -> ApiError {
    let mut error = api::failure(app, caller, (op, needs), code, *id, wanted.as_ref()).await;
    let mut saved = "Nothing was applied.";
    match code {
        // The answer to a commit can get lost, so only a retry tells.
        ErrorCode::Unavailable => {
            saved = "It is not known whether the batch was applied.";
            error.next_step = "Repeat the same call with the same idempotency_key.".into();
        }
        // No field is wrong, so what is left is a write that opens a review.
        ErrorCode::InvalidInput if total > 1 && wrong_field().is_none() => {
            error.message = "This item was refused. It may need a review of its own.".into();
            error.next_step = "Send this item alone with its own idempotency_key.".into();
        }
        _ => {}
    }
    error.message = format!("writes[{n}] ({}): {} {saved}", op.name, error.message);
    error
}
/// Stable per outer key and position, in a namespace callers do not use.
fn item_key(outer: &str, index: usize) -> String {
    let digest = sha256(format!("zack-apply-v1\0{index}\0{outer}").as_bytes());
    format!("apply:{}", hex::encode(digest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_bytes_survive_framing() {
        for (catalog, bytes) in [
            (MCP_GROUPED_TOOLS_LIST_JSON, 2904),
            (MCP_CODE_TOOLS_LIST_JSON, 830),
        ] {
            let frame = framed(&json!(7), Ok(catalog.into()));
            assert_eq!(catalog.len(), bytes);
            assert_eq!(
                frame,
                format!(r#"{{"jsonrpc":"2.0","id":7,"result":{catalog}}}"#)
            );
        }
    }
    #[test]
    fn every_record_in_a_result_is_named() {
        let id = |n: u128| Id::from_u128(n);
        let page = |ops: Vec<&'static str>, value: Value| {
            let named = Named::from(&Answer { value, ops });
            let list = |set: BTreeSet<Ref>| -> Vec<String> {
                set.iter().map(ToString::to_string).collect()
            };
            (list(named.rows), list(named.others))
        };
        let (rows, others) = page(
            vec!["issue.get", "search", "skill.export", "ops"],
            json!({ "results": [
                { "data": { "id": id(1), "creator": id(9), "children": [id(2)], "body": "Z-7",
                    "comments": { "items": [{ "id": id(3), "issue": id(1), "author": id(9) }] } } },
                { "data": { "items": [{ "source": { "ref": format!("page:{}", id(4)), "rev": "1" } }] } },
                { "data": { "files": [{ "path": format!("references/{}.md", id(5)) }] } },
                { "error": { "code": "not_found" } },
            ] }),
        );
        let named = |kind: &str, n| format!("{kind}:{}", id(n));
        assert_eq!(
            rows,
            [
                named("comment", 3),
                named("issue", 1),
                named("page", 4),
                named("page", 5)
            ]
        );
        for other in ["Z-7".into(), named("issue", 2)] {
            assert!(others.contains(&other), "{other}");
        }
        assert!(!format!("{rows:?}{others:?}").contains(&id(9).to_string()));
        // A staged page has no page yet, only its proposal.
        let card = json!({ "id": id(6), "kind": "proposal", "recipient": id(9),
            "subject": format!("page:{}", id(8)) });
        for (ops, value) in [
            (vec!["page.save"], json!({ "data": card })),
            (vec!["page.save"], json!({ "pending": card })),
        ] {
            assert_eq!(page(ops, value).0, [named("proposal", 6)]);
        }
    }
    #[test]
    fn batch_keys_are_stable_and_distinct() {
        let key = "staging-login-0001";
        assert_eq!(item_key(key, 1), item_key(key, 1));
        assert_ne!(item_key(key, 1), item_key(key, 2));
        assert!((16..=128).contains(&item_key(key, 19).len()));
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
