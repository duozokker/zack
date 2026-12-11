# Zack's simplicity budget

Anyone may lower a limit at any time. Raising a limit requires a sentence in the
pull request saying what was removed or folded away instead, or why that was
impractical.

[simplicity-budget.json](../simplicity-budget.json) keeps a ceiling and a target
for each measure. The regular test run fails above a ceiling and names new or
expanded contributors. The target records where the product should end up. Run
`bun run simplicity` for a Markdown table. Distance is the current count minus
the target.

The UI counts the destinations and icons in the rail, the largest visible tab
set for a member and for an owner, capture metadata before any “more” control,
first-page keyboard shortcuts, the Inbox card stack and adjacent boxes, and the
sections a member sees in settings. The test reads the navigation and shortcut
registries, tab definitions and JSX. Compact rail counts cover destination
icons, excluding actions and individual project links. Capture counts use a
product project so its side picker is included.

The default workspace uses core, Wiki, and agent execution. Operations in
those areas count toward the total and their grouped MCP namespaces before
discovery filtering.
The MCP byte counts are UTF-8 bytes of the actual `tools/list` result, excluding
the transport envelope. Setup bytes use the served Markdown with a fixed
example origin. The `prime` measure counts the compact MCP briefing text for a
fresh agent in a fixed, in-memory demo workspace with two tasks and an Inbox
card. Desktop blocker coverage counts the request kinds in the desktop startup
allowlist. Today all request variants share one `request` Inbox kind.

Meet a byte budget by removing duplicates, folding operations or moving rare ones to
Code Mode, never by cutting what a field means, when to use a call, or which limit
applies. A description that loses its meaning to fit is a regression; raise the limit
with that reason instead.

Move infrequent controls behind “more,” reuse an existing page for a new
view, and use [code-only discovery](code-mode.md)
for operations outside the daily loop. When lowering a limit, refresh its
baseline names so the failure message can point to the next addition.

## What this does not catch

- Rail checks route links and navigation entries in Rail.tsx. It misses destinations implemented in a child component or through a click handler.
- Tabs guard the inputs to PageTabs and the `areaViews` lists in `shell/views.ts` that `ViewSwitcher` renders; views behind its "Mehr Ansichten" menu are not counted. A custom tab bar needs its own count source.
- Capture checks the metadata row. It misses controls rendered elsewhere or added inside a field picker.
- Inbox checks route-level panels and layout wrappers. It misses extra boxes inside an existing panel.
- Member settings counts the shared form and sections through layout divs, skipping panels behind `role === "owner"`. It cannot evaluate other role or feature gates or sections inside another component.
- Agents counts page-level panels. Sections inside a page-level component need a registry to be counted separately.
- Keyboard help counts registry entries and direct key labels. It misses shortcuts rendered inside another component.

A component rebuilt around a registry must export it and be counted from it.

The grouped worker tool covers availability and assignment. The grouped run
tool reads runs and their output. The runner protocol and administrative
operations remain available in Code Mode or the CLI.

## Keep grouped tools focused

Use `request.return` to decline a handoff and `request.wait` to receive replies
and addressed events. Installed hooks use `request.prompt` and workers use
`run.finish` through REST. These machine operations are also available through
Code Mode and the CLI.

Keep maintainer runbooks out of the agent setup guides. Keep the primary setup
path on `/setup.md` and link to separate guides for other setup methods.

Group the Meetings tools for reading, listing and searching. Use Code Mode or
the CLI to connect providers, sync meetings and submit or review proposals.
Use `history.list` with `entityId` for a meeting's history, and
`source.list` with the `processing` filter for sources held for later.
