# Zack v2 architecture

This contract targets Rust 2024, pinned rustc 1.100.1, one Cargo workspace and one Postgres database. All application code, generators, clients and tests use Rust and Rune. No TypeScript, Node, Bun, embedded model, inference call or hosted AI service. Ideen and Asse have no v2 domain, importer write path or navigation. Time tracking is back, see [Time](TIME.md). Preserve excluded v1 records in the source backup.

## Ownership

Assume frontier and smaller external agents working over multiple turns, authenticated writes with external effects, and workspace-specific knowledge. People and their agents interpret evidence and choose intent. The host verifies identity, typed transitions, time, provenance, resource limits and authorization. Search order is retrieval only. No text pattern, fuzzy score, webhook prose or tool result may decide an assignment, approval, status, truth or secret name.

| Crate | Dependencies inside workspace | Boundary |
|---|---|---|
| `zack-proto` | none | Serde DTOs, closed input/output types, registry, JSON schemas, delta records, error codes, pure transition functions and test generators. No DB, HTTP, server secrets or OS assumptions in public types. |
| `zack-memory` | proto | Page history, temporal facts, links between pages and retrieval on a caller transaction. |
| `zack-vault` | proto | Encryption, version checks, grant policies and private byte handling on a caller transaction. |
| `zack-core` | proto, memory, vault | sqlx Postgres pool, runtime migrations, authenticated dispatcher, atomic mutations, inbox, audit, sync, sweep, connector inbox and outbox. |
| `zack-server` | core, proto | One Axum process for HTTP, auth, MCP, SSE/WS, tiny HTML and workers. No alternate write path. |
| `zack-cli` | proto | Native `zack`, profile store, daemon, client, stdio MCP. Migration feature additionally links core for local database access. |
| `zack-app` | proto | Native Rune desktop, SQLite, in-memory projections, sync and mock renderer. Optional WASM shell consumes identical protocol. |

Use `dispatch(Principal, Envelope, Deadline)` with a server-created principal. Domain modules receive a scoped transaction and typed input. No domain module starts a second commit. CLI and app perform local validation with proto. Only server transactions establish authority. [API contract](API_CONTRACT.md) fixes every operation. [Connector spec](CONNECTOR_SPEC.md) fixes transport, installation, wake and webhook behavior.

## Physical inventory

Postgres has **106 application tables**, and two more derived tables with pgvector. This excludes sqlx migration metadata, extension internals, indexes, views, temporary staging and the separate local SQLite cache. Keep one ordered SQL chain under workspace `migrations/`. Run `sqlx::migrate::Migrator` from disk under the migration lock before readiness. Bundle the directory alongside the server. Local target `127.0.0.1:54517` uses pgvector (extension `vector` 1.0.0), `pg_trgm` 1.6 and built-in `tsvector`. Check extension versions at startup. No embedding key is required.

All tenant rows have workspace_id, globally random UUID id and created_at unless a composite key below subsumes id. Mutable domain objects have rev starting at 1, updated_at and optional archived_at. Common fields and matching [wire fields](API_CONTRACT.md) are implicit below. Use composite tenant foreign keys, unique constraints scoped to workspace, timestamptz, bigint counters and checked text enums. Use transaction-local principal settings with forced RLS and a non-owner runtime role. Separate administrative migration credentials.

| # | Table | Key fields, constraints and access paths |
|---:|---|---|
| 1 | workspaces | slug unique, sync_seq, retained_from, next_issue_number, access_epoch, company. What a customer reads as our name |
| 2 | actors | handle unique, kind, owner_id, role, capabilities, enabled, policy, verified_email, slack_user_id |
| 3 | connections | actor_id, device_label, client_id, proof_public_key, scopes, access_epoch, revoked_at |
| 4 | auth_challenges | kind, purpose, lookup_digest unique, verifier_digest, pkce_challenge, attempts, expires_at, consumed_at |
| 5 | token_families | connection_id unique, generation, current_digest, previous_digest, grace_until, sealed_successor, revoked_at, expires_at |
| 6 | agent_sessions | connection_id, session_id unique per connection, state, last_seen, listener, issue_id, acked_seq, t3 (the thread of T3 Code, sent only to the agent's person), doing_verb, doing_object, sign_at. The last three are for the agent's own person and in no replica row |
| 7 | operation_receipts | unique(caller_connection_id,idempotency_key), op, keyed_digest, safe_result_ref, original_seq |
| 8 | audit_events | actor_id, connection_id, sync_seq, op, subjects, safe_changes, inverse_of unique when set |
| 9 | sync_log | primary key(workspace_id,sync_seq), event_ids, ordered mutations, addressed signals and audience descriptors |
| 10 | projects | slug unique, name, tier, side, health |
| 11 | milestones | project_id, name, due_on |
| 12 | cycles | project_id, start_date, end_date, check start_date < end_date |
| 13 | labels | name unique, color |
| 14 | saved_views | owner_id, visibility, typed filter JSON, layout, icon, display JSON, customers JSON. With the last one it shows customers and no issues, its filter is empty, and a program of 1.0 never receives it |
| 15 | issues | number unique, creator_id, assignee_id, project_id, parent_id, milestone_id, cycle_id, status, priority, scope, stand, expires_at, position. Index (project_id,status,priority,number), (assignee_id,status), (expires_at) |
| 16 | issue_labels | primary key(workspace_id,issue_id,label_id) |
| 17 | issue_relations | unique(from_id,to_id,relation), reverse index, reject self |
| 18 | comments | issue_id, author_id, body, evidence, index (issue_id,created_at,id) |
| 19 | proposals | kind, target_id, base_rev, frozen_input, evidence, reviewer_id, state, expires_at |
| 20 | requests | kind, requester_id, target_id, claimed_by, parent_id, state, body, sealed_review_digest, outcome metadata, deadline. Index (target_id,state,deadline) |
| 21 | request_messages | request_id, author_id, reply, evidence, key_ref, sync_seq |
| 22 | pages | slug unique, project_id, owner_id, scope, purpose, current_rev, title, markdown |
| 23 | page_versions | unique(page_id,rev), immutable authored snapshot, evidence |
| 24 | page_aliases | slug unique, page_id. Reserve current and historical names in one namespace |
| 25 | memory_facts | page_id, text, kind, source_ref, valid_from, valid_until, superseded_by unique when set, author_id. Index (page_id,valid_from,valid_until) |
| 26 | memory_entities | unique(kind,object_id), display_name, canonical_ref |
| 27 | memory_edges | unique(from_id,to_id,predicate,source_ref), reverse index (to_id,predicate,from_id), source_rev |
| 28 | search_documents | unique(entity_id,source_rev), normalized text, tsvector GIN, trigram GIN, model and vector (no longer used), content_digest |
| 29 | key_collections | slug unique, owner_id, purpose, visibility, writer and approver actor IDs |
| 30 | secrets | collection_id, name, current_version, unique(collection_id,name) |
| 31 | secret_versions | unique(secret_id,version), key_epoch, salt, wrapping_nonce, wrapped_dek, data_nonce, ciphertext with tag |
| 32 | actor_public_keys | actor_id, fingerprint, public_key, verified_by, verified_at |
| 33 | key_batches | request_id unique and equal to id, unique(caller_connection_id,idempotency_key), digest, refs, target, minutes, deadline, state, two_yeses, agreed (whose yeses released it) |
| 34 | key_leases | batch_id, root_id, target_connection_id, target_actor_id, refs, expires_at, used_at, revoked_at. Unique active target per root |
| 35 | one_use_secrets | request_id unique, recipient_connection_id, same envelope fields as secret_versions, expires_at, consumed_at |
| 36 | connectors | provider, external account ID, typed config, private credential handle, enabled |
| 37 | connector_deliveries | unique(connector_id,delivery_id), body_digest, received_at, attempts, state, safe payload |
| 38 | pr_links | unique(connector_id,repo_id,pr_number,issue_id), state, head_sha, provider_updated_at, merged_at |
| 39 | notification_outbox | unique(event_id,connector_id,destination), safe template args, available_at, claim_until, attempts, status, provider_receipt |
| 40 | migration_map | unique(source_instance,source_table,source_id), target_ref, digest, imported_at |
| 41 | api_tokens | v1 `zk_` tokens: actor_id, name, prefix unique, token_hash, app_session, last_used_at, revoked_at |
| 42 | removed_logins | primary key(workspace_id,email), removed_at |
| 43 | files | v1 uploads, and the file a wiki page was made from, which has the ID of its page: name, mime, size, data, owner_only, created_by, deleted_at |
| 44 | link_mentions | Source kind, ID and possible target name, including unresolved links. The Markdown parser verifies candidates. |
| 45 | search_sources | Source kind, ID, revision and indexed revision. A partial index finds objects missing a current document. |
| 46 | search_postings | Document ID and distinct lexeme or trigram. Workspace and term lead the lookup index. |
| 47 | contacts | project_id, name, company, email, phone, stage, owner_id, next_id, scope, creator_id. The next step is the issue in next_id. Index (project_id,lower(name),id) |
| 48 | contact_notes | contact_id, kind, at, text, attendees, author_id. Audience of the contact. Index (contact_id,at,id) |
| 49 | legacy_records | v1 rows without a place in v2: unique(source_table,source_id,private_to), at, actor_id, subject, data. Read by workspace owners or the one person it belongs to, written only by the import. `private_to` is from that day, so whoever builds a reader also asks `standing` when it reads, because something can turn private later |
| 50 | invites | actor_id, created_by (none from the machine of the server), email, lookup_digest unique, expires_at, accepted_at, browser_digest, revoked_at |
| 51 | push_devices | connection_id, actor_id, endpoint unique, public_key, secret, told, due_at. Ends with its connection |
| 52 | passes | Who may reach what: object_kind (machine, visit, service, shelf, screen), object_id and scope_ref (only this part), to_kind (everyone, role, person with their agents, agent), level (ask, look, work), until, issue_id (ends with the issue), parent_id (given on, never wider), decision (what the person read), given_by, ended_at. Giving needs the browser, ending a person. `zack_core::rights::pass` alone answers. Without a pass it answers as for something that does not exist, and with `ask` that one may ask |
| 53 | pass_uses | pass_id, actor_id, what (one word), started_at, ended_at. Never content |
| 54 | hub_servers | A connected service: slug, name, url, account (none, shared, each, key), own (an owner or admin entered the address), connected_by, connected_at, listed_at (when its tools were read, empty while disconnected) |
| 55 | hub_accounts | The sign-in of Zack at a service, sealed as one: tokens and client. signed_in_by, refused (a person has to sign in again) |
| 56 | hub_sign_ins | A sign-in on its way through a browser: digest of the state, actor, browser session, sealed verifier. Ten minutes, once |
| 57 | hub_tools | name, about, input, read_only, destructive, fingerprint, state (on, off, waits), gone, words for `tool.find` |
| 58 | hub_calls | Every tool call, noted before it leaves: actor, connection, use_id, tool, idempotency key, outcome (answered, failed, empty when unknown). Never what was sent or answered |
| 59 | google_clients | What Zack is known as at Google: client_id, sealed secret, set_by. One for each workspace |
| 60 | google_accounts | The sign-in of one person at Google for one purpose (mail, files), sealed. email (only they see it), refused. Read through `google::token` alone, which takes the person and no account |
| 61 | key_yeses | primary key(workspace_id,batch_id,actor_id), said_at. Written once for each person, for a batch that needs two |
| 62 | session_nudges | primary key(workspace_id,session_row), actor_id, nudge ask or stop. The last word of a person to a quiet session, gone once its computer took it |
| 63 | time_entries | person_id, author_id, agent, session_id, project_id, issue_id, note, started_at, ended_at, zone, day, timer, cut, late, billable, rate_cents, currency, external_ref unique, print, table_ref unique, table_print. At most one running timer per person and one per session |
| 64 | time_projects | The id of the project, billable, rate_cents, currency, budget_minutes |
| 65 | time_locks | person_id (none: everybody), from_day, until_day, state (handed_in, settled, returned), note. At most one open week per person and Monday |
| 66 | time_imports | event_id, entry_id, rev, was. What one import wrote, so that it can be taken back as a whole |
| 67 | machines | The computers of a person, see [ROAD.md](ROAD.md): person_id, connection_id, key unique, name, who signed it, reaches, closed, removed_at, asked_at, looked_at. Unique name and connection among those not removed. A row stays, because others follow its signature |
| 68 | visits | actor_id (who helps), contact_id, agents, ended_at, ended_by. `created_at` is the start. Never what was seen. See [HELP.md](HELP.md) |
| 69 | shelves | A shared folder: owner, name as its owner wrote it, kind (drive, link, computer), place (its id or path), connection_id of the computer, where its meetings go and since when, closed_at. Never what is in it |
| 70 | file_reads | Who read which file: use_id (in `pass_uses`, with actor and time), shelf_id, file, name. Never what was in it |
| 71 | shelf_meetings | The page that a meeting became, its revision as Zack wrote it, and the files it was made of |
| 72 | rooms | What is open to somebody outside: issue_id or project_id, host_id, company, title and body as released, progress, suggestion and suggested (what the host's own agent would answer, and its number), until, ended_at, ended_by, notice_id (the card that tells the host). See docs/OUTSIDE.md |
| 73 | room_grants | One link into a room: role (guest, customer, or helper, which only suggests), name, until, ended_at. The link is made from the id with a key of the server and stands nowhere. Never an actor, never a pass |
| 74 | room_messages | What was said: n, grant_id or actor_id, program, text. No operation reads it |
| 75 | room_files | Copies of files, deleted when the room ends |
| 76 | search_passages | Only with pgvector: document ID, ordinal, model, content, embedding, and the digest of the text and titles the model read |
| 77 | search_unread | Only with pgvector: document ID and since when the server's model has to read it |
| 78 | saved_chats | Owner, saving actor, session and part, original content digest, transcript, note, filing state and page IDs |
| 79 | deleted_saved_sessions | Owner and session digest to prevent a retry after deletion |
| 80 | saved_citations | Fact ID, chat ID and optional position, length and digest of a quotation |

Saved chats outlive issue handovers. They never enter shared search, replication or a room. Row policies check the current connection and its live private grant. Receipts and events contain no transcript. A fact stores its page as the public source. The private citation is resolved at read time, after checking access to the fact. A redaction invalidates older downloadable answers that mention saved chats.

Tables 44 to 46 store lookup keys without timestamps. Triggers keep them current within the source transaction. They have the same forced tenant isolation as the source tables. Matching keys confer no permission to read an object.

## Commit, visibility and sync

1. Authenticate and pin the principal. For mutations lock the workspace counter row first, then affected records in UUID order. Recheck enabled membership, actor scope, expected revisions, row audiences and receipt in this transaction. A replay returns the prior receipt with current visibility, or current batch state for a key request. Private consumption follows the one-shot rules in the API contract. Changed input fails. Keep receipt tombstones for the life of the connection. For approvals reserve a receipt pointing to the pending request, then atomically replace the pending result at decision time. No duplicate audit on replay.
2. Run pure reducers, constraints and side effects in the same transaction. Increment `workspaces.sync_seq` exactly once per changed transaction, append audit events and one complete sync_log row, insert outbox rows and store receipts. A batch has one seq. Rollback publishes nothing. A row lock held to commit gives commit ordering even when concurrent writers abort. Independent SQL sequences cannot provide this guarantee. No network I/O under this lock.
3. Publish a sequenced hint after commit. Readers take one repeatable-read snapshot for high-water, data, scope and cursor. Project each complete frame against its original audience and current authorization, including signal refs, search hits, audit before/after, linked evidence and counts. Advance through invisible frames. No pagination inside a frame. See [delta pagination](CONNECTOR_SPEC.md#delta-pagination).
4. Workspace records require membership. Private issues, pages and views belong to the owning human and explicitly delegated connections only. Comments, edges, evidence, links, requests and derived data inherit the intersection of relevant permissions. Reject widening via assignment, child or link. `zack_memory::scope::standing` alone answers how a record stands for a viewer: open, archived, or hidden, which is also the answer for a private parent, a missing row and an unknown kind. A quote, fact, edge, link or search hit is shown only while everything it rests on is open. The history of an archived record stays with those who could read it. Every read, page, stored result and replay asks this function, and the table test `visibility.rs` walks each kind through each of them. For ACL changes bump access_epoch and invalidate affected replicas, resources and page cursors. Purge on logout, revocation or reset before reloading. A disconnected machine cannot learn a revocation until reconnect. Keep each user's cache private on disk.
5. Audit domain actions, access decisions, redemptions, jobs, migration and undo. Log safe identifiers and field-level changes only. Secret, credential and token paths use allowlisted metadata. Session heartbeats coalesce identical presence into a last_seen update without a workspace change. Auth attempts use a restricted security log. No audit payload is an unrestricted replay of an input.
6. One-click `event.undo` locks the original write set and checks current permission, references and unchanged affected fields. Apply its inverse as a new event, restoring page text as a new version, tombstoning created objects only if no subsequent dependent edits exist. A created contact or note is archived, never deleted, because others may cite it. Preserve unrelated edits. Conflicts return stale_revision. Security effects, consumed credentials, sent messages, external provider state and irreversible events are marked undoable=false. Cancel unsent notifications transactionally. Undo cannot silently restore a grant.

The Rune app maintains **four local SQLite tables** per profile, `replica(kind,id,rev,json)`, `pending(key,op,input,base_rev,order_no)`, `checkpoint(workspace,seq,epoch)`, `conflicts(key,local,remote)`. Hydrate an in-memory normalized store and indexes from the complete authorized non-secret replica. Reads and optimistic writes do zero network round trips on the interaction path. Paint immediately, persist pending intent and local overlay atomically before reporting durable success. Rebuild overlays after crash. Replay in sequence with the original keys, correlate deltas with receipts, deduplicate echoes, and rebase remaining overlays. Keep both versions on conflict. Never silently overwrite or drop a queued edit. No offline grant, private bytes, auth decision or external dispatch. Pending actions stay visibly pending. `zack-app --mock --snap <path.png>` uses fixed clock, data, window, fonts and scale, no network, then exports the composed Rune frame.

## Transition contract

Implement pure `step(state,event,context) -> Result<(state,effects),ErrorCode>`. Context includes trusted now, identity, scope, versions, targets and proof facts. Every unlisted pair or failed guard rejects without effects. A terminal state has no outgoing edge except where stated. Check replay before applying a transition. Time comparisons use server time, with expiry inclusive at the boundary. Human means an authenticated authorized person. An agent cannot act as its owner.

### Issue status

Let O = {triage, backlog, todo, in_progress, in_review}, C = {done, canceled}.

| From | Event and guard | To and effect |
|---|---|---|
| absent | create committed or accept draft | triage, allocate one number |
| O | move to a distinct member of O | requested status, set expiry only for backlog |
| O | finish, evidence present for agent, review satisfied if required | done, record proof |
| O | cancel by authorized editor. An agent gives evidence, and alone only for work that it holds and that no person made | canceled, notify creator and assignee |
| C | reopen by authorized editor | todo |
| backlog | renew_backlog by owner | backlog, reset deadline |
| backlog | sweep when due | canceled, notify owner with undo |

Review-required work passes through in_review and a human finish. Reject start while a visible open blocker remains. Blocks is directed from prerequisite to dependent. Duplicate points at the canonical issue. Reject cycles in parent, blocks and duplicate chains under the workspace lock. Store relates in sorted endpoint order. Relating a duplicate never closes it implicitly. A stand replaces all five fields together. Reject incomplete evidence where required, including empty note, inaccessible source or a supplied quote absent from the source. Validate structural provenance only.

### Draft to task and suggestions

| From | Event and guard | To and effect |
|---|---|---|
| absent | draft, agent commitment that its owner restricted, or assignment requiring another person's consent | pending draft with recipient and frozen fields |
| absent | agent edit of title or body somebody else wrote, of a published page, or of a project or label that belongs to another person, agent cancel of work that is not its own, or new agent page | pending suggestion with base revision, zero for new |
| pending | human reviewer approves unchanged base and evidence before expiry | accepted, issue creation or exact patch/page save once |
| pending | reviewer rejects | rejected |
| pending | sweep when due | expired |

Unreviewed proposals have no active issue number, compiled page, search document or downstream automation. Agent proposals require sourced evidence. Never split a protected patch to apply some fields early. An agent closing work that is assigned to it needs a one-line proof other than the issue itself. Its owner can take that right away on `/agents`, see [Rights of an agent](API_CONTRACT.md#rights-of-an-agent). Cross-owner reassignment is reviewed as a suggestion. The sweep selects pending proposals and backlog entries due seven days (168 h) after entry or explicit renewal. Run every hour and on startup, recheck under lock and use a stable (object, revision, deadline) key. No permanent deletion or incidental renewal on read.

### Requests and handoffs

| Kind and from | Event and guard | To and effect |
|---|---|---|
| ask, absent | open for a human | pending, address one card |
| ask, pending | deadline with fallback / without fallback | fallback / expired, notify asker |
| ask, pending or fallback | recipient answers | answered, new outcome supersedes fallback |
| handoff, absent | create with target or exact tag | open, notify eligible targets |
| handoff, open | first eligible claim with current rev | released if allowed, otherwise pending_release with receiving owner's card |
| handoff, pending_release | receiving owner approves or rejects | released or rejected |
| handoff with keys, pending_release | receiving owner releases with the keys, optionally for another duration | released, and one active root lease for the claiming connection, in the same commit. If the grant is refused, neither happens |
| handoff with keys, pending_release | receiving owner releases without the keys | released, linked key batch ended, zero leases |
| handoff, released | claimant sends progress | released, append progress |
| handoff, released | claimant delivers matching form and proof, no pending child | delivered, wake requester |
| approval or key, absent | stage reviewed payload | pending |
| approval, pending | authorized approve or reject | approved and apply atomically, or rejected |
| key, pending | key.grant | approved or rejected per batch transition |
| handoff or approval or key, nonterminal | deadline reached | expired, withdraw cards and pending children |
| any open, pending, pending_release or released | requester or owner stops | withdrawn, close pending children |
| delivered credential or approved key | authorized stop | revoked, invalidate unconsumed receipt or live leases |

Only the claimant and authorized participants can read the released detail. Before release return restricted body for targets lacking access. Same-owner exact capability claims follow explicit policy. Cross-owner claims require receiving owner consent. Reject disabled actors, mismatched tags and repeated concurrent claims. Named targets claim too. `request.answer` handles decisions and progress except key approval, which requires `key.grant`. Waiting and acknowledgment leave request state unchanged. A request outcome records status and optional evidence or structured reference. The batch status revoked corresponds to request state withdrawn on a pre-approval stop. No lease exists until approval. A takeover of an earlier version ends with its parent and cannot be opened any more. An ask in fallback stays answerable without reactivating the original deadline.


### Key batch and lease

| From | Event and guard | To and effect |
|---|---|---|
| absent | request known current versions, eligible explicit target, 15/30/60/480/1440 minutes | pending, create one request and one card with a 24 h decision deadline |
| pending | approve before deadline, same target, minutes, versions and permissions | approved, create active root lease starting now |
| pending | reject / deadline / stop | rejected / expired / revoked, zero leases |
| active | grant another eligible target by authorized human from root | active child, identical refs, same expiry and issue |
| active root | extend same target by explicit minutes with human approval | active, add 15/30/60/480/1440 minutes to expiry. Existing children keep earlier end |
| active | redeem by exact bound principal while root and versions are valid | active, stamp use and return private bytes |
| active | now >= expires_at | expired, deny retrieval immediately |
| active | revoke, version change, disabled actor, lost permission or connection replacement | revoked, cascade root termination to children |

Whoever may approve in every collection of the batch may open the card and decide it. The first decision counts, and the page then tells the others who decided. Refuse a batch without such a person. Reject incompatible batches before creating a card. Multiple keys use one root, all or none. Root expiry or revocation also ends batch access. Request state records the decision unless explicitly stopped. A child cannot outlive or extend the root. Root leases use their own id as root_id. Retire expired rows before enforcing the active-target constraint. A new target requires a displayed verified connection and actor, selected from directory. With that selection a single human action grants access without re-request by the destination. A change to both duration and target requires separate review. Machine labels have no authority. A wrong connection receives target_mismatch even for the same actor. A disconnected target cannot redeem.

`UNIQUE(caller_connection_id,idempotency_key)` is enforced in both key_batches and operation_receipts. Authenticate the caller connection independently of the requested destination. Digest the canonical typed body with sorted unique versioned refs and explicit defaults, including issue, target, reason and duration. Concurrent callers using the same pair serialize on a single receipt. Equal payload returns the same batch ID with its current decision and leases, including after expiry. Different payload returns idempotency_conflict even if the old card closed. Do not infer duplicates from titles or similar reasons.

### Who releases a key

A person in a browser decides about keys. Nothing that lies on a computer does.

- **A collection belongs to a person.** One that an agent makes belongs to the agent's person, who approves its releases. An agent without a person cannot make one, and an agent names nobody but its person and itself in it. An agent may add a new key where it is a writer. It never replaces, renames or revokes a stored key and never changes who sees, writes or approves. Those answers are 403 and name `/keys`, where a person makes and changes collections and sees who else can replace the keys of each one or ask for them. When an agent owns one, as older ones may, only its person may take it over. When the person is gone, only somebody who already approves its keys may. Nobody gets more than they had, so writing into it or owning the workspace is no reason, and one without such a person stays closed: `/keys` says so, and the keys are stored again in a new one. `/keys` and the vault ask one rule, `MAY_CHANGE` in `zack-vault/src/store.rs`.
- **The card shows everything, or nobody can approve it.** `/approve/{id}` lists every key by collection and says who may use them: the name, the handle, whose agent it is and on which computer. Each key says one thing: the agent never sees it, or it receives the value. When a text or the names of the keys do not fit, the card is cut and says so, and nobody can agree there: no approval, no answer, no release, with or without keys. Only Reject is left, and "Show all" (`?all=1`), where the whole text stands and everything can be decided. Characters that nobody can see follow one list, `signs` in `zack-proto/src/card.rs`, for every text on every card: the page, the app, Slack and the CLI. Inside an emoji or between letters of a script that needs them they stay. Where they may be right they are spelled out (`\u{200c}`), so they were seen and can be agreed to. Where they have no work to do, they are spelled out and nobody agrees, in no view. The POST checks the same rule (`Decision::offer`) for the view that the form came from, and its token holds for that view only, so a hand-made form gets no further. The card and the list on the home page ask one rule who may decide, `DECIDES` in `html.rs`. While a handoff waits, it decides about its keys and nobody else does.
- **Two yeses, where a collection asks for them.** Two different people who approve all of the keys have to say yes. An agent's person counts once, like everybody. The first yes is written into `key_yeses`, puts the card before somebody else and leaves one hour at most. One no ends it. The card names who said yes, and a yes of somebody who left or no longer approves is worth nothing. A request keeps the rule it was made under, and one that is still open takes on a rule that came since. Who released the keys is kept with the batch, so it stays true when they leave. The rule needs two people to begin and two to end: the first asks, the other agrees within an hour, and only when nobody else is left one person ends it alone. Such a key gets no more time and goes to no second computer without a new request. A handoff with such keys starts with the first yes, and its keys wait on a card of their own.
- **A running key comes along to a computer of the same person only.** On `/keys/use` and on the card a person takes a key that an agent of theirs holds to another connected computer of theirs. Both connections are theirs or their agents', and both prove themselves with a key of their own, so a browser or a v1 token is none. The end stays the same, and the event names who did it.
- **A cookie alone proves nothing.** A change with a session cookie needs our own `Origin` or `Sec-Fetch-Site: same-origin`, otherwise it is 403. Requests with a token are not concerned.

The app keeps a person's sign-in and its proof key in a file. Every agent of the same user can read that file, so this sign-in proves no person where a key is at stake. A test puts every operation on one side of this table.

| Path | With the sign-in of the app |
|---|---|
| `key.grant` approve, `key.extend`, `request.answer` with `release_with_key` or `allow` | refused. The answer names `/approve/{id}`, and the app opens that page |
| `key.ssh` with `verified` | refused, needs a browser session |
| `key.collection`, new or changed, since it names who approves, writes and sees | refused, needs a browser session. The same for a v1 token of a person |
| `key.set`, a new key or a new value | refused. The answer names `/keys`, the page where a person stores a key, and the app opens it |
| `key.grant` reject, `key.revoke`, `request.stop` | allowed, they only end or deny access |
| `key.request`, `request.handoff`, `request.claim` | allowed, a person still releases in the browser |
| `key.redeem`, `key.receive` | allowed, only for what was released or sent to this very connection |
| `event.undo`, `proposal.resolve`, a button in Slack | cannot touch keys |
| A browser session or another device out of the saved sign-in | impossible. `/approve` and `/connect` take the session cookie only, and a session starts with a mailed code. No operation changes a person's address |

The sign-in itself is one approval on `/connect`, for the client `zack-app`. It acts as that person everywhere else: it reads, writes issues and pages, resolves proposals, answers questions and releases work without keys.

An agent has a name of its own. It may store new keys where a collection names it as writer. A browser session can be stolen by the same user too, but not by reading one file.

### Services of others

Zack is a client of other MCP servers, so an agent needs no account of its own there. `hub/` in `zack-server` makes the calls, `zack_core::services` says who may.

- **A person connects it once, from `/access`.** Only owners and admins. A service with an account opens its own sign-in page (OAuth 2.1 with PKCE, `iss` and a state that works once, in the browser that began it). Nobody has access until the one question is answered: only me and my agents, or everyone here. Giving needs the browser, since the app keeps its sign-in in a file. Ending is possible for whoever has it.
- **The sign-in never leaves the server.** It is sealed like a key and goes to that service only. Everything the service says, names and descriptions of its tools as well, is searched for the token first. The log gets no word of a service. The root key can change without a new sign-in.
- **A renewal happens once.** Renewing spends the old token, so one task does it, under a lock in the process and on the row, and saves the new one even when the caller has left.
- **An agent sees what a pass opens.** `prime` has one line with the names, `tool.find` finds tools, `tool.call` calls one. Without a pass every answer is the one for a tool that does not exist. With `ask` the agent learns that it may ask: `request.ask` with `open` puts all it needs on one card, and one yes in the browser opens it, until the issue closes if there is one.
- **Look means look.** Only a tool that its service marks as reading can be called. With `work` also those that change something, and one that could delete something, or says nothing about it, needs a yes for every call: a card in the browser with its name and arguments, for the person of the agent or an owner or admin. The yes counts once, for exactly this call, within an hour. Names that speak of secrets start switched off. A tool that turns harmless later waits for a person, by a fingerprint of all that the service says about it.
- **Noted first, then sent.** A call uses up its idempotency key before it leaves. The same key never reaches the service twice, also when no answer came.
- **Everybody has their own mail.** Google knows a workspace by one entry of its own (`/google`, `google_clients`), and each person signs in for one purpose at a time, which only looks (`google.rs`). `tool.call` takes the sign-in of the person behind the agent and has no argument that could name another one. A pass alone reads nothing until that person signed in.
- **An own address.** An owner or admin can add any MCP service by name and address, with a key or with the sign-in it asks for. New and changed tools of such a service always wait for a person. An address never changes under a name that somebody has access to: the old one is disconnected first, and its access ends with it.
- **Only the open internet.** Every address, also those the service names for its sign-in, has to be a public name on port 443, checked at the moment of connecting (`outside.rs`, shared with `key.call`). No redirects.

### Folders of others

Agents read files that lie elsewhere without an account there. `folders/` in `zack-server` reads, `zack_core::shelves` says who may, and `/folders` is where people decide.

- **Three places.** Google Drive with the sign-in of the person who shares. A Drive folder that is open to everybody with its link, which needs no app and no sign-in, and where only names can be searched. A folder of a computer.
- **Google once for a company.** The same entry at Google serves mail and files, and each person signs in for the files on their own (`google::token` with the purpose `files`). The only scope for it is `drive.readonly`, and Drive only ever gets GET.
- **It starts closed.** A new folder is open to its owner and their agents. The owner can let others ask for it, and then they learn its name and whose it is. No answer says whether a file exists: a real one and an invented one read the same.
- **The owner picks.** `request.ask` with `open` of kind `shelf` goes to the owner of the folder and nobody else. The card lists the files that fit the words of the question, and the owner ticks one, some or all of it, for a time. Without a time it is a day, and never more than 31. The browser is needed, as for every pass.
- **Read where it lies now.** Before each read the way from the file up to the folder is asked for live, so a file that was moved out is closed at once. Links and shortcuts are not followed. The read is noted before the file is fetched, and nothing of a file is stored.
- **A computer answers for itself.** `zack share` opens the page where the person says yes, and only then writes the folder on a list in the private folder of the profile. The listener then holds one request open and answers what is asked for, in folders on that list only and until their end. Only a person in a terminal can put one there. A stop and the end count for the next file, whatever the server says, and a stop in the browser takes it from the list too. Closing the computer or letting no agents in empties the list. While somebody elsewhere reads, the screen there says so. Every step goes through the open handle of the folder before (`door/dir.rs`), so a link that comes meanwhile leads nowhere. Hidden files and files with keys are not there for anybody. A piece of a file goes to an agent as it is asked for, and the server keeps none of it, so an end is one. Nothing on the computer listens to the network.
- **Meetings.** A Drive folder can turn new recordings, transcripts and notes of Google Meet into one page for each meeting, in a project or for the owner alone. It is off until the owner says where. A page that somebody changed is left alone.

### OAuth token rotation

| From | Event and guard | To and effect |
|---|---|---|
| absent | create device challenge bound to client, proof key and PKCE S256 | pending |
| pending | validated human confirmation / denial / timeout | authorized / denied / expired |
| authorized | consume once with verifier, client and installation proof before expiry | active(0), issue one family |
| active(g) | current refresh, valid installation proof | active(g+1), replace current under row lock, retain sealed successor and previous digest for 30 s |
| active(g+1) | previous generation during grace with same proof identity | active(g+1), replay identical successor, no rotation |
| active | verified reuse outside grace or older spent generation | revoked, invalidate family and connection leases |
| active | logout / disabled / absolute expiry | revoked / revoked / expired |

Use signed generation identifiers and a random refresh secret with keyed digest. Reject unknown, invalid or incorrectly bound tokens without revoking another principal. For the grace interval coalesce another current refresh to the same live pair so no second successor can displace the first. Erase replay material at expiry of grace. Access tokens last 15 min and families 30 days absolute. Reject new access after revocation. Clients refresh once under a profile lock within 60 s of expiry or on one authenticated 401. See [installation and rotation](CONNECTOR_SPEC.md#installation-and-rotation).

## Vault boundary

- Keep a random 32-byte root outside Postgres, with versioned key epochs. Derive a wrapping key per version via ring HKDF-SHA256 with fresh salt and length-delimited workspace, epoch, object, version and purpose. Generate a fresh 32-byte DEK per stored value with the OS RNG. Use ring AES-256-GCM with distinct keys and fresh 96-bit nonces for data and DEK. Bind workspace, collection, immutable ID, name, version and purpose as canonical length-prefixed AAD. Authenticate before release. On any failure return a generic error and zero temporary buffers. Rewrap DEKs transactionally for root rotation, verify before retiring old epochs. Back up roots separately from data.
- Accept `key.set` only from a scoped writer over a private authenticated route: an agent's proven installation, or the page `/keys` with a person's browser session. Expected zero creates, otherwise compare the current version. Append immutable ciphertext and invalidate prior leases. Public actor SSH keys are Ed25519, parsed and fingerprinted in Rust. Replacing a key clears verification. A separate human administrator confirms the displayed fingerprint against a trusted channel. SSH registration confers no lease. `/ssh-key` is the page for it: a person stores their own key and sees its fingerprint, and an owner or admin other than them confirms it there.
- For text delivery, `key_ref` is optional. When present lock the exact stored version and require current version, same workspace, and metadata visibility for both claimant and recipient. On wait, prime expansion, list and replay recheck both parties. Return unavailable=true without ref on loss or rotation. No value is requested to finish a text handoff. No delivery implies permission to redeem. A plain sentence stays plain text.
- A credential handoff accepts private bytes only in the private delivery variant, bound to the original requester connection. Store a separate one-use envelope with deadline min(request deadline, now + 1 h). `key.receive` atomically consumes and erases the wrapped key and ciphertext before replying once. Race losers, expiry, stop and replays never retrieve bytes. Disallow one-use values in key batches.
- Use separate private request/response types without Debug, tracing, tool serialization, persistence to receipts or automatic retries of consumption. Apply allowlists to errors, traces, crash reports, events, history, outbox, search, snapshots and MCP. No plaintext secrets, auth material or raw bodies there. Public references contain only name and version. Trust ends at the server process, OS account and authorized child. Revocation prevents future retrieval and cannot erase a previously delivered copy.

## Compiled Truth and Temporal Facts

Each accepted Markdown save checks rev, writes an immutable page_versions snapshot and updates pages in one commit. Preserve old slug aliases for `[[slug]]`, `[[slug|label]]`, `[[project:slug]]` and `[[Z-12]]`. Parse explicit links outside code spans and fenced blocks. Resolve by unique workspace key only, keep unresolved links as text and revisit on alias creation. Bind graph nodes by (kind,object_id), update only edges derived from the changed source, and keep user predicates separate from reserved wikilink edges. Backlinks sort by distinct visible supporting sources descending, latest source revision time descending, then stable ID. Require visible endpoints and source on every traversal.

Fact validity is half-open `[valid_from,valid_until)` with null end unbounded. Reject empty intervals. Keep original fact text immutable. A versioned supersedes reference must identify a visible unsuperseded fact on the same page. Lock it, require a strictly later start within its interval, set its end to the new start, point superseded_by to the new row and insert the successor atomically. No automatic contradiction resolution. As-of reads filter the interval, including historical predecessors. History lists every version. A fact does not rewrite compiled truth.

Retrieval operates on authorized, current documents and time-valid facts. Plain text queries use indexed equality on lexemes and trigrams to narrow the candidates under row security. The union includes unindexed revisions. Syntax with operators uses the general retrieval path. Both paths apply visibility, project, time and kind filters before ranking. Index source revisions transactionally. For each channel select up to 100 candidates with stable reference as the final tie break.

1. Use a simple-config tsvector and websearch_to_tsquery, ordered by ts_rank_cd descending.
2. Use pg_trgm similarity on normalized title and text, descending, with positive matches only.
3. With the server's own model, rank visible passages by similarity above the limit of the model. A passage counts only while its digest equals that of the current text and borrowed title. Texts the model has not read, and names of people, are compared by their letters. So are the ten texts with most of the words. Words count twice.

Fuse by source with `RRF(d) = sum(1 / (60 + rank_channel(d)))` over contributing channels, one-based ranks, missing contribution zero. The issue with the number that was typed stands before all others, then an object whose whole title or name is the query, then the best text by its words or, when none has them, the closest spelling. The model has no part in these places. Then sort by the sum descending, then by stable ref. Return source, date, excerpt and `found_by`: `words` for the name, the number, or a text with every word as it was typed, small words included, because "on" and "off" turn a sentence around. Everything else is `similarity`: another form of a word, a slip, a missing word or only the meaning. It is related and may not answer. When every hit is only related, `hint` says so. Preserve a deterministic lexical-only result without network access. No algorithm promotes a hit to a fact.

## Migration and acceptance

`zack migrate-v1 --from <old_pg> --dry-run` reads a consistent read-only source snapshot using a DSN without inline credentials. Report counts, unresolved owners, ACL or relation conflicts, excluded rows and unreadable encrypted versions. No target writes or secret output. Map draft to proposal, doing to in_progress, review to in_review, trash to archived canceled, mid to medium. Preserve issue numbers, timestamps, links, sourced history and privacy. Read v1 envelopes with the original current and previous root epochs and exact source AAD (workspace identity, bundle ID, name and version). Preserve each identifier and version, verify decryption in memory and re-encrypt through the v2 vault. Do not copy ciphertext into a different AAD format. Never import old sessions or grants. Apply mode uses a local target, migration_map and checked batches. Stop on unmapped live data. Validate counts and digests against a restored copy before cutover. Retain the old store and rollback point. `--contacts` brings only the contacts and what was said to them into a workspace that was imported before. Other changes in v1 do not stop it, and a contact that arrived once is never touched again. New notes on it still arrive. Text over a limit is not lost: a name, company, address or number is cut and its full text opens the timeline, a note over 20,000 characters is split. The dry run counts both. `zack migrate-v1-rest --from <old_pg> --target <database>` completes a workspace that an earlier importer brought over: additive, repeatable, a dry run unless `--apply` is given. It brings the contacts too.

For tear-pbt enumerate every state × event pair above, including both sides of each guard, boundary clocks (deadline − 1 ms, equal, + 1 ms), wrong principals, stale bases and repeated keys. Model-check short traces and shrink failing long concurrent schedules. Compare reducer effects to committed Postgres state through the same public operations. Acceptance requires these witnesses.

- Race approvals with expiry, claim with withdrawal, undo with edit and two superseders with the same base. At most one wins. No partial event, issue, edge, lease or outbox artifacts survive a rejected transition.
- Race commits, rollback the first, drop stream hints and replay after pruning. Snapshot plus deltas converges with a new authorized snapshot. Revoke private access and check cached, search, graph, history and offload paths.
- Exercise 100 simultaneous identical key requests, changed payload, another caller, two target machines, rotation, wrong version, lease extension, expiry and one-use double fetch. Scan every nonprivate output for a fixture canary.
- Exercise 70 concurrent refresh attempts across CLI, daemon and MCP, kill the winning process after server commit, and replay during grace. Exactly one generation advances. A wrong proof cannot consume or revoke it.
- Run the [cold connector probes](CONNECTOR_SPEC.md#acceptance-probes) and compare the serialized catalogs and skill to [budget fixtures](API_CONTRACT.md#frozen-mcp-wire-fixtures). Runtime verification remains a release gate.

