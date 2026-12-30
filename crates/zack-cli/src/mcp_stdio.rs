//! MCP over stdin and stdout, one JSON-RPC message per line.
use crate::{
    asks::{self, Read, Sending},
    bridge::Bridge,
    client::{Client, MAX_RESULT, Reply},
    dir::Dir,
    door::own,
    error::{Error, Result},
    jsonc,
    os::{self, Out},
    profile::Store,
    screen::agent::Screens,
    seat::{self, Host},
};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    task::{AbortHandle, JoinSet},
};
use zack_proto::{
    ErrorCode, HELP_LOOK, KEY_CALL, KeyCallOutput, MCP_TOOLS_LIST_JSON, OpChannel, Operation,
    OpsInput, SCREEN_LIST, SCREEN_USE, WebAccess, instructed, keep_rules, offered, ops_for_agents,
    parts::Part,
};

/// Newest first. 2025-03-26 is left out because it requires JSON-RPC batches.
pub const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2024-11-05"];
/// The release in `serverInfo`, the same as `VERSION` in zack-server.
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const OFFLOAD_ABOVE: usize = 8_000;
const KEEP: Duration = Duration::from_secs(15 * 60);
/// How often a quiet process looks for expired results.
const SWEEP: Duration = Duration::from_secs(60);
const MAX_LINE: u64 = 16 * 1024 * 1024;

/// How long the handshake waits for the house rules. A session that has none by then has none.
const RULES_WAIT: Duration = Duration::from_secs(3);

/// The client name of `zack connect` when it checks an installed entry.
pub const CHECK: &str = "zack-connect";

/// One call of a tool.
struct Turn<'a> {
    /// What the client says about it.
    meta: &'a Value,
    /// What the agent gets to know with the reply.
    reads: Mutex<Vec<Read>>,
}

pub struct Server {
    store: Store,
    profile: Option<String>,
    client: Mutex<Option<Arc<Client>>>,
    /// The client that started this process, if Zack can wake its sessions.
    host: OnceLock<Host>,
    bridge: Mutex<Option<Arc<Bridge>>>,
    /// Whether the server has the web, once it said so.
    web: OnceLock<WebAccess>,
    /// The house rules as the handshake told them, also when it told none. A change is for the next
    /// session.
    rules: OnceLock<String>,
    /// What the client calls itself, for a person who reads it on a card.
    name: OnceLock<String>,
    screens: OnceLock<Screens>,
}

impl Server {
    pub fn new(store: Store, profile: Option<String>) -> Self {
        Self {
            store,
            profile,
            client: Mutex::new(None),
            host: OnceLock::new(),
            bridge: Mutex::new(None),
            web: OnceLock::new(),
            rules: Default::default(),
            name: OnceLock::new(),
            screens: OnceLock::new(),
        }
    }
    /// The house rules the server has now. One that knows none has none.
    async fn ask_rules(&self) -> Result<String> {
        let input = json!({"rules": true});
        match self.client()?.call_op("prime", &input, None).await {
            Ok(reply) => Ok(reply.data()["rules"]
                .as_str()
                .unwrap_or_default()
                .to_owned()),
            Err(e) if e.api_code() == Some(ErrorCode::InvalidInput) => Ok(String::new()),
            Err(e) => Err(e),
        }
    }
    /// Opened on first use, so the handshake works before anyone has signed in.
    fn client(&self) -> Result<Arc<Client>> {
        let mut slot = self.client.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(client) = &*slot {
            return Ok(client.clone());
        }
        let id = self.store.select(self.profile.as_deref())?;
        let client = Arc::new(Client::open(self.store.clone(), &id)?);
        *slot = Some(client.clone());
        Ok(client)
    }

    /// Which operations for the web are listed. None are while nobody knows.
    async fn web(&self) -> WebAccess {
        if let Some(web) = self.web.get() {
            return *web;
        }
        let Ok(client) = self.client() else {
            return WebAccess::None;
        };
        let said = client.web().await;
        said.map_or(WebAccess::None, |web| *self.web.get_or_init(|| web))
    }

    /// The line to the listener. Starts as soon as somebody is signed in.
    fn bridge(&self) -> Option<Arc<Bridge>> {
        let host = *self.host.get()?;
        let mut slot = self.bridge.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            let bridge = Bridge::new(host, self.client().ok()?);
            // Without it everything works except being woken.
            let bridge = bridge.map_err(|e| eprintln!("Zack cannot wake this session: {e}"));
            let bridge = bridge.ok()?;
            tokio::spawn(bridge.clone().run());
            *slot = Some(bridge);
        }
        slot.clone()
    }

    /// The parts of Zack that this company does not use. Nobody waits long for it.
    async fn hidden(&self) -> Vec<Part> {
        match self.client() {
            Ok(client) => client.hidden().await,
            Err(_) => vec![],
        }
    }

    /// Removes expired results of the profile this process opened, if any.
    fn sweep(&self) {
        let slot = self.client.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(client) = &*slot {
            purge_expired(client.store(), client.id());
        }
    }

    pub async fn serve(
        self: Arc<Self>,
        input: impl AsyncBufRead + Unpin,
        output: impl Out,
    ) -> std::io::Result<()> {
        let timer = async {
            loop {
                tokio::time::sleep(SWEEP).await;
                self.sweep();
            }
        };
        tokio::select! {
            result = self.clone().answer_all(input, output) => result,
            never = timer => never,
        }
    }
    async fn answer_all(
        self: Arc<Self>,
        mut input: impl AsyncBufRead + Unpin,
        output: impl Out,
    ) -> std::io::Result<()> {
        let output = Arc::new(tokio::sync::Mutex::new(output));
        let running: Arc<Mutex<HashMap<String, AbortHandle>>> = Default::default();
        let mut calls = JoinSet::new();
        // Replies that need no work go out in their order, and not from this loop: while nobody reads
        // them, the next line in can be the cancellation of what stands in the way.
        let (short, mut replies) = tokio::sync::mpsc::channel::<String>(1024);
        let mut writer = JoinSet::new();
        writer.spawn({
            let output = output.clone();
            async move {
                while let Some(line) = replies.recv().await {
                    write_line(&output, &line).await?;
                }
                std::io::Result::Ok(())
            }
        });
        loop {
            while calls.try_join_next().is_some() {}
            let mut line = vec![];
            let read = (&mut input)
                .take(MAX_LINE)
                .read_until(b'\n', &mut line)
                .await?;
            if read == 0 {
                break;
            }
            if line.trim_ascii().is_empty() {
                continue;
            }
            let message = match decode(&line) {
                Ok(message) => message,
                Err(reply) => {
                    if short.send(reply).await.is_err() {
                        break;
                    }
                    if line.last() != Some(&b'\n') {
                        break;
                    }
                    continue;
                }
            };
            let method = message["method"].as_str().unwrap_or_default().to_owned();
            let Some(id) = message.get("id").cloned() else {
                if method == "notifications/cancelled" {
                    let id = message["params"]["requestId"].to_string();
                    let handle = running
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&id);
                    if let Some(handle) = handle {
                        handle.abort();
                    }
                }
                continue;
            };
            if method != "tools/call" {
                if method == "initialize" {
                    let name = message["params"]["clientInfo"]["name"].as_str();
                    let host = name.and_then(Host::of_client);
                    if let Some(name) = host.map(Host::name).or(name) {
                        let _ = self.name.set(name.into());
                    }
                    if let Some(host) = host {
                        let _ = self.host.set(host);
                        self.bridge();
                    }
                    if name != Some(CHECK) && self.rules.get().is_none() {
                        // Not cut off halfway: a renewed sign-in would be lost with it.
                        let server = self.clone();
                        let asked = tokio::spawn(async move { server.ask_rules().await });
                        let told = tokio::time::timeout(RULES_WAIT, asked).await;
                        let told = told.ok().and_then(|done| done.ok()?.ok());
                        _ = self.rules.set(told.unwrap_or_default());
                    }
                }
                let reply = self.answer(&id, &method, &message["params"]);
                if method == "initialize" {
                    // Nothing goes out before the handshake, whoever sends all lines at once.
                    write_line(&output, &reply).await?;
                } else if short.send(reply).await.is_err() {
                    break;
                }
                continue;
            }
            // Calls run side by side, so a long wait never blocks a ping or a cancellation.
            let (server, output, done) = (self.clone(), output.clone(), running.clone());
            let name = id.to_string();
            let mut entries = running.lock().unwrap_or_else(PoisonError::into_inner);
            let handle = calls.spawn({
                let name = name.clone();
                async move {
                    let (reply, reads) = match server.call(&message["params"]).await {
                        Ok((result, reads)) => (success(&id, &result.to_string()), reads),
                        Err(why) => (failure(&id, -32602, &why), vec![]),
                    };
                    let bridge = server.bridge().filter(|_| !reads.is_empty());
                    // Until its turn has come, its first byte can go out and its note is made, a call
                    // can be cancelled. From the first byte on a line goes out whole.
                    let mut output = output.lock().await;
                    os::room(&mut *output).await;
                    let sent = match &bridge {
                        Some(bridge) => bridge.sending(&message["params"], reads),
                        None => Ok(vec![]),
                    };
                    let (sent, reply) = match sent {
                        Ok(sent) => (sent, reply),
                        Err(e) => {
                            let error = tool_result(&json!({"error":e.to_api()}), true);
                            (vec![], success(&id, &error.to_string()))
                        }
                    };
                    let mine = done
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&name);
                    if mine.is_none() {
                        sent.into_iter().for_each(Sending::failed);
                        return;
                    }
                    let written = put_line(&mut *output, &reply).await;
                    drop(output);
                    // An agent has read only what reached its client.
                    match (written, bridge) {
                        (Ok(()), Some(bridge)) => bridge.read(sent).await,
                        _ => sent.into_iter().for_each(Sending::failed),
                    }
                }
            });
            entries.insert(name, handle);
        }
        drop(short);
        // The host closed stdin. Finish what is running, within the longest wait.
        let end = tokio::time::timeout(Duration::from_secs(15), async {
            while calls.join_next().await.is_some() {}
            writer.join_next().await
        });
        match end.await {
            // Nobody hears us any more.
            Ok(Some(Ok(result))) => result,
            _ => Ok(()),
        }
    }

    fn answer(&self, id: &Value, method: &str, params: &Value) -> String {
        match method {
            "initialize" => {
                let asked = params["protocolVersion"].as_str();
                let version = VERSIONS
                    .iter()
                    .find(|v| Some(**v) == asked)
                    .unwrap_or(&VERSIONS[0]);
                let woken = self.host.get().is_some_and(|host| seat::wakes(*host));
                let rules = self.rules.get().map_or("", String::as_str);
                let result = json!({"protocolVersion":version,"capabilities":{"tools":{}},
                    "serverInfo":{"name":"zack","version":SERVER_VERSION},
                    "instructions":instructed(woken, rules)});
                success(id, &result.to_string())
            }
            "ping" => success(id, "{}"),
            "tools/list" => success(id, MCP_TOOLS_LIST_JSON),
            _ => failure(id, -32601, &format!("Method not found: {method}")),
        }
    }

    /// `Err` is a protocol error. Failures of the operation are results the model can read.
    /// With it comes what the agent learns, once the result is written out.
    async fn call(&self, params: &Value) -> Result<(Value, Vec<Read>), String> {
        let name = params["name"].as_str().ok_or("params.name is required")?;
        let empty = json!({});
        let arguments = params.get("arguments").unwrap_or(&empty);
        if !matches!(name, "zack_read" | "zack_write") {
            return Err(match zack_proto::is_old_tool(name) {
                true => zack_proto::OLD_TOOL.into(),
                false => format!("Unknown tool: {name}"),
            });
        }
        let turn = &Turn {
            meta: &params["_meta"],
            reads: Mutex::default(),
        };
        if arguments["op"] == SCREEN_USE {
            // Its pictures go to the agent as they are, and never into a file.
            let result = self.screen(name, arguments).await;
            let failed = |e: Error| tool_result(&json!({"error":e.to_api()}), true);
            return Ok((result.unwrap_or_else(failed), vec![]));
        }
        let result = self.run(name, arguments, turn).await;
        self.sweep();
        let mut reads = turn.reads.lock().unwrap_or_else(PoisonError::into_inner);
        let reads = std::mem::take(&mut *reads);
        // Somebody waited for this one, so it is worth its place.
        let most = OFFLOAD_ABOVE * if reads.is_empty() { 1 } else { 4 };
        let (result, whole) = result
            .and_then(|value| self.fit(value, most, arguments["op"].as_str().unwrap_or_default()))
            .unwrap_or_else(|e| (tool_result(&json!({"error":e.to_api()}), true), false));
        // Of a long result the agent has only the name of a file so far.
        Ok((result, if whole { reads } else { vec![] }))
    }

    async fn screen(&self, tool: &str, arguments: &Value) -> Result<Value> {
        let (_, _, input) = named(tool, arguments)?;
        self.screens()?.call(input).await
    }
    fn screens(&self) -> Result<&Screens> {
        if let Some(screens) = self.screens.get() {
            return Ok(screens);
        }
        let id = self.client()?.id().to_owned();
        let name = self.name.get().map_or("An agent", String::as_str);
        let exe = crate::exe(&self.store)?;
        let new = Screens::new(self.store.clone(), id, exe, name.into());
        Ok(self.screens.get_or_init(|| new))
    }
    async fn run(&self, tool: &str, arguments: &Value, turn: &Turn<'_>) -> Result<Value> {
        let (arguments, op, mut input) = named(tool, arguments)?;
        if op.name == "feedback.send" {
            // What an agent says here itself nobody could check.
            let client = self.name.get().map(String::as_str);
            input["about"] = json!(crate::feedback::about(zack_proto::Surface::Mcp, client));
        }
        if op.name == SCREEN_LIST {
            return Ok(json!({ "data": self.screens()?.list().await? }));
        }
        if op.name == "ops" {
            let input: OpsInput = serde_json::from_value(input)
                .map_err(|_| Error::invalid("ops takes name, kind and output."))?;
            // Offline it names everything, which costs an agent a few words and nothing else.
            let off = self.hidden().await;
            let part = Part::of(input.name.as_deref().unwrap_or_default());
            if let Some(part) = part.filter(|part| off.contains(part)) {
                return Err(Error::invalid(part.switched_off()));
            }
            let told = ops_for_agents(&input, self.web().await, &off)
                .ok_or_else(|| Error::invalid("Unknown operation. ops with {} names all."))?;
            return Ok(json!({ "data": told }));
        }
        let key = optional_key(arguments)?;
        if op.name == KEY_CALL {
            return Ok(json!({ "data": self.key_call(input, key).await? }));
        }
        if op.name == HELP_LOOK {
            return Ok(json!({ "data": self.client()?.help_look(&input).await? }));
        }
        Ok(self.dispatch(op, &input, key, turn).await?.body)
    }
    async fn dispatch(
        &self,
        op: &Operation,
        input: &Value,
        key: Option<&str>,
        turn: &Turn<'_>,
    ) -> Result<Reply> {
        let client = self.client()?;
        let call = async {
            if op.name == "prime" {
                let mut words = input.clone();
                if words.get("lines").is_none() {
                    words["lines"] = true.into();
                }
                // This session has the house rules, so the server puts none among the lines.
                let mut quiet = words.clone();
                if quiet.get("rules").is_none() {
                    quiet["rules"] = false.into();
                }
                // An older server knows neither field.
                for input in [quiet, words] {
                    match client.call_op(op.name, &input, key).await {
                        Err(e) if e.api_code() == Some(ErrorCode::InvalidInput) => {}
                        reply => return reply,
                    }
                }
            }
            client.call_op(op.name, input, key).await
        };
        let Some(bridge) = self.bridge() else {
            let mut reply = call.await?;
            if self.host.get().is_some() {
                asks::note(op.name, input, &mut reply.body);
            }
            self.started_with(op, &mut reply.body);
            return Ok(reply);
        };
        let noted = bridge.before(turn.meta, &[(op.name, input)]).await;
        let reply = match asks::asks_for_all(op.name, input) {
            true => bridge.waiting(turn.meta).await.map(Reply::from),
            false => call.await,
        };
        // Without an answer it may have arrived.
        let refused = match &reply {
            Ok(reply) => reply.staged,
            Err(e) => e.api_code().is_some(),
        };
        let data = reply.as_ref().map(Reply::data);
        let replies: Vec<_> = data.iter().map(|data| (op.name, input, *data)).collect();
        let after = bridge.after(turn.meta, noted, refused, &replies).await;
        let mut reply = reply?;
        turn.learns(after, &mut reply.body);
        if op.name == "prime" {
            bridge.own_lines(turn.meta, &mut reply.body["data"]).await;
        }
        self.started_with(op, &mut reply.body);
        Ok(reply)
    }
    fn started_with(&self, op: &Operation, body: &mut Value) {
        if op.name == "prime" {
            let rules = self.rules.get().map_or("", String::as_str);
            keep_rules(&mut body["data"], rules);
        }
    }
    /// The answer of the service as one value. Its body stops at 1 MiB, as on the server.
    async fn key_call(&self, input: Value, key: Option<&str>) -> Result<KeyCallOutput> {
        let key = key.ok_or_else(|| {
            Error::invalid(format!(
                "{KEY_CALL} needs an idempotency_key of 16 to 128 characters."
            ))
        })?;
        let input = serde_json::from_value(input).map_err(|_| {
            Error::invalid(format!(
                "Read ops with name {KEY_CALL} for the fields of its input."
            ))
        })?;
        let mut answer = self.client()?.key_call(&input, Some(key)).await?;
        let (status, headers) = (answer.status, std::mem::take(&mut answer.headers));
        let mut body = vec![];
        while let Some(piece) = answer.next().await? {
            body.extend(piece);
            if body.len() > KeyCallOutput::LARGEST {
                return Err(Error::invalid(format!(
                    "The service answered {status}, but with more than 1 MiB. The request was sent. Use zack keys call for large answers."
                )));
            }
        }
        Ok(KeyCallOutput::new(status, headers, body))
    }

    /// The result itself, or a private file with a short preview when it would flood the
    /// context. Like the server, this measures the whole result object before framing. Returns
    /// whether it is the whole result.
    fn fit(&self, mut value: Value, most: usize, op: &str) -> Result<(Value, bool)> {
        let fits = |value: &Value| tool_result(value, false).to_string().len() <= most;
        if zack_proto::shared::cut(op, &mut value, fits) {
            return Ok((tool_result(&value, false), true));
        }
        let (content, pictured) = zack_proto::tool_content(&value);
        let result = json!({"content":content,"isError":false});
        // A picture goes to the agent and never into a file.
        if pictured || result.to_string().len() <= most {
            return Ok((result, true));
        }
        let text = value.to_string();
        if text.len() > MAX_RESULT {
            let mut error = zack_proto::ApiError::from(ErrorCode::TooLarge);
            error.message = "The result is larger than 16 MiB.".into();
            error.next_step = "Ask for fewer rows with limit and continue with cursor.".into();
            return Err(Error::Api(Box::new(error)));
        }
        // The client that fetched the result, even if the default profile changed since.
        let client = self.client()?;
        let dir = client
            .store()
            .profile_dir(client.id())?
            .private_child(OFFLOADS)?;
        let name = format!(
            "{OFFLOAD}{}-{}.json",
            client.connection().simple(),
            uuid::Uuid::new_v4().simple()
        );
        dir.create_new(&name, text.as_bytes(), 0o600)?;
        let file = dir.path().join(name);
        Ok((tool_result(&preview(&file, &value), false), false))
    }
}
impl Turn<'_> {
    fn learns(&self, (read, lost): (Option<Read>, bool), reply: &mut Value) {
        if lost {
            asks::say_lost(reply);
        }
        let mut reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
        reads.extend(read);
    }
}

fn decode(line: &[u8]) -> Result<Value, String> {
    let parsed = std::str::from_utf8(line).ok().and_then(|text| {
        let value: Value = serde_json::from_str(text).ok()?;
        Some((value, jsonc::check_unique(text)))
    });
    let Some((message, unique)) = parsed else {
        return Err(failure(&Value::Null, -32700, "Parse error"));
    };
    let id = message.get("id").cloned().unwrap_or_default();
    if let Err(why) = unique {
        return Err(failure(&id, -32600, &format!("Invalid request: {why}")));
    }
    let valid = message["jsonrpc"] == "2.0"
        && message["method"].is_string()
        && matches!(
            message.get("id"),
            None | Some(Value::String(_) | Value::Number(_))
        );
    if valid {
        Ok(message)
    } else {
        Err(failure(&id, -32600, "Invalid request"))
    }
}
fn success(id: &Value, result: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#)
}
fn failure(id: &Value, code: i32, message: &str) -> String {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}).to_string()
}
async fn write_line(
    output: &tokio::sync::Mutex<impl AsyncWrite + Unpin>,
    line: &str,
) -> std::io::Result<()> {
    put_line(&mut *output.lock().await, line).await
}
async fn put_line(output: &mut (impl AsyncWrite + Unpin), line: &str) -> std::io::Result<()> {
    output.write_all(format!("{line}\n").as_bytes()).await?;
    output.flush().await
}
fn closed<'a>(value: &'a Value, allowed: &[&str]) -> Result<&'a Map<String, Value>> {
    let map = value
        .as_object()
        .ok_or_else(|| Error::invalid("Expected a JSON object."))?;
    match map.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(key) => Err(Error::invalid(format!(
            "Unknown field {key:?}. Allowed: {}.",
            allowed.join(", ")
        ))),
        None => Ok(map),
    }
}
/// The operation of a call, if this tool takes it.
fn named<'a>(
    tool: &str,
    arguments: &'a Value,
) -> Result<(&'a Map<String, Value>, &'static Operation, Value)> {
    let arguments = closed(arguments, &["op", "input", "idempotency_key"])?;
    let (op, input) = item(arguments)?;
    refuse_private(op, &input)?;
    match op.tool().filter(|own| *own != tool) {
        Some(own) => Err(Error::invalid(format!("{} belongs to {own}.", op.name))),
        None => Ok((arguments, op, input)),
    }
}
fn item(map: &Map<String, Value>) -> Result<(&'static Operation, Value)> {
    let name = map
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::invalid("op is required."))?;
    let op = offered(WebAccess::Browses)
        .find(|op| op.name == name)
        .ok_or_else(|| {
            Error::invalid(format!(
                "Unknown operation {name:?}. zack_read op ops lists them."
            ))
        })?;
    match map.get("input") {
        None => Ok((op, json!({}))),
        Some(input) if input.is_object() => Ok((op, input.clone())),
        Some(_) => Err(Error::invalid("input must be an object.")),
    }
}
fn optional_key(map: &Map<String, Value>) -> Result<Option<&str>> {
    match map.get("idempotency_key") {
        None => Ok(None),
        Some(Value::String(key)) => Ok(Some(key)),
        Some(_) => Err(Error::invalid("idempotency_key must be a string.")),
    }
}
/// This process holds a bound credential, so the server would accept private variants.
/// They stop here instead.
fn refuse_private(op: &Operation, input: &Value) -> Result<()> {
    let credential = op.channel == OpChannel::Mixed && input["result"]["type"] == "credential";
    if op.channel != OpChannel::Private && !credential {
        return Ok(());
    }
    let mut error = zack_proto::ApiError::from(ErrorCode::Forbidden);
    error.message = "Private values never travel through MCP.".into();
    error.next_step = "Use zack keys or zack request deliver --credential in a terminal.".into();
    Err(Error::Api(Box::new(error)))
}
fn tool_result(value: &Value, failed: bool) -> Value {
    json!({"content":zack_proto::tool_content(value).0,"isError":failed})
}
fn preview(file: &Path, value: &Value) -> Value {
    let data = value.get("data").unwrap_or(value);
    let lists = [data, &data["items"]];
    let rows = lists.into_iter().find_map(Value::as_array);
    let single = [data.clone()];
    let rows = rows.map_or(&single[..], Vec::as_slice);
    let names = |v: &Value| v.as_object().map(|m| m.keys().cloned().collect::<Vec<_>>());
    let mut fields = rows.first().and_then(names).unwrap_or_default();
    fields.truncate(50);
    let mut result = json!({"file":file,"count":rows.len(),"fields":fields,"preview_rows":[]});
    if let Some(outcome) = value.get("page_save") {
        result["page_save"] = outcome.clone();
    }
    for row in rows.iter().take(5) {
        let mut row = row.clone();
        shorten(&mut row, 0);
        let size = row.to_string().len() + result.to_string().len();
        if size < OFFLOAD_ABOVE / 3
            && let Some(list) = result["preview_rows"].as_array_mut()
        {
            list.push(row);
        }
    }
    result
}
fn shorten(value: &mut Value, depth: usize) {
    match value {
        Value::String(s) if s.chars().count() > 120 => {
            *s = s.chars().take(119).chain(['…']).collect();
        }
        Value::Array(list) => {
            list.truncate(if depth > 2 { 0 } else { 3 });
            list.iter_mut().for_each(|v| shorten(v, depth + 1));
        }
        Value::Object(map) => map.values_mut().for_each(|v| shorten(v, depth + 1)),
        _ => {}
    }
}
const OFFLOADS: &str = "offloads";
const OFFLOAD: &str = "zack-result-";
pub fn purge_expired(store: &Store, id: &str) {
    if let Ok(profile) = store.profile_dir(id) {
        purge_offloads(&profile, KEEP);
    }
}
/// Removes result files of at least this age. Anything else in the directory stays, and a
/// directory that is a link or belongs to someone else is not even listed.
pub fn purge_offloads(profile: &Dir, max_age: Duration) {
    let Ok(dir) = profile.own_child(OFFLOADS) else {
        return;
    };
    for name in dir.names().unwrap_or_default() {
        let generated = name
            .to_str()
            .is_some_and(|n| n.starts_with(OFFLOAD) && n.ends_with(".json"));
        if !generated {
            continue;
        }
        // Describes a link itself, not its target.
        let Ok(meta) = dir.entry(&name) else { continue };
        if !meta.is_file() || !os::is_mine(&meta) {
            continue;
        }
        // An unreadable or future timestamp counts as new.
        let age = meta.modified().ok().and_then(|t| t.elapsed().ok());
        if age.unwrap_or_default() >= max_age {
            let _ = own::remove(&dir, &name);
        }
    }
}
