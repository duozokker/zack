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
    time::Instant,
};
use zack_proto::{
    ErrorCode, Kind, MCP_CODE_TOOLS_LIST_JSON, MCP_GROUPED_TOOLS_LIST_JSON, OpChannel, Operation,
};

/// Newest first. 2025-03-26 is left out because it requires JSON-RPC batches.
pub const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2024-11-05"];
/// The release in `serverInfo`, the same as `VERSION` in zack-server.
pub const SERVER_VERSION: &str = "2.0.0";
pub const OFFLOAD_ABOVE: usize = 8_000;
const KEEP: Duration = Duration::from_secs(15 * 60);
/// How often a quiet process looks for expired results.
const SWEEP: Duration = Duration::from_secs(60);
const EXECUTE_DEADLINE: Duration = Duration::from_secs(10);
const MAX_LINE: u64 = 16 * 1024 * 1024;
/// Longest wait that still leaves room to answer inside the execute deadline.
const EXECUTE_WAIT: u64 = 8;

/// The client name of `zack connect` when it checks an installed entry.
pub const CHECK: &str = "zack-connect";
/// What a client shows its model when a session starts. The text never changes, because clients
/// keep the first one they saw. What waits right now is in `prime`.
fn instructions(woken: bool) -> String {
    let answer = match woken {
        true => "Zack wakes this session when the answer is there.",
        false => "The answer waits in prime when this session continues.",
    };
    format!(
        "Zack holds this team's issues, decisions, approvals and knowledge. Start with the operation prime: it lists what waits for you. When a person or another agent has to answer, send the request, save your state in the issue's Stand and end your turn. {answer} Only request.list with its id proves an answer."
    )
}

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
    code: bool,
    client: Mutex<Option<Arc<Client>>>,
    /// The client that started this process, if Zack can wake its sessions.
    host: OnceLock<Host>,
    bridge: Mutex<Option<Arc<Bridge>>>,
}

impl Server {
    pub fn new(store: Store, profile: Option<String>, code: bool) -> Self {
        Self {
            store,
            profile,
            code,
            client: Mutex::new(None),
            host: OnceLock::new(),
            bridge: Mutex::new(None),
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
                    if let Some(host) = name.and_then(Host::of_client) {
                        let _ = self.host.set(host);
                        self.bridge();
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
                let woken = self.host.get().is_some_and(|host| !seat::hosted(*host));
                let result = json!({"protocolVersion":version,"capabilities":{"tools":{}},
                    "serverInfo":{"name":"zack","version":SERVER_VERSION},
                    "instructions":instructions(woken)});
                success(id, &result.to_string())
            }
            "ping" => success(id, "{}"),
            "tools/list" => success(
                id,
                if self.code {
                    MCP_CODE_TOOLS_LIST_JSON
                } else {
                    MCP_GROUPED_TOOLS_LIST_JSON
                },
            ),
            _ => failure(id, -32601, &format!("Method not found: {method}")),
        }
    }

    /// `Err` is a protocol error. Failures of the operation are results the model can read.
    /// With it comes what the agent learns, once the result is written out.
    async fn call(&self, params: &Value) -> Result<(Value, Vec<Read>), String> {
        let name = params["name"].as_str().ok_or("params.name is required")?;
        let empty = json!({});
        let arguments = params.get("arguments").unwrap_or(&empty);
        let known = if self.code {
            matches!(name, "execute" | "apply")
        } else {
            zack_proto::OPERATIONS
                .iter()
                .any(|op| op.group == Some(name))
        };
        if !known {
            return Err(format!("Unknown tool: {name}"));
        }
        let turn = &Turn {
            meta: &params["_meta"],
            reads: Mutex::default(),
        };
        let result = match name {
            "execute" => self.execute(arguments, turn).await,
            "apply" => self.apply(arguments, turn).await,
            group => self.grouped(group, arguments, turn).await,
        };
        self.sweep();
        let mut reads = turn.reads.lock().unwrap_or_else(PoisonError::into_inner);
        let reads = std::mem::take(&mut *reads);
        // Somebody waited for this one, so it is worth its place.
        let most = OFFLOAD_ABOVE * if reads.is_empty() { 1 } else { 4 };
        let (result, whole) = result
            .and_then(|value| self.fit(value, most))
            .unwrap_or_else(|e| (tool_result(&json!({"error":e.to_api()}), true), false));
        // Of a long result the agent has only the name of a file so far.
        Ok((result, if whole { reads } else { vec![] }))
    }

    async fn grouped(&self, group: &str, arguments: &Value, turn: &Turn<'_>) -> Result<Value> {
        let arguments = closed(arguments, &["op", "input", "idempotency_key"])?;
        let (op, input) = item(arguments)?;
        if op.group != Some(group) {
            return Err(Error::invalid(match op.group {
                Some(other) => format!("{} belongs to {other}.", op.name),
                None => format!("{} is not available over MCP.", op.name),
            }));
        }
        let key = optional_key(arguments)?;
        Ok(self.dispatch(op, input, key, turn).await?.body)
    }
    async fn dispatch(
        &self,
        op: &Operation,
        input: &Value,
        key: Option<&str>,
        turn: &Turn<'_>,
    ) -> Result<Reply> {
        refuse_private(op, input)?;
        let client = self.client()?;
        let call = async {
            // An older server does not know the field.
            if op.name == "prime" && input.get("lines").is_none() {
                let mut input = input.clone();
                input["lines"] = true.into();
                match client.call_op(op.name, &input, key).await {
                    Err(e) if e.api_code() == Some(ErrorCode::InvalidInput) => {}
                    reply => return reply,
                }
            }
            client.call_op(op.name, input, key).await
        };
        let Some(bridge) = self.bridge() else {
            let mut reply = call.await?;
            if self.host.get().is_some() {
                asks::note(op.name, input, &mut reply.body);
            }
            return Ok(shown(op, input, reply));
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
        Ok(shown(op, input, reply))
    }

    async fn execute(&self, arguments: &Value, turn: &Turn<'_>) -> Result<Value> {
        let arguments = closed(arguments, &["reads"])?;
        let reads = items(arguments, "reads", Kind::Read)?;
        let deadline = Instant::now() + EXECUTE_DEADLINE;
        let calls = reads.into_iter().map(|(op, input)| async move {
            let mut input = input.clone();
            if op.name == "request.wait" {
                let asked = input["seconds"].as_u64();
                if asked.is_none_or(|s| s > EXECUTE_WAIT && s <= 12) {
                    input["seconds"] = json!(EXECUTE_WAIT);
                }
            }
            let result = tokio::time::timeout_at(deadline, self.dispatch(op, &input, None, turn))
                .await
                .unwrap_or_else(|_| Err(Error::Network("No answer within 10 seconds.".into())));
            result.map_or_else(|e| json!({"error":e.to_api()}), |reply| reply.body)
        });
        Ok(json!({"results":join_all(calls).await}))
    }
    async fn apply(&self, arguments: &Value, turn: &Turn<'_>) -> Result<Value> {
        let outer = closed(arguments, &["writes", "idempotency_key"])?;
        let writes = items(outer, "writes", Kind::Write)?;
        let key = optional_key(outer)?.ok_or_else(|| {
            Error::invalid("apply needs an idempotency_key of 16 to 128 characters.")
        })?;
        if let [(op, input)] = writes.as_slice() {
            let reply = self.dispatch(op, input, Some(key), turn).await?;
            return Ok(if reply.staged {
                json!({"pending":reply.data()})
            } else {
                json!({"results":[reply.body]})
            });
        }
        for (op, input) in &writes {
            refuse_private(op, input)?;
        }
        // Several writes commit together or not at all, which only the server can do.
        let client = self.client()?;
        let named: Vec<(&str, &Value)> = writes.iter().map(|(op, i)| (op.name, *i)).collect();
        let bridge = self.bridge();
        let noted = match &bridge {
            Some(bridge) => Some(bridge.before(turn.meta, &named).await),
            None => None,
        };
        let result = client.mcp_tool("/mcp/code", "apply", arguments).await;
        let mut result = result.and_then(|result| applied(&result));
        if let (Some(bridge), Some(noted)) = (bridge, noted) {
            let (refused, results) = match &result {
                Ok(value) => (value.get("results").is_none(), value["results"].as_array()),
                Err(e) => (e.api_code().is_some(), None),
            };
            let results = results.into_iter().flatten();
            let replies: Vec<(&str, &Value, &Value)> = (named.iter().zip(results))
                .map(|((op, input), reply)| (*op, *input, &reply["data"]))
                .collect();
            let after = bridge.after(turn.meta, noted, refused, &replies).await;
            if let Ok(value) = &mut result {
                turn.learns(after, value);
            }
        }
        result
    }

    /// The result itself, or a private file with a short preview when it would flood the
    /// context. Like the server, this measures the whole result object before framing. Returns
    /// whether it is the whole result.
    fn fit(&self, value: Value, most: usize) -> Result<(Value, bool)> {
        let result = tool_result(&value, false);
        if result.to_string().len() <= most {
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

fn shown(op: &Operation, input: &Value, mut reply: Reply) -> Reply {
    if op.name == "ops" {
        hide_private_ops(&mut reply.body, input);
    }
    reply
}
/// The server puts a refusal of all writes into the text of its result.
fn applied(result: &Value) -> Result<Value> {
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    let value: Value = serde_json::from_str(text)
        .map_err(|_| Error::Network("The server sent an unreadable MCP result.".into()))?;
    match serde_json::from_value(value["error"].clone()) {
        Ok(error) => Err(Error::Api(Box::new(error))),
        Err(_) => Ok(value),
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
async fn join_all(calls: impl Iterator<Item = impl Future<Output = Value>>) -> Vec<Value> {
    let mut calls: Vec<_> = calls.map(|c| (Box::pin(c), None)).collect();
    std::future::poll_fn(|cx| {
        for (call, result) in &mut calls {
            if result.is_none()
                && let std::task::Poll::Ready(value) = call.as_mut().poll(cx)
            {
                *result = Some(value);
            }
        }
        if calls.iter().all(|(_, r)| r.is_some()) {
            return std::task::Poll::Ready(());
        }
        std::task::Poll::Pending
    })
    .await;
    calls.into_iter().filter_map(|(_, result)| result).collect()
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
fn item(map: &Map<String, Value>) -> Result<(&'static Operation, &Value)> {
    let name = map
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::invalid("op is required."))?;
    let op = zack_proto::operation(name)
        .ok_or_else(|| Error::invalid(format!("Unknown operation {name:?}.")))?;
    let input = map
        .get("input")
        .filter(|v| v.is_object())
        .ok_or_else(|| Error::invalid("input must be an object."))?;
    Ok((op, input))
}
fn items<'a>(
    outer: &'a Map<String, Value>,
    field: &str,
    kind: Kind,
) -> Result<Vec<(&'static Operation, &'a Value)>> {
    let list = outer
        .get(field)
        .and_then(Value::as_array)
        .filter(|l| (1..=20).contains(&l.len()))
        .ok_or_else(|| Error::invalid(format!("{field} takes 1 to 20 items.")))?;
    let tool = if kind == Kind::Read {
        "execute"
    } else {
        "apply"
    };
    list.iter()
        .enumerate()
        .map(|(i, value)| {
            let (op, input) = item(closed(value, &["op", "input"])?)?;
            match op.code_tool {
                Some(t) if t == tool => Ok((op, input)),
                Some(other) => Err(Error::invalid(format!(
                    "{field}[{i}] {} belongs to {other}.",
                    op.name
                ))),
                None => Err(Error::invalid(format!(
                    "{field}[{i}] {} is not available over MCP.",
                    op.name
                ))),
            }
        })
        .collect()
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
/// The REST catalog includes private operations. MCP hosts see only what they can call.
fn hide_private_ops(reply: &mut Value, input: &Value) {
    let Some(specs) = reply["data"]["items"].as_array_mut() else {
        return;
    };
    specs.retain_mut(|spec| {
        let op = spec["name"].as_str().and_then(zack_proto::operation);
        match op.map(|op| (op.channel, op.mcp_spec())) {
            Some((OpChannel::Private, _)) => false,
            Some((OpChannel::Mixed, Some(public))) => {
                *spec = json!(public);
                true
            }
            _ => true,
        }
    });
    let kind = serde_json::from_value(input["kind"].clone()).ok();
    let total = zack_proto::list_ops(input["name"].as_str(), kind, true).len();
    reply["data"]["total_count"] = json!(total);
}

fn tool_result(value: &Value, failed: bool) -> Value {
    json!({"content":[{"type":"text","text":value.to_string()}],"isError":failed})
}
fn preview(file: &Path, value: &Value) -> Value {
    // A batch of one read is shown as that read.
    let value = match value["results"].as_array().map(Vec::as_slice) {
        Some([only]) => only,
        _ => value,
    };
    let data = value.get("data").unwrap_or(value);
    let lists = [data, &data["items"], &data["files"], &value["results"]];
    let rows = lists.into_iter().find_map(Value::as_array);
    let single = [data.clone()];
    let rows = rows.map_or(&single[..], Vec::as_slice);
    let names = |v: &Value| v.as_object().map(|m| m.keys().cloned().collect::<Vec<_>>());
    let mut fields = rows.first().and_then(names).unwrap_or_default();
    fields.truncate(50);
    let mut result = json!({"file":file,"count":rows.len(),"fields":fields,"preview_rows":[]});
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
