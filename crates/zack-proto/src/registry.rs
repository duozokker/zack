use crate::*;
use schemars::JsonSchema;
use serde_json::{Map, Value};

pub struct Operation {
    pub name: &'static str,
    pub kind: OpKind,
    pub channel: OpChannel,
    pub group: Option<&'static str>,
    pub code_tool: Option<&'static str>,
    input: fn() -> Map<String, Value>,
    output: fn() -> Map<String, Value>,
    decode: fn(&[u8]) -> Result<Input, ErrorCode>,
    /// Checks a successful, non-staged response against this operation's output.
    pub accepts_reply: fn(&Value) -> bool,
}

fn schema<T: JsonSchema>() -> Map<String, Value> {
    schemars::schema_for!(T)
        .to_value()
        .as_object()
        .unwrap()
        .clone()
}
impl Operation {
    pub fn spec(&self) -> OpSpec {
        OpSpec {
            name: self.name.into(),
            kind: self.kind,
            channel: self.channel,
            group: self.group.map(str::to_owned),
            input_schema: (self.input)(),
            output_schema: (self.output)(),
        }
    }
    pub fn mcp_spec(&self) -> Option<OpSpec> {
        if self.channel == OpChannel::Private {
            return None;
        }
        let mut spec = self.spec();
        if self.channel == OpChannel::Mixed {
            spec.input_schema = schema::<TextDeliveryInput>();
        }
        Some(spec)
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
 ($($name:literal,$variant:ident,$input:ty,$output:ty,$kind:ident,$channel:ident,$group:expr,$tool:expr;)+)=>{
 pub enum Input{$($variant(Box<$input>),)+}
 pub static OPERATIONS:&[Operation]=&[$(Operation{
 name:$name,kind:Kind::$kind,channel:OpChannel::$channel,group:$group,code_tool:$tool,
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
"prime",Prime,PrimeInput,PrimeOutput,Read,Public,Some("zack_workspace"),Some("execute");
"ops",Ops,OpsInput,OpsOutput,Read,Public,Some("zack_workspace"),Some("execute");
"search",Search,SearchInput,SearchOutput,Read,Public,Some("zack_workspace"),Some("execute");
"directory",Directory,DirectoryInput,DirectoryOutput,Read,Public,Some("zack_workspace"),Some("execute");
"session.beat",SessionBeat,SessionBeatInput,SessionBeatOutput,Write,Public,Some("zack_workspace"),Some("apply");
"inbox.list",InboxList,InboxListInput,InboxListOutput,Read,Public,Some("zack_workspace"),Some("execute");
"event.list",EventList,EventListInput,EventListOutput,Read,Public,Some("zack_workspace"),Some("execute");
"event.undo",EventUndo,EventUndoInput,EventUndoOutput,Destructive,Public,Some("zack_workspace"),Some("apply");
"project.list",ProjectList,ProjectListInput,ProjectListOutput,Read,Public,Some("zack_project"),Some("execute");
"project.save",ProjectSave,ProjectSaveInput,ProjectSaveOutput,Write,Public,Some("zack_project"),Some("apply");
"milestone.save",MilestoneSave,MilestoneSaveInput,MilestoneSaveOutput,Write,Public,Some("zack_project"),Some("apply");
"cycle.save",CycleSave,CycleSaveInput,CycleSaveOutput,Write,Public,Some("zack_project"),Some("apply");
"label.save",LabelSave,LabelSaveInput,LabelSaveOutput,Write,Public,Some("zack_project"),Some("apply");
"view.save",ViewSave,ViewSaveInput,ViewSaveOutput,Write,Public,Some("zack_project"),Some("apply");
"contact.list",ContactList,ContactListInput,ContactListOutput,Read,Public,Some("zack_project"),Some("execute");
"contact.save",ContactSave,ContactSaveInput,ContactSaveOutput,Write,Public,Some("zack_project"),Some("apply");
"note.save",NoteSave,NoteSaveInput,NoteSaveOutput,Write,Public,Some("zack_project"),Some("apply");
"issue.list",IssueList,IssueListInput,IssueListOutput,Read,Public,Some("zack_issue"),Some("execute");
"issue.get",IssueGet,IssueGetInput,IssueGetOutput,Read,Public,Some("zack_issue"),Some("execute");
"issue.create",IssueCreate,IssueCreateInput,IssueCreateOutput,Write,Public,Some("zack_issue"),Some("apply");
"issue.update",IssueUpdate,IssueUpdateInput,IssueUpdateOutput,Write,Public,Some("zack_issue"),Some("apply");
"issue.transition",IssueTransition,IssueTransitionInput,IssueTransitionOutput,Write,Public,Some("zack_issue"),Some("apply");
"issue.relate",IssueRelate,IssueRelateInput,IssueRelateOutput,Write,Public,Some("zack_issue"),Some("apply");
"issue.comment",IssueComment,IssueCommentInput,IssueCommentOutput,Write,Public,Some("zack_issue"),Some("apply");
"proposal.list",ProposalList,ProposalListInput,ProposalListOutput,Read,Public,Some("zack_issue"),Some("execute");
"proposal.resolve",ProposalResolve,ProposalResolveInput,ProposalResolveOutput,Write,Public,Some("zack_issue"),Some("apply");
"page.get",PageGet,PageGetInput,PageGetOutput,Read,Public,Some("zack_memory"),Some("execute");
"page.save",PageSave,PageSaveInput,PageSaveOutput,Write,Public,Some("zack_memory"),Some("apply");
"page.history",PageHistory,PageHistoryInput,PageHistoryOutput,Read,Public,Some("zack_memory"),Some("execute");
"fact.list",FactList,FactListInput,FactListOutput,Read,Public,Some("zack_memory"),Some("execute");
"fact.record",FactRecord,FactRecordInput,FactRecordOutput,Write,Public,Some("zack_memory"),Some("apply");
"graph.get",GraphGet,GraphGetInput,GraphGetOutput,Read,Public,Some("zack_memory"),Some("execute");
"graph.link",GraphLink,GraphLinkInput,GraphLinkOutput,Write,Public,Some("zack_memory"),Some("apply");
"memory.embed",MemoryEmbed,MemoryEmbedInput,MemoryEmbedOutput,Write,Public,Some("zack_memory"),Some("apply");
"skill.export",SkillExport,SkillExportInput,SkillExportOutput,Read,Public,Some("zack_memory"),Some("execute");
"request.list",RequestList,RequestListInput,RequestListOutput,Read,Public,Some("zack_request"),Some("execute");
"request.ask",RequestAsk,RequestAskInput,RequestAskOutput,Write,Public,Some("zack_request"),Some("apply");
"request.handoff",RequestHandoff,RequestHandoffInput,RequestHandoffOutput,Write,Public,Some("zack_request"),Some("apply");
"request.claim",RequestClaim,RequestClaimInput,RequestClaimOutput,Write,Public,Some("zack_request"),Some("apply");
"request.answer",RequestAnswer,RequestAnswerInput,RequestAnswerOutput,Write,Public,Some("zack_request"),Some("apply");
"request.takeover",RequestTakeover,RequestTakeoverInput,RequestTakeoverOutput,Write,Public,Some("zack_request"),Some("apply");
"request.deliver",RequestDeliver,RequestDeliverInput,RequestDeliverOutput,Write,Mixed,Some("zack_request"),Some("apply");
"request.stop",RequestStop,RequestStopInput,RequestStopOutput,Destructive,Public,Some("zack_request"),Some("apply");
"request.wait",RequestWait,RequestWaitInput,RequestWaitOutput,Read,Public,Some("zack_request"),Some("execute");
"request.ack",RequestAck,RequestAckInput,RequestAckOutput,Write,Public,Some("zack_request"),Some("apply");
"key.list",KeyList,KeyListInput,KeyListOutput,Read,Public,Some("zack_key"),Some("execute");
"key.get",KeyGet,KeyGetInput,KeyGetOutput,Read,Public,Some("zack_key"),Some("execute");
"key.collection",KeyCollection,KeyCollectionInput,KeyCollectionOutput,Write,Public,Some("zack_key"),Some("apply");
"key.set",KeySet,KeySetInput,KeySetOutput,Write,Private,None,None;
"key.request",KeyRequest,KeyRequestInput,KeyRequestOutput,Write,Public,Some("zack_key"),Some("apply");
"key.grant",KeyGrant,KeyGrantInput,KeyGrantOutput,Write,Public,Some("zack_key"),Some("apply");
"key.extend",KeyExtend,KeyExtendInput,KeyExtendOutput,Write,Public,Some("zack_key"),Some("apply");
"key.revoke",KeyRevoke,KeyRevokeInput,KeyRevokeOutput,Destructive,Public,Some("zack_key"),Some("apply");
"key.redeem",KeyRedeem,KeyRedeemInput,KeyRedeemOutput,Write,Private,None,None;
"key.ssh",KeySsh,KeySshInput,KeySshOutput,Write,Public,Some("zack_key"),Some("apply");
"key.receive",KeyReceive,KeyReceiveInput,KeyReceiveOutput,Destructive,Private,None,None;
"connector.list",ConnectorList,ConnectorListInput,ConnectorListOutput,Read,Public,Some("zack_connector"),Some("execute");
"connector.save",ConnectorSave,ConnectorSaveInput,ConnectorSaveOutput,Write,Public,Some("zack_connector"),Some("apply");
}

pub fn operation(name: &str) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|op| op.name == name)
}
pub fn op_spec(name: &str) -> Option<OpSpec> {
    operation(name).map(Operation::spec)
}
pub fn list_ops(name: Option<&str>, kind: Option<Kind>, mcp: bool) -> Vec<OpSpec> {
    OPERATIONS
        .iter()
        .filter(|o| name.is_none_or(|n| n == o.name) && kind.is_none_or(|k| k == o.kind))
        .filter_map(|o| if mcp { o.mcp_spec() } else { Some(o.spec()) })
        .collect()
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
            IssueList(v) => v.limit,
            IssueGet(v) => v.limit,
            ProposalList(v) => v.limit,
            PageHistory(v) => v.limit,
            FactList(v) => v.limit,
            GraphGet(v) => v.limit,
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
            FactRecord(v) => v.valid_until.is_none_or(|t| t > v.valid_from),
            IssueRelate(v) => v.to != v.id,
            KeyRedeem(v) => crate::fsm::vault::valid_refs(&v.refs) && !v.leases.is_empty(),
            KeyCollection(v) => crate::types::slug(&v.slug, false),
            PageSave(v) if v.markdown.len() > 256 * 1024 => return Err(ErrorCode::TooLarge),
            ProjectSave(v) => v.side.is_none() || v.tier == Tier::Produkt,
            CycleSave(v) => v.start < v.end,
            NoteSave(v) => {
                let one = |a: &String| !a.trim().is_empty() && a.chars().count() <= 180;
                v.text.as_ref().is_none_or(|t| !t.trim().is_empty())
                    && v.attendees
                        .iter()
                        .flatten()
                        .all(|all| all.len() <= 50 && all.iter().all(one))
            }
            RequestAsk(v) => {
                v.options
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
            MemoryEmbed(v) => v.vector.valid(),
            Search(v) => v.vector.as_ref().is_none_or(Vector::valid),
            _ => true,
        };
        valid.then_some(()).ok_or(ErrorCode::InvalidInput)
    }
}
impl Vector {
    fn valid(&self) -> bool {
        (1..=4096).contains(&self.values.len())
            && self.values.iter().all(|x| x.is_finite())
            && self.values.iter().any(|x| *x != 0.)
    }
}
