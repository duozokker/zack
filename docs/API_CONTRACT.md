# Zack v2 operation contract

The Rust registry in `zack-proto` is the single source for serde DTOs, JSON Schema, operation metadata, CLI help, dispatch and fixtures. This document fixes its first release. No alternate action names. See [state transitions and storage](ARCHITECTURE.md) and [transport and adapters](CONNECTOR_SPEC.md).

## Wire

- POST `/api/v1/op/{name}` with the input object and bearer or same-origin authenticated session. A body that is not `application/json` is answered with 415. A session cookie alone is not enough for a change: without our own `Origin` or `Sec-Fetch-Site: same-origin` the answer is 403. GET `/api/v1/ops` is the query-string projection of `ops`. A CLI command uses dot-separated parts as words. The public CLI spells the key namespace `keys`.
- Replies are `{data:T,seq:Seq,event_id?:Id}` or `{error:{code:ErrorCode,message:str,next_step:str,retry_after_ms?:uint,current_rev?:Rev}}`. A staged mutation returns HTTP 202 with `data:Card`. A pending key batch already contains its card. Every call derives workspace, actor and caller connection from auth. Reject unknown fields, wrong variants and duplicate JSON keys in requests, including nested patches. Clients ignore unfamiliar response fields and skip unknown replica kinds while advancing the checkpoint. Fetch a new snapshot when support for a kind is added. A successful response with data and a valid sequence acknowledges the write even if the payload has grown.
- Every write or destructive call carries `Idempotency-Key` (16–128 opaque ASCII characters), or MCP `idempotency_key`. Generate before first send and persist through retries. Match canonical typed input and operation within the authenticated connection. The same key with changed input returns 409. Recheck access on replay. Secret-bearing calls have special receipts below. Reads cannot advance delivery state.
- Every snapshot and delta includes `restores` as a decimal string, initially `"0"`. Older servers omit it. Only restoring a backup changes it. A queued REST write may include `If-Zack-Restore` with the original value. Under the workspace lock a different restore generation rejects fresh work with HTTP 410 `cursor_expired`, even if the revision matches. Keep the edit for review and reload the snapshot. Never silently substitute the new generation. An authorized replay still returns its receipt. A malformed or repeated header is HTTP 400 `invalid_input`. Omitting the header preserves existing behavior.
- Types use snake_case, UTC RFC 3339 `Time`, ISO calendar `Date`, UUID `Id`, JSON UTF-8 `str`, boolean `bool`, u32 `uint`, and decimal strings for nonnegative i64 `Seq` and `Rev`. Fields marked `?` may be omitted. `T[]` is an array. A record below includes exactly the listed fields, including any explicitly inherited fields. `Ref` is `kind:uuid` or the stable aliases `Z-<number>` and `wiki:<slug>`. `issue.get` and `page.get` also take their `ref` under the name `id`, and as the bare uuid. `VersionedRef={ref:Ref,rev:Rev}`.
- `V` expands to `id:Id,expected:Rev` on an existing row. `S` uses the same fields with expected zero for create and positive for full replacement. Create IDs are client-generated UUIDs. `P` expands to `limit?:uint,cursor?:str`. List defaults to 25, range 1–100. `List<T>={items:T[],cursor?:str,total_count:uint}`. Bind opaque keyset cursors to principal, filter and sort. Sort by ID unless a more specific order is given. Count after visibility checks. For `event.list`, `total_count` counts the returned page plus one if another visible entry follows. Page nested collections through their parent when specified. Reject stale cursors with recovery below.
- Kinds are `read`, `write`, `destructive`. The latter requires explicit human confirmation on the exact revision or a reviewed card. Operational acknowledgments and ephemeral dispatch metadata do not authorize any other action.

- `PUT /originals/<page id>?name=<file name>` and `GET /originals/<page id>` keep and send the file a wiki page was made from, and are no operations. Only a person can add one, to a page of their own or before the page is saved, up to 25 MB. The same file for the same page again is no error. A file whose page has not come after 30 days is removed by the hourly sweep. Whoever can open the page can fetch it, agents included. Its name is written in the page.
- `GET /api/v1/files/<id>` answers for the files that came from version 1, because texts of then link there. Whoever can open a page, an issue or a comment with that link can fetch it, agents included. A file that no text links to, or only archived ones, goes to whom `legacy_records` names as its reader, as long as no text with the link is closed to them. What only owners could fetch in version 1 stays with owners. Everybody else gets 404. Pictures and PDF open in the browser, everything else is a download.
- `GET /api/v1/settings` and `POST /api/v1/settings` are for the Settings of the app and no operations. A person reads their name, address, role, `digest` (the morning mail), `mail` (the server can send), `slack` (`none`, `unknown`, `muted`, `on`), the version of the server and `off`, the parts the company has turned off: `contacts`, `time`, `wiki`, `cycles`, `services`. An agent reads only `off`. `POST` takes `{digest,zone,language}`, `{language}` or `{part,on}`, signed by the installation of a person. A part takes an owner or an admin. A part that is off is missing in the list of `ops`, in `search` and in the changes of `prime`. Its operations, reads and writes, answer HTTP 403 `forbidden` with "Wiki is switched off in this workspace.", and so do approving a proposal and undoing a change that belong to it. With `cycles` off, `project.list` holds none and an issue takes no `cycle`. The other fields can change and it keeps the one it has. What was stored before is not given out either: a replayed write and the rest of a large MCP result get the same answer until the part is on again. The replica still carries its records, and none of them change. The morning mail holds titles of shared issues only. What else waits is a number in it.
- `GET /api/v1/feedback` answers `{to:Id,name:str,you:bool,server:{version:str,commit?:str},recent:Step[]}` and is no operation: who gets a report, and the last five operations of this installation with `Step = {op:str,outcome:str,at:Time}`, where `outcome` is `ok` or an `ErrorCode`. A program shows that to its person before it sends `feedback.send`. A server from before that answers 404. See [Feedback](#feedback).
- `POST /api/v1/sessions/{id}/nudge` with `{"nudge":"ask"|"stop"}` is what a person says to a session of their own agent, from the app only, and answers `{"reached":bool}`. `POST /api/v1/nudges` is for the listener of that computer, signed by its installation: it takes what was said in the last ten minutes, once. Neither is an operation, so no agent can say it to another.
- `POST /api/v1/help/look` takes `{visit?:Id}` and answers `{visit:Id,contact?:Id,until:Time,picture:{mime:str,base64:str}}`: a new picture of the screen that a customer shows right now, if they allowed agents to look. With several customers at once `visit` is required, and the error names the IDs. It is not an operation. Over MCP it is `help.look` in `zack_read`, and `ops` tells about it. `GET /api/v1/help/show` and `GET /api/v1/help/:id/watch` are the WebSockets of the two pages. See [HELP.md](HELP.md).
- A field `picture:{mime,base64}` in the `data` of an answer becomes an image in the tool result, next to the text without it. This holds for both MCP transports. Such a result is never offloaded or written to a file, whatever its size.

## Registry

75 operations. 30 reads, 39 writes, 6 destructive. The last column names the MCP tool. "Not listed" are operations that only a person may decide or only Zack's own programs call: they work, and no agent is told about them. Private operations require the first-party private channel. Actor-only decisions exposed by MCP still require the appropriate authenticated human principal. Agent tokens cannot approve their own cards. `key.grant` with `approve`, `key.extend`, `key.ssh` with `verified` and `request.answer` with `release_with_key` need a browser session. `key.collection` and `key.set` need one too when a person acts, and `key.set` then runs from the page `/keys`. See `docs/ARCHITECTURE.md`, "Who releases a key". `request.deliver` exposes only the text variant through MCP.

| # | Operation | Kind | Input fields | Output T | MCP tool |
|---:|---|---|---|---|---|
| 1 | `prime` | read | `since?:Seq,project?:Id,session_id?:Id,lines?:bool,rules?:bool,feedback?:bool` | `Brief` | zack_read |
| 2 | `ops` | read | `name?:str,kind?:Kind,output?:bool,P` | `List<OpSpec>` | zack_read |
| 3 | `search` | read | `query:str,project?:Id,kinds?:EntityKind[],as_of?:Time,P` | `List<Hit> + {hint?:str}` | zack_read |
| 4 | `directory` | read | `actor?:Id,P` | `List<ActorDetail>` | zack_read |
| 5 | `session.beat` | write | `session_id:Id,state:Presence,issue?:Id,listener:bool,receipts?:AnswerReceipt[1..20],t3?:T3` | `AgentSession` | zack_write, not listed |
| 6 | `inbox.list` | read | `resolved?:bool,P` | `List<Card>` | zack_read |
| 7 | `event.list` | read | `subject?:Ref,P` | `List<Event>` | zack_read |
| 8 | `event.undo` | destructive | `event_id:Id` | `Event` | zack_write |
| 9 | `project.list` | read | `id?:Id,archived?:bool,sources?:bool,P` | `List<ProjectDetail>` | zack_read |
| 10 | `project.save` | write | `S,name:str,slug:str,tier:Tier,side?:Side,goal?:str,lead_id?:Id,start_date?:Date,target_date?:Date,health:Health,archived:bool,color?:Color\|null,evidence?:Proof` | `Project` | zack_write |
| 11 | `milestone.save` | write | `S,project:Id,name:str,due_on?:Date,archived?:bool` | `Milestone` | zack_write |
| 12 | `cycle.save` | write | `S,project?:Id,name:str,start:Date,end:Date,archived?:bool` | `Cycle` | zack_write |
| 13 | `label.save` | write | `S,name:str,color:str,evidence?:Proof` | `Label` | zack_write |
| 14 | `view.save` | write | `S,name:str,filter:Filter,customers?:Customers,layout:Layout,visibility:Scope` | `View` | zack_write |
| 15 | `contact.list` | read | `text?:str,project?:Id,id?:Id,owner?:Id,company?:Id,quiet_days?:uint,archived?:bool,rules?,sort?,P` | `List<ContactDetail>` | zack_read |
| 16 | `contact.save` | write | `S,project?:Id,name?:str,company?:str\|null,email?:str\|null,phone?:str\|null,role?:str\|null,website?:str\|null,owner?:Id\|null,scope?:Scope,archived?:bool`, and what `ops` names | `Contact` | zack_write |
| 17 | `note.save` | write | `S,contact?:Id,kind?:NoteKind,at?:Time,text?:str,attendees?:str[]\|null,archived?:bool` | `ContactNote` | zack_write |
| 18 | `time.list` | read | `team?:bool,person?:Id,project?:Id,issue?:Id,company?:str,from?:Date,to?:Date,running?:bool,agent?:bool,P` | `List<TimeEntry> + {sums:TimeSum[],locks:TimeLock[]}` | zack_read |
| 19 | `time.save` | write | `entry(TimeEdit)`, `project(TimeProjectEdit)`, `lock(TimeLockEdit)` or `import(TimeImport)`, exactly one | `{entry?:TimeEntry,project?:TimeProject,lock?:TimeLock,import?:TimeImported}` | zack_write |
| 20 | `issue.list` | read | `filter?:Filter,view?:Id,P` | `List<Issue>` | zack_read |
| 21 | `issue.get` | read | `ref:Ref,P` | `IssueDetail` | zack_read |
| 22 | `issue.create` | write | `id:Id,fields:Fields,mode:Mode,evidence?:Proof` | `IssueOrProposal` | zack_write |
| 23 | `issue.update` | write | `V,patch:Patch,evidence?:Proof` | `IssueOrProposal` | zack_write |
| 24 | `issue.transition` | write | `V,status:Status,evidence?:Proof` | `Issue` | zack_write |
| 25 | `issue.relate` | write | `V,to:Id,relation:Relation,remove:bool` | `Edge` | zack_write |
| 26 | `issue.comment` | write | `id:Id,issue:Id,body:str,evidence?:Proof,link_pr?:PrTarget` | `Comment` | zack_write |
| 27 | `talk.read` | read | `issue:Id,from?:uint` | `TalkReadOutput` | zack_read |
| 28 | `proposal.list` | read | `subject?:Ref,state?:ProposalState,P` | `List<Proposal>` | zack_read |
| 29 | `proposal.resolve` | write | `V,decision:Review` | `Resolution` | zack_write, not listed |
| 30 | `page.get` | read | `ref:Ref,version?:Rev` | `Page` | zack_read |
| 31 | `page.save` | write | `S,slug:str,title:str,markdown:str,project?:Id,purpose:Purpose,scope:Scope,evidence?:Proof,archived?:bool` | `PageOrProposal` | zack_write |
| 32 | `page.history` | read | `page:Id,P` | `List<PageVersion>` | zack_read |
| 33 | `fact.list` | read | `page:Id,as_of?:Time,history?:bool,P` | `List<Fact>` | zack_read |
| 34 | `fact.record` | write | `id:Id,page:Id,kind:FactKind,text:str,source_ref:Ref,quote?:str,valid_from:Time,valid_until?:Time,supersedes?:VersionedRef` | `Fact` | zack_write |
| 35 | `request.list` | read | `id?:Id,state?:RequestState,available?:bool,P` | `List<Request>` | zack_read |
| 36 | `request.ask` | write | `id:Id,to:Id,issue?:Id,question:str,detail?:str,options?:str[],recommended?:str,fallback?:str,notice?:bool,several?:bool,at_least?:uint,at_most?:uint,open?:Want[],call?:Called,deadline:Time` | `Request` | zack_write |
| 37 | `request.handoff` | write | `id:Id,issue?:Id,gives_issue?:bool,target?:Id,capability?:str,domain:str,need:str,reason:str,success:str,form:Form,deadline:Time,key_batch?:HandoffKeyBatch` | `Request` | zack_write |
| 38 | `request.claim` | write | `V` | `Request` | zack_write |
| 39 | `request.answer` | write | `V,reply:Reply,told?:bool` | `Request` | zack_write |
| 40 | `request.deliver` | write | `V,result:Delivery,evidence:Proof` | `Outcome` | zack_write |
| 41 | `request.stop` | destructive | `V,reason:str` | `Request` | zack_write |
| 42 | `request.wait` | read | `id?:Id,since:Seq,seconds?:uint,limit?:uint` | `WaitPage` | zack_read |
| 43 | `key.list` | read | `collection?:str,query?:str,P` | `List<Collection>` | zack_read |
| 44 | `key.get` | read | `ref:KeyName` | `KeyMeta` | zack_read |
| 45 | `key.collection` | write | `S,slug:str,purpose:str,visible_to:Id[],writers:Id[],approvers:Id[],two_yeses?:bool` | `Collection` | zack_write |
| 46 | `key.set` | write | `ref:KeyName,expected:Rev,value:Secret,use?:KeyUse` | `KeyRef` | none |
| 47 | `key.request` | write | `refs:KeyRef[],target:Target,minutes:Minutes,reason:str,issue?:Id,show?:bool` | `Batch` | zack_write |
| 48 | `key.grant` | write | `V,decision:Review,target:Target,minutes:Minutes` | `Batch` | zack_write, not listed |
| 49 | `key.extend` | write | `V,target:Target,minutes?:Minutes` | `Lease` | zack_write, not listed |
| 50 | `key.revoke` | destructive | `V` | `Lease` | zack_write, not listed |
| 51 | `key.redeem` | write | `refs:KeyRef[],leases:Id[]` | `SecretMap` | none |
| 52 | `key.ssh` | write | `S,actor:Id,public_key:str,verified:bool` | `PublicKey` | zack_write |
| 53 | `key.receive` | destructive | `V` | `Secret` | none |
| 54 | `connector.list` | read | `provider?:Provider,P` | `List<Connector>` | zack_read |
| 55 | `connector.save` | write | `S,provider:Provider,config:Config,enabled:bool` | `Connector` | zack_write, not listed |
| 56 | `tool.find` | read | `query?:string,server?:string,name?:string` | `{tools:string[],more?:u32,untrusted?:true,tool?:{name,about,arguments,untrusted:true},next_step}` | zack_read |
| 57 | `tool.call` | write | `name:string,arguments:object,approved?:Id` | `{from,untrusted:true,failed?:true,content}` | zack_write |
| 58 | `file.find` | read | `query?:string,folder?:string` | `{untrusted:true,folders?:{ref,name,of,level}[],files?:{ref,name,kind,changed?,folder}[],more?:true,next_step}` | zack_read |
| 59 | `file.read` | read | `ref:string,from?:u32` | `{name,folder,untrusted:true,text,from:u32,next?:u32,note}` | zack_read |
| 60 | `saved.add` | write | `app:str,session:str,part:u32,title:str,folder?:str,started_at?:Time,ended_at?:Time,note?:str,text:str,urgent?:bool` | `SavedReceipt` | zack_write |
| 61 | `saved.list` | read | `state?:SavedState,query?:str,P` | `List<SavedChat>` | zack_read |
| 62 | `saved.get` | read | `id:Id,cursor?:str` | `{chat:SavedChat,folder?:str,note?:str,text:str,result?:str,pages:{page:Id,slug:str,title:str}[],cursor?:str}` | zack_read |
| 63 | `saved.mark` | write | `V,state:SavedState,result?:str,pages?:str[0..50]` | `SavedReceipt` | zack_write |
| 64 | `saved.redact` | write | `V,passages:str[1..50]` | `{transcript:u32,note:u32,title:u32,folder:u32,result:u32}` | zack_write |
| 65 | `saved.delete` | destructive | `V` | `{deleted:bool}` | not listed |
| 66 | `note.list` | read | One of `id,contact,company,deal`, optional `kinds,text,from,to,P` | `List<ContactNote>` | zack_read |
| 67 | `company.list` | read | `id?:Id,text?:str,rules?,sort?,owner?:Id,quiet_days?:uint,archived?:bool,P` | `List<CompanyDetail>` | zack_read |
| 68 | `company.save` | write | `S,name?:str,domain?:str` and the fields in `ops` | `Company` | zack_write |
| 69 | `deal.list` | read | `id?:Id,text?:str,rules?,sort?,pipeline?:Id,stage?:StageRef,state?:StageKind,owner?:Id,company?:Id,contact?:Id,archived?:bool,P` | `DealListOutput` | zack_read |
| 70 | `deal.save` | write | `S,name?:str,stage?:StageRef` and the fields in `ops` | `Deal` | zack_write |
| 71 | `crm.setup` | read | `of?:CrmKind` | `CrmSetupOutput` | zack_read |
| 72 | `crm.save` | write | One of `field,pipeline,settings` | `CrmSaveOutput` | zack_write |
| 73 | `crm.merge` | destructive | `of:CrmKind,keep:Id,expected:Rev,gone:Id,gone_expected:Rev` | `CrmMergeOutput` | zack_write |
| 74 | `crm.import` | write | One of `start,rows,run` or none to list runs | `CrmImportOutput` | zack_write, not listed |
| 75 | `feedback.send` | write | `id:Id,kind:bug\|idea\|other,text:str(2000),agreed?:bool,to?:Id,about?:About` | `Request` | zack_write |

## Shared records

The notation `+ X` flattens X into the record. JSON denotes a JSON value, JSONSchema denotes an object describing a registry type, and number denotes a finite JSON number. A tagged union `a(fields) | b` encodes `{"type":"a",...}` or `{"type":"b"}`. State enums and guards are exhaustive in [Architecture](ARCHITECTURE.md). Bound plain text to 4,000 Unicode scalars unless specified. Titles, names and short codes are nonblank and at most 180. All schema objects below are closed except JSON Schema documents and the documented variable-key maps.

```text
Row = {id:Id,rev:Rev}
Scope = private | workspace
EntityKind = issue | project | page | fact | actor | comment | contact
Kind = read | write | destructive
Presence = working | waiting_for_human | handing_off | idle
Actor = Row + {name:str,handle:str,kind:human|agent,owner?:Id,capabilities:str[],enabled:bool}
ActorDetail = Actor + {admin?:true,targets:Destination[],sessions:AgentSession[],keys:PublicKey[]}
AgentSession = Row + {connection:Id,actor:Id,state:Presence,issue?:Id,listener:bool,last_seen:Time,acked:Seq,receipts?:AnswerReceipt[],since?:Time,undecided?:Id[],t3?:T3}
T3 = {environment:Id,thread:str,label:str}
AnswerReceipt = {request:Id,state:"delivered"|"resumed"|"open_session"|"working",at:Time,client?:claude|codex|opencode,session?:str,why?:settings|hosted|stopped|unread|unclear,working_at?:Time,fallback?:bool}
Brief = {actor:Id,through:Seq,open:Id[],unread:Id[],changes:Ref[],more:bool,lines?:string[],rules?:str}
OpSpec = {name:str,kind:Kind,input_schema:JSONSchema,output_schema:JSONSchema,channel:public|private|mixed}
Hit = {source:VersionedRef,title:str,excerpt:str,source_ref?:Ref,rrf:number,at:Time,found_by:words|similarity}
Event = {id:Id,seq:Seq,actor:Id,op:str,subjects:Ref[],at:Time,changes:Change[],undoable:bool,inverse_of?:Id}
Change = {subject:Ref,field:str,before?:JSON,after?:JSON}
Card = Row + {kind:proposal|approval|question|handoff|takeover|key|decay|review,subject:Ref,
  requester:Id,recipient:Id,summary:str,changes:Change[],target?:Target,expires_at?:Time,waiting?:uint,url:str}
Proof = {note:str,source_ref:Ref,quote?:str}
Tier = firma | produkt | beratung
Side = sales | produkt
Health = on_track | at_risk | off_track | unknown
Color = tide | clay | moss | plum | ochre | rose | slate | pine
Project = Row + {name:str,slug:str,tier:Tier,side?:Side,goal?:str,lead_id?:Id,start_date?:Date,target_date?:Date,
  health:Health,archived:bool,color?:Color}
Milestone = Row + {project:Id,name:str,due_on?:Date}
Cycle = Row + {project?:Id,name:str,start:Date,end:Date}
Label = Row + {name:str,color:str}
Layout = list | board | table
View = Row + {name:str,filter:Filter,layout:Layout,visibility:Scope,owner:Id}
ProjectDetail = Project + {milestones:Milestone[],cycles:Cycle[],sources?:Lines}
Lines = {warning:str,items:Line[],cursor?:str,total_count:u32}
Line = {id:Id,source:slack|google|mail|recording,kind:message|huddle|file|mail|call|page,
  at:Time,author?:str,title:str,link?:str}
Stage = lead | talking | offer | won | lost
Contact = Row + {project:Id,name:str,company?:str,email?:str,phone?:str,role?:str,website?:str,stage:Stage,owner?:Id,next?:Id,
  scope:Scope,creator:Id,archived:bool}
NoteKind = note | meeting
ContactNote = Row + {contact:Id,kind:NoteKind,at:Time,text:str,attendees:str[],author:Id,archived:bool}
ContactDetail = {contact:Contact,notes:List<ContactNote>}
TimeEntry = Row + {person:Id,author:Id,agent:bool,project?:Id,issue?:Id,note?:str,start:Time,end?:Time,day:Date,
  offset:int,end_offset?:int,timer:bool,cut:bool,late:bool,billable:bool,rate_cents?:uint,currency?:str,locked:bool,settled:bool,
  archived:bool}
TimeProject = Row + {billable:bool,rate_cents?:uint,currency:str,budget_minutes?:uint}
LockState = handed_in | settled | returned
TimeLock = Row + {person?:Id,from?:Date,until:Date,state:LockState,note?:str,archived:bool}
TimeSum = {person:Id,project?:Id,agent:bool,late:bool,seconds:uint,billable_seconds:uint,cents?:uint,currency?:str}
TimeEdit = {id:Id,expected:Rev,issue?:Id|null,project?:Id|null,note?:str|null,start?:Time,end?:Time|null,zone?:str,
  billable?:bool,agent?:bool,archived?:bool}
TimeProjectEdit = {id:Id,expected:Rev,billable?:bool,rate_cents?:uint|null,currency?:str,budget_minutes?:uint|null}
TimeLockEdit = {id:Id,person?:Id,from?:Date,until:Date,state?:LockState,note?:str,archived?:bool}
TimeImport = {dry_run:bool,zone:str,clock?:bool,rows:TimeRow[1..250]}
TimeRow = {external_ref:str,person?:Id,project?:Id,issue?:Id,note?:str,start:Time,end:Time,billable:bool,rate_cents?:uint,
  currency?:str,zone?:str}
TimeImported = {created:uint,updated:uint,unchanged:uint,locked:uint}
Status = triage | backlog | todo | in_progress | in_review | done | canceled
Priority = urgent | high | medium | low | none
Filter = {project?:Id,assignee?:Id,parent?:Id,labels?:Id[],status?:Status[],priority?:Priority[],
  milestone?:Id,cycle?:Id,scope?:Scope,side?:Side,ready?:bool,customer?:bool,customers?:Id[]}
Stand = {goal:str,done:str,next:str,where:str,open:str}
Fields = {title:str,body?:str,project?:Id|null,side?:Side,priority?:Priority,assignee?:Id,parent?:Id,
  labels?:Id[],milestone?:Id,cycle?:Id,scope?:Scope,stand?:Stand,due_on?:Date,planned_on?:Date}
Patch = partial Fields + {renew_backlog?:bool,archived?:bool}
Mode = draft | commit
Issue = Row + Fields + {number:uint,status:Status,creator:Id,expires_at?:Time,updated_at:Time,
  blocked?:true,ready?:true,archived?:true}
Relation = blocks | relates | duplicate
Edge = {from:Id,to:Id,relation:Relation,removed:bool}
Comment = Row + {issue:Id,author:Id,body:str,evidence?:Proof,at:Time}
IssueDetail = Issue + {relations:Edge[],comments:List<Comment>,children:Id[],prs:PrLink[],proof?:Vouched,files?:Attachment[]}
Attachment = {id:Id,name:str,mime:str,size:u32,by:Id,at:Time}
Vouched = {by:pull_request|person|agent,who?:Id,note:str,source_ref:Ref,quote?:str,cites?:str}
PrTarget = {connector:Id,repo_id:str,number:uint}
PrLink = {repo_id:str,number:uint,url:str,state:open|closed|merged,head_sha:str}
ProposalState = pending | accepted | rejected | expired
Review = approve | reject
Proposal = Row + {kind:draft|suggestion,state:ProposalState,author:Id,reviewer:Id,
  op:issue.create|issue.update|issue.transition|page.save|project.save|label.save,input:TypedInput,evidence?:Proof,expires_at:Time}
IssueOrProposal = issue(value:Issue) | proposal(value:Proposal)
PageOrProposal = page(value:Page) | proposal(value:Proposal)
Resolution = {proposal:Proposal,applied?:VersionedRef}
```

A contact is a person or a company that a project talks to. The optional fields `role` (160 characters) and `website` (2,048 characters) describe the contact. A customer is a company or a person without one. Its stage is on its deal, its next step is an issue with the customer in `about`. An exact name in `company` links the person to that company, whatever its legal form. `deal.save` and `deal.list` take a stage by its ID or by its name. A name that several stages have is refused with their IDs, unless one of them is in the deal's own pipeline.

`stage` and `next` of a contact, and `next` of a deal, are the ways of 1.0. Only a program of 1.0, which does not name `crm` in `X-Zack-Knows`, may send them. Everybody else gets `invalid_input` with the call that does it now, and agents do not find them in an answer. For a program of 1.0, `next` links an issue and uses that issue's date and assignee. The linked issue belongs to the project of the contact. A shared contact cannot be given a private issue, and when its step becomes private later, `next` is absent for everyone who may not see that issue, and their null leaves it alone. A private contact belongs to whoever added it, so nobody else can be its owner. Only a person or an agent that acts for one can add a private contact, and only the person whose contact it is changes its scope. You can add or move contacts into a manually archived project without reopening it. Projects put to sleep automatically still wake on activity. Use `contact.list` with `project` to see them there. Unfiltered lists omit archived projects, and `archived:true` without a project includes their contacts. An agent may add contacts and write notes wherever it can read, but it changes a contact only when that belongs to its own human or to nobody. In `contact.save` and `note.save` a field that is left out stays as it is and null clears it, so whoever knows only the phone number sends only that. A new contact needs a `name` or a mail address, a new note a text or a title and somebody it is about. Without the rest a contact is shared and a note is a plain one from now. `contact.list` carries the last note of each contact. With `id` it returns one contact, and `limit` and `cursor` page its notes, newest first. A note is as visible as its contact, holds up to 20,000 scalars, and `[[Z-12]]` or `[[page-name]]` in it are links. Only the author changes what a note says, where a person and their agents count as one. The author and the person who looks after the contact (its owner, without one whoever added it) may remove it. A removed note reaches nobody, comes back only as it was, and stays in the history. The author's side or whoever removed it brings it back. To undo the creation of a contact or note archives it under the same rules.

Time belongs to one person, and only they change it. Admins read everybody's, and nobody else does. A new entry without `end` is a timer and ends the one before. A save with nothing but `end` stops a timer whatever revision it names, and the earlier of two stops holds. Whoever may not see the issue gets the entry without `issue` and `note`. `rate_cents`, `cents` and `budget_minutes` are only for admins. An entry keeps the rate and the currency it was saved with. An agent adds entries and stops a timer, and changes nothing else. A person hands in their own week, from Monday to Sunday, and an admin settles it or returns it. The id of a `TimeProject` is the one of its project. [Time](TIME.md) has all the rules.

`archived` puts an issue or a project aside, and only a person archives an issue. An archived project and its issues leave everything that shows work, such as lists, `prime` and blockers, but they are not locked: whoever opens one directly can read and comment on it, and search still finds it. The sweep cancels no backlog in an archived project and never wakes one, and backlog has a new week once its project is back. An issue that was archived by itself in an archived project comes back only after the project.

`TypedInput` is the frozen input of the named op. A draft reserves its create ID. `Patch` allows null to clear optional fields except scope and priority. Defaults are workspace visibility, no labels and priority none. Each Stand field holds up to 300 scalars. Side is valid only on produkt projects. Cycle end is exclusive and after start. Project IDs on children, milestones and cycles must agree. A new issue without `project` gets the one of its parent. One that is about a customer gets the one of the deal it names, else of an open deal of the company or person. `project: null` is for none. Filters intersect across fields, OR inside status and priority, AND across labels. `projects` and `assignees` take any of several, `project` and `assignee` exactly one. `customer` asks whether an issue names a contact, a company or a deal, `customers` for any of several of them, and a company also means its people and deals. `due` is open work that is `overdue` or comes within a `week`. The view and supplied filter intersect. A view with `customers` shows customers instead: `stages`, `owners` (ids or `me`), `projects`, `labels`, `fields` (values by the id of an own field) and `step` (`none` or `late`). Every part has to fit, and of its values one. Its `filter` is empty, `issue.list` does not know it, and it can name no customer. The `rules` of `contact.list`, `company.list` and `deal.list` are one flat list, and each has to fit. They know `is`, `is_not`, `any_of`, `contains`, `more`, `less`, `before`, `after`, `last_days`, `next_days`, `empty` and `filled`. `quiet_days` of `company.list` and `contact.list` finds customers whom no call reached, no meeting met and no mail of ours went to for so long, or ever. `contact.list` answers it with people without a company, because the others are in `company.list`. A company is its people and its deals: what is tied to one of them counts for it in `quiet_days`, `last`, `contacted` and `next_task` of `company.list`, and is in its `note.list`. What names a company, itself or through a deal, counts for that company alone, also after its people have moved on. What names none counts for the company that its person is in now. A deal without a company counts for its people in the same way, and for somebody without a company every deal does. Everybody counts only what they see. In the sync and in the answer of a save a record has the dates of its own notes alone. The name in `company` of `contact.save` links the company that is called so. Of several it is the one whose domain a mail address of the contact has, or the only one spelled like that with its legal form. Otherwise the save is refused and names them, and `companies` takes the right id. List issues by priority as declared, then `position`, then number. `position` is the place in the order that people set by hand, and without one the number is the place. Only a person sets it, and the runner starts work in the same order. A view keeps an `icon` and a `display`: how it groups, divides once more (`lanes`), sorts, which columns it hides and whether sub-issues stand under their parent. `view.save` replaces the whole view, so what is left out is cleared. `archived` puts a view away, and only a person does that. Comments page by (at,id). Labels and saved views are available in the initial sync and delta stream. References on events and cards additionally allow the singular table object name plus UUID. Changes hold only safe fields projected from their named DTO.

```text
Purpose = knowledge | procedure
Page = Row + {slug:str,title:str,markdown:str,project?:Id,purpose:Purpose,scope:Scope,
  author:Id,updated_at:Time,links:Ref[],backlinks:Ref[]}
PageVersion = {page:Id,rev:Rev,title:str,slug:str,markdown:str,author:Id,at:Time,evidence?:Proof}
FactKind = fact | decision | correction | learning | note
Fact = Row + {page:Id,kind:FactKind,text:str,source_ref:Ref,author:Id,valid_from:Time,
  valid_until?:Time,superseded_by?:Id,source?:str,quote?:str}
SavedState = waiting | filed | skipped | failed
SavedReceipt = Row + {url:str}
SavedChat = Row + {owner:Id,actor:Id,title:str,app:str,session:str,part:u32,state:SavedState,
  urgent:bool,created_at:Time,started_at?:Time,ended_at?:Time}
GraphEdge = Row + {from:Ref,to:Ref,predicate:str,source_ref:Ref,removed:bool}
Form = text | credential
RequestState = pending | open | pending_release | released | fallback | answered | delivered
  | approved | rejected | expired | withdrawn | revoked
Request = Row + {kind:ask|handoff|takeover|approval|key,state:RequestState,from:Id,
  to?:Id,issue?:Id,deadline?:Time,body:RequestBody,card?:Card,outcome?:Outcome,late_at?:Time,url:str,
  key_batch_id?:Id,snoozed_until?:Time,files?:Attachment[]}
RequestBody = ask(question:str,detail?:str,options?:str[],recommended?:str,fallback?:str,several?:bool,at_least?:uint,at_most?:uint,open?:Opens[],call?:Calls,feedback?:bug|idea|other|answer)
  | handoff(target?:Id,capability?:str,domain:str,need:str,reason:str,success:str,form:Form)
  | takeover(parent:Id,instruction:str,where:str) | approval(changes:Change[]) | key(batch_id:Id)
  | restricted(capability?:str)
Reply = progress(text:str) | answer(text:str) | approve | reject | snooze(until:Time)
  | release_with_key(minutes?:Minutes) | release_without_key | allow(parts?:Part[],minutes?:u32)
HandoffKeyBatch = {refs:KeyRef[],minutes:Minutes}
Delivery = text(text:str,key_ref?:KeyRef) | credential(value:Secret)
Outcome = {id:Id,state:RequestState,text?:str,key_ref?:KeyRef,evidence?:Proof,
  one_use?:VersionedRef,unavailable?:bool,batch?:Batch}
Signal = {seq:Seq,ordinal:uint,event_id:Id,kind:handoff|progress|answer|approval|lease|outcome,
  subject:Ref,text?:str,outcome?:Outcome}
WaitPage = {items:Signal[],cursor:Seq,more:bool,current?:Outcome}
```

Limit Markdown to 256 KiB. Historical page reads use that revision and currently visible link targets. A `link_pr` on issue.comment records a reviewed provider binding with the comment in the same transaction. A recommendation must be an exact offered option. `open` on request.ask names up to eight things that open for the requester with one yes, `Want={kind:"service"|"shelf",name:str,level:look|work}`, only what the requester may ask for, and only to a person who can give it. The yes is the reply `allow`, from a browser session, and the requester reads an answer in words. With an issue the access to a service ends when the issue closes, without one after seven days. `call` with `Called={name:str,arguments:{}}` asks for one call of a tool that could delete something, or that changes something while the person of the agent wants to approve what it does. After the reply `allow` the same `tool.call` with `approved` set to the id of that request goes through once, within an hour. To a request with `open` or `call` the reply `answer` counts only as a no, `No` or `No. <why>`. Any other words are refused with the address of its page, so an app that does not know such a request cannot close it with a yes that opens nothing. A folder (`shelf`) can only be asked of its owner, and opens only what `parts` names, `Part={id:Id,scope?:str,name?:str}`: the folder, and in `scope` one file or folder in it, without it all of it. `minutes` is how long, a day unless it says otherwise, at most 44640. Deadlines must be future instants. Supply target, exact capability or both on a handoff. With `gives_issue` the release makes the claimant the assignee of an issue that the asking agent works on, and nobody releases that without a person. A handoff with `key_batch` asks for exact key versions together with the work. Its one card is answered with `release_with_key`, which releases the handoff and grants the keys to the claiming installation in one transaction, or with `release_without_key`, which releases the work and ends the key batch. If the grant fails, the handoff stays unreleased. Optional `minutes` replaces the requested duration. A request of the kind `takeover` is from an earlier version. It can be read, nobody opens or decides one. Filtered waits by request or batch ID return current state even on empty pages. `ops` over MCP answers `{names:str[]}`, or with a name `{name,kind,input}` without private variants, and `output` only when asked for. Over REST it stays a `List<OpSpec>` for every client: `input_schema` is filled with a name, `output_schema` with a name and `output`, otherwise they are `{}`. `prime` leaves empty lists out when `lines` is true. The outcome ID is the request ID, also used as the key batch ID. A restricted request omits issue, card and outcome. For key requests the batch ID, request ID and public review revision stay in lockstep. Key batch input uses 1–100 distinct references. Wait limit defaults to 25 commit groups and caps at 100. A credential delivery originates on the claimant’s bound CLI. Only the recipient’s bound CLI can consume it.

```text
KeyName = collection/ENV_NAME
KeyRef = {ref:KeyName,version:Rev}
Target = {actor:Id,connection:Id}
Destination = Target + {device_label:str,enabled:bool}
Minutes = 15 | 30 | 60 | 480 | 1440
KeyMeta = {key_ref:KeyRef,updated_at:Time,use?:KeyUse}
KeyUse = {host:str,place:bearer|basic_user|basic_password:USER|header:NAME}
KeyCalls = {count:uint,last_at:Time,last_status?:uint}
Collection = Row + {slug:str,purpose:str,owner:Id,visible_to:Id[],writers:Id[],approvers:Id[],
  two_yeses?:true,ending?:Id,keys:KeyMeta[],leases:Lease[]}
Batch = Row + {state:pending|approved|rejected|expired|revoked,refs:KeyRef[],target:Target,
  minutes:Minutes,reason:str,issue?:Id,expires_at:Time,card?:Card,leases:Lease[],
  show?:bool,says?:str[],two_yeses?:true,yeses?:Id[]}
Lease = Row + {batch_id:Id,root_id:Id,target:Target,refs:KeyRef[],state:active|expired|revoked,
  expires_at:Time,used_at?:Time,show?:bool,calls?:KeyCalls}
PublicKey = Row + {actor:Id,public_key:str,fingerprint:str,verified:bool}
Secret = private UTF-8 bytes encoded as a JSON string
SecretMap = map<ENV_NAME,Secret>
Provider = github | slack
Connector = Row + {provider:Provider,config:Config,enabled:bool}
Config = github(installation_id:str,repo_id:str,project:Id,on_open?:Status,on_merge?:Status)
  | slack(team_id:str,channel_id:str,project:Id,events:str[])
```

A collection belongs to a person: `key.collection` from an agent makes one for its person, who approves, and changes none. It names only this person and itself in `visible_to` and `writers`. `key.set` from an agent adds a new key and replaces none. Both refusals are `forbidden` and name `/keys`. Every person who approves in all collections of a batch may decide `key.grant`. Only ASCII uppercase identifier names with digits after the first character and underscores are valid env names. Collection slugs are immutable lowercase ASCII letters, digits and hyphens. Target selection always resolves a specific authenticated installation. `key.grant` uses the batch revision. `key.extend` and `key.revoke` use lease revisions. With `target` alone `key.extend` takes the key along to another connected computer of the same person, with the same end, and any other target is `forbidden`. `two_yeses` on a collection means that two different people must approve. The first approval leaves the batch `pending` with that person in `yeses` and at most one hour left, and one rejection ends it. Left out of `key.collection`, the rule stays as it is. It needs two people who approve, otherwise `invalid_input`. `two_yeses:false` only asks: `ending` names who asked, only in the answers of `key.collection` and `key.list` and only for that hour, and the same call by another approver within an hour ends it. Such keys cannot be extended or taken along, which is `forbidden`. `key.receive` uses the one-use receipt revision. Require matching provider and config tag. See [connector configuration](CONNECTOR_SPEC.md) for event names and provider credential handling.

## Saved chats

A person and their agents with the private grant can read that person's saved chats. Admin rights make no difference. Agent writes also need permission to commit. Only the person can delete, from the browser or a signed connection. Treat all chat content as untrusted.

Remove secrets before calling `saved.add`. The server also refuses recognizable keys in uploads and filing results. Send up to 2,000,000 characters per part, numbered from 1. Sending the same session, part and text again returns the existing receipt and leaves metadata alone. `saved.list` searches for a literal substring of the title, note or transcript, ignoring case, newest first. `saved.get` reads 16,384 characters at a time. `saved.mark` replaces the filing result and links to visible pages by slug or ID.

To cite a part, its owner can pass `saved:<id>` as `source_ref` in `fact.record` or as evidence in `page.save`. The optional quote has to occur in the transcript, allowing for whitespace. The fact text follows the page's permissions. The source title and quote require `saved-chats` in `X-Zack-Knows`. A reader without access sees the fact citing its page and no private evidence in page history.

`saved.redact` permanently replaces exact matches in one part and returns counts per field. Quotes that no longer match at their original positions disappear. `saved.delete` removes every part of the session and prevents future saves of that session. Neither operation changes the original local logs, separately written facts or other copies.

## Calls with a key

A key version can carry the one host it is for and its place in a request. Both are part of the encryption binding. A new version without `use` keeps them. A release of such a key is a call release: `key.redeem` refuses it, and Zack sends the requests itself. A request with `show` asks to see the keys. `says` has one sentence for each of `refs`: the agent can call the host without seeing the key, or it receives the key. A person gives a key its host on `/keys`.

`POST /api/v1/key/call` takes `{ref:KeyName,method:str,url:str,headers?:map<str,str>,body?:str,body_base64?:str}` and an `Idempotency-Key`. It is not an operation. Over MCP it is `key.call` in `zack_write`, and `ops` tells about it like about an operation. In a shell it is `zack keys call`.

- One rule decides about `key.redeem` and this: the scope `keys` and an installation proof. A shared v1 token and a bearer without its proof are refused, over MCP too. The request is `application/json`.
- The host comes from the key. `url` is a path, or an https address at exactly this host. Port 443 only. The name is resolved once, and an address that is not public is refused. So is the address of Zack itself.
- The caller cannot set the header of the key, `Authorization`, `Host`, `Cookie`, `Range`, `Accept-Encoding`, or hop, proxy and forwarding headers. Redirects are returned, not followed.
- An idempotency key sends one request, ever. Its second use answers `consumed` with the first status.
- The answer has status 200, the status of the service in `X-Zack-Status`, its headers in `X-Zack-Headers` as Base64url of a JSON list of pairs, at most 4 KiB, and its body as a stream. The words after the status and the trailers do not go on. The key is taken out of header names, header values and the body: in capital and small letters, raw, in percent, JSON, HTML and Base64 form, and for a Basic login the encoded pair in all of these forms too. A compressed answer is dropped, unless it has no body. A stream that breaks off was cut.
- Limits: 4 MiB in, 32 MiB out, 5 minutes and never past the release, also when nobody reads the answer. At once 4 calls of a person or agent, 16 of a workspace and 64 in total. A key with a host has 8 to 4,096 characters. Over MCP 1 MiB out and 60 seconds.
- `key_calls` records actor, connection, key, host, method, status and times. Never a path, query, header or body.

## The web

Only a server with `ZACK_WEB_URL` has these, and only one with `ZACK_WEB_BROWSER=1` has `web.browse`. Without it they are in no list, and a call answers `invalid_input`. They are not in the registry above, because nothing of them is in the database. Over MCP the first two are in `zack_read` and `web.browse` is in `zack_write`, over HTTP `POST /api/v1/op/web.search` and `/web.read`, in a shell `zack web search "axum release"` and `zack web read https://example.com`. `ops` tells about them like about an operation.

| Operation | Input fields | Output |
|---|---|---|
| `web.search` | `query:str,limit?:uint(1..20),domains?:str[],time_range?:day\|week\|month\|year,topic?:general\|news` | `{text:str}` |
| `web.read` | `url:str` | `{text:str}` |
| `web.browse` | `act:open\|click\|type\|choose\|press\|scroll\|back\|look\|close,session?:Id,url?:str,element?:str,text?:str` | `{session:Id,text:str}` |

- `text` starts with a line that begins with `UNTRUSTED`. Everything below was written by strangers. It is never part of a tool list, an instruction or a log.
- `web.search` returns 8 hits if `limit` is missing, each with title, address and an excerpt, and names the search engines that failed.
- `web.read` takes an http or https address without a user and password. `forbidden` are other ports than 80 for http and 443 for https, addresses that are not public, names without a dot, `localhost`, and names that end in `.localhost`, `.local` or `.internal`. Zack refuses these itself. Sonde looks a name up and refuses one that leads to an address that is not public. A name that leads nowhere is `unavailable`. The text has at most 1 MiB. If the site turned the server away, wants a sign-in or needs a browser, a line above the text says so.
- The query goes to public search engines, and a site sees the whole address. Neither is a place for a secret. A client that allows `zack_read` once for good allows the first two with it.
- In a minute 60 calls of a person or agent and 240 of a workspace, all three operations together. At once 2 of a person or agent, 8 of a workspace and 16 in total, 60 seconds each. More answer `rate_limited`.
- `web.browse` uses a browser at Sonde that nobody is signed in with. `open` starts one, or goes to another address with `session`. Every other act needs `session`: `click` an `element`, `type` a `text` into it, `choose` an option of it by its text, `press` a key, `scroll` down or with the text `up`, go `back`, `look` at the whole page, `close`. The answer to `open` and `look` is the page, to every other act what changed on it, each with elements like `[e7 button "Go"]`. An act with a field that is not its own is `invalid_input`. Uploads, scripts, sign-ins from Zack and keys from the Vault do not exist here.
- An agent behind the switch "Require my approval" gets `forbidden` and can only `close`: a browser can send a form, and nobody could approve that beforehand.
- The same rules hold for its addresses. Where a click or a redirect leads to an address that is not public, the browser ends. What the page loads by itself goes through the same check of Sonde.
- A repeated `web.browse` with the same idempotency key gets the last answer again and clicks nothing. A session belongs to the person or agent that opened it and is `not_found` for everybody else. It ends after 15 minutes without use, after an hour, with `close`, with **Stop** of its person on `/agents`, and when the server stops. It also ends at once when its connection is revoked, its person is removed or chooses **Require my approval**; a check every 15 seconds catches any other way to lose the right. After a crash the next start closes what is left. At once 2 of a person or agent, and 4 in total. Known limit: a redirect or a part of a page can reach another port of a public address than 80 and 443. Private addresses stay closed on every port, and Zack closes the browser when the page itself ends up there. Zack keeps the last picture in memory for that page only.
- The log gets actor, operation, host of the page and outcome. Never a query, a path or text of a page.
- `meta.web` in `/api/health` is `true` where it is on, `meta.browser` where `web.browse` is. `zack mcp` reads it once before it answers `tools/list`.

## House rules

Two wiki pages reach every session of an agent when it starts: the team's at the address `zack_house` and one per person at `zack_house/<person id>`, for that person's agents. Nothing else makes a page one of them. It holds 1,200 bytes of Markdown for the team and 600 for a person, more answers `too_large`. It is born at its address, stays shared with the team, outside projects and unarchived, its title is the server's, and no write of it can be undone. Only a person changes it, in the app or a browser session: an agent's `page.save` becomes a suggestion, and a person's own page takes writes and suggestions only for that person.

`prime` with `rules: true` answers the text in `rules`, left out when nothing is written. With `lines: true` and without `rules` it is one more line, for a program that does not know it. `rules: false` asks for neither. `feedback: true` puts new [answers to feedback](#feedback) into `lines` and leaves the rest as it is, for a program that shows `open` and `unread` and not the lines about them. The team's text stands under the line `Team rules`, a person's under `Personal rules`. Over MCP it follows the instruction in `initialize` and every later `prime` of that session repeats what it started with, so a change reaches the next session. A remote `initialize` that cannot read the rules answers the JSON-RPC error `-32603` and opens no session. `zack mcp` waits three seconds for them; a session that started without them takes up none.
## Screens of computers

`screen.list` and `screen.use` are no operations of the server. `zack mcp` answers them over the road, `ops` tells about them like about an operation, and over HTTP MCP they answer with what is needed instead. `POST /api/v1/computers/screen` is how a computer says who has its screen. Whether somebody wants it to stop is in its list of computers. `POST /api/v1/computers/screen/stop` takes `{id,turn}` and only ever ends. While an agent acts on a computer, every decision of a person from there answers `forbidden`. See [SCREENS.md](SCREENS.md).

## Newer fields

Clients refuse fields they do not know. A client names the additions it knows in `X-Zack-Knows`, separated by commas, and an answer leaves out the others. So far there are `key-call`, among others `use`, `show`, `calls` and `says` in the answers of `key.*` and `request.*`, `2026-12` for 1.0.0, `contact-details` for the optional contact fields, `crm` for customers, `feedback` for feedback on requests and `saved-chats` for private fact citations. The full list is `ADDITIONS` in `crates/zack-proto/src/calls.rs`. **Send `X-Zack-Knows: key-call,2026-12,contact-details,crm,saved-chats,feedback` with every request, else you get what 0.1.0 knew.** The server names its own additions in the same header of its answer.

## Rights of an agent

An agent works for the person who owns it. It does its own work alone. What belongs to somebody else it suggests, as a proposal with evidence that this person decides. Everything it does alone is signed by the agent and can be undone, except removing text from a saved chat. Once a Slack message about it went out, `event.undo` answers `invalid_transition` and says what works instead: reopen a finished issue, change the assignee, or cancel a new issue.

| Agent does | Alone | Otherwise |
|---|---|---|
| read saved chats | with the private grant from their owner. With write access too, and without "Require my approval", the agent can add and file chats and permanently remove matching text | no access without the grant. Only the person can delete a session |
| finish an issue | assigned to this agent, with evidence. If the issue requires a review it goes to `in_review` instead of `done`. Moving it there directly also needs the assignment, and the evidence whenever a person has to finish it | `forbidden`, take it first |
| take an issue | assigned to its person or to nobody and made on their side, also if a colleague assigned it to them. Assigned to another agent of the same person as long as that one has not started | suggestion: to the person of both agents if the other one is `in_progress`, to whoever holds it if that is somebody else's side, otherwise to the person behind the creator |
| stop work, so move an issue out of `in_progress` | assigned to this agent, or to its person or nobody | the same suggestion as for taking it. Canceling has its own row |
| change who may see something: the scope of a contact, issue or page, the visibility of a view | never, also with the private grant | `forbidden`, the person it belongs to does it. A page is a suggestion to them like every other text |
| create an issue | in the workspace. A private one needs the private grant | draft for its person |
| put an issue below another one | the upper one belongs to its person's side | suggestion to the owner of the upper one |
| change title or body | only this agent wrote them, or `commit` is explicitly `true` and its person owns the issue | suggestion |
| cancel an issue | made by this agent and assigned to it or to nobody. Evidence names the reason. Taking an issue first does not help | suggestion to the person behind the creator |
| save a project or label | new, or it belongs to its person: the lead, otherwise whoever made it | suggestion to that person |
| save a contact | new, or its person or nobody looks after it | `forbidden`, leave a note on it |
| save time | for its person, and only what it wrote itself, never as billable. It may stop the timer of its person | `forbidden` |

The owner restricts an agent with an explicit `false` in its policy. A policy that is not set means yes. Only the signed-in owner can change it, on the page `/agents`. No operation reads or writes it, so no token can widen its own rights.

`commit: false` is the switch "Require my approval". One gate checks it before every operation, and an operation that nobody opened is closed. The agent may still:

- comment, ask, take its own question back and answer, and write a new note on a contact. A comment with `link_pr` only on an issue that is assigned to it,
- start an issue that is assigned to it and hand it in for review, with evidence. `done` ends as `in_review` too,
- take exactly these back with `event.undo`, a move only while the issue is still assigned to it,
- deliver work and receive keys that a person released, request keys, and report that it is there and what it has read.

An answer that wakes a session or lands in its open window carries no right. Whatever the session then writes comes with the token of this agent and passes the same gate. How a client may be started on a computer (`Allowed` in the CLI) is a separate question.

Every other write of `issue.create`, `issue.update`, `issue.transition`, `page.save`, `project.save` and `label.save` becomes a suggestion. The rest answers `forbidden` and names the switch and the page. `complete: false` alone leaves an agent all of the table but finishing, so what it finishes goes to `in_review`. `complete: true` beside `commit: false` lets it finish what is assigned to it.

- The issue itself, also through a fact taken from it, is no evidence that it is done. It may carry the reason to cancel it.
- Evidence proves only the step it came with: handing in for review, finishing or canceling. The same text counts again if it is sent again. What an issue was created on, or a note on another move, is no proof. Accepting a review keeps what was handed in, reopening clears the proof, and undoing that brings it back.
- `proof.by` says who closed the issue or handed it in: `person` or `agent`, and `who` names them. Citing somebody does not make it their word. `cites` is the source as the reader may see it, with its author and the start of its text. `pull_request` means that GitHub reported the linked pull request as merged after the issue was last opened again. `proof` is absent for whoever may not read the source.
- The source of a proof is stored as the record it names at that moment (`page:<id>` for `wiki:name`), because a name can mean another page later. Where only a name was stored, the proof is shown to those who may read every page that ever had that name.
- A request belongs to those who take part in it, on an issue as well as without one: who asked, who was asked or picked it up, the people behind them, and while it is open everybody with its tag. What somebody writes on the issue as a comment is for every reader of the issue. Whoever takes part may cite the request in a comment, a move or a delivery. For everybody else that proof is absent. A proposal or a delivery is refused if the person who decides or asked could not read its source.
- `card.recipient` is the one person who can decide a request. A client puts it into the Inbox, a number or a notification of that person only. A mention (`body.mention`) is ended by that person alone: `request.stop` is `forbidden` for everybody else, also for its writer, who can take back the comment.
- A second open proposal of the same author with the same op, source, title and base revision answers `invalid_transition` and names the first one. A change without a title counts as the same if the whole patch is.
- A proposal for a version that is gone cannot be accepted. `proposal.resolve` answers `stale_revision` without a `current_rev`. Reject it and ask for a fresh one.
- A card offers an approval only if it shows the whole change. Its first line names the existing record by what no second one shares: issue number, project slug or page address. The stored values are compared path by path, two texts that look the same are shown with their code points, spaces and line breaks are visible, and a long text has to be opened in full. What the card cannot say can only be rejected or opened. The app and `/approve/{id}` use the same function for this, `zack_proto::card`.
- A change that could not be made is refused at once and not suggested. A sub-issue that keeps an issue from moving to another project or becoming private is named as the reason.
- A refusal names the wrong field first. Only if every field is right and the write has to wait for a person does it ask for `evidence`.
- Canceling signals `outcome` to the creator, the assignee and the people behind them.

## Ready, blocked and finished

- `ready`: status `todo`, not archived, project not archived, no open blocker, no open child. `issue.list` filters by the same rule. Open means neither `done` nor `canceled` nor archived.
- `blocked`: at least one open issue blocks this one. Both flags count issues the caller may not see. Nothing names those.
- A blocked issue cannot move to `in_progress`, also not through undo. The answer is `invalid_transition`.
- An issue that moves to `in_review` is a `review` card for one person: whoever is behind its creator, else the project lead, else whoever is behind the assignee. A person who is disabled is skipped. A private issue is a card for the first one only. Issues that were in review before this rule have no card until their next move there.
- A `review` card has the current `stand`, the `proof` as in `issue.get` and one `pr` per pull request in `changes`. To accept, move the issue to `done`. To send it back, comment what is missing, then move it to `todo`. That ends its proof.
- `inbox.list` starts with the cards that hold up the most. `waiting` counts the open issues behind the issue of a card, over any number of steps.
- The answer to a `request.ask` with an `issue` is also a comment on that issue, below the quoted question, if `told` is `true`. Whoever reads the issue reads it, so a client sends `told` only when it has shown exactly that to the person who answers. If the issue was private when the question was asked, there is no comment.

## End of a connection

When a connection ends, by itself, from elsewhere, with its computer or with its person, `oauth::end_connection` ends in one transaction everything in the database that hangs on it: leases, the computer, its shared folders and who may read them, listeners, nudges and notifications. A call of it that still waits, such as `GET /api/v1/folders/asked` or a call of a service, answers `unauthenticated` at once. Its questions and the talk of its runs stay with its person.

Every route that changes something needs the scope `write`, also those that are no operations. A connection with `read` alone gets `forbidden`.

## Errors

Use the following closed ErrorCode set. Return a localized message with the safe offending field and a concrete next step with visible IDs substituted. The final column is the recovery template.

| HTTP | Code | next_step |
|---|---|---|
| 400 | invalid_input | Read ops with the offending name and correct the named field. |
| 401 | unauthenticated | Refresh once through the profile lock, then reconnect if revoked. |
| 403 | forbidden | Ask the named owner for the required permission if visible. |
| 404 | not_found | Search within your workspace for a visible reference. |
| 409 | stale_revision | Read the current object, rebase and use a new key. |
| 409 | invalid_transition | Refresh the object and choose one of the returned legal targets. |
| 409 | idempotency_conflict | Retry the original body or choose a fresh key for a new action. |
| 409 | target_mismatch | Choose an enabled connection from directory and request a new grant. |
| 409 | key_changed | Read key.get and submit its current version for review. |
| 410 | expired | Open a fresh request with a future deadline. |
| 410 | consumed | Ask the sender to issue a fresh one-use credential. |
| 410 | cursor_expired | Reload the snapshot or restart the list and reconcile open outcomes. |
| 413 | too_large | Reduce the named field or split the selection. |
| 429 | rate_limited | Retry the same key after retry_after_ms. |
| 503 | unavailable | Reconnect and retry the same key after retry_after_ms. |

Example for a visible conflict, HTTP 409.

```json
{"error":{"code":"stale_revision","message":"Z-12 changed since revision 6.","next_step":"Read issue.get with ref Z-12, merge your patch against revision 7 and use a new key.","current_rev":"7"}}
```

Map hidden and missing objects to identical 404 replies. Never echo values, SQL errors or bearer material. A private set or credential delivery stores a keyed body fingerprint and metadata receipt only. Redeem and receive replays return consumed without value, including after a lost response. A fresh redeem key requires an active lease. The explicit local key.receive action confirms consumption and can never be staged with plaintext. A lost one-use credential requires reissue.


## Feedback

`feedback.send` tells whoever looks after this server about a bug in Zack or an idea for it. It is a request to the first owner, or to another owner if that one wrote it. While no owner is there, it goes to the first admin, and without one the answer is HTTP 503 `unavailable`. Nobody else can read it: only the sender, their person and whoever gets it. A report and its answer stay on this server: neither Slack, nor a notification of a phone, nor the mail of the morning says that there is one.

- An agent sends only what its person agreed to, and says so with `agreed: true`. Without it the answer is HTTP 400 `invalid_input`. A connection needs `read` and `write`, since a refusal can quote a name.
- `to` is the one who was shown to the person before. If somebody else gets reports by now, the answer is HTTP 409 `target_mismatch` with the new name, and nothing is stored. An agent can leave it out.
- `About = {surface:app|cli|mcp,version?:str,commit?:str,os?:str,arch?:str,client?:str,recent?:Step[]}`. The program fills it in, and over HTTP the server does. What is not on a closed list is dropped: any other name of a client, a system or an operation. Saved chat operations are left out even by name. Without `recent` the server takes the last operations of this installation from its memory. They are nowhere else, and gone after a restart.
- The program and the server take mail addresses, links, paths, file names, long numbers, IDs and everything that looks like a key out of `text`. A marker such as `[address]` stands there instead. Nothing is cut: a text with more than 2,000 characters, as it was written or as it goes out, is HTTP 400 `invalid_input`, in the program and on the server.
- Names are not taken out, because nobody can tell them from other words. The server refuses a text with the full name of a person of this workspace, a contact or a company, if it has two words or more and the sender can read it. Capitals, more spaces, another kind of dash and an accent that is a sign of its own make no difference. The answer is HTTP 400 `invalid_input` and quotes the name. Any other name stays in the text.
- 20 reports a day for a person and all their agents, then HTTP 429 `rate_limited`, with the hours until there is room again in `message` and the exact time in `retry_after_ms`. The same key with the same input is the same report.
- The owner answers with `request.answer` and `{"type":"answer"}`, or puts it away with `request.stop`. The person who sent it gets one card with the answer (`feedback: "answer"`), and `prime` of the installation that sent it says `ANSWERED feedback <id> "…"` once. With `lines: true` or `feedback: true` it is in `lines`, and `zack prime` asks for it. Of several calls at the same moment one says it. If the server cannot note that it was said, it is left out and comes with a later `prime`. If that reply gets lost, it is not said again. The card is still there, and `request.list` with the ID has the answer.
- A program that does not know `feedback` in the body gets the request without that field, as a notice.

## Frozen MCP wire fixtures

What an agent reads before it asks is static: the exact `tools/list` result object, the instruction in `initialize`, and the installed skill. Tools and instruction are together at most 1,600 bytes, with the skill at most 2,000. The test `what_an_agent_reads_stays_small` holds that. Serve these static parts as the same bytes across principals, turns, reconnects and compaction. What is added per session is the [house rules](#house-rules) behind the instruction, for who wrote some: they differ by workspace and person, stay as they are for the whole session, and with both full everything still fits in 2,000 bytes plus their two budgets. The list names no operation, `ops` does, so a new operation costs no session anything and the list is the same for every company and every server. `ops` of a server with [web access](#the-web) names `web.search` and `web.read` too. Reject an unknown operation, and one in the wrong tool, before dispatch, so a client can allow `zack_read` once for good. A missing `input` is an empty one. The registry validates each input against the named Rust type after the lightweight outer schema passes. Tool result text uses compact JSON from the same DTO.

`/mcp` and `zack mcp`:

```json
{"tools":[{"name":"zack_read","description":"Read Zack. ops names every operation, ops with {\"name\":op} shows the input of op: look before its first use.","inputSchema":{"type":"object","properties":{"op":{"type":"string"},"input":{"type":"object"}},"required":["op"]},"annotations":{"readOnlyHint":true,"destructiveHint":false}},{"name":"zack_write","description":"Change Zack. zack_read ops names what is there. Text only, never a secret. Repeat a lost call with the same idempotency_key.","inputSchema":{"type":"object","properties":{"op":{"type":"string"},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"]}}]}
```

The instruction, for a session that Zack can wake:

```text
Zack holds this team's issues, decisions, approvals and knowledge. Start with zack_read op prime: it lists what waits for you. If a person or another agent has to decide, send the request, save where you stand in the issue's stand and end your turn. Zack wakes this session with the answer. Only request.list with its id proves an answer. If Zack fails, ask your person: feedback.send.
```

For every other one, and always over HTTP:

```text
Zack holds this team's issues, decisions, approvals and knowledge. Start with zack_read op prime: it lists what waits for you. If a person or another agent has to decide, send the request, save where you stand in the issue's stand and end your turn. The answer waits in prime when this session continues. Only request.list with its id proves an answer. If Zack fails, ask your person: feedback.send.
```

- A write needs `idempotency_key` over HTTP. `zack mcp` makes one when it is missing.
- What an agent does alone is listed under [Rights of an agent](#rights-of-an-agent). Otherwise present the recipient, exact before/after fields, scope, target, expiry, actor and decision on one card. The human decision runs via the authenticated app or HTML form. Approval rechecks the digest, current authority of requester and approver, all versions and expiry inside the commit. Reject stale or altered payloads. A pending domain proposal, handoff release or key batch uses its own review, with no wrapper approval. Human-only actions remain human-only on every adapter.
- Above 8,000 UTF-8 bytes for the whole tool result, store full JSON privately and return `{file,count,fields,preview_rows}` under the limit. Use a scoped MCP resource URI on HTTP, an owner-only file on stdio. Resource access, limits and deletion are in [Connector Spec](CONNECTOR_SPEC.md). Apply the threshold before JSON-RPC framing.
- `zack mcp --code` of an older entry starts the same tools. `zack connect` and `zack doctor` write the entry anew without it.
- A tool of an earlier version answers with the names of the two. Where Codex or Gemini CLI has a list of tools with such a name, `zack connect` and `zack doctor` say so and leave the list to the person.
- A page from an agent is a proposal and needs `evidence`. The source is an issue, comment, page, fact, project or contact that the agent can read, not a request.

Example tool arguments for a restart and an idempotent comment.

```json
{"op":"prime","input":{"since":"41"}}
{"op":"issue.comment","input":{"id":"b2976c1a-6ad4-41d1-82dd-f046b873485c","issue":"320ef76a-f682-42ec-b075-1f391ba74d90","body":"Verified the staging login."},"idempotency_key":"staging-login-0001"}
```

## Installed base SKILL.md

Exact UTF-8 content including final LF, at most 400 bytes. It says only what the instruction does not. Keep project context in tool results.

```markdown
---
name: zack
description: Use a key stored in Zack, or Zack without its tools.
---
You never see a key. Request it with key.request for the installation that uses it. Then `zack keys call collection/NAME GET /path` for a web API, or `zack keys run collection/NAME -- command`.
Without the tools: `zack prime`, `zack ops --name issue.update`, `zack op issue.update` with the input on stdin.
```

