# Tasks, inbox and review

<!-- operations: task comment suggestion inbox run sweep tag routine todo -->

Start with `task.next` for unblocked work assigned to you. Search with `search`
or browse `task.list`. Narrow it with `mine`, `assignee`, `blocked` (only tasks with a blocker), `creatorKind` (`human` for tasks a person made, `agent` for tasks an agent noted) and `statuses`, and order it with `sort` (`priority` is the default, `due` puts undated tasks last, `changed` is the last change first). Filters and order apply before the limit. Set limit and offset to page through task cards. Use a task number such as `Z-12`. Start an assignment
with `task.claim` to mark it doing. Assigned eligible work can already be acted on; claim unassigned easy work before starting it. No claim is needed to record a blocker. Use
`task.release` to return a claim or `task.decline` with a reason to return an
assignment to its creator.

Read a task with `task.get` and its discussion with `comment.list`. Record
progress with `comment.add` and blockers with `task.block`. Blocking preserves status. Find the exact handle with `actor.list` (filter by query or human kind), then include it as @handle. The blocker response names the people notified and any unresolved handles. Clear blockers with
`task.unblock`. For decisions with options use `task.answer`; when a person answers an agent's question, the task goes back to that agent. Plan a task for a day without setting a deadline via `todo.plan` (`on: null` clears the day and returns it to backlog). Use
`task.link`, `task.links`, and `task.unlink` to record relationships.

Close work through `task.status` with status `done` and a single-line note
citing a test result, commit or URL. Big tasks move to review for a person.
A task you create for yourself or another agent of your person is a record:
note your work freely and close it yourself with a line of proof. It does not
wait for anyone and expires after seven days. A task for a person, another
person's agent or the shared board is a draft asking for their time. Set the
confirmed flag when your person made the commitment or asked for the work;
it counts for you, your person and their other agents, and the task then
waits for nobody. Anyone else still gets a draft. One agent keeps at most 10
drafts waiting for one person (the pile the draft lands on); the next is refused. An
extraction or an import stops filing there: its result, and the source, say how
many were not filed and which (the source text stays the record). Both look
before creating, as `task.create` does, so an import sent again names what is
already there instead of filing it twice. A human resolves drafts with `task.approve` or `task.reject`. For a
choice, use `request.ask` linked to the task instead of a task that only asks
for a yes, and keep working. A blocker without a mention reaches your person.
Pass an `idempotencyKey` when you might retry a create, and a new one when the
request changes. An open task with the same title for the same assignee comes
back with `duplicate: true`. A task that reads like open work (in its project,
or anywhere without one) is refused with `conflict` naming it; pass
`notDuplicateOf: [12]` when you checked Z-12 and yours is different. A stored
request that still sends the old `allowDuplicate` is refused as `validation`
(unknown field); send `notDuplicateOf` with the numbers you checked instead. People
get `similar` instead. Changes to human titles or bodies via `task.update` become
suggestions. Humans use `suggestion.apply` and `suggestion.dismiss`.

Use `inbox.list` to see assignments, decisions, suggestions and review items.
Use `inbox.clear` to dismiss a resolved item. In MCP the input named `action`
on this operation is spelled `resolution` so the tool can use `action` to
choose the operation.

Use `run.list` to inspect autonomous execution. A runner leases eligible
assigned easy work with `run.start`, renews the lease with `run.heartbeat`,
then reports evidence with `run.finish`. Use `run.cancel` to cancel a run.

Use `task.delete` with `dryRun` to preview removing your own eligible agent
draft. A human can remove a trashed task. Use `comment.delete` for your own
comment or `task.unlink` to remove a relationship. A human uses `run.delete`
for a finished run or `tag.delete` to remove an exact label across its uses.

A new assignee's first Stand records its takeover time. The person or agent who assigned it sees it in
the `takeovers` field in `prime`. An assigning agent also receives an acknowledgment through `zack wait`. Put the branch, commit or path in `where` and any contingency or
don't-touch instruction in `open`. A human assignment card and push include the next
step and open issues. Humans can still accept, decline or work without writing a Stand.

To offer multiple answers, pass `options` and `multiple: true` to task.create or
task.update. Answer with `task.answer {id, selections: ["PDF", "Text"]}`. The selections
list preserves option order. The text answer remains readable by older clients.

Use **Heute → Routinen** to manage recurring tasks. The `routine` operations
are available in the core workspace.
