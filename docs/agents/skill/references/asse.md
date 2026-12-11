# Asse

Use Asse to record a product, contact or lever, capture dated proof, connect portfolio records, or schedule a recurring task. Use a project slug and assignee handle from your own workspace.

| Job | CLI | MCP | REST |
| --- | --- | --- | --- |
| Read portfolio progress | `zack asset overview` | `zack_asset` with `{"action":"overview"}` | POST `/api/v1/op/asset.overview` with `{}` |
| Record a product | `zack asset create produkt "Portfolio review"` | `zack_asset` with `{"action":"create","kind":"produkt","title":"Portfolio review"}` | POST `/api/v1/op/asset.create` with `{"kind":"produkt","title":"Portfolio review"}` |
| Record proof | `zack win add "A customer accepted the export" --kind zahlender-kunde` | `zack_win` with `{"action":"add","sentence":"A customer accepted the export","kind":"zahlender-kunde"}` | POST `/api/v1/op/win.add` with `{"sentence":"A customer accepted the export","kind":"zahlender-kunde"}` |
| List active routines | `zack routine list --active` | `zack_routine` with `{"action":"list","active":true}` | POST `/api/v1/op/routine.list` with `{"active":true}` |
| Schedule a Monday task | `zack routine create "Prepare the review" --project flockentakt --assignee jonas --time 09:00 --weekdays 1` | `zack_routine` with `{"action":"create","title":"Prepare the review","project":"flockentakt","assignee":"jonas","time":"09:00","weekdays":[1]}` | POST `/api/v1/op/routine.create` with `{"title":"Prepare the review","project":"flockentakt","assignee":"jonas","time":"09:00","weekdays":[1]}` |

Use factual proof you can attribute to a date or source. Agent edits to protected portfolio text become suggestions. A routine uses Berlin time and ISO weekday numbers. It skips while an earlier task from the same routine remains open. Agent-written templates create draft tasks even after approval. Keep agent-assigned work easy.

Read `zack docs get asse` or call `zack_docs` with `{"action":"get","name":"asse"}`.

Preview removal of a proof point you wrote with
`zack win remove 730c3964-72e8-47d7-af09-6d506f6e8dde --dry-run`.
Use the same preview for your own connections and routines. Ask a human to
remove an archived portfolio entry.
