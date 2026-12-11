# Wiki

Use this when looking up wiki content or patching a page.

| Job | CLI | MCP |
| --- | --- | --- |
| Search | `zack search "team-notes"` | `zack_search` with `{"action":"search","query":"team-notes"}` |
| Read by slug | `zack doc get team-notes` | `zack_doc` with `{"action":"get","slug":"team-notes"}` |
| Replace text | `zack doc edit team-notes --old "Original content" --new "Revised content"` | `zack_doc` with `{"action":"edit","slug":"team-notes","old":"Original content","new":"Revised content"}` |
| Pages linking here | `zack doc backlinks team-notes` | Code Mode: `zack.doc.backlinks({ slug: "team-notes" })` |
| Place after a sibling | `zack doc move team-notes --after onboarding` | `zack_doc` with `{"action":"move","slug":"team-notes","after":"onboarding"}` |
| Pin for yourself | `zack doc pin team-notes` | Code Mode: `zack.doc.pin({ slug: "team-notes" })` |
| Read an old version | `zack doc version team-notes 0f8e7d6c-5b4a-4321-9876-543210fedcba` | Code Mode: `zack.doc.version({ slug: "team-notes", version: "0f8e7d6c-5b4a-4321-9876-543210fedcba" })` |

Read the current text first. The old text must match exactly once. Include surrounding text if the phrase repeats. Use a short patch and retain the page’s structure. Callouts (`> [!NOTE]`), toggles (`<details>`) and `==highlight==` are blocks people see; the full list is in the wiki guide.

Read `zack docs get wiki` or call `zack_docs` with `{"action":"get","name":"wiki"}`.

Before asking a person, look in the wiki's memory, and write what you learn back with its source: [memory and playbooks](memory.md) (`skill/memory`) covers `prime` briefs, `doc.remember`, Stand, Verlauf and imports.

A human previews permanent removal of archived pages with
`zack doc delete team-notes --dry-run`. Ask the uploader or workspace owner
to remove an attachment after its references have been cleared. Read
`zack docs get deletion` for collection and attachment rules.
