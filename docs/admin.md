# Projects, identities and history

<!-- operations: project timeline actor agent person token invite history me prime push area language -->

Read `project.list` and `project.get` for project slugs, focus and status.
Use `project.create` with a slug, name and tier. Pass the new project slug
to `task.update` to move a task. Update projects with `project.update`,
`project.status`, and `project.archive`. Use `timeline.list`,
`timeline.add`, and `timeline.remove` for project milestones.

Use `prime` to load your current work and workspace context, or `me` to
confirm your identity. Use `actor.list` for human and agent handles.
A human creates an agent with `agent.create`, then mints a credential with
`token.create` for that agent handle. The raw token is shown once. A human
can inspect or revoke it with `token.list` or `token.revoke`. Use the token
at the read-only MCP endpoint to limit tools in a particular connection.
Tokens themselves inherit the actor’s permissions and remain valid until
revoked or the actor is disabled. A human uses `agent.autonomy` to set the base action
policy for their own agents and `agent.action-policy` for a category on one agent.

The workspace owner invites a person by e-mail with `invite.create`
(address, optional name and mail language, `en` or `de`). From then on the
address may sign in, beside the server's `ZACK_ALLOWED_EMAILS`. The mail's
link signs the person in once within seven days; after that they sign in
with their address as usual. The mail goes out right after the invitation is
saved, outside the write lock; `invite.list` shows open invitations, each
with its `delivery` (`sent`, `sending` or `failed`), and the default mail
language. `invite.resend` mails a fresh link and ends the old
one, and `invite.withdraw` (preview with `dryRun`) withdraws an invitation
before it is used. `person.remove` ends access after that. Agents cannot
invite, so these operations are left out of grouped MCP (Code Mode and the
CLI list them).

Use `history.list` with a narrow filter such as task, project or `from`/`to`
dates. Pass the
event UUID to `history.revert` to undo an eligible change. Agents can only
revert eligible agent-authored changes. Later changes can make a revision
ineligible. On clients that manage notification devices, `push.list`,
`push.subscribe`, and `push.unsubscribe` manage Web Push subscriptions.

Preview `project.delete`, `person.remove` and `client.delete` with `dryRun`.
A human chooses whether to move or delete project content. The workspace
owner removes people and clients. Review reassignment, retained history and
irreversible revocations before applying. Use the [deletion guide](deletion.md)
for dependency choices.

Workspace owners can change areas with `area.set` and reverse the resulting
audit event through history. Read [Workspace areas](areas.md) or call `docs.get`
with `{"name":"areas"}`.

Choose English or German in Settings. `language.get` returns the person’s
choice, workspace default and resolved language. `language.set` accepts
`en`, `de` or `null` to follow the workspace. An owner can pass
`workspace: true` to set the workspace default, including `auto` to follow
each person’s browser or desktop system language.

- REST uses `POST /api/v1/op/language.set`.
- Grouped MCP uses `zack_people` with `action: "language.set"`. To inherit,
  pass `clear: ["language"]`. Read the current choice with `me`.
- Code Mode uses `zack.language.set({ language: "de" })`.
- CLI uses `zack language set de` or
  `zack language set --input '{"language":null}'`. Read with `zack language get`.

Agent-facing responses are in English. Use `prime.recipientLanguage` for the
agent’s person. `search`, `actor.list` and the person rows in `prime --names`
include `recipientLanguage` for other people.
