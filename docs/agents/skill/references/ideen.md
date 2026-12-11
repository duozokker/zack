# Ideen

Use this when capturing a product idea, testing an assumption, or handing evidence to a human for a decision. Substitute the idea number returned by create. For REST, send each example body with your bearer token.

| Job | CLI | MCP | REST |
| --- | --- | --- | --- |
| Capture a draft | `zack idea add "Test the export idea" --tags validation` | `zack_idea` with `{"action":"create","title":"Test the export idea","tags":"validation"}` | POST `/api/v1/op/idea.create` with `{"title":"Test the export idea","tags":"validation"}` |
| Read its context | `zack idea get I-12` | `zack_idea` with `{"action":"get","id":"I-12"}` | POST `/api/v1/op/idea.get` with `{"id":"I-12"}` |
| Add an assumption | `zack assumption add I-12 "Teams will pay for saved time" --kind zahlen` | `zack_idea` with `{"action":"assumption.add","idea":"I-12","statement":"Teams will pay for saved time","kind":"zahlen"}` | POST `/api/v1/op/assumption.add` with `{"idea":"I-12","statement":"Teams will pay for saved time","kind":"zahlen"}` |
| Read the playbook | `zack playbook get markt-wettbewerbscheck` | Code Mode: `return await zack.playbook.get({ slug: "markt-wettbewerbscheck" })` | POST `/api/v1/op/playbook.get` with `{"slug":"markt-wettbewerbscheck"}` |
| Start the experiment | `zack experiment start I-12 markt-wettbewerbscheck` | `zack_experiment` with `{"action":"start","id":"I-12","playbook":"markt-wettbewerbscheck"}` | POST `/api/v1/op/experiment.start` with `{"id":"I-12","playbook":"markt-wettbewerbscheck"}` |
| Record evidence | `zack evidence add I-12 "Three products charge for CSV export" --kind wettbewerber --verdict stuetzt --strength meinung` | `zack_experiment` with `{"action":"evidence.add","idea":"I-12","text":"Three products charge for CSV export","kind":"wettbewerber","verdict":"stuetzt","strength":"meinung"}` | POST `/api/v1/op/evidence.add` with `{"idea":"I-12","text":"Three products charge for CSV export","kind":"wettbewerber","verdict":"stuetzt","strength":"meinung"}` |
| Read round status | `zack idea round status` | `zack_idea` with `{"action":"idea.round.status"}` | POST `/api/v1/op/idea.round.status` with `{}` |
| Promote after a human decision | `zack idea promote I-12 project --reason anderes` | `zack_idea` with `{"action":"promote","id":"I-12","to":"project","reason":"anderes"}` | POST `/api/v1/op/idea.promote` with `{"id":"I-12","to":"project","reason":"anderes"}` |

- Agent-captured ideas arrive as Funke drafts. Ask a human to approve them. Propose edits to approved text for human review.
- Use the round action for blind voting. Submit votes before the deadline. The open round shows only your ballots, and a human closes it to reveal results.
- Fix the hypothesis, metric, threshold and deadline before starting. Use Meinung for observations and Einsatz for actual commitments. Conclude with the result, outcome and learning.
- Humans decide and promote. A reason, learning and revisit trigger are optional; suggest them in a comment when you know them. Project promotion links the idea and moves its open tasks.

Read `zack docs get ideen` or call `zack_docs` with `{"action":"get","name":"ideen"}`.

Preview removal of your own rating with `zack idea unrate I-12 --dry-run` or
`zack_idea` with `{"action":"unrate","id":"I-12","dryRun":true}`. Use
`dryRun` when removing assumptions or evidence you recorded. Ask a human
to remove an archived idea, an experiment or a playbook.
