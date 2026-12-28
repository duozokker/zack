# Zack v2 operation contract

The Rust registry in `zack-proto` is the single source for serde DTOs, JSON Schema, operation metadata, CLI help, dispatch and fixtures. This document fixes its first release. No alternate action names. See [state transitions and storage](ARCHITECTURE.md) and [transport and adapters](CONNECTOR_SPEC.md).

## Wire

- POST `/api/v1/op/{name}` with the input object and bearer or same-origin authenticated session. GET `/api/v1/ops` is the query-string projection of `ops`. A CLI command uses dot-separated parts as words. The public CLI spells the key namespace `keys`.
- Replies are `{data:T,seq:Seq,event_id?:Id}` or `{error:{code:ErrorCode,message:str,next_step:str,retry_after_ms?:uint,current_rev?:Rev}}`. A staged mutation returns HTTP 202 with `data:Card`. A pending key batch already contains its card. Every call derives workspace, actor and caller connection from auth. Reject unknown fields, wrong variants and duplicate JSON keys in requests, including nested patches. Clients ignore unfamiliar response fields and skip unknown replica kinds while advancing the checkpoint. Fetch a new snapshot when support for a kind is added. A successful response with data and a valid sequence acknowledges the write even if the payload has grown.
- Every write or destructive call carries `Idempotency-Key` (16–128 opaque ASCII characters), or MCP `idempotency_key`. Generate before first send and persist through retries. Match canonical typed input and operation within the authenticated connection. The same key with changed input returns 409. Recheck access on replay. Secret-bearing calls have special receipts below. Reads cannot advance delivery state.
- Every snapshot and delta includes `restores` as a decimal string, initially `"0"`. Older servers omit it. Only restoring a backup changes it. A queued REST write may include `If-Zack-Restore` with the original value. Under the workspace lock a different restore generation rejects fresh work with HTTP 410 `cursor_expired`, even if the revision matches. Keep the edit for review and reload the snapshot. Never silently substitute the new generation. An authorized replay still returns its receipt. A malformed or repeated header is HTTP 400 `invalid_input`. Omitting the header preserves existing behavior.
- Types use snake_case, UTC RFC 3339 `Time`, ISO calendar `Date`, UUID `Id`, JSON UTF-8 `str`, boolean `bool`, u32 `uint`, and decimal strings for nonnegative i64 `Seq` and `Rev`. Fields marked `?` may be omitted. `T[]` is an array. A record below includes exactly the listed fields, including any explicitly inherited fields. `Ref` is `kind:uuid` or the stable aliases `Z-<number>` and `wiki:<slug>`. `VersionedRef={ref:Ref,rev:Rev}`.
- `V` expands to `id:Id,expected:Rev` on an existing row. `S` uses the same fields with expected zero for create and positive for full replacement. Create IDs are client-generated UUIDs. `P` expands to `limit?:uint,cursor?:str`. List defaults to 25, range 1–100. `List<T>={items:T[],cursor?:str,total_count:uint}`. Bind opaque keyset cursors to principal, filter and sort. Sort by ID unless a more specific order is given. Count after visibility checks. For `event.list`, `total_count` counts the returned page plus one if another visible entry follows. Page nested collections through their parent when specified. Reject stale cursors with recovery below.
- Kinds are `read`, `write`, `destructive`. The latter requires explicit human confirmation on the exact revision or a reviewed card. Operational acknowledgments and ephemeral dispatch metadata do not authorize any other action.

## Registry

58 operations. 21 reads, 33 writes, 4 destructive. The last column names the grouped tool and Code Mode tool. Private operations require the first-party private channel. Actor-only decisions exposed by MCP still require the appropriate authenticated human principal. Agent tokens cannot approve their own cards. `key.grant` with `approve`, `key.extend`, `key.ssh` with `verified` and `request.answer` with `release_with_key` need a browser session. `key.collection` and `key.set` need one too when a person acts, and `key.set` then runs from the page `/keys`. See `docs/ARCHITECTURE.md`, "Who releases a key". Row 39 exposes only the text variant through MCP.

| # | Operation | Kind | Input fields | Output T | MCP grouped / code |
|---:|---|---|---|---|---|
| 1 | `prime` | read | `since?:Seq,project?:Id,session_id?:Id` | `Brief` | zack_workspace / execute |
| 2 | `ops` | read | `name?:str,kind?:Kind,P` | `List<OpSpec>` | zack_workspace / execute |
| 3 | `search` | read | `query:str,project?:Id,kinds?:EntityKind[],as_of?:Time,vector?:Vector,P` | `List<Hit>` | zack_workspace / execute |
| 4 | `directory` | read | `actor?:Id,P` | `List<ActorDetail>` | zack_workspace / execute |
| 5 | `session.beat` | write | `session_id:Id,state:Presence,issue?:Id,listener:bool` | `AgentSession` | zack_workspace / apply |
| 6 | `inbox.list` | read | `resolved?:bool,P` | `List<Card>` | zack_workspace / execute |
| 7 | `event.list` | read | `subject?:Ref,P` | `List<Event>` | zack_workspace / execute |
| 8 | `event.undo` | destructive | `event_id:Id` | `Event` | zack_workspace / apply |
| 9 | `project.list` | read | `id?:Id,archived?:bool,P` | `List<ProjectDetail>` | zack_project / execute |
| 10 | `project.save` | write | `S,name:str,slug:str,tier:Tier,side?:Side,goal?:str,lead_id?:Id,start_date?:Date,target_date?:Date,health:Health,archived:bool,evidence?:Proof` | `Project` | zack_project / apply |
| 11 | `milestone.save` | write | `S,project:Id,name:str,due_on?:Date,archived?:bool` | `Milestone` | zack_project / apply |
| 12 | `cycle.save` | write | `S,project?:Id,name:str,start:Date,end:Date,archived?:bool` | `Cycle` | zack_project / apply |
| 13 | `label.save` | write | `S,name:str,color:str,evidence?:Proof,archived?:bool` | `Label` | zack_project / apply |
| 14 | `view.save` | write | `S,name:str,filter:Filter,layout:Layout,visibility:Scope,archived?:bool` | `View` | zack_project / apply |
| 15 | `contact.list` | read | `project?:Id,id?:Id,stage?:Stage,archived?:bool,P` | `List<ContactDetail>` | zack_project / execute |
| 16 | `contact.save` | write | `S,project?:Id,name?:str,company?:str\|null,email?:str\|null,phone?:str\|null,stage?:Stage,owner?:Id\|null,next?:Id\|null,scope?:Scope,archived?:bool` | `Contact` | zack_project / apply |
| 17 | `note.save` | write | `S,contact?:Id,kind?:NoteKind,at?:Time,text?:str,attendees?:str[]\|null,archived?:bool` | `ContactNote` | zack_project / apply |
| 18 | `issue.list` | read | `filter?:Filter,view?:Id,archived?:bool,P` | `List<Issue>` | zack_issue / execute |
| 19 | `issue.get` | read | `ref:Ref,P` | `IssueDetail` | zack_issue / execute |
| 20 | `issue.create` | write | `id:Id,fields:Fields,mode:Mode,evidence?:Proof` | `IssueOrProposal` | zack_issue / apply |
| 21 | `issue.update` | write | `V,patch:Patch,evidence?:Proof` | `IssueOrProposal` | zack_issue / apply |
| 22 | `issue.transition` | write | `V,status:Status,evidence?:Proof` | `Issue` | zack_issue / apply |
| 23 | `issue.relate` | write | `V,to:Id,relation:Relation,remove:bool` | `Edge` | zack_issue / apply |
| 24 | `issue.comment` | write | `id:Id,issue:Id,body:str,evidence?:Proof,link_pr?:PrTarget` | `Comment` | zack_issue / apply |
| 25 | `proposal.list` | read | `subject?:Ref,state?:ProposalState,P` | `List<Proposal>` | zack_issue / execute |
| 26 | `proposal.resolve` | write | `V,decision:Review` | `Resolution` | zack_issue / apply |
| 27 | `page.get` | read | `ref:Ref,version?:Rev` | `Page` | zack_memory / execute |
| 28 | `page.save` | write | `S,slug:str,title:str,markdown:str,project?:Id,purpose:Purpose,scope:Scope,evidence?:Proof` | `PageOrProposal` | zack_memory / apply |
| 29 | `page.history` | read | `page:Id,P` | `List<PageVersion>` | zack_memory / execute |
| 30 | `fact.list` | read | `page:Id,as_of?:Time,history?:bool,P` | `List<Fact>` | zack_memory / execute |
| 31 | `fact.record` | write | `id:Id,page:Id,kind:FactKind,text:str,source_ref:Ref,valid_from:Time,valid_until?:Time,supersedes?:VersionedRef` | `Fact` | zack_memory / apply |
| 32 | `graph.get` | read | `ref:Ref,direction:Direction,P` | `List<GraphEdge>` | zack_memory / execute |
| 33 | `graph.link` | write | `from:Ref,to:Ref,predicate:str,source_ref:Ref,remove:bool,expected:Rev` | `GraphEdge` | zack_memory / apply |
| 34 | `memory.embed` | write | `source:VersionedRef,vector:Vector` | `EmbeddingReceipt` | zack_memory / apply |
| 35 | `skill.export` | read | `project?:Id,pages?:Id[],as_of?:Time` | `Bundle` | zack_memory / execute |
| 36 | `request.list` | read | `id?:Id,state?:RequestState,available?:bool,P` | `List<Request>` | zack_request / execute |
| 37 | `request.ask` | write | `id:Id,to:Id,issue?:Id,question:str,options?:str[],recommended?:str,fallback?:str,deadline:Time` | `Request` | zack_request / apply |
| 38 | `request.handoff` | write | `id:Id,issue?:Id,target?:Id,capability?:str,domain:str,need:str,reason:str,success:str,form:Form,deadline:Time,key_batch?:HandoffKeyBatch` | `Request` | zack_request / apply |
| 39 | `request.claim` | write | `V` | `Request` | zack_request / apply |
| 40 | `request.answer` | write | `V,reply:Reply` | `Request` | zack_request / apply |
| 41 | `request.takeover` | write | `id:Id,parent:Id,instruction:str,where:str` | `Request` | zack_request / apply |
| 42 | `request.deliver` | write | `V,result:Delivery,evidence:Proof` | `Outcome` | zack_request / apply |
| 43 | `request.stop` | destructive | `V,reason:str` | `Request` | zack_request / apply |
| 44 | `request.wait` | read | `id?:Id,since:Seq,seconds?:uint,limit?:uint,session_id?:Id` | `WaitPage` | zack_request / execute |
| 45 | `request.ack` | write | `session_id:Id,through:Seq,receipt:str` | `Ack` | zack_request / apply |
| 46 | `key.list` | read | `collection?:str,query?:str,P` | `List<Collection>` | zack_key / execute |
| 47 | `key.get` | read | `ref:KeyName` | `KeyMeta` | zack_key / execute |
| 48 | `key.collection` | write | `S,slug:str,purpose:str,visible_to:Id[],writers:Id[],approvers:Id[]` | `Collection` | zack_key / apply |
| 49 | `key.set` | write | `ref:KeyName,expected:Rev,value:Secret` | `KeyRef` | none / none |
| 50 | `key.request` | write | `refs:KeyRef[],target:Target,minutes:Minutes,reason:str,issue?:Id` | `Batch` | zack_key / apply |
| 51 | `key.grant` | write | `V,decision:Review,target:Target,minutes:Minutes` | `Batch` | zack_key / apply |
| 52 | `key.extend` | write | `V,target:Target,minutes?:Minutes` | `Lease` | zack_key / apply |
| 53 | `key.revoke` | destructive | `V` | `Lease` | zack_key / apply |
| 54 | `key.redeem` | write | `refs:KeyRef[],leases:Id[]` | `SecretMap` | none / none |
| 55 | `key.ssh` | write | `S,actor:Id,public_key:str,verified:bool` | `PublicKey` | zack_key / apply |
| 56 | `key.receive` | destructive | `V` | `Secret` | none / none |
| 57 | `connector.list` | read | `provider?:Provider,P` | `List<Connector>` | zack_connector / execute |
| 58 | `connector.save` | write | `S,provider:Provider,config:Config,enabled:bool` | `Connector` | zack_connector / apply |

## Shared records

The notation `+ X` flattens X into the record. JSON denotes a JSON value, JSONSchema denotes an object describing a registry type, and number denotes a finite JSON number. A tagged union `a(fields) | b` encodes `{"type":"a",...}` or `{"type":"b"}`. State enums and guards are exhaustive in [Architecture](ARCHITECTURE.md). Bound plain text to 4,000 Unicode scalars unless specified. Titles, names and short codes are nonblank and at most 180. All schema objects below are closed except JSON Schema documents and the documented variable-key maps.

```text
Row = {id:Id,rev:Rev}
Scope = private | workspace
EntityKind = issue | project | page | fact | actor | comment | contact
Kind = read | write | destructive
Presence = working | waiting_for_human | handing_off | idle
Actor = Row + {name:str,handle:str,kind:human|agent,owner?:Id,capabilities:str[],enabled:bool}
ActorDetail = Actor + {targets:Destination[],sessions:AgentSession[],keys:PublicKey[]}
AgentSession = Row + {connection:Id,actor:Id,state:Presence,issue?:Id,listener:bool,last_seen:Time,acked:Seq}
Brief = {actor:Id,through:Seq,open:Id[],unread:Id[],changes:Ref[],more:bool}
OpSpec = {name:str,kind:Kind,input_schema:JSONSchema,output_schema:JSONSchema,group?:str,channel:public|private|mixed}
Hit = {source:VersionedRef,title:str,excerpt:str,source_ref?:Ref,rrf:number,at:Time}
Event = {id:Id,seq:Seq,actor:Id,op:str,subjects:Ref[],at:Time,changes:Change[],undoable:bool,inverse_of?:Id}
Change = {subject:Ref,field:str,before?:JSON,after?:JSON}
Card = Row + {kind:proposal|approval|question|handoff|takeover|key|decay|review,subject:Ref,
  requester:Id,recipient:Id,summary:str,changes:Change[],target?:Target,expires_at?:Time,waiting?:uint,url:str}
Proof = {note:str,source_ref:Ref,quote?:str}
Tier = firma | produkt | beratung
Side = sales | produkt
Health = on_track | at_risk | off_track | unknown
Project = Row + {name:str,slug:str,tier:Tier,side?:Side,goal?:str,lead_id?:Id,start_date?:Date,target_date?:Date,
  health:Health,archived:bool,quiet?:Date}
Milestone = Row + {project:Id,name:str,due_on?:Date,archived?:true}
Cycle = Row + {project?:Id,name:str,start:Date,end:Date,archived?:true}
Label = Row + {name:str,color:str,archived?:true}
Layout = list | board | table
View = Row + {name:str,filter:Filter,layout:Layout,visibility:Scope,owner:Id,archived?:true}
ProjectDetail = Project + {milestones:Milestone[],cycles:Cycle[]}
Stage = lead | talking | offer | won | lost
Contact = Row + {project:Id,name:str,company?:str,email?:str,phone?:str,stage:Stage,owner?:Id,next?:Id,
  scope:Scope,creator:Id,archived:bool}
NoteKind = note | meeting
ContactNote = Row + {contact:Id,kind:NoteKind,at:Time,text:str,attendees:str[],author:Id,archived:bool}
ContactDetail = {contact:Contact,notes:List<ContactNote>}
Status = triage | backlog | todo | in_progress | in_review | done | canceled
Priority = urgent | high | medium | low | none
Filter = {project?:Id,assignee?:Id,parent?:Id,labels?:Id[],status?:Status[],priority?:Priority[],
  milestone?:Id,cycle?:Id,scope?:Scope,side?:Side,ready?:bool}
Stand = {goal:str,done:str,next:str,where:str,open:str}
Fields = {title:str,body?:str,project?:Id,side?:Side,priority?:Priority,assignee?:Id,parent?:Id,
  labels?:Id[],milestone?:Id,cycle?:Id,scope?:Scope,stand?:Stand,due_on?:Date,planned_on?:Date}
Patch = partial Fields + {renew_backlog?:bool,after?:Id,first?:true,archived?:bool}
Mode = draft | commit
Issue = Row + Fields + {number:uint,status:Status,creator:Id,expires_at?:Time,updated_at:Time,
  blocked?:true,ready?:true,position?:number,archived?:true}
Relation = blocks | relates | duplicate
Edge = {from:Id,to:Id,relation:Relation,removed:bool}
Comment = Row + {issue:Id,author:Id,body:str,evidence?:Proof,at:Time}
IssueDetail = Issue + {relations:Edge[],comments:List<Comment>,children:Id[],prs:PrLink[],proof?:Vouched}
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

A contact is a person or a company that a project talks to. `next` names the issue that is the next step, so its date and assignee are those of that issue. The step belongs to the project of the contact. A shared contact cannot be given a private issue, and when its step becomes private later, `next` is absent for everyone who may not see that issue, and their null leaves it alone. A private contact belongs to whoever added it, so nobody else can be its owner. Only a person or an agent that acts for one can add a private contact, and only the person whose contact it is changes its scope. No new contact goes into an archived project. An agent may add contacts and write notes wherever it can read, but it changes a contact only when that belongs to its own human or to nobody. In `contact.save` and `note.save` a field that is left out stays as it is and null clears it, so whoever knows only the stage sends only the stage. A new contact needs `project` and `name`, a new note `contact` and `text`. Without the rest a contact starts as a shared lead and a note as a plain one from now. `contact.list` carries the last note of each contact. With `id` it returns one contact, and `limit` and `cursor` page its notes, newest first. A note is as visible as its contact, holds up to 20,000 scalars, and `[[Z-12]]` or `[[page-name]]` in it are links. Only the author changes what a note says, where a person and their agents count as one. The author and the person who looks after the contact (its owner, without one whoever added it) may remove it. A removed note reaches nobody, comes back only as it was, and stays in the history. The author's side or whoever removed it brings it back. To undo the creation of a contact or note archives it under the same rules.

`TypedInput` is the frozen input of the named op. A draft reserves its create ID. `Patch` allows null to clear optional fields except scope and priority. Defaults are workspace visibility, no labels and priority none. Each Stand field holds up to 300 scalars. Side is valid only on produkt projects. Cycle end is exclusive and after start. Project IDs on children, milestones and cycles must agree. Filters intersect across fields, OR inside status and priority, AND across labels. The view and supplied filter intersect. `parent` in the filter of a view is the nil UUID for everybody who may not see that issue. It finds nothing, and sent back it leaves the stored one alone. A shared view cannot be given a private `parent`. List issues by priority as declared, then position, then number. Comments page by (at,id). Labels and saved views are available in the initial sync and delta stream. References on events and cards additionally allow the singular table object name plus UUID. Changes hold only safe fields projected from their named DTO.

`archived:true` puts an issue, milestone, cycle, label or view away, `archived:false` brings it back, and `event.undo` takes either back. Only a person may do that. Reads leave archived records out, replicas get a tombstone, and `issue.list` with `archived:true` lists only archived issues. A reference to an archived record stays where it is and cannot be set anew. An issue somebody still waits for an answer on cannot be archived. Undoing an archive or a restore answers `stale_revision` once anything else happened to the record, or once a sub-issue came to it or came back. A label gives its name back when it is archived, so bringing it back can fail because the name is taken.

`position` is the place of an issue in the one line that all issues of a workspace stand in, whatever their priority. It is there to sort by and nothing to send. A move names its neighbor: `after` puts an issue right behind another one, `first:true` before all others. A neighbor that is archived or has another priority by now still says where, so a move made offline is sent as it was. Its event has a change of the field `after` with the issue that stood right before it and the one that does now. Only an issue that everybody with access to the moved one may see is named there. Without one the value is absent, so a change of `after` with neither says that the issue moved and nothing else. The undo knows the exact place all the same, also beside an issue that is archived or has another priority. A suggestion that others decide about names the nearest such issue as well, or `first`, also when a neighbor turns private while it waits, and an approval does what the card said. A new issue comes last. When no room is left between two, the next ones move up: they reach replicas with a new `position` and an unchanged `rev`. A cursor of `issue.list` goes on behind the last issue it returned, wherever that one is by then, with the priority it has by then. `issue.list`, the `children` of `issue.get`, `prime` and the web pages all sort by priority, then `position`.

A project without an event for 14 days is archived, counted from the day it came here, so an imported one gets its two weeks as well. It stays while a question is open, an agent works in it, an issue is in progress or in review, a contact has an open next step, or a `due_on`, target or cycle lies ahead. A `planned_on` is only a wish for a day and keeps nothing. `quiet` holds the day it was put aside. The next event in it brings it back, and so does an agent session that starts to work on one of its issues.

Its lead gets one `outcome` signal with a text per sweep, the owners of the workspace get it for projects without a lead. For several projects the signal belongs to a `sweep.projects` event whose subjects are all of them, and each has its own `sweep.project` event to undo. If a sweep would archive more than half of all projects, it archives nothing and sends one owner a `request.ask` with the options `Archive them` and `Keep them`. A yes archives the projects that the question named and that are still quiet, once, and only if whoever gave it is an owner at that moment. If the person who was asked is no owner any more, no answer of theirs counts and neither does silence: an open card is withdrawn, and an owner gets a new one. Projects that went quiet since are a new question. After a no, or no answer, nothing is archived for 14 days, and after that only when it is no longer more than half.

```text
Purpose = knowledge | procedure
Page = Row + {slug:str,title:str,markdown:str,project?:Id,purpose:Purpose,scope:Scope,
  author:Id,updated_at:Time,links:Ref[],backlinks:Ref[]}
PageVersion = {page:Id,rev:Rev,title:str,slug:str,markdown:str,author:Id,at:Time,evidence?:Proof}
FactKind = fact | decision | correction | learning | note
Fact = Row + {page:Id,kind:FactKind,text:str,source_ref:Ref,author:Id,valid_from:Time,
  valid_until?:Time,superseded_by?:Id}
Direction = in | out | both
GraphEdge = Row + {from:Ref,to:Ref,predicate:str,source_ref:Ref,removed:bool}
Vector = {model:str,values:number[]}
EmbeddingReceipt = {source:VersionedRef,model:str,dimensions:uint}
Bundle = {through:Seq,as_of:Time,files:File[]}
File = {path:str,markdown:str,sha256:str}
Form = text | credential
RequestState = pending | open | pending_release | released | fallback | answered | delivered
  | approved | rejected | expired | withdrawn | revoked
Request = Row + {kind:ask|handoff|takeover|approval|key,state:RequestState,from:Id,
  to?:Id,issue?:Id,deadline?:Time,body:RequestBody,card?:Card,outcome?:Outcome,url:str,
  key_batch_id?:Id,snoozed_until?:Time}
RequestBody = ask(question:str,options?:str[],recommended?:str,fallback?:str)
  | handoff(target?:Id,capability?:str,domain:str,need:str,reason:str,success:str,form:Form)
  | takeover(parent:Id,instruction:str,where:str) | approval(changes:Change[]) | key(batch_id:Id)
  | restricted(capability?:str)
Reply = progress(text:str) | answer(text:str) | approve | reject | snooze(until:Time)
  | release_with_key(minutes?:Minutes) | release_without_key
HandoffKeyBatch = {refs:KeyRef[],minutes:Minutes}
Delivery = text(text:str,key_ref?:KeyRef) | credential(value:Secret)
Outcome = {id:Id,state:RequestState,text?:str,key_ref?:KeyRef,evidence?:Proof,
  one_use?:VersionedRef,unavailable?:bool,batch?:Batch}
Signal = {seq:Seq,ordinal:uint,event_id:Id,kind:handoff|progress|answer|approval|lease|outcome,
  subject:Ref,text?:str,outcome?:Outcome}
WaitPage = {items:Signal[],cursor:Seq,more:bool,current?:Outcome,receipt?:str}
Ack = {session_id:Id,through:Seq}
```

Limit Markdown to 256 KiB. Historical page reads use that revision and currently visible link targets. A `link_pr` on issue.comment records a reviewed provider binding with the comment in the same transaction. A recommendation must be an exact offered option. Deadlines must be future instants. Supply target, exact capability or both on a handoff. A handoff with `key_batch` asks for exact key versions together with the work. Its one card is answered with `release_with_key`, which releases the handoff and grants the keys to the claiming installation in one transaction, or with `release_without_key`, which releases the work and ends the key batch. If the grant fails, the handoff stays unreleased. Optional `minutes` replaces the requested duration. Filtered waits by request or batch ID return current state even on empty pages. Only unfiltered waits authenticated to the named session issue acknowledgment receipts. `ops` on MCP projects out private variants. The outcome ID is the request ID, also used as the key batch ID. A restricted request omits issue, card and outcome. For key requests the batch ID, request ID and public review revision stay in lockstep. Key batch input uses 1–100 distinct references. Wait limit defaults to 25 commit groups and caps at 100. A credential delivery originates on the claimant’s bound CLI. Only the recipient’s bound CLI can consume it. Acknowledgment accepts the exact receipt without applying the plain-text length limit.

```text
KeyName = collection/ENV_NAME
KeyRef = {ref:KeyName,version:Rev}
Target = {actor:Id,connection:Id}
Destination = Target + {device_label:str,enabled:bool}
Minutes = 15 | 30 | 60 | 480 | 1440
KeyMeta = {key_ref:KeyRef,updated_at:Time}
Collection = Row + {slug:str,purpose:str,owner:Id,visible_to:Id[],writers:Id[],approvers:Id[],
  keys:KeyMeta[],leases:Lease[]}
Batch = Row + {state:pending|approved|rejected|expired|revoked,refs:KeyRef[],target:Target,
  minutes:Minutes,reason:str,issue?:Id,expires_at:Time,card?:Card,leases:Lease[]}
Lease = Row + {batch_id:Id,root_id:Id,target:Target,refs:KeyRef[],state:active|expired|revoked,
  expires_at:Time,used_at?:Time}
PublicKey = Row + {actor:Id,public_key:str,fingerprint:str,verified:bool}
Secret = private UTF-8 bytes encoded as a JSON string
SecretMap = map<ENV_NAME,Secret>
Provider = github | slack
Connector = Row + {provider:Provider,config:Config,enabled:bool}
Config = github(installation_id:str,repo_id:str,project:Id,on_open?:Status,on_merge?:Status)
  | slack(team_id:str,channel_id:str,project:Id,events:str[])
```

Only ASCII uppercase identifier names with digits after the first character and underscores are valid env names. Collection slugs are immutable lowercase ASCII letters, digits and hyphens. Target selection always resolves a specific authenticated installation. `key.grant` uses the batch revision. `key.extend` and `key.revoke` use lease revisions. `key.receive` uses the one-use receipt revision. Require matching provider and config tag. See [connector configuration](CONNECTOR_SPEC.md) for event names and provider credential handling.

## Rights of an agent

An agent works for the person who owns it. It does its own work alone. What belongs to somebody else it suggests, as a proposal with evidence that this person decides. Everything it does alone is signed by the agent and can be undone. Once a Slack message about it went out, `event.undo` answers `invalid_transition` and says what works instead: reopen a finished issue, change the assignee, or cancel a new issue.

| Agent does | Alone | Otherwise |
|---|---|---|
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

The owner restricts an agent with an explicit `false` in its policy. A policy that is not set means yes. Only the signed-in owner can change it, on the page `/agents`. No operation reads or writes it, so no token can widen its own rights.

`commit: false` is the switch "Require my approval". One gate checks it before every operation, and an operation that nobody opened is closed. The agent may still:

- comment, ask and answer, and write a new note on a contact. A comment with `link_pr` only on an issue that is assigned to it,
- start an issue that is assigned to it and hand it in for review, with evidence. `done` ends as `in_review` too,
- take exactly these back with `event.undo`, a move only while the issue is still assigned to it,
- deliver work and receive keys that a person released, request keys, and report that it is there.

Every other write of `issue.create`, `issue.update`, `issue.transition`, `page.save`, `project.save` and `label.save` becomes a suggestion. The rest answers `forbidden` and names the switch and the page. `complete: false` alone leaves an agent all of the table but finishing, so what it finishes goes to `in_review`. `complete: true` beside `commit: false` lets it finish what is assigned to it.

- The issue itself, also through a fact taken from it, is no evidence that it is done. It may carry the reason to cancel it.
- Evidence proves only the step it came with: handing in for review, finishing or canceling. The same text counts again if it is sent again. What an issue was created on, or a note on another move, is no proof. Accepting a review keeps what was handed in, reopening clears the proof, and undoing that brings it back.
- `proof.by` says who closed the issue or handed it in: `person` or `agent`, and `who` names them. Citing somebody does not make it their word. `cites` is the source as the reader may see it, with its author and the start of its text. `pull_request` means that GitHub reported the linked pull request as merged after the issue was last opened again. `proof` is absent for whoever may not read the source.
- The source of a proof is stored as the record it names at that moment (`page:<id>` for `wiki:name`), because a name can mean another page later. Where only a name was stored, the proof is shown to those who may read every page that ever had that name.
- A request belongs to those who take part in it, on an issue as well as without one: who asked, who was asked or picked it up, the people behind them, and while it is open everybody with its tag. What somebody writes on the issue as a comment is for every reader of the issue. Whoever takes part may cite the request in a comment, a move or a delivery. For everybody else that proof is absent. A proposal or a delivery is refused if the person who decides or asked could not read its source.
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
- The answer to a `request.ask` with an `issue` is also a comment on that issue, below the quoted question. Whoever reads the issue reads it. If the issue was private when the question was asked, the comment is only written while it still is.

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


## Frozen MCP wire fixtures

These lines are the exact compact UTF-8 JSON-RPC result objects of `tools/list`, excluding framing and trailing newline. Serve static bytes for the negotiated release across principals, turns, reconnects and compaction. Gate invocation at runtime. Reject a group/op mismatch before dispatch. The registry validates each input against the named Rust type after the lightweight outer schema passes. Tool result text uses compact JSON from the same DTO. No vendor prompts, mutable descriptions or injected session metadata in the catalog.

Grouped Streamable HTTP `/mcp` has 7 tools, 2918 bytes, ceiling 10 tools and 10,000 bytes.

```json
{"tools":[{"name":"zack_workspace","description":"Brief, discover ops, find evidence and inspect changes. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["prime","ops","search","directory","session.beat","inbox.list","event.list","event.undo"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_project","description":"Read and maintain projects, labels, cycles, views and contacts. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["project.list","project.save","milestone.save","cycle.save","label.save","view.save","contact.list","contact.save","note.save"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_issue","description":"Track work and review proposals. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["issue.list","issue.get","issue.create","issue.update","issue.transition","issue.relate","issue.comment","proposal.list","proposal.resolve"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_memory","description":"Read, cite and maintain shared knowledge. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["page.get","page.save","page.history","fact.list","fact.record","graph.get","graph.link","memory.embed","skill.export"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_request","description":"Hand off work and resume on outcomes. Send text only. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["request.list","request.ask","request.handoff","request.claim","request.answer","request.takeover","request.deliver","request.stop","request.wait","request.ack"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_key","description":"Inspect references and request timed access. Metadata only. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["key.list","key.get","key.collection","key.request","key.grant","key.extend","key.revoke","key.ssh"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_connector","description":"Inspect and configure GitHub or Slack. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["connector.list","connector.save"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}}]}
```

Split Streamable HTTP `/mcp/code` has 2 tools, 830 bytes, ceiling 1,000 bytes.

```json
{"tools":[{"name":"execute","description":"Batch reads. Use ops for schemas. Results keep order.","inputSchema":{"type":"object","properties":{"reads":{"type":"array","minItems":1,"maxItems":20,"items":{"type":"object","properties":{"op":{"type":"string"},"input":{"type":"object"}},"required":["op","input"],"additionalProperties":false}}},"required":["reads"],"additionalProperties":false}},{"name":"apply","description":"Submit typed writes for review. Retry with same key.","inputSchema":{"type":"object","properties":{"writes":{"type":"array","minItems":1,"maxItems":20,"items":{"type":"object","properties":{"op":{"type":"string"},"input":{"type":"object"}},"required":["op","input"],"additionalProperties":false}},"idempotency_key":{"type":"string"}},"required":["writes","idempotency_key"],"additionalProperties":false}}]}
```

- `execute` validates the whole array as reads first. Run independent reads concurrently on read-only connections with one 10 s wall deadline and cancellation. Return ordered `{results:[{data,seq}|{error}]}`. Rejection of one valid read leaves the others intact. Clients compute locally from JSON. The host accepts no source code.
- `apply` validates and stages 1–20 writes as one ordered transaction. Use one stable key for the outer payload, reserve unique item keys from (outer key, index) under a separate namespace, and preserve the original caller identity. A single-item call uses the original key across transports. Check every member, target, revision and permission before committing any. No substitution from earlier results. Multiple items cannot write the same aggregate. A batch that would create a domain review must contain just that one item. Return `{results:[{data,seq,event_id}]}` or one `{pending:Card}`, or one error identifying the failed index in the message. Keep key requests and human decisions single-item so a native batch gets exactly one card. Reject mixed reviewers.
- Each MCP mutation has a typed preview. What an agent does alone is listed under [Rights of an agent](#rights-of-an-agent). Otherwise present the recipient, exact before/after fields, scope, target, expiry, actor and decision on one card. The human decision runs via the authenticated app or HTML form. Approval rechecks the digest, current authority of requester and approver, all versions and expiry inside the commit. Reject stale or altered payloads. A pending domain proposal, handoff release or key batch uses its own review, with no wrapper approval. Human-only actions remain human-only on every adapter. Grouped calls share the same checks.
- Above 8,000 UTF-8 bytes for the whole tool result, store full JSON privately and return `{file,count,fields,preview_rows}` under the limit. Use a scoped MCP resource URI on HTTP, an owner-only file on stdio. Resource access, limits and deletion are in [Connector Spec](CONNECTOR_SPEC.md). Apply the threshold before JSON-RPC framing. A bundle offloads identically.

Example tool arguments for a restart and an idempotent comment.

```json
{"reads":[{"op":"prime","input":{"since":"41"}},{"op":"request.wait","input":{"since":"41","seconds":0}}]}
{"writes":[{"op":"issue.comment","input":{"id":"b2976c1a-6ad4-41d1-82dd-f046b873485c","issue":"320ef76a-f682-42ec-b075-1f391ba74d90","body":"Verified the staging login."}}],"idempotency_key":"staging-login-0001"}
```

## Installed base SKILL.md

Exact UTF-8 content including final LF, 847 bytes, ceiling 1,500 bytes. Keep project context in tool results. Test with and without this skill before claiming zero negative transfer.

```markdown
---
name: zack
description: Shared issues, decisions, handoffs and scoped knowledge for this workspace.
---
Use `zack prime --since last` to resume. Search with `zack search "words"`. Open the cited page or issue for context. `zack ops --name issue.update` shows exact fields.
Keep the issue's Stand current when handing over work. Cite the source when recording a decision or correction. Use an existing issue for an open commitment and close it with evidence.
A decision can go to its owner through request.ask. For another agent use request.handoff. Wait from the saved cursor. A key_ref identifies a stored version. Request access for the installation running the command and use `zack keys run collection/NAME -- command`.
In Code Mode batch reads with execute. Submit typed changes through apply and reuse the same idempotency key on retry.
```

