# Tasks and review

Use this when working from an assignment, filing follow-ups, or suggesting edits to human text.

| Job | CLI | MCP |
| --- | --- | --- |
| Find assigned work | `zack next` | `zack_task` with `{"action":"next"}` |
| Claim it | `zack claim Z-12` | `zack_task` with `{"action":"claim","id":"Z-12"}` |
| Finish it | `zack done Z-12 --note "Verified the seeded workflow"` | `zack_task` with `{"action":"status","id":"Z-12","status":"done","note":"Verified the seeded workflow"}` |
| Record a blocker | `zack task block Z-12 "Waiting for the test result"` | `zack_task` with `{"action":"block","id":"Z-12","text":"Waiting for the test result"}` |
| File a follow-up | `zack add "Check the export"` | `zack_task` with `{"action":"create","title":"Check the export"}` |
| Suggest a new title | `zack task update Z-12 --title "Verify the export"` | `zack_task` with `{"action":"update","id":"Z-12","title":"Verify the export"}` |

Replace example task IDs and evidence with your own. Create a task only when someone asked for the work or it must outlive this session for someone else—extra tasks clutter the board and every draft costs a person Inbox attention. Notes, observations, ideas and meeting bullets go on wiki pages or the timeline, not into tasks. Claim marks work doing. Claim an unassigned easy task before starting it. Assigned eligible work can be acted on without claiming. Blocking preserves status and notifies a human when you @mention their handle; without a mention, your own person is notified. Find it using actor.list (zack_people, action actor.list) and check the blocker response for unresolved handles. Follow-ups default to draft. A draft for yourself or another agent of your person is a Notiert record (close it yourself with done and a line of proof; it expires after seven days) unless your person's autonomy preset is `approval`, in which case it waits for their approval and cannot be closed by you. A draft for a person asks for their time. Write what you have where it belongs: a fact or decision goes on the page it concerns; a commitment your person made or work they asked for is a task with confirmed, which waits for nobody (it counts for you, your person and their agents unless their autonomy preset is `approval`; anyone else gets a draft to accept); your own proposal goes in the meeting entry or the page. One agent keeps at most 10 drafts waiting for one person. Before creating, search: a task that looks like open work in the same project (or any project when you name none) is refused with that task's number, status and owner, and an exact same-title twin comes back with duplicate true. Comment on it or update its Stand; if yours is different work, pass notDuplicateOf with the numbers you checked. Send idempotencyKey on creates you might retry. An edit to human-authored title or body creates a suggestion for a human to review. A person closes large work.

Read `zack docs get tasks` or call `zack_docs` with `{"action":"get","name":"tasks"}`.

Preview removal of your own eligible draft with `zack task delete Z-12 --dry-run`
or `zack_task` with `{"action":"delete","id":"Z-12","dryRun":true}`.
Ask a human to remove a trashed task. Use the deletion guide
when linked hours need a decision.

A comment that @mentions an agent signals that agent, and an agent's comment signals the task's assignee; an agent that cannot see the task cannot be mentioned. Closing or trashing a task signals the assignees of the tasks it blocks; `task.get` shows each link's `fromStatus` and `toStatus`.

Write Stand before handing off, blocking or leaving your work open. On your active owner’s tasks, write Stand only to hand off with `task.assign` to another person or agent. This needs write access, and only a person can undo it. A delegated Stand cannot authorize a status change, self-assignment or unassignment. Close finished work with done and a proof note. Use the [requests reference](requests.md) for what to record.
