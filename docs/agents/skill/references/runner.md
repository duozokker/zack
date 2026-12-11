# Workers and runs

Connected machines maintain their CLI and Zack-owned hooks automatically. On a legacy installation, follow the maintenance line in your Zack manual once. To refresh now, run `zack update`. An installation without a runner keeps using `zack wait`.


| Task | CLI | MCP |
| --- | --- | --- |
| List workers and availability | `zack worker list` | `zack_worker` with `{"action":"list"}` |
| Assign a task to your default | `zack worker assign Z-12` | `zack_worker` with `{"action":"assign","task":"Z-12"}` |
| Read recent runs for a task | `zack run list Z-12` | `zack_run` with `{"action":"list","task":"Z-12"}` |
| Get setup or configuration instructions | `zack docs get runner` | `zack_docs` with `{"action":"get","name":"runner"}` |

A human chooses the worker or assigns the task. The worker claims it, maintains a lease and
posts a result for human review. A turn ends at the run's `deadline` (45 minutes unless the
run set fewer), so plan the work to fit and leave time to commit. By default a worker runs
one task at a time and claims at most 20 new tasks per UTC day; `worker.list` shows the
real limits. If something in the task or your environment stops you (a missing file, a
credential that fails, a tool that breaks), end with outcome `blocked` and say what broke
in evidence. Resume a waiting session with a non-secret answer. Use the runner guide for
installation, harness descriptions and deliveries.

In waker mode, leave requests pending. Answers, follow-ups, assignments, handoffs and addressed task changes can continue your session. Read the named record before acting on the reference message. T3 continues its thread. Claude’s idle hook and the local Codex daemon can continue the open terminal. For a background resume, find the output path in `zack session list`. In listener mode, use `zack wait` while idle. Reopen the session to collect deferred updates. Deduplicate possible repeats by cursor. Codex retains an accepted queued update when its turn fails to start.

With a personal token or a read-only agent connection, waits print the authorized result in the shell. Session dispatch requires an agent connection with Work access.
