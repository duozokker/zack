//! Command-line access to every operation, with flags derived from the registry schemas.
use crate::{
    asks::{self, Asks},
    client::{Client, Reply},
    error::{Context, Error, Result},
    export, jsonc, keys,
};
use serde_json::{Map, Value, json};
use std::{
    io::{IsTerminal, Read, Write},
    path::{Path, PathBuf},
};
use zack_proto::{
    Brief, Delivery, Id, Kind, List, OPERATIONS, OpSpec, Proof, Ref, RequestDeliverInput, Rev, Seq,
};

/// Prime output stays strictly below this many bytes, line break included.
pub const BRIEF_LIMIT: usize = 1_500;

pub enum Since {
    Start,
    Last,
    At(Seq),
}

pub fn print_line(text: &str) -> Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{text}")
        .and_then(|()| out.flush())
        .at("stdout")
}
pub fn print_reply(reply: &Reply) -> Result<()> {
    print_line(&reply.body.to_string())
}

/// The briefing cursor moves only after the text reached stdout. `next` stands at its end.
pub async fn prime(
    client: &Client,
    since: Since,
    project: Option<Id>,
    next: Option<&str>,
) -> Result<()> {
    let (last, from) = match since {
        Since::Start => (false, None),
        Since::Last => (true, Some(client.profile().briefing_seq)),
        Since::At(seq) => (false, Some(seq)),
    };
    let mut input = Map::new();
    if let Some(from) = from {
        input.insert("since".into(), json!(from));
    }
    if let Some(project) = project {
        input.insert("project".into(), json!(project));
    }
    let brief: Brief = client
        .call_op("prime", &input.into(), None)
        .await?
        .parse()?;
    let (text, through) = fit_brief(brief, from.unwrap_or(Seq::ZERO));
    print_line(&match (next, text.strip_suffix('}')) {
        (Some(next), Some(open)) => format!("{open},\"next\":{}}}", json!(next)),
        _ => text,
    })?;
    if last && from.is_some_and(|from| through > from) {
        client
            .update(|p| p.briefing_seq = p.briefing_seq.max(through))
            .await?;
    }
    Ok(())
}
/// The server pages briefs to fit. If one still arrives too long, open and unread previews
/// shrink first. Cut changes hold the cursor back, so none of them is skipped.
pub fn fit_brief(mut brief: Brief, since: Seq) -> (String, Seq) {
    loop {
        let text = json!(brief).to_string();
        if text.len() + 1 < BRIEF_LIMIT {
            return (text, brief.through);
        }
        let previews = if brief.unread.len() >= brief.open.len() {
            &mut brief.unread
        } else {
            &mut brief.open
        };
        if previews.pop().is_none() {
            if brief.changes.pop().is_none() {
                return (text, since);
            }
            brief.through = since;
        }
        brief.more = true;
    }
}

pub async fn wait(client: &Client, since: Seq, seconds: Option<u32>, id: Option<Id>) -> Result<()> {
    let mut input = json!({"since":since});
    if let Some(seconds) = seconds {
        if seconds > 12 {
            return Err(Error::invalid("--seconds takes 0 to 12."));
        }
        input["seconds"] = json!(seconds);
    }
    if let Some(id) = id {
        input["id"] = json!(id);
    }
    let (reply, read) = call_noted(client, "request.wait", &input, None).await?;
    print_line(&reply.data().to_string())?;
    read.done(client).await;
    Ok(())
}

fn read_stdin(limit: u64) -> Result<zeroize::Zeroizing<Vec<u8>>> {
    let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(64 * 1024));
    let mut stdin = std::io::stdin().lock();
    if stdin.is_terminal() {
        eprintln!("Reading JSON from the terminal. End with Ctrl-D.");
    }
    (&mut stdin)
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .at("stdin")?;
    if bytes.len() as u64 > limit {
        return Err(Error::invalid("The input is larger than 4 MiB."));
    }
    Ok(bytes)
}
/// One operation from an agent's shell. The session that asks here waits like one that asks
/// through MCP.
async fn call_noted(
    client: &Client,
    op: &str,
    input: &Value,
    key: Option<&str>,
) -> Result<(Reply, Reading)> {
    let Some(seat) = crate::seat::of_shell() else {
        return Ok((client.call_op(op, input, key).await?, Reading(None)));
    };
    let asks = match Asks::open(client.store(), client.id()) {
        Ok(asks) => asks,
        Err(e) => {
            eprintln!("Zack cannot note who asked: {e}");
            let mut reply = client.call_op(op, input, key).await?;
            asks::note(op, input, &mut reply.body);
            return Ok((reply, Reading(None)));
        }
    };
    let noted = asks.sending(Some(seat.clone()), &[(op, input)]);
    let reply = match asks::asks_for_all(op, input) {
        true => asks.waiting_for(client, &seat).await.map(Reply::from),
        false => client.call_op(op, input, key).await,
    };
    // Without an answer it may have arrived.
    let refused = match &reply {
        Ok(reply) => reply.staged,
        Err(e) => e.api_code().is_some(),
    };
    let data = reply.as_ref().map(Reply::data);
    let replies: Vec<_> = data.iter().map(|data| (op, input, *data)).collect();
    let (read, lost) = asks
        .after(noted, refused, &replies, std::future::ready(None))
        .await;
    let mut reply = reply?;
    if lost {
        asks::say_lost(&mut reply.body);
    }
    if op == "prime" {
        let brief = &mut reply.body["data"];
        asks.own_lines(client, Some(&seat), brief).await;
    }
    Ok((reply, Reading(read.map(|read| (asks, read)))))
}
/// What the session behind this shell gets to know. It counts once the reply is printed.
struct Reading(Option<(Asks, asks::Read)>);
impl Reading {
    async fn done(self, client: &Client) {
        if let Some((asks, read)) = self.0 {
            asks.read(client, read).await;
        }
    }
}
/// `zack op <name>`: any operation, with its input object on stdin.
pub async fn op(
    client: impl FnOnce() -> Result<Client>,
    name: &str,
    key: Option<&str>,
    out: Option<&Path>,
) -> Result<()> {
    if zack_proto::operation(name).is_none() {
        return Err(Error::invalid(format!(
            "Unknown operation {name:?}. Run zack ops --names for the list."
        )));
    }
    if out.is_some() && name != export::OPERATION {
        return Err(Error::invalid(format!(
            "--out works with {} only.",
            export::OPERATION
        )));
    }
    let client = client()?;
    let mut body = read_stdin(4 * 1024 * 1024)?;
    if body.trim_ascii().is_empty() {
        *body = b"{}".to_vec();
    }
    check_object(&body)?;
    let (reply, read) = match serde_json::from_slice(&body) {
        Ok(input) if asks::concerns(name) => call_noted(&client, name, &input, key).await?,
        _ => (client.call_op_body(name, &body, key).await?, Reading(None)),
    };
    finish(&reply, out)?;
    read.done(&client).await;
    Ok(())
}
fn finish(reply: &Reply, out: Option<&Path>) -> Result<()> {
    match out {
        Some(dir) => print_line(&export::write(reply, dir)?.to_string()),
        None => print_reply(reply),
    }
}
fn check_object(bytes: &[u8]) -> Result<Value> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| Error::invalid("The input must be UTF-8."))?;
    // serde_json's own message may quote the input, which can be private.
    let value: Value = serde_json::from_str(text).map_err(|e| {
        Error::invalid(format!(
            "Invalid JSON at line {}, column {}.",
            e.line(),
            e.column()
        ))
    })?;
    jsonc::check_unique(text).map_err(|e| Error::invalid(format!("Invalid JSON: {e}.")))?;
    if !value.is_object() {
        return Err(Error::invalid("The input must be a JSON object."));
    }
    Ok(value)
}

/// `zack <noun> <verb> [REF] [--field value]...` for every public operation.
pub struct Words {
    pub name: String,
    pub args: Vec<String>,
}
fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Read => "read",
        Kind::Write => "write",
        Kind::Destructive => "destructive",
    }
}
/// `name  kind  group`, one operation per line. `-` marks one that MCP never offers.
fn name_table<'a>(rows: impl Iterator<Item = (&'a str, Kind, Option<&'a str>)>) -> String {
    let rows: Vec<_> = rows.collect();
    let width = rows.iter().map(|row| row.0.len()).max().unwrap_or(0);
    let lines: Vec<String> = rows
        .into_iter()
        .map(|(name, kind, group)| {
            let (kind, group) = (kind_name(kind), group.unwrap_or("-"));
            format!("{name:width$}  {kind:11}  {group}")
        })
        .collect();
    lines.join("\n")
}
/// Goes to stderr, so stdout keeps only operations.
fn note_cut(shown: usize, total: usize) {
    if shown < total {
        eprintln!("Showing {shown} of {total} operations.");
    }
}
/// `zack ops` from this binary's own registry.
pub fn local_ops(
    name: Option<&str>,
    kind: Option<Kind>,
    limit: Option<u32>,
    names: bool,
) -> Result<()> {
    let mut found: Vec<_> = OPERATIONS
        .iter()
        .filter(|op| name.is_none_or(|n| n == op.name) && kind.is_none_or(|k| k == op.kind))
        .collect();
    let total = found.len();
    if total == 0 {
        return Err(Error::invalid(
            "Unknown operation. Run zack ops --names for the list.",
        ));
    }
    found.truncate(limit.map_or(total, |n| n as usize));
    if names {
        print_line(&name_table(
            found.iter().map(|op| (op.name, op.kind, op.group)),
        ))?;
    } else {
        let specs: Vec<OpSpec> = found.iter().map(|op| op.spec()).collect();
        print_line(&json!(specs).to_string())?;
    }
    note_cut(found.len(), total);
    Ok(())
}
/// The same table from the server, which sends its registry in pages.
pub async fn remote_op_names(
    client: &Client,
    name: Option<&str>,
    kind: Option<Kind>,
    limit: Option<u32>,
) -> Result<()> {
    const PAGE: u32 = 100;
    let mut specs: Vec<OpSpec> = vec![];
    let mut cursor: Option<String> = None;
    let total = loop {
        let left = limit.map_or(PAGE, |n| n - specs.len() as u32).min(PAGE);
        let page: List<OpSpec> = client
            .get_ops(name, kind, Some(left), cursor.as_deref())
            .await?
            .parse()?;
        let empty = page.items.is_empty();
        specs.extend(page.items);
        specs.truncate(limit.map_or(usize::MAX, |n| n as usize));
        cursor = page.cursor;
        if empty || cursor.is_none() || limit.is_some_and(|n| specs.len() >= n as usize) {
            break page.total_count as usize;
        }
    };
    if specs.is_empty() {
        return Err(Error::invalid("The server has no such operation."));
    }
    print_line(&name_table(
        specs
            .iter()
            .map(|op| (&*op.name, op.kind, op.group.as_deref())),
    ))?;
    note_cut(specs.len(), total);
    Ok(())
}

pub fn asks_help(arg: &str) -> bool {
    matches!(arg, "--help" | "-h" | "help")
}
fn verbs(noun: &str) -> impl Iterator<Item = (&'static str, &'static zack_proto::Operation)> {
    OPERATIONS
        .iter()
        .filter_map(move |op| Some((op.name.strip_prefix(noun)?.strip_prefix('.')?, op)))
}
/// `zack <noun> --help`. Empty for a noun without operations.
pub fn namespace_help(noun: &str) -> String {
    let Some((first, _)) = verbs(noun).next() else {
        return String::new();
    };
    let table = name_table(verbs(noun).map(|(_, op)| (op.name, op.kind, op.group)));
    let list: Vec<&str> = verbs(noun).map(|(verb, _)| verb).collect();
    let mut text = format!(
        "zack {noun} {} [reference] [--field <value>]...\n\nOperations (name, kind, MCP group):\n",
        list.join("|")
    );
    for line in table.lines() {
        text += &format!("  {line}\n");
    }
    text += "\nInput:\n  --json <object>|-         The whole input as JSON, or - to read it from stdin. Field flags win.\n";
    if verbs(noun).any(|(_, op)| op.kind != Kind::Read) {
        text += "  --idempotency-key <key>   For writes, 16 to 128 characters. A retry needs the same key and input, --id included.\n";
    }
    text + &format!(
        "\nFields of one operation: zack {noun} {first} --help\nExact schema: zack ops --name {noun}.{first}"
    )
}
pub fn usage(spec: &OpSpec) -> String {
    let fields = Fields::new(spec);
    let words = spec.name.replacen('.', " ", 1);
    let mut text = format!("zack {words} [--json <object>|-]");
    for (name, required) in fields.names() {
        let flag = format!("--{}", name.replace('_', "-"));
        text += &if required {
            format!(" {flag} <value>")
        } else {
            format!(" [{flag} <value>]")
        };
    }
    if spec.kind != Kind::Read {
        text += " [--idempotency-key <key>]";
    }
    if spec.name == export::OPERATION {
        text += " [--out <dir>]";
    }
    text + &format!("\nFull schema: zack ops --name {}", spec.name)
}

/// Input fields by name. Members of the nested object an operation is about
/// (`fields`, `patch`, `filter`) and of `evidence` can be given directly.
struct Fields<'a> {
    spec: &'a OpSpec,
}
const NESTED: [&str; 4] = ["fields", "patch", "filter", "evidence"];
impl<'a> Fields<'a> {
    fn new(spec: &'a OpSpec) -> Self {
        Self { spec }
    }
    fn follow(&self, schema: &'a Value) -> &'a Value {
        let target = schema["$ref"]
            .as_str()
            .and_then(|r| r.strip_prefix("#/$defs/"));
        match target {
            Some(name) => self
                .spec
                .input_schema
                .get("$defs")
                .map_or(schema, |d| &d[name]),
            None => schema,
        }
    }
    fn property(&self, name: &str) -> Option<&'a Value> {
        self.spec.input_schema.get("properties")?.get(name)
    }
    fn nested(&self, parent: &str) -> Option<&'a Map<String, Value>> {
        self.follow(self.property(parent)?)["properties"].as_object()
    }
    /// Path to the field and its schema.
    fn find(&self, name: &str) -> Option<(Vec<&str>, &'a Value)> {
        if let Some(schema) = self.property(name) {
            return Some((vec![], self.follow(schema)));
        }
        NESTED.iter().find_map(|parent| {
            let schema = self.nested(parent)?.get(name)?;
            Some((vec![*parent], self.follow(schema)))
        })
    }
    fn required(&self, name: &str) -> bool {
        let list = self
            .spec
            .input_schema
            .get("required")
            .and_then(Value::as_array);
        list.is_some_and(|l| l.iter().any(|v| v == name))
    }
    fn names(&self) -> Vec<(String, bool)> {
        let mut names = vec![];
        let own = self
            .spec
            .input_schema
            .get("properties")
            .and_then(Value::as_object);
        for name in own.into_iter().flat_map(Map::keys) {
            match self
                .nested(name)
                .filter(|_| NESTED.contains(&name.as_str()))
            {
                Some(inner) => names.extend(inner.keys().map(|k| (k.clone(), false))),
                None => names.push((name.clone(), self.required(name))),
            }
        }
        names
    }
    fn types(&self, schema: &'a Value) -> Vec<&'a str> {
        let mut types: Vec<&str> = match &schema["type"] {
            Value::String(t) => vec![t],
            Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        for branch in schema["anyOf"].as_array().into_iter().flatten() {
            types.extend(self.types(self.follow(branch)));
        }
        if types.is_empty() && schema["enum"].is_array() {
            types.push("string");
        }
        types
    }
    fn coerce(&self, name: &str, schema: &'a Value, raw: &str) -> Result<Value> {
        let types = self.types(schema);
        let bad =
            |want: &str| Error::invalid(format!("--{} needs {want}.", name.replace('_', "-")));
        if raw == "null" && types.contains(&"null") {
            return Ok(Value::Null);
        }
        if types.contains(&"array") {
            if raw.starts_with('[') {
                return serde_json::from_str(raw).map_err(|_| bad("a JSON array"));
            }
            let direct = &schema["items"];
            let nullable = schema["anyOf"].as_array().into_iter().flatten();
            let items = nullable
                .map(|b| &self.follow(b)["items"])
                .find(|i| !i.is_null());
            let items = self.follow(items.unwrap_or(direct));
            return Ok(Value::Array(vec![self.coerce(name, items, raw)?]));
        }
        if types.contains(&"integer") || types.contains(&"number") {
            let number = raw
                .parse::<serde_json::Number>()
                .map_err(|_| bad("a number"))?;
            return Ok(number.into());
        }
        if types.contains(&"boolean") {
            return raw
                .parse::<bool>()
                .map(Value::from)
                .map_err(|_| bad("true or false"));
        }
        if types.contains(&"string") {
            return Ok(raw.into());
        }
        serde_json::from_str(raw).map_err(|_| bad("a JSON value"))
    }
}

struct Parsed {
    input: Value,
    key: Option<String>,
    /// Read the credential for request.deliver from hidden input.
    credential: bool,
    /// An issue or page named by a readable reference where the operation needs its UUID.
    lookup: Option<(String, Ref)>,
    /// Directory for the files of skill.export.
    out: Option<PathBuf>,
}
fn parse_words(spec: &OpSpec, args: &[String]) -> Result<Parsed> {
    let fields = Fields::new(spec);
    let mut parsed = Parsed {
        input: json!({}),
        key: None,
        credential: false,
        lookup: None,
        out: None,
    };
    let mut given = vec![];
    let mut positional = None;
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        let Some(flag) = arg.strip_prefix("--") else {
            if positional.replace(arg.clone()).is_some() {
                return Err(Error::invalid(format!("Unexpected argument {arg:?}.")));
            }
            continue;
        };
        let (flag, inline) = match flag.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_owned())),
            None => (flag, None),
        };
        let name = flag.replace('-', "_");
        if name == "credential" && spec.name == "request.deliver" {
            parsed.credential = true;
            continue;
        }
        let found = fields.find(&name);
        let boolean = found
            .as_ref()
            .is_some_and(|(_, s)| fields.types(s).contains(&"boolean"));
        let bare = boolean
            && args
                .peek()
                .is_none_or(|next| !matches!(next.as_str(), "true" | "false"));
        let value = match inline {
            Some(value) => value,
            None if bare => "true".into(),
            None => args
                .next()
                .cloned()
                .ok_or_else(|| Error::invalid(format!("--{flag} needs a value.")))?,
        };
        match (name.as_str(), found) {
            ("json", None) => {
                let bytes = if value == "-" {
                    read_stdin(4 * 1024 * 1024)?
                } else {
                    zeroize::Zeroizing::new(value.into_bytes())
                };
                parsed.input = check_object(&bytes)?;
            }
            ("idempotency_key", None) => parsed.key = Some(value),
            ("out", None) if spec.name == export::OPERATION => parsed.out = Some(value.into()),
            (_, Some((path, schema))) => {
                given.push((path, name.clone(), fields.coerce(&name, schema, &value)?))
            }
            (_, None) => {
                return Err(Error::invalid(format!(
                    "Unknown flag --{flag}.\n{}",
                    usage(spec)
                )));
            }
        }
    }
    if let Some(raw) = positional {
        let name = ["ref", "query", "id", "page", "parent"]
            .into_iter()
            .find(|n| fields.property(n).is_some())
            .ok_or_else(|| Error::invalid(format!("Unexpected argument {raw:?}.")))?;
        match raw.parse::<Ref>() {
            Ok(reference) if matches!(name, "id" | "page") => {
                parsed.lookup = Some((name.into(), reference));
            }
            _ => parsed.input[name] = raw.into(),
        }
    }
    // Flags win over --json, whichever comes first. Repeated list flags add up.
    let mut seen: Vec<String> = vec![];
    for (path, name, value) in given {
        let mut target = &mut parsed.input;
        for part in path {
            target = &mut target[part];
        }
        let slot = &mut target[&name];
        match (slot, value) {
            (Value::Array(list), Value::Array(more)) if seen.contains(&name) => list.extend(more),
            (slot, value) => *slot = value,
        }
        seen.push(name);
    }
    if spec.name == "request.deliver" && parsed.input["result"]["type"] == "credential" {
        return Err(Error::invalid(
            "Use --credential. The value is then read from hidden input or stdin.",
        ));
    }
    if parsed.lookup.is_none() {
        fill_defaults(spec, &fields, &mut parsed.input);
    }
    Ok(parsed)
}
/// Only values the contract already implies. A missing revision on an existing row stays an
/// error, because guessing it would hide someone else's change.
fn fill_defaults(spec: &OpSpec, fields: &Fields, input: &mut Value) {
    let new_row = input["id"].is_null();
    let mut default = |name: &str, value: Value| {
        if fields.required(name) && input[name].is_null() {
            input[name] = value;
        }
    };
    let creates = spec.name.ends_with(".save")
        || matches!(
            spec.name.as_str(),
            "issue.create"
                | "issue.comment"
                | "fact.record"
                | "request.ask"
                | "request.handoff"
                | "request.takeover"
        );
    if creates && new_row {
        default("id", json!(uuid::Uuid::new_v4()));
        default("expected", json!("0"));
    }
    default("mode", json!("commit"));
    default("remove", json!(false));
    default("archived", json!(false));
    default("scope", json!("workspace"));
    default("purpose", json!("knowledge"));
    default("health", json!("unknown"));
    default("valid_from", json!(crate::now()));
}

pub async fn words(client: impl FnOnce() -> Result<Client>, words: &Words) -> Result<()> {
    let (noun, verb) = words.name.split_once('.').unwrap_or((&words.name, ""));
    let help = words.args.iter().any(|a| a == "--help" || a == "-h");
    let first_asks = words.args.first().is_some_and(|a| asks_help(a));
    if verb == "help" || (verb.is_empty() && first_asks) {
        let text = namespace_help(noun);
        if !text.is_empty() {
            return print_line(&text);
        }
    }
    let spec = zack_proto::op_spec(&words.name).ok_or_else(|| {
        let known: Vec<&str> = verbs(noun).map(|(verb, _)| verb).collect();
        Error::invalid(if known.is_empty() {
            format!("Unknown command {noun:?}. Run zack --help.")
        } else {
            format!("zack {noun} supports: {}.", known.join(", "))
        })
    })?;
    if help {
        return print_line(&usage(&spec));
    }
    let mut parsed = parse_words(&spec, &words.args)?;
    let client = client()?;
    if let Some((name, reference)) = parsed.lookup.take() {
        let read = if matches!(reference, Ref::Wiki(_)) {
            "page.get"
        } else {
            "issue.get"
        };
        parsed.input[&name] = match &reference {
            Ref::Object { id, .. } => json!(id),
            _ => {
                let found = client
                    .call_op(read, &json!({"ref":reference}), None)
                    .await?;
                let row = found.data();
                if parsed.input["expected"].is_null() && Fields::new(&spec).required("expected") {
                    return Err(Error::invalid(format!(
                        "{reference} is at revision {}. Repeat with --expected {} to change that version.",
                        row["rev"].as_str().unwrap_or("?"),
                        row["rev"].as_str().unwrap_or("?"),
                    )));
                }
                row["id"].clone()
            }
        };
        fill_defaults(&spec, &Fields::new(&spec), &mut parsed.input);
    }
    if parsed.credential {
        return deliver_credential(&client, parsed).await;
    }
    let key = parsed.key.as_deref();
    let (reply, read) = call_noted(&client, &spec.name, &parsed.input, key).await?;
    finish(&reply, parsed.out.as_deref())?;
    read.done(&client).await;
    Ok(())
}
async fn deliver_credential(client: &Client, parsed: Parsed) -> Result<()> {
    let field = |name: &str| parsed.input[name].clone();
    let bad = |name: &str| Error::invalid(format!("request deliver --credential needs {name}."));
    let id: Id = serde_json::from_value(field("id")).map_err(|_| bad("the request id"))?;
    let expected: Rev = serde_json::from_value(field("expected")).map_err(|_| bad("--expected"))?;
    let evidence: Proof =
        serde_json::from_value(field("evidence")).map_err(|_| bad("--note and --source-ref"))?;
    let value = keys::read_secret("One-use credential").await?;
    let input = RequestDeliverInput {
        id,
        expected,
        result: Delivery::Credential { value },
        evidence,
    };
    let body = keys::private_json(&input)?;
    drop(input);
    print_reply(
        &client
            .call_op_body("request.deliver", &body, parsed.key.as_deref())
            .await?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(op: &str, args: &[&str]) -> Result<Value> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        parse_words(&zack_proto::op_spec(op).unwrap(), &args).map(|p| p.input)
    }
    #[test]
    fn flags_follow_the_schema() {
        let id = "320ef76a-f682-42ec-b075-1f391ba74d90";
        assert_eq!(
            input(
                "issue.list",
                &["--status", "todo", "--status=done", "--limit", "5"]
            )
            .unwrap(),
            json!({"filter":{"status":["todo","done"]},"limit":5})
        );
        let update = [
            "--json",
            r#"{"patch":{"title":"a","body":"b"}}"#,
            id,
            "--expected",
            "3",
            "--title",
            "c",
            "--due-on",
            "null",
        ];
        assert_eq!(
            input("issue.update", &update).unwrap(),
            json!({"id":id,"expected":"3","patch":{"title":"c","body":"b","due_on":null}})
        );
        let created = input(
            "issue.create",
            &["--title", "x", "--note", "n", "--source-ref", "Z-1"],
        )
        .unwrap();
        assert_eq!(created["mode"], "commit");
        assert_eq!(created["evidence"], json!({"note":"n","source_ref":"Z-1"}));
        assert!(created["id"].is_string() && created.get("expected").is_none());
        assert_eq!(
            input("issue.get", &["Z-12"]).unwrap(),
            json!({"ref":"Z-12"})
        );
        assert_eq!(
            input("page.save", &["--slug", "a"]).unwrap()["expected"],
            "0"
        );
        assert!(
            input("page.save", &["--id", id])
                .unwrap()
                .get("expected")
                .is_none()
        );
        for bad in [
            &["--nope", "1"][..],
            &["--limit", "x"],
            &["a", "b"],
            &["--limit"],
            &["--json", "[]"],
        ] {
            assert!(input("issue.list", bad).is_err(), "{bad:?}");
        }
        let secret = r#"{"result":{"type":"credential","value":"s"}}"#;
        assert!(input("request.deliver", &["--json", secret]).is_err());
    }
    #[test]
    fn usage_covers_every_operation() {
        for op in zack_proto::OPERATIONS {
            assert!(usage(&op.spec()).contains("--json"), "{}", op.name);
        }
    }
    #[test]
    fn long_briefs_never_skip_changes() {
        let id = Id::nil();
        let brief = |changes| Brief {
            actor: id,
            through: Seq::from(9),
            open: vec![id; 40],
            unread: vec![id; 40],
            changes: vec!["Z-123456".parse().unwrap(); changes],
            more: false,
            lines: vec![],
        };
        let (text, through) = fit_brief(brief(10), Seq::from(4));
        assert!(text.len() < BRIEF_LIMIT && text.contains("\"more\":true"));
        assert_eq!(through, Seq::from(9));
        let (text, through) = fit_brief(brief(400), Seq::from(4));
        assert!(text.len() < BRIEF_LIMIT);
        assert_eq!(through, Seq::from(4));
    }
}
