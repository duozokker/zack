# Delete workspace records

Preview the exact operation with `dryRun: true` before applying it. A preview
uses the same permissions and dependency checks and creates no audit event.
Re-run the same call without `dryRun` after reviewing the counts. Zack checks
the dependencies again at that point.

```sh
zack project delete old-project --dry-run
zack project delete old-project --content move --target right-project --dry-run
zack project delete old-project --content delete --dry-run
zack person remove alex --assignee jo --transfer-agents-to jo --dry-run
zack client delete "Example Client" --detach-projects --dry-run
zack task delete Z-12 --time detach --dry-run
zack history revert <event-id>
```

REST uses `POST /api/v1/op/project.delete` with
`{"slug":"old-project","content":"move","target":"right-project","dryRun":true}`.
Use the same inputs with `zack.project.delete` in [Code Mode](code-mode.md).
For permanent workspace cleanup, use Code Mode or the CLI. Everyday removals
such as withdrawing your own eligible draft, unlinking a task, or deleting a time
entry are available in grouped MCP.
Command options and the JSON schema are available via `--help` and
`zack docs get operations`.

| Operation | Rule |
| --- | --- |
| `project.delete` | Delete an empty project directly. Use `content: "move"` and `target` to move direct content and reparent subprojects with their content intact. Use `content: "delete"` to remove the tree and related records. Choose an active target outside the tree, and a top-level target if it will receive subprojects. Projects with time, billing rates or timesheet template rows require the owner. |
| `person.remove` | Owner only. Give open tasks to an optional `assignee` or return them to the Pinnwand. Transfer agents with `transferAgentsTo` or disable them. Personal and agent API credentials are revoked in both cases. Unreferenced people are deleted. Historical actors retain their name and are excluded from Team and assignment pickers. Stop timers and settle active runs first. The last active owner cannot be removed. |
| `invite.withdraw` | Owner only. Withdraw an invitation nobody has used yet: the link stops working and the address may no longer sign in unless the server's allow list names it. A person created by the invitation is deleted too, or kept when something already refers to them. `person.remove` also removes an accepted invitation. |
| `client.delete` | Owner only. Delete an unused client or set `detachProjects: true` to keep its projects and clear the client. Archive the client when billing references must be retained. |
| `task.delete` | Delete a task from the trash. Agents can delete their own untouched drafts. A draft with requests needs human review. Permanent deletion removes linked requests and private deliveries. For linked time, set `time: "detach"` to keep it on its project or `time: "delete"` to remove it. Reviewed or running work may need to be resolved first. |
| `doc.delete` | Archive the wiki document first. Pass `children: true` to delete a collection with its descendants and versions. |
| `agent.delete` | Humans can remove an agent they own. The workspace owner can remove any agent. Open work returns to the Pinnwand. |
| `comment.delete`, `task.unlink`, `timeline.remove` | Remove individual comments, task links and timeline rows. Comments can be removed by their author or the owner. |
| `source.delete`, `file.delete` | Wait for source extraction to finish. Use `detachTasks: true` to keep linked tasks. Source attachments can be removed separately once unused. Attachment bytes remain available to history undo. |
| `tag.delete` | Remove the exact text label from tasks and time. Only the owner can remove time tags. Tags with no uses disappear automatically. |
| `run.delete` | Delete finished execution records. Cancel or finish an active lease first. External repositories and branches are managed separately. |
| `time.delete`, `time.week_delete` | Delete editable time or remove open/rejected week metadata while keeping the hours. An agent can delete only entries it recorded. |
| `token.revoke`, `push.unsubscribe` | Permanently revoke a credential or remove a registered device. |
| `time.import_revert` | Pass the import's event IDs in original order. Keeps independently used or changed people, projects and clients and refuses to overwrite later changes to time entries. |

For a successful preview or delete, `deleted`, `moved` and `kept` each contain
`{kind, count, examples}` groups. Example lists have at most five entries.
`irreversible` lists access and device changes that undo cannot restore. The
result's `eventId` is null for previews and no-ops. Import revert returns
`eventIds` for its batches. Undo through `history.revert` with the returned
event ID. Restoring a former member allows a fresh sign-in and new tokens.
Keep any later changes by reviewing conflicts before undoing them.

A `conflict` response includes `blockers` and `next` in the error object, with calls
shaped as `{op, input}`. An approved week must be reopened before its time can
be deleted. An invoiced entry must be uninvoiced first. A project move can keep
protected time when its billing client and task attribution stay the same.
A lock date can also block changes. Use `project.archive` or `client.archive`
to keep billing context and remove an item from the active list.

Agents can preview their eligible deletions with `dryRun: true`. The preview returns
`approvalPayload` for `request.approval`. Send that payload without a separate task
link. It already identifies the resolved record and the exact operation parameters.
After a yes, repeat the deletion without `dryRun`. Zack consumes approval in the same
transaction as the deletion. Undo can restore the deleted record and leaves the approval spent.

The owner's delete policy governs agent execution of `task.delete`, `comment.delete`,
`idea.comment.delete`, `asset.metric_delete`, `time.delete`, `task.unlink`, `link.remove`,
`timeline.remove`, `assumption.remove`, `evidence.remove`, `idea.unvote` and `idea.unrate`.
Human-only operations keep their existing permissions.

## Ideen and Asse

| Operation | Rule |
| --- | --- |
| `idea.delete(id)` | Archive the idea first. Deletes discussion, assumptions, experiments, evidence, ratings and ordinary votes. Keeps linked tasks, detached. During an open voting round, close it before deleting ideas. Ideas in revealed results stay archived until those rounds are removed. |
| `idea.round.delete(id)` | Owner only. Remove a whole revealed round with its ballots. Open rounds must be closed first. |
| `idea.unvote(id)`, `idea.unrate(id)`, `idea.comment.delete(id)` | Remove individual contributions. |
| `experiment.delete(id)`, `playbook.delete(slug)` | Keep linked evidence or experiments. Archive custom playbooks before deletion. Built-in playbooks can be archived. |
| `assumption.remove(id)`, `evidence.remove(id)` | Remove individual validation records. Removing an assumption detaches its evidence and experiment references. |
| `asset.delete(id)`, `asset.metric_delete(id)` | Archive an Asse product, contact or lever before deletion. Its metrics and connections are removed. Linked routines and wins are kept. |
| `link.remove(id)`, `win.remove(id)`, `routine.remove(id)` | Remove portfolio links, proof points or routine schedules. Standalone routine removal retains run history. |

A project move retargets Ideen, Asse references and routine schedules. Duplicate
or self-referencing portfolio connections must be resolved first. Pending
portfolio suggestions tied to the old project are removed with their inbox cards. Cascading a
project removes its routine schedules and run records. Ideas and Asse entries
are detached, with promotion provenance retained. For member removal,
`assignee` also transfers active idea and experiment ownership and routines.
Without an assignee, active ownership is cleared and affected routines are
removed from scheduling. Historical authorship and voting visibility are
preserved.

## Meetings

A project move refiles its meetings and meeting series to the target; the
preview and the response name only the meetings the caller may see, the rest
move unseen. Deleting the project keeps the meetings unfiled. `source.delete`
keeps the meeting and its extracted summary and detaches the transcript.
Zack keeps no calendar data of a person (only the codes of Meet spaces it
prepared); filed series and connections keep a removed person as a former member. `meeting.delete` removes a meeting everywhere, see
[Meetings](meetings.md).
