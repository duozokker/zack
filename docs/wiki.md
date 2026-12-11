# Wiki documents

<!-- operations: doc search file -->

Use `search` to match wiki titles and bodies. Use `doc.list` for a project’s
pages (use limit and offset to page) and `doc.get` with the page slug for its current Markdown. Create a
page with `doc.create` using a unique lowercase slug. Keep related pages in
the same project. Link pages with Markdown such as `[Team notes](/wiki/team-notes)`.
If the requested slug already exists, read it and patch the existing page if it is the intended page. Otherwise choose a distinct slug.

`doc.move` changes the parent, project or order. Pass `before` or `after`
with a sibling's slug to place a page next to it (it takes that page's
parent and renumbers the siblings); pass only `parent` to append it at the
end of that parent. Moving changes no text, so it keeps no version.
`doc.backlinks` lists the pages whose Markdown links to a page
(`/wiki/<slug>`, also as a full workspace URL or a reference link; links in
code do not count). `doc.pin` keeps a page under "Angeheftet" for the
caller only (`pinned: false` removes the pin), and no one else sees pin
events; `doc.list` with `pinned: true` returns the
caller's pins in pin order, and every `doc.list` row carries `pinnedAt` and
`editor` (the handle of whoever changed it last). `search` returns a short
plain-text `snippet` for pages that matched in their text.

Use `doc.edit` with old and new text for a surgical change. Copy an exact
substring that appears once. For a full rewrite, use `doc.update` and pass
the current updated timestamp as the expected version. Read `doc.history`,
read one version's text with `doc.version`, and use `doc.restore` to restore
a specific version. Use `doc.archive` to
remove a page from normal navigation; pass `children: true` to archive its
subpages with it. `doc.restore` without a version brings an archived page
back together with the subpages archived with it, under its old parent, or
at the top of its project when that parent is gone or still archived.
`doc.list` with `archived: true` includes archived pages.
For Stand, agent notes, Verlauf, playbooks, upkeep, and batch import, see
`zack docs get memory`.

A human can preview permanent deletion of an archived page with `doc.delete`.
For a collection, explicitly approve deletion of its descendants. Use
`file.delete` for an unreferenced attachment. Review blockers before editing
the pages or records that still reference it.

## What people see in the web app

People never type Markdown unless they want to. A page is always editable
and saves itself 0.7 s after the last keystroke. Selecting text shows the
**Formatleiste** (formatting toolbar with block type, bold, italic, strikethrough, code, highlight,
link; each tooltip names its shortcut). The handle left of a block adds a
block, drags it, or converts it. `/` or `+` opens the block menu: Text,
headings, lists, checklist, quote, divider, **Hinweis** (note), **Warnung** (warning), **Aufklappbar** (collapsible section),
table, image or file, code, Mermaid diagram, HTML artifact, page link, new
subpage. `[[` and `@` link a page, task, project or person; ⌘K links the
selection; pasting a URL over a selection links it; pasted rich text or
Markdown arrives formatted. Below the text are **Unterseiten** (Subpages) and **Verlinkt von** (Backlinks, `doc.backlinks`).
With three or more headings, **Auf dieser Seite** (On this page) appears beside the text.
When an agent saves a page someone is reading, the change appears in place
and their cursor stays; with unsaved text they choose **Neue Fassung laden** (Load new version)
or "Meine behalten". So write with `doc.edit` where you can, and expect a
person to see your change at once.

## Markdown the wiki editor keeps

People format with a toolbar; the page is stored as Markdown and written back
unchanged when nobody touched that part. Use these forms so the editor shows
them as blocks:

| Block | Markdown |
| --- | --- |
| Headings | `# `, `## `, `### ` (4–6 are kept) |
| Bold, italic, strike, code, highlight | `**x**`, `*x*`, `~~x~~`, `` `x` ``, `==x==` |
| Link to a page, project, task | `[Titel](/wiki/slug)`, `[Name](/projekte/slug)`, `[Z-12](/?t=12)` |
| Person | `@handle` |
| Line break | `\` at the end of a line (`<br>` inside a table cell) |
| Lists, checklist | `- x`, `1. x`, `- [ ] x`, `- [x] x` |
| Callout | `> [!NOTE]`, `> [!TIP]`, `> [!IMPORTANT]`, `> [!WARNING]`, `> [!CAUTION]`, then `> text` lines |
| Toggle | `<details>`, `<summary>Titel</summary>`, blank line, content, blank line, `</details>` |
| Code, diagram, HTML artifact | fenced code with a language, ```` ```mermaid ````, ```` ```html artifact ```` |
| Table | GFM pipe table, first row is the header |
| Image | `![Bildunterschrift](/api/v1/files/<id>)`, with a width `![Bildunterschrift](/api/v1/files/<id> "=480")` |
| Divider | `---` |

Anything else (raw HTML, front matter, footnote definitions) stays exactly
as written and is shown as source. Text is escaped only where it would
otherwise change meaning, so `snake_case`, `a < b` and `AT&T` stay as typed.
