use crate::screen::{ScreenListInput, ScreenListOutput, ScreenUseInput, ScreenUseOutput};
use crate::*;
use chrono::Datelike;
use schemars::JsonSchema;
use serde_json::{Map, Value, json};

pub struct Operation {
    pub name: &'static str,
    pub kind: OpKind,
    pub channel: OpChannel,
    /// Whether agents are told about it. What only a person may do, or only Zack's own programs
    /// call, works all the same.
    pub listed: bool,
    input: fn() -> Map<String, Value>,
    output: fn() -> Map<String, Value>,
    decode: fn(&[u8]) -> Result<Input, ErrorCode>,
    /// Checks a successful, non-staged response against this operation's output.
    pub accepts_reply: fn(&Value) -> bool,
}

pub(crate) fn schema<T: JsonSchema>() -> Map<String, Value> {
    let mut schema = schemars::schema_for!(T).to_value();
    let schema = schema.as_object_mut().unwrap();
    slim(schema);
    std::mem::take(schema)
}
/// Leaves out what tells a caller nothing: the dialect and the names of our types.
pub fn slim(schema: &mut Map<String, Value>) {
    schema.retain(|key, value| !(matches!(key.as_str(), "$schema" | "title") && value.is_string()));
    for value in schema.values_mut() {
        match value {
            Value::Object(inner) => slim(inner),
            Value::Array(all) => all
                .iter_mut()
                .filter_map(Value::as_object_mut)
                .for_each(slim),
            _ => {}
        }
    }
}
impl Operation {
    /// The tool that takes it over MCP. Private values never go that way.
    pub fn tool(&self) -> Option<&'static str> {
        match (self.channel, self.kind) {
            (OpChannel::Private, _) => None,
            (_, OpKind::Read) => Some("zack_read"),
            _ => Some("zack_write"),
        }
    }
    /// The fields it takes. A credential cannot be delivered over MCP.
    pub fn input(&self, mcp: bool) -> Map<String, Value> {
        match self.channel {
            OpChannel::Mixed if mcp => schema::<TextDeliveryInput>(),
            _ => (self.input)(),
        }
    }
    pub fn output(&self) -> Map<String, Value> {
        (self.output)()
    }
    /// The answer of `ops` about one operation. An agent sees a result when it gets it, so its
    /// schema only comes when asked for.
    pub fn told(&self, mcp: bool, output: bool) -> Value {
        let mut told = json!({"name":self.name,"kind":self.kind,"input":self.input(mcp)});
        if output {
            told["output"] = self.output().into();
        }
        told
    }
    /// Decode directly from the wire so duplicate fields are never collapsed.
    pub fn parse(&self, bytes: &[u8], private: bool) -> Result<Input, ErrorCode> {
        if self.channel == OpChannel::Private && !private {
            return Err(ErrorCode::Forbidden);
        }
        // Serde also accepts positional arrays for structs. Wire inputs are objects only.
        if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
            return Err(ErrorCode::InvalidInput);
        }
        let input = (self.decode)(bytes)?;
        if !private
            && matches!(&input,Input::RequestDeliver(v) if matches!(v.result,Delivery::Credential{..}))
        {
            return Err(ErrorCode::Forbidden);
        }
        input.validate()?;
        Ok(input)
    }
}

#[derive(JsonSchema, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct TextDeliveryInput {
    id: Id,
    expected: Rev,
    result: TextDelivery,
    evidence: Proof,
}
#[derive(JsonSchema, serde::Deserialize, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum TextDelivery {
    Text {
        #[schemars(length(max = 4000))]
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[schemars(with = "KeyRef")]
        key_ref: Option<KeyRef>,
    },
}

macro_rules! registry{
 ($($name:literal,$variant:ident,$input:ty,$output:ty,$kind:ident,$channel:ident,$listed:literal;)+)=>{
 pub enum Input{$($variant(Box<$input>),)+}
 pub static OPERATIONS:&[Operation]=&[$(Operation{
 name:$name,kind:Kind::$kind,channel:OpChannel::$channel,listed:$listed,
 input:schema::<$input>,output:schema::<$output>,
 accepts_reply:|value| matches!(<ApiReply<$output> as serde::Deserialize>::deserialize(value),Ok(ApiReply::Success{..})),
 decode:|bytes|serde_json::from_slice(bytes).map(Input::$variant).map_err(|_|ErrorCode::InvalidInput)
 },)+];
 impl Input{
 pub fn name(&self)->&'static str{match self{$(Self::$variant(_)=>$name,)+}}
 }
 };
}
registry! {
"prime",Prime,PrimeInput,PrimeOutput,Read,Public,true;
"ops",Ops,OpsInput,OpsOutput,Read,Public,true;
"search",Search,SearchInput,SearchOutput,Read,Public,true;
"directory",Directory,DirectoryInput,DirectoryOutput,Read,Public,true;
"session.beat",SessionBeat,SessionBeatInput,SessionBeatOutput,Write,Public,false;
"inbox.list",InboxList,InboxListInput,InboxListOutput,Read,Public,true;
"event.list",EventList,EventListInput,EventListOutput,Read,Public,true;
"event.undo",EventUndo,EventUndoInput,EventUndoOutput,Destructive,Public,true;
"project.list",ProjectList,ProjectListInput,ProjectListOutput,Read,Public,true;
"project.save",ProjectSave,ProjectSaveInput,ProjectSaveOutput,Write,Public,true;
"milestone.save",MilestoneSave,MilestoneSaveInput,MilestoneSaveOutput,Write,Public,true;
"cycle.save",CycleSave,CycleSaveInput,CycleSaveOutput,Write,Public,true;
"label.save",LabelSave,LabelSaveInput,LabelSaveOutput,Write,Public,true;
"view.save",ViewSave,ViewSaveInput,ViewSaveOutput,Write,Public,true;
"contact.list",ContactList,ContactListInput,ContactListOutput,Read,Public,true;
"contact.save",ContactSave,ContactSaveInput,ContactSaveOutput,Write,Public,true;
"note.save",NoteSave,NoteSaveInput,NoteSaveOutput,Write,Public,true;
"note.list",NoteList,NoteListInput,NoteListOutput,Read,Public,true;
"company.list",CompanyList,CompanyListInput,CompanyListOutput,Read,Public,true;
"company.save",CompanySave,CompanySaveInput,CompanySaveOutput,Write,Public,true;
"deal.list",DealList,DealListInput,DealListOutput,Read,Public,true;
"deal.save",DealSave,DealSaveInput,DealSaveOutput,Write,Public,true;
"crm.setup",CrmSetup,CrmSetupInput,CrmSetupOutput,Read,Public,true;
"crm.save",CrmSave,CrmSaveInput,CrmSaveOutput,Write,Public,true;
"crm.merge",CrmMerge,CrmMergeInput,CrmMergeOutput,Destructive,Public,true;
"crm.import",CrmImport,CrmImportInput,CrmImportOutput,Write,Public,false;
"time.list",TimeList,TimeListInput,TimeListOutput,Read,Public,true;
"time.save",TimeSave,TimeSaveInput,TimeSaveOutput,Write,Public,true;
"issue.list",IssueList,IssueListInput,IssueListOutput,Read,Public,true;
"issue.get",IssueGet,IssueGetInput,IssueGetOutput,Read,Public,true;
"issue.create",IssueCreate,IssueCreateInput,IssueCreateOutput,Write,Public,true;
"issue.update",IssueUpdate,IssueUpdateInput,IssueUpdateOutput,Write,Public,true;
"issue.transition",IssueTransition,IssueTransitionInput,IssueTransitionOutput,Write,Public,true;
"issue.relate",IssueRelate,IssueRelateInput,IssueRelateOutput,Write,Public,true;
"issue.comment",IssueComment,IssueCommentInput,IssueCommentOutput,Write,Public,true;
"talk.read",TalkRead,TalkReadInput,TalkReadOutput,Read,Public,true;
"proposal.list",ProposalList,ProposalListInput,ProposalListOutput,Read,Public,true;
"proposal.resolve",ProposalResolve,ProposalResolveInput,ProposalResolveOutput,Write,Public,false;
"page.get",PageGet,PageGetInput,PageGetOutput,Read,Public,true;
"page.save",PageSave,PageSaveInput,PageSaveOutput,Write,Public,true;
"page.history",PageHistory,PageHistoryInput,PageHistoryOutput,Read,Public,true;
"fact.list",FactList,FactListInput,FactListOutput,Read,Public,true;
"fact.record",FactRecord,FactRecordInput,FactRecordOutput,Write,Public,true;
"request.list",RequestList,RequestListInput,RequestListOutput,Read,Public,true;
"request.ask",RequestAsk,RequestAskInput,RequestAskOutput,Write,Public,true;
"request.handoff",RequestHandoff,RequestHandoffInput,RequestHandoffOutput,Write,Public,true;
"request.claim",RequestClaim,RequestClaimInput,RequestClaimOutput,Write,Public,true;
"request.answer",RequestAnswer,RequestAnswerInput,RequestAnswerOutput,Write,Public,true;
"request.deliver",RequestDeliver,RequestDeliverInput,RequestDeliverOutput,Write,Mixed,true;
"request.stop",RequestStop,RequestStopInput,RequestStopOutput,Destructive,Public,true;
"request.wait",RequestWait,RequestWaitInput,RequestWaitOutput,Read,Public,true;
"feedback.send",FeedbackSend,FeedbackSendInput,FeedbackSendOutput,Write,Public,true;
"key.list",KeyList,KeyListInput,KeyListOutput,Read,Public,true;
"key.get",KeyGet,KeyGetInput,KeyGetOutput,Read,Public,true;
"key.collection",KeyCollection,KeyCollectionInput,KeyCollectionOutput,Write,Public,true;
"key.set",KeySet,KeySetInput,KeySetOutput,Write,Private,false;
"key.request",KeyRequest,KeyRequestInput,KeyRequestOutput,Write,Public,true;
"key.grant",KeyGrant,KeyGrantInput,KeyGrantOutput,Write,Public,false;
"key.extend",KeyExtend,KeyExtendInput,KeyExtendOutput,Write,Public,false;
"key.revoke",KeyRevoke,KeyRevokeInput,KeyRevokeOutput,Destructive,Public,false;
"key.redeem",KeyRedeem,KeyRedeemInput,KeyRedeemOutput,Write,Private,false;
"key.ssh",KeySsh,KeySshInput,KeySshOutput,Write,Public,true;
"key.receive",KeyReceive,KeyReceiveInput,KeyReceiveOutput,Destructive,Private,false;
"saved.add",SavedAdd,SavedAddInput,SavedReceipt,Write,Public,true;
"saved.list",SavedList,SavedListInput,List<SavedChat>,Read,Public,true;
"saved.get",SavedGet,SavedGetInput,SavedGetOutput,Read,Public,true;
"saved.mark",SavedMark,SavedMarkInput,SavedReceipt,Write,Public,true;
"saved.redact",SavedRedact,SavedRedactInput,SavedRedactOutput,Write,Public,true;
"saved.delete",SavedDelete,SavedDeleteInput,SavedDeleteOutput,Destructive,Public,false;
"connector.list",ConnectorList,ConnectorListInput,ConnectorListOutput,Read,Public,true;
"connector.save",ConnectorSave,ConnectorSaveInput,ConnectorSaveOutput,Write,Public,false;
"tool.find",ToolFind,ToolFindInput,ToolFindOutput,Read,Public,true;
"tool.call",ToolCall,ToolCallInput,ToolCallOutput,Write,Public,true;
"file.find",FileFind,FileFindInput,FileFindOutput,Read,Public,true;
"file.read",FileRead,FileReadInput,FileReadOutput,Read,Public,true;
}

pub fn operation(name: &str) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|op| op.name == name)
}
/// Everything `ops` tells about: the operations, and those beside them that no `Input` holds.
pub fn described() -> impl Iterator<Item = &'static Operation> + Clone {
    offered(WebAccess::None)
}
/// The same, with those for the web that the server has.
pub fn offered(web: WebAccess) -> impl Iterator<Item = &'static Operation> + Clone {
    let web = WEB.iter().filter(move |op| match op.name {
        WEB_BROWSE => web >= WebAccess::Browses,
        _ => web >= WebAccess::Reads,
    });
    OPERATIONS.iter().chain(&BESIDE).chain(web)
}
/// What `/api/v1/op/<name>` takes.
pub fn callable(name: &str) -> Option<&'static Operation> {
    operation(name).or_else(|| web_operation(name))
}
pub fn web_operation(name: &str) -> Option<&'static Operation> {
    WEB.iter().find(|op| op.name == name)
}
/// Their answers come from strangers and touch no record, so no `Input` holds them either.
static WEB: [Operation; 3] = [
    Operation {
        name: WEB_SEARCH,
        kind: Kind::Read,
        channel: OpChannel::Public,
        listed: true,
        input: schema::<WebSearchInput>,
        output: schema::<WebOutput>,
        decode: |_| Err(ErrorCode::InvalidInput),
        accepts_reply: web_reply::<WebOutput>,
    },
    Operation {
        name: WEB_READ,
        kind: Kind::Read,
        channel: OpChannel::Public,
        listed: true,
        input: schema::<WebReadInput>,
        output: schema::<WebOutput>,
        decode: |_| Err(ErrorCode::InvalidInput),
        accepts_reply: web_reply::<WebOutput>,
    },
    // It can send a form, so it is a write, and a repeated one must not click twice.
    Operation {
        name: WEB_BROWSE,
        kind: Kind::Write,
        channel: OpChannel::Public,
        listed: true,
        input: schema::<WebBrowseInput>,
        output: schema::<WebBrowseOutput>,
        decode: |_| Err(ErrorCode::InvalidInput),
        accepts_reply: web_reply::<WebBrowseOutput>,
    },
];
fn web_reply<T: serde::de::DeserializeOwned>(value: &Value) -> bool {
    let reply = <ApiReply<T> as serde::Deserialize>::deserialize(value);
    matches!(reply, Ok(ApiReply::Success { .. }))
}
/// Its answer is a picture that no record holds.
const LOOKED: Operation = Operation {
    name: HELP_LOOK,
    kind: Kind::Read,
    channel: OpChannel::Public,
    listed: true,
    input: schema::<HelpLookInput>,
    output: schema::<HelpLookOutput>,
    decode: |_| Err(ErrorCode::InvalidInput),
    accepts_reply: |_| false,
};
/// Screens belong to the computers of a person, and `zack` goes there itself.
const LISTED: Operation = Operation {
    name: SCREEN_LIST,
    kind: Kind::Read,
    channel: OpChannel::Public,
    listed: true,
    input: schema::<ScreenListInput>,
    output: schema::<ScreenListOutput>,
    decode: |_| Err(ErrorCode::InvalidInput),
    accepts_reply: |_| false,
};
const USED: Operation = Operation {
    name: SCREEN_USE,
    kind: Kind::Destructive,
    channel: OpChannel::Public,
    listed: true,
    input: schema::<ScreenUseInput>,
    output: schema::<ScreenUseOutput>,
    decode: |_| Err(ErrorCode::InvalidInput),
    accepts_reply: |_| false,
};
static BESIDE: [Operation; 4] = [CALLED, LOOKED, LISTED, USED];
/// Its answer is a stream from somebody else and not a record, so no `Input` holds it.
const CALLED: Operation = Operation {
    name: KEY_CALL,
    kind: Kind::Destructive,
    channel: OpChannel::Public,
    listed: true,
    input: schema::<KeyCallInput>,
    output: schema::<KeyCallOutput>,
    decode: |_| Err(ErrorCode::InvalidInput),
    accepts_reply: |_| false,
};
/// Stands behind the names, where an agent is about to choose one and guess its fields.
const LOOK_FIRST: &str = "ops with {\"name\":\"issue.update\"} shows what one takes, so look before its first use. A new record has a UUID from you as its id and expected \"0\". A program gets a key with zack keys run collection/NAME -- command.";
/// Said where an agent chooses, because it would look for a stage and a next step on the person.
pub const CUSTOMER: &str = "A customer is a company or a person without one. Its stage is on its deal, its next step is an issue.";
/// The answer of `ops` to an agent: the names without those of parts that are `off`, or what one
/// operation takes. One of a part that is off is not there.
pub fn ops_for_agents(input: &OpsInput, web: WebAccess, off: &[parts::Part]) -> Option<Value> {
    let Some(name) = &input.name else {
        let names: Vec<_> = offered(web)
            .filter(|op| op.listed && input.kind.is_none_or(|kind| kind == op.kind))
            .filter(|op| parts::has(op.name, off))
            .map(|op| op.name)
            .collect();
        let next = match parts::has("contact.list", off) {
            true => format!("{LOOK_FIRST} {CUSTOMER}"),
            false => LOOK_FIRST.into(),
        };
        return Some(json!({ "names": names, "next": next }));
    };
    // Two operations take one of several things, and all of them at once are too much to read.
    let split = |op: &'static str| Some((op, name.strip_prefix(op)?.strip_prefix('.')?));
    let part = split("crm.save").or_else(|| split("crm.import"));
    let (name, part) = match part {
        Some((op, part)) => (op, Some(part)),
        None => (&**name, None),
    };
    let op = offered(web).find(|op| op.name == name && op.tool().is_some())?;
    if !parts::has(op.name, off) {
        return None;
    }
    let output = input.output == Some(true);
    if !["crm.save", "crm.import"].contains(&op.name) {
        let mut told = op.told(true, output);
        in_place(&mut told["input"]);
        return Some(told);
    }
    // Only the agent's guide is split. The operation and its wire format stay the same.
    let Some(part) = part else {
        if op.name == "crm.import" {
            return Some(json!({
                "name": op.name, "kind": op.kind,
                "parts": ["crm.import.start", "crm.import.rows", "crm.import.run"],
                "next": "Read ops with one of these names. Write crm.import with exactly that field, or with none to see the runs so far. The easier way is zack crm import FILE..."
            }));
        }
        return Some(json!({
            "name": op.name, "kind": op.kind,
            "parts": ["crm.save.field", "crm.save.pipeline", "crm.save.settings"],
            "next": "Read ops with one of these names. Write crm.save with exactly that field. It needs admin rights."
        }));
    };
    if op.name == "crm.import" {
        return import_part(op, part, output);
    }
    let mut field = match (part, output) {
        ("field", false) => schema::<FieldEdit>(),
        ("pipeline", false) => schema::<PipelineEdit>(),
        ("settings", false) => schema::<CrmSettingsEdit>(),
        ("field", true) => schema::<Field>(),
        ("pipeline", true) => schema::<Pipeline>(),
        ("settings", true) => schema::<CrmSettings>(),
        _ => return None,
    };
    let defs = field.remove("$defs");
    let mut shape = json!({"type":"object", "properties":{(part):field},
        "required":[part], "additionalProperties":false});
    if let Some(mut defs) = defs {
        // Keep the instructions on stages and moved, and the constraints of every nested type.
        if part == "pipeline" {
            compact(&mut defs);
        }
        shape["$defs"] = defs;
    }
    let side = if output { "output" } else { "input" };
    Some(json!({"name":op.name, "kind":op.kind, (side):shape}))
}

/// A type that is used once stands where it is used. That says the same in fewer words.
fn in_place(shape: &mut Value) {
    let Some(Value::Object(mut defs)) = shape.as_object_mut().and_then(|s| s.remove("$defs"))
    else {
        return;
    };
    let names: Vec<String> = defs.keys().cloned().collect();
    for name in names {
        let to = format!("#/$defs/{name}");
        let within = defs.get(&name).map_or(0, |def| uses(def, &to));
        let all = uses(shape, &to) + defs.values().map(|def| uses(def, &to)).sum::<usize>();
        if (within, all) != (0, 1) {
            continue;
        }
        if let Some(def) = defs.remove(&name) {
            put(shape, &to, &def);
            defs.values_mut().for_each(|other| put(other, &to, &def));
        }
    }
    if !defs.is_empty() {
        shape["$defs"] = defs.into();
    }
}
fn uses(value: &Value, to: &str) -> usize {
    match value {
        Value::Array(items) => items.iter().map(|v| uses(v, to)).sum(),
        Value::Object(fields) => {
            let here = fields.get("$ref").and_then(Value::as_str) == Some(to);
            usize::from(here) + fields.values().map(|v| uses(v, to)).sum::<usize>()
        }
        _ => 0,
    }
}
/// What stands beside the reference, like words about this one field, goes before the type's own.
fn put(value: &mut Value, to: &str, def: &Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| put(v, to, def)),
        Value::Object(fields) => {
            if fields.get("$ref").and_then(Value::as_str) == Some(to) {
                fields.remove("$ref");
                for (name, held) in def.as_object().into_iter().flatten() {
                    fields.entry(name.clone()).or_insert_with(|| held.clone());
                }
                return;
            }
            fields.values_mut().for_each(|v| put(v, to, def));
        }
        _ => {}
    }
}

/// Every part of an import answers with the runs.
fn import_part(op: &Operation, part: &str, output: bool) -> Option<Value> {
    let mut field = match part {
        "start" => schema::<ImportStart>(),
        "rows" => schema::<ImportRows>(),
        "run" => schema::<ImportRunStep>(),
        _ => return None,
    };
    if output {
        let mut shape = Value::Object(schema::<CrmImportOutput>());
        compact(&mut shape);
        shorter(&mut shape);
        return Some(json!({"name":op.name, "kind":op.kind, "output":shape}));
    }
    let defs = field.remove("$defs");
    let mut shape = json!({"type":"object", "properties":{(part):field},
        "required":[part], "additionalProperties":false});
    if let Some(defs) = defs {
        shape["$defs"] = defs;
    }
    Some(json!({"name":op.name, "kind":op.kind, "input":shape}))
}

/// Whoever reads an answer needs no limits of its numbers, and the words of a list in one piece.
fn shorter(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(shorter),
        Value::Object(fields) => {
            let number = fields.get("type").and_then(Value::as_str) == Some("integer");
            fields.retain(|name, held| match &**name {
                "minimum" | "maximum" => !number,
                "additionalProperties" => *held != Value::Bool(false),
                _ => true,
            });
            let words = |one: &Value| match (one.get("const"), one.get("enum")) {
                (Some(word), _) => Some(vec![word.clone()]),
                (None, Some(Value::Array(words))) => Some(words.clone()),
                _ => None,
            };
            let all = fields.get("oneOf").and_then(Value::as_array);
            let all: Option<Vec<_>> = all.and_then(|all| all.iter().map(words).collect());
            if let Some(all) = all {
                fields.remove("oneOf");
                fields.insert("enum".into(), all.concat().into());
            }
            fields.values_mut().for_each(shorter);
        }
        _ => {}
    }
}
fn compact(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(compact),
        Value::Object(fields) => {
            fields.remove("description");
            if matches!(
                fields.get("type").and_then(Value::as_str),
                Some("integer" | "number")
            ) {
                fields.remove("format");
            }
            fields.values_mut().for_each(compact);
        }
        _ => {}
    }
}

impl Input {
    pub fn validate(&self) -> Result<(), ErrorCode> {
        use Input::*;
        let limit = match self {
            Ops(v) => v.limit,
            Search(v) => v.limit,
            Directory(v) => v.limit,
            InboxList(v) => v.limit,
            EventList(v) => v.limit,
            ProjectList(v) => v.limit,
            ContactList(v) => v.limit,
            CompanyList(v) => v.limit,
            DealList(v) => v.limit,
            NoteList(v) => v.limit,
            SavedList(v) => v.limit,
            TimeList(v) => v.limit,
            IssueList(v) => v.limit,
            IssueGet(v) => v.limit,
            ProposalList(v) => v.limit,
            PageHistory(v) => v.limit,
            FactList(v) => v.limit,
            RequestList(v) => v.limit,
            RequestWait(v) => v.limit,
            KeyList(v) => v.limit,
            ConnectorList(v) => v.limit,
            _ => None,
        };
        if limit.is_some_and(|n| !(1..=100).contains(&n)) {
            return Err(ErrorCode::InvalidInput);
        }
        let existing_revision = match self {
            IssueUpdate(v) => Some(v.expected),
            SavedMark(v) => Some(v.expected),
            SavedRedact(v) => Some(v.expected),
            SavedDelete(v) => Some(v.expected),
            IssueTransition(v) => Some(v.expected),
            IssueRelate(v) => Some(v.expected),
            ProposalResolve(v) => Some(v.expected),
            RequestClaim(v) => Some(v.expected),
            RequestAnswer(v) => Some(v.expected),
            RequestDeliver(v) => Some(v.expected),
            RequestStop(v) => Some(v.expected),
            KeyGrant(v) => Some(v.expected),
            KeyExtend(v) => Some(v.expected),
            KeyRevoke(v) => Some(v.expected),
            KeyReceive(v) => Some(v.expected),
            _ => None,
        };
        if existing_revision == Some(Rev::ZERO) {
            return Err(ErrorCode::InvalidInput);
        }
        let evidence = match self {
            IssueCreate(v) => v.evidence.as_ref(),
            IssueUpdate(v) => v.evidence.as_ref(),
            IssueTransition(v) => v.evidence.as_ref(),
            IssueComment(v) => v.evidence.as_ref(),
            PageSave(v) => v.evidence.as_ref(),
            ProjectSave(v) => v.evidence.as_ref(),
            LabelSave(v) => v.evidence.as_ref(),
            RequestDeliver(v) => Some(&v.evidence),
            _ => None,
        };
        if evidence.is_some_and(|p| {
            p.note.trim().is_empty() || p.quote.as_ref().is_some_and(|q| q.trim().is_empty())
        }) {
            return Err(ErrorCode::InvalidInput);
        }
        let valid = match self {
            SavedAdd(v) => v.valid(),
            SavedMark(v) => v.valid(),
            SavedRedact(v) => {
                (1..=50).contains(&v.passages.len())
                    && v.passages.iter().all(|p| !p.expose().is_empty())
            }
            SavedList(v) => v
                .query
                .as_ref()
                .is_none_or(|s| !s.contains('\0') && s.chars().count() <= 4000),
            FactRecord(v) => v.valid_until.is_none_or(|t| t > v.valid_from),
            IssueRelate(v) => v.to != v.id,
            KeyRedeem(v) => crate::fsm::vault::valid_refs(&v.refs) && !v.leases.is_empty(),
            KeyCollection(v) => crate::types::slug(&v.slug, false),
            PageSave(v) if v.markdown.len() > 256 * 1024 => return Err(ErrorCode::TooLarge),
            ProjectSave(v) => v.side.is_none() || v.tier == Tier::Produkt,
            CycleSave(v) => v.start < v.end,
            NoteSave(v) => v.valid(),
            NoteList(v) => v.valid(),
            ContactList(v) => v.valid(),
            ContactSave(v) => v.valid(),
            CompanyList(v) => v.valid(),
            CompanySave(v) => v.valid(),
            DealList(v) => v.valid(),
            DealSave(v) => v.valid(),
            CrmSave(v) => v.valid(),
            CrmMerge(v) => v.keep != v.gone && v.of != CrmKind::Task,
            ViewSave(v) => v
                .customers
                .iter()
                .flatten()
                .all(|c| c.valid() && v.filter.is_empty()),
            CrmImport(v) => v.valid(),
            IssueCreate(v) => {
                crate::dto::task_valid(v.fields.about.as_ref(), v.fields.due_time.as_ref())
            }
            IssueUpdate(v) => crate::dto::task_valid(
                v.patch.about.as_ref().and_then(|a| a.as_ref()),
                v.patch.due_time.as_ref().and_then(|t| t.as_ref()),
            ),
            TimeList(v) => {
                !matches!((v.from, v.to), (Some(a), Some(b)) if b < a)
                    && v.company.as_ref().is_none_or(|c| c.chars().count() <= 160)
            }
            TimeSave(v) => v.valid(),
            RequestAsk(v) => {
                let plain = v.options.is_none() && !v.notice && !v.several;
                (v.open.is_empty() && v.call.is_none() || plain && v.open.len() <= 8)
                    && (v.open.is_empty() || v.call.is_none())
                    && v.options
                        .as_ref()
                        .is_none_or(|opts| opts.iter().all(|s| s.chars().count() <= 4000))
                    && v.recommended
                        .as_ref()
                        .is_none_or(|r| v.options.as_ref().is_some_and(|opts| opts.contains(r)))
            }
            RequestHandoff(v) => {
                (v.target.is_some() || v.capability.as_ref().is_some_and(|c| !c.trim().is_empty()))
                    && v.key_batch
                        .as_ref()
                        .is_none_or(|batch| crate::fsm::vault::valid_refs(&batch.refs))
            }
            RequestWait(v) => v.seconds.is_none_or(|s| s <= 12),
            ConnectorSave(v) => match (&v.provider, &v.config) {
                (Provider::Github, Config::Github { .. }) => true,
                (Provider::Slack, Config::Slack { events, .. }) => events.iter().all(|e| {
                    matches!(
                        e.as_str(),
                        "issue.assigned"
                            | "issue.review"
                            | "issue.done"
                            | "request.opened"
                            | "request.answered"
                    )
                }),
                _ => false,
            },
            PageSave(v) => crate::types::slug(&v.slug, true) && v.slug.len() <= 120,
            KeyRequest(v) => crate::fsm::vault::valid_refs(&v.refs),
            _ => true,
        };
        valid.then_some(()).ok_or(ErrorCode::InvalidInput)
    }
}
impl TimeSaveInput {
    fn valid(&self) -> bool {
        /// A name of the time zone database. Only the database knows whether there is such a zone.
        fn zone(name: &str) -> bool {
            (1..=64).contains(&name.len())
                && name.starts_with(|c: char| c.is_ascii_alphabetic())
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_+-/".contains(&c))
        }
        const MOST: u32 = 100_000_000;
        let money = |c: &str| c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase());
        let given = [
            self.entry.is_some(),
            self.project.is_some(),
            self.lock.is_some(),
            self.import.is_some(),
        ];
        given.iter().filter(|g| **g).count() == 1
            && self
                .entry
                .as_ref()
                .is_none_or(|e| e.zone.as_deref().is_none_or(zone))
            && self.project.as_ref().is_none_or(|p| {
                let short = |n: Option<Option<u32>>| n.flatten().is_none_or(|n| n <= MOST);
                short(p.rate_cents)
                    && short(p.budget_minutes)
                    && p.budget_minutes != Some(Some(0))
                    && p.currency.as_deref().is_none_or(money)
            })
            && self.lock.as_ref().is_none_or(|l| {
                let week = |from: Date| {
                    from.weekday() == chrono::Weekday::Mon && (l.until - from).num_days() == 6
                };
                match l.state {
                    None | Some(LockState::Settled) => {
                        l.note.is_none() && l.from.is_none_or(|from| from <= l.until)
                    }
                    Some(state) => {
                        l.person.is_some()
                            && l.from.is_some_and(week)
                            && (l.note.is_none() || state == LockState::Returned)
                    }
                }
            })
            && self.import.as_ref().is_none_or(|i| {
                zone(&i.zone)
                    && (1..=250).contains(&i.rows.len())
                    && i.rows.iter().all(|r| {
                        (1..=200).contains(&r.external_ref.chars().count())
                            // Where the clocks go back, a clock can show an earlier time at the end.
                            && (r.end >= r.start || i.clock == Some(true) && r.seconds.is_some())
                            && r.rate_cents.is_none_or(|c| c <= MOST)
                            && r.rate_cents.is_some() == r.currency.is_some()
                            && r.currency.as_deref().is_none_or(money)
                            && r.zone.as_deref().is_none_or(zone)
                    })
            })
    }
}
