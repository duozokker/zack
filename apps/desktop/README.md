# Zack Desktop

Zack’s native Rune app in the "Glut im Glas" look: smoked glass over coloured light on near-black.
Chrome marks the one primary action, completion and the logo. Ember marks urgency, and the shimmer
marks agents only. Every read and write goes through Zack’s REST operations (`POST /api/v1/op/<name>`),
with SSE for live refresh.

![Heute](docs/today.png)

## What is native

The rail matches the web app: **Heute**, **Pinnwand**, **Inbox**, **Backlog**, the project tree
grouped by tier, **Projekte**, **Alle Aufgaben** with list, sortable table, board, graph and filters, **Team**,
**Verlauf**, **Wiki** and **Agents**. **Neue Aufgabe** sits in the rail on every screen; task lists
(not the board) also float it over their rows, which fade out beneath it. On a short window only the project tree
scrolls, so the navigation is never cut off.

- **Bereiche.** Owners can switch workspace areas in settings. Navigation follows the workspace snapshot.
- **Heute** groups your work, then "Wartet auf Freigabe", then "Entwürfe, warten auf dich". Clicking
  the ring completes with a short chrome moment; the keyboard completes instantly.
- **Neue Aufgabe** accepts multiline details, inline token suggestions, field pickers and answer options.
  The project and assignee start from the current screen.
- **Transkript / Audio** on Heute (T) opens a native picker or a pasted-text form. Drop a transcript or
  audio file over the window to open it directly. Recent sources show processing results and retries.
- **Sprachnotizen** record in the composer for up to five minutes. Preview or discard the audio before
  saving. Pinnwand and task details play uploaded memos, and the task panel shows transcription status.
- **Pinnwand** lists unassigned tasks with **Nehme ich** (claim) and **Abgeben** (release) in the detail panel.
- **Backlog** supports pulling tasks into Heute, extending their expiry, and moving them to **Papierkorb**.
  Restoring a task requires a reason.
- **Alle Aufgaben** supports status and tier filters, sortable columns, and board moves by drag or keyboard.
- **Team** shows active agent runs with cancellation and links to their tasks.
- **Drag tasks** from a list, board, or Team onto a project in either sidebar layout to file them.
  Drop on **Heute** to schedule work for today and claim it if it is unassigned, **Backlog** to defer
  it, or **Pinnwand** to make it available. On **Team**, drop onto a person or agent to reassign it.
  The destination highlights while you hold a task it can accept. Escape cancels the drag.
  After a drop, use the toast’s Undo button or Ctrl/Cmd+Z.
  [See a held task over a project](docs/task-drop.png).
- **Inbox** is one pile of cards, as on the web (`docs/INBOX-CARDS.md`). The server decides what a
  card is and whether it waits: every `inbox.list` row carries its `card` and `role`, the desktop
  groups rows by `card` and counts only blocker cards, so the header, the rail and the Dock badge say
  what the web header and `prime` say (`waitingCards`). Each card offers up to four options, numbered
  1 to 4 under it (a question's answers as rows inside it), → the yes, ← the no or not now. Each
  action clears only what it covers: **Verlängern** clears the expiry notice and leaves the question
  as the task's next card; answering clears the question and the assignment.
- **Bursts:** the drafts one agent made in one go are one card, "47 Entwürfe von @agent", with
  **Alle übernehmen**, **Alle verwerfen** (armed) and, opened, a box per draft: "k übernehmen", "Rest
  verwerfen", "Auswahl aufheben". Each is one write and one undo (`task.approve` / `task.reject`,
  reverted together). A card keeps its place and key while drafts join or leave it.
- **Key requests** group the keys by collection ("Sammlung orchard", or someone's own keys), each group
  with when it applies (now, or once the collection's owner agrees too). A box carries what the server
  offered, `collection/NAME` or a bare name on cards from before collections, and sends it back
  unchanged; all start ticked, "k von n freigeben" approves the ticked ones,
  **Ablehnen** or "Mit Nachricht ablehnen …" (R) declines; the result line comes from `key.status`.
- **The wiki digest** is one card per day with its lines: a page to confirm (**Stimmt noch**,
  `doc.verify`), a project to wake (**Aufwecken**, `project.restore`), suggestions and drafts to see on
  their page. It leaves the pile when every line is settled.
- **Agents' requests** are cards in the same pile (`inbox.list` with `includeAllKinds`, details from
  `request.list`): a question with its options, the recommended one marked, its deadline and what
  happens without an answer, and "Etwas anderes …" for a free answer; an approval with the exact
  bound values (an approval with a parameter missing its name or value says it is incomplete and
  offers no **Freigeben**); a clarification one question at a time; a take-over ("Erledigt"); a
  handoff decision; and a private credential field that is masked, never logged, and wiped once sent
  and on every way off its card (another screen or project, a modal or the task panel over it,
  a refresh without the request, the window closing). Esc blurs a filled field and keeps its masked draft. Every answer control is keyed and checked by
  card and question, and nothing (key, click, swipe) answers a card and question until Rune reports a
  presented frame that showed them (`State::answerable`). After an answer the pile says where it went
  ("„Breit“ · claude-toni arbeitet weiter"); Z takes it back where the server allows it.
- **Meetings** (behind the workspace's Meetings switch; `docs/meetings.md`): a meeting belongs to the
  one person who gets its card, and only they see it until they share it. Its card asks whether to
  read it at all (**Auswerten** / **Verwerfen**, `read` / `skip`) or, collapsed, offers only
  **Details** and **Alle verwerfen**; opened, it shows every proposal in full and editable (task title
  and text, a note on an existing task, a decision with "entschieden am"), the quote under each, and
  accepts exactly the proposals shown with the wording as shown. The meeting page uses the same
  review (`views::meetings::review`) and adds what was decided, the meeting's tasks, the earlier
  meeting's, "Mit dem Team teilen" (said first, then final) and the project. The list of meetings,
  connecting Google with a pasted key, the Slack switch, the rules and retention open from Settings →
  Workspace (owners), a card (O), a `zack://meetings/<id>` link or a pasted transcript, which becomes
  the person's own meeting. Meeting content lives only while a view shows it and never in a log.
- **Agents → Übergaben** lists hand-overs (**Stoppen**, **Lieferung sperren**) and **Offene eigene
  Anfragen**, each withdrawn with a reason (`request.stop`), 15 a page.
- **For you and Notiert:** the pile holds only blocker cards: first what an agent waits on (an
  open request for this person), by deadline; then people's before agents', then the earlier date,
  then the older arrival (the web's `order.ts`). A waiting card that arrives behind the pile is
  named in one quiet line above it; F or a click brings it forward. The Keys screen shows waiting
  key requests on top, with the Inbox card's ticks and choices. An answered request says who
  answered, when and through which door (its Notiert row, and a notification's notice). Records are under **Notiert** (N),
  grouped by sender: an agent's notes for its own work, a task the person's own agent put on their
  list, an ended key grant, a withdrawn or answered request, a settled digest, notices. Each row has
  the card's own right-hand option (Festschreiben, Gesehen, Gelesen) and its left-hand one; the header
  offers "Alle festschreiben" when every row keeps a draft and "Alle abhaken" otherwise. Records never
  count and never notify. Every card names its sender (a person, your agent, a colleague's agent and
  whose) and its project, and opens in place on a click or Enter.
- **Task detail** includes inline title and description editing, assignment and dates, blockers,
  answer options, task links, filterable comments, agent runs and per-task history.
- **Task actions** show a timed toast. Use **Rückgängig** or Z to revert the latest action.
- **Ctrl/Cmd+K** opens the command palette with task actions, navigation and search. **?** lists
  shortcuts, and **[** toggles the rail.
- **Wiki** is a full client and writes like a document, with no edit or preview mode. One click on a
  page opens it and unfolds its children; the open page and its parents stay unfolded and highlighted.
  The tree has **Angeheftet** and a section per project plus Allgemein; the start page shows pinned,
  recently changed pages with who and when, and each project's pages. N creates a page in one step
  (title selected), **Neue Unterseite** in the menus a subpage; drag and drop, Ctrl/Cmd+Shift+arrows or **Verschieben …** move
  pages, and archiving takes the subpages along; every one of these has an undo toast. **Archiv (n)**
  under the tree restores a page or deletes it for good with its subpages and versions
  (**Löschen**, then **Endgültig löschen**, `doc.delete`), undoable right after. The text is a
  native rich editor on Rune's text input: bold looks bold, headings, lists, checklists, quotes, code,
  links, tables, images, callouts, toggles and Mermaid (rendered natively) look like themselves while
  you write. Selecting text shows the Formatleiste, `/` the block menu, `[[` the link picker;
  Ctrl/Cmd+B, I, E, Shift+S, Shift+H and K (a link while writing; elsewhere K opens the palette)
  work, and so do Markdown typing shortcuts. Rich text pasted from a browser arrives formatted.
  Autosave runs 700 ms after typing and on Ctrl/Cmd+S; a conflict banner offers "Neue Fassung laden"
  or "Meine behalten"; an agent's change appears in place without moving the cursor. Pins
  (`doc.pin`), **Verlinkt von** (`doc.backlinks`), moves and versions use the same server operations
  as the web, so they show there and for agents. **Auf dieser Seite** lists the headings on wide
  windows. Files go in by dialog, drop or paste and upload in the background; images show inline
  and attachments open or save. **Versionen** previews and restores older versions, with undo.
  The Markdown is the web editor's, byte for byte (tests share the web's fixtures).
  Only HTML artifacts stay a card that opens in the browser.
- **Agents** connects agents with a copyable prompt, creates agents, manages personal and agent
  tokens, and shows recent agent activity. A new token is displayed once and masked by default.
- **Einstellungen** edits your profile and sets, for this device, the **Darstellung** (Glut, or
  the flat **Schlicht dunkel** and **Schlicht hell**, as on the web; `ZACK_LOOK=dark|light`
  overrides it for screenshots), interface sounds and system notifications.
- **Verlauf** filters the audit trail by project and actor, loads older entries, shows changes
  and restores the previous state with confirmation.
- **Projekte** has a **Neues Projekt** button on the page and a plus beside **Projekte** in the rail.
  **Bearbeiten** changes the name, area, colour, product focus and parent. **Archiv** lists archived
  projects and restores them through the audit trail. Timeline entries can be added, opened, removed
  and restored.
- **Graph** draws open tasks and their relationships in Alle and projects. Links can be
  created, removed and restored from the graph.
  The project graph’s link picker can miss selected endpoints outside the 500-task workspace snapshot.
- **Ideen** (`g d`, behind the workspace's Ideen switch) follows the web's simplified idea board:
  two tabs, **Ideen** (the Wand: capture with duplicate hints, plain votes, filters and sort folded
  under "Filtern und sortieren") and **Archiv**, with **Pipeline**, **Matrix**, **Experimente** and
  **Vorlagen** behind "…". The pipeline takes the list keys (↑/↓/←/→, Enter) and moves a card with
  Shift+←/→ (undo with Z); the matrix is drag only, as on the web. An idea's page shows the decision
  bar (stages, "Als Projekt starten", "…" for Parken and Verwerfen), the verdict in words with the
  ratings folded under it, and folded Annahmen, Experimente, Belege and Notizen. `I` or the palette's
  "Idee festhalten" captures an idea from anywhere; experiment, revisit and draft cards come through
  the Inbox; a project that began as an idea says "Aus Idee I-n"; `zack://ideen/I-<n>` and wiki
  links to `/ideen/I-<n>` open the idea. With Ideen off, all of it is gone: rail, `g d`, `I`, the
  palette, search hits, deep links and the help sheet's rows. The web's menus (Mehr Ansichten,
  Anders entscheiden, a template's actions) unfold inline, because the desktop opens menus only on a
  secondary press.
- **Asse** (`g s`, behind the workspace's Asse switch) follows the web's views: Überblick, Kontakte
  and Erfolge, with Produkte and Hebel (list and 5×5 value/effort matrix) behind **Mehr Ansichten**.
  Erfolge is a wall with filters and pinning; **Erfolg festhalten** also comes from the palette. A
  product that is a project opens the project and shows its Stand. Entries open in a side sheet with
  ratings, facts, Markdown notes, metric sparklines, connections (add and remove), wins, routines and
  open tasks. Routines (schedules, pause/resume, manual run, run history) live under **Heute** behind
  **Routinen**, also with Asse off; then a routine has no lever to file it under.
- **Zeit** (`g z`, in the rail and the palette) follows the merged web time area: one line to type
  into (`time.phrase` reads it; Enter starts the timer or logs past time, ↑/↓ pick a match), Zuletzt
  capsules and recent projects with client names, the running card, the week with plain sums
  (targets and Saldo only for people who set target hours), day rows with gaps and the suggestions
  that fit (never over tracked time; **Alle N übernehmen** is one write and one undo), and
  **Woche einreichen** for the last open week with time. Rows: ↑/↓ or J/K, Enter edits, Space
  selects, S continues an ended entry, ⌫ deletes; ←/→ change the day in Liste (Shift: the week).
  Team (owner) has **Freigaben**: one card per submitted week, approved at the revision it showed,
  **Alle ohne Auffälligkeiten freigeben** as one batch. Abrechnung starts with what is open per
  client, opens that client's invoice as the server drafts it (`time.invoice_draft`), asks for a
  missing address and rates, hands it to an owner's agent (`time.invoice_handoff`, which holds the
  entries until **Als abgerechnet markieren** or **Zurückholen**). In the Inbox a submitted week is a
  card (Freigeben / Ablehnen); a returned week, a runaway timer, a reminder and a budget warning are
  Notiert rows that are never counted. Shift+T opens the line or stops the timer. With the time area
  switched off (Einstellungen → Bereiche) the rail entry, timer, palette commands, menu item and help
  rows disappear and no `time.*` call is made. `cargo test live_time -- --ignored` proves every time
  call against a live server.
- File uploads are
  one click away through **Im Browser öffnen** (Ctrl/Cmd+Shift+O), which opens the matching web page.

| | | |
| --- | --- | --- |
| ![Inbox](docs/inbox.png) | ![Detail](docs/detail.png) | ![Palette](docs/palette.png) |
| ![Frage eines Agents](docs/inbox-question.png) | ![Karte geöffnet](docs/inbox-open.png) | ![Notiert](docs/inbox-records.png) |
| ![Pinnwand](docs/pinnwand.png) | ![Board](docs/board.png) | ![Projekt](docs/project.png) |
| ![Team](docs/team.png) | ![Verlauf](docs/verlauf.png) | ![Wiki](docs/wiki.png) |
| ![Agents](docs/agents.png) | ![Einstellungen](docs/settings.png) | ![Bereiche](docs/areas.png) |
| ![Projekte](docs/projects.png) | | |
| ![Timeline](docs/timeline.png) | ![Graph](docs/graph.png) | |
| ![Transkript](docs/transcript.png) | ![Sprachnotiz](docs/voice.png) | ![Tabelle](docs/table.png) |
| ![Tastenkürzel](docs/shortcuts.png) | ![Zeit](docs/zeit.png) | ![Abrechnung](docs/zeit-billing.png) |
| ![Neue Aufgabe](docs/composer.png) | ![Anmelden](docs/sign-in.png) | |
| ![Wiki: Schreiben](docs/wiki-edit.png) | ![Wiki: Versionen](docs/wiki-versions.png) | ![Wiki: Konflikt](docs/wiki-conflict.png) |
| ![Wiki: 900 px](docs/wiki-narrow.png) | ![Wiki: Blockmenü](docs/wiki-slash.png) | ![Wiki: langer Titel](docs/wiki-long.png) |
| ![Ideen: Wand](docs/ideas.png) | ![Ideen: Pipeline](docs/ideas-pipeline.png) | ![Ideen: Detail](docs/ideas-detail.png) |

[Agent-Freigaben](docs/agent-policy.png) · [Aufgabenstand](docs/task-stand.png) ·
[Geteilte Textübergabe](docs/inbox-shared-handoff.png)

[Update available](docs/update-notice.png) · [Restarting](docs/update-running.png) ·
[Version in settings](docs/update-settings.png)

[Add a project](docs/project-add.png) · [Edit project details](docs/project-edit.png) ·
[Project archive](docs/project-archived.png)

Context menu captures cover [tasks](docs/context-task.png), [projects](docs/context-project.png),
the [project rail](docs/context-project-rail.png), [project header](docs/context-project-header.png),
[wiki](docs/context-wiki.png), [people](docs/context-person.png), [agents](docs/context-agent.png),
[tokens](docs/context-token.png), [timeline](docs/context-timeline.png), [inbox](docs/context-inbox.png)
and [history](docs/context-history.png).

![Asse](docs/asse.png)

![Heute: Routinen](docs/routinen.png)

The captures use the headless binary with mock data: `python3 scripts/docs_screens.py
target/debug/zack-desktop` renders most of them again after `cargo build --locked`.

## Build and run

From `apps/desktop`, with Rust 1.99 or later and a native linker installed:

```sh
cargo build --locked
cargo run --locked -- --mock
cargo run --locked
```

Cargo fetches the pinned Rune revision and its renderer patches. Use `cargo build --locked --release` for the native release binary. The binary is named `zack-desktop` (`zack-desktop.exe` on Windows).

Sign in with your email and the six-digit Zack code. If the build has no default server, enter
your Zack server's HTTPS origin. The app creates a personal token named after the computer and
closes the temporary web session. Tokens appear under **Agents** and can be revoked there.
**Abmelden** removes the desktop credential after the server confirms the token is revoked.
If Zack cannot confirm revocation, you can retry or choose **Nur lokal abmelden** and revoke the
token under **Agents** after signing in again.

The credential goes into macOS Keychain, Linux Secret Service or Windows Credential Manager.
Linux systems without Secret Service or a default collection can fall back to a private `0600` file at
`$XDG_CONFIG_HOME/zack/desktop-session.json` (or `~/.config/zack/desktop-session.json`). If the
native store is in use, the local file only records which store to read. Older desktop builds
shared the CLI credential. Sign in again on first launch of this release to create a device token.

| Setting | Effect |
| --- | --- |
| `ZACK_DEFAULT_URL` | Build-time Zack origin. Release builds read the GitHub Actions variable of the same name. |
| `ZACK_URL` | Override the default origin at runtime, useful for local development. |
| `--mock` or `ZACK_MOCK=1` | Use an in-memory demo with German sample tasks, inbox cards and comments. |
| `ZACK_PLAIN=1` | Select Rune’s CPU rendering path for the native window. Zack also selects it when GPU initialization fails. |
| `ZACK_GLASS=0` | Turn off the system material (macOS glass, Windows Mica) and paint the backdrop instead. |
| `ZACK_DESKTOP_VERSION` | Version override for local update tests. Release builds use the shared product version. |
| `ZACK_DOWNLOADS_URL` | Build-time release feed, matching the web server's public release base. |
| `ZACK_UPDATE_PUBLIC_KEY` | Build-time 32-byte Ed25519 public key in lowercase hexadecimal. |
| `ZACK_CARRY_OVER_APP_ID` | Build-time identifier that installed apps of this line had before. Unset: nothing is carried over. |

## Window and desktop integration

| Platform | Window material |
| --- | --- |
| macOS | System glass (`NSGlassEffectView` on macOS 26, vibrancy before) behind a transparent window, with a unified 52 pt title bar and native traffic lights. |
| Windows 11 | Mica behind a transparent window with Rune’s drawn caption buttons. Where DWM refuses Mica, the app paints its own backdrop. |
| Linux | The painted backdrop (blurred colour light under smoked glass). |
| No GPU | Rune’s CPU path with an opaque, unblurred version of the same backdrop. |

With *Reduce transparency* on, the system material is turned off; with *Reduce motion* on, springs
become instant. Keyboard actions never animate.

- **Fonts:** Instrument Sans and Geist Mono are bundled (`assets/fonts`, SIL OFL 1.1).
- **Notifications** for new inbox items, and an **unread badge** on the Dock or taskbar icon.
  Click a notification to open its task.
- **Window placement** is remembered in `zack/desktop-window.json` next to the session file.
  On macOS, the red button and ⌘W hide the window while Zack stays connected and keeps its Dock
  badge. Open it again from the Dock, the app switcher, a notification or a `zack://` link. ⌘H hides
  the app, ⌘M minimizes the window and ⌘Q quits. On Windows and Linux, Close hides the window if
  the system tray is available. The tray offers **Zack öffnen** and **Beenden**. Linux desktops
  without an active StatusNotifier host quit on Close once pending work is safe. If the tray host
  disappears while the window is hidden, Zack shows it again. Launching Zack again brings the
  running window forward.
- **Menus (macOS):** *Ablage* (Neue Aufgabe ⌘N, Suchen ⌘K, Im Browser öffnen ⇧⌘O, Abmelden) and
  *Gehe zu* (⌘1–⌘9). Windows and Linux have no menu bar; every command has a key in the window.
- **Deep links:** `zack://task/Z-12`, `zack://heute`, `zack://inbox`, `zack://pinnwand`,
  `zack://projekte`, `zack://projekt/<slug>`, `zack://wiki/<slug>`, `zack://agents`. A second launch hands its link to the running app.
  The macOS bundle declares the scheme in `Info.plist`; the Linux desktop entry declares
  `x-scheme-handler/zack`. On Windows the app points the per-user
  `HKEY_CURRENT_USER\Software\Classes\zack` entry at itself on every start (Rune's
  `register_url_scheme`). A link that arrives before the saved session is loaded, or before sign-in,
  opens once the app is connected.

## Releases

`.github/workflows/desktop-release.yml` builds, tests and packages all three archives. The Mac
build targets Apple Silicon and Intel and is signed ad hoc, not notarized. `scripts/package.py`
writes `latest.json` with each archive's size and SHA-256. With an update key configured, every
entry is signed and the app installs only updates signed by the key compiled into it; without
one, the app has no update feed and people download new versions themselves.

Where the archives go depends on the repository. The workflow in a public checkout attaches them
to a GitHub Release for a `desktop-v<version>` tag after a second maintainer approves. A deployment
can instead upload each archive to S3-compatible storage such as R2 (`package.py publish`) before
updating its signed entry in `latest.json`. The version, date and commit are tracked per platform.
The desktop updater compares only the installed platform's signed build version, so two builds of
one product version can update correctly. Signed-in users can find the download and their
platform's version in the account menu.

Create the Ed25519 signing key once. Put the PEM contents in Actions secret
`ZACK_UPDATE_PRIVATE_KEY` and the command's hex output in Actions variable `ZACK_UPDATE_PUBLIC_KEY`.
Use the same public key for all three builds.

```sh
umask 077
openssl genpkey -algorithm ED25519 -out zack-update-private.pem
openssl pkey -in zack-update-private.pem -pubout -outform DER | tail -c 32 | xxd -p -c 32
```

The signing step requires a matching key pair and signs a versioned message for each platform
containing its release version, archive filename, byte length and SHA-256. Zack verifies that
signature with the embedded public key before downloading and checks length and SHA-256. The
helper repeats both checks on the retained manifest and archive before unpacking into fresh
private staging. Windows and Linux extract the single executable from the normal release archive with
system tar. macOS stages the entire signed bundle and verifies its code signature. macOS and Linux
swap atomically on writable supported filesystems. Windows waits for the old executable to exit and
keeps it beside the installation until the replacement starts.

Zack checks on launch, periodically in the background and when returning after an absence. When the
download is ready, **Update verfügbar** installs and restarts into the same signed-in window and
screen. An install outside a supported writable location opens **Desktop-App** instead. A failed
verification or restart shows the download page as a fallback. The macOS 0.1.0 download predates the updater and
requires one install from **Desktop-App**.

The app uses `io.github.duozokker.zack` for the bundle, keyring, notifications and Linux desktop entry.
Distributors migrating an existing installation can set `ZACK_CARRY_OVER_APP_ID` at build time
to the previous reverse-DNS identifier. On first launch, Zack copies an existing sign-in to the
new keyring entry and verifies the copy before removing the old entry.

The universal Mac archive contains an ad-hoc-signed `Zack.app`. On the
download page, the recommended macOS installer verifies the SHA-256 before extraction and opens
the app from `/Applications` or `~/Applications`. It replaces an earlier Zack there and refuses
any other app at that path. For the ZIP, move Zack to Applications and
try opening it. Then open **System Settings → Privacy & Security**, scroll to **Open Anyway**,
and confirm with **Open**. [Apple Support](https://support.apple.com/en-us/102445)

The Windows page offers a ZIP with `Zack.exe` and a PowerShell command that fetches
`/install-app.ps1`. The installer verifies the SHA-256, installs Zack under
`%LOCALAPPDATA%/Programs/Zack`, creates a Start menu shortcut and opens the app. A server whose
people have installations of an earlier identifier sets `ZACK_CARRY_OVER_APP_ID` and
`ZACK_CARRY_OVER_WINDOWS_FOLDER` (that installation's folder below `%LOCALAPPDATA%`). The macOS
installer then takes an app with that identifier for Zack, and the Windows installer upgrades an
installation in that folder where it is, since the app updates itself there, rather than adding a
second copy. Values with other characters than an identifier or a plain folder path need, the
app's own identifier in any case, or a folder without a valid identifier are ignored with a warning
in the server log. The Windows installer replaces a folder only if it provably holds Zack: neither
the folder nor anything at its top level is a link, and its `Zack.exe` contains the app's identifier
or the earlier one. The build embeds no version resource, but every build carries its identifier in
the executable. Any other content at either path stops the installer before it moves anything.
Close Zack before replacing an existing Windows installation.

## Keyboard

Ctrl means Cmd on macOS.

- **Everywhere:** Ctrl+K or / opens the palette, C or Ctrl+N/Ctrl+T a new task, T the transcript form,
  Z undoes the last action, ? shows shortcuts, [ toggles the rail, and Esc closes the topmost overlay.
  Use G then a letter or Ctrl+1–9 to navigate. Ctrl+Shift+O opens the current page in the browser.
- **Context menus:** Right-click a row or card, or press the context-menu key or Shift+F10 on the
  focused item. Use arrows or type the beginning of a command to select it. Esc closes the menu.
- **Lists:** Up/Down or J/K select, Enter opens details. X completes, S starts, B moves to Backlog. For a
  draft, A approves and X rejects; for a task in review, A approves.
- **Pinnwand:** N claims the selected task. **Backlog:** H pulls it to Heute, V extends it, and W moves
  it to trash. **Alle:** G L opens the list, G O the board, and G E the table. On the board, use
  Left/Right between columns and Shift+Left/Right to move the selected task.
- **Inbox:** the web's keys. 1–4 choose the card's option, → the yes (or the recommended answer), ←
  the no or not now (a card without one goes to the back); ↓ or J the next card, ↑ or K the one
  before (on a clarification the question before). Drag the card left or right for the same. Enter
  sends a question's recommended answer and opens every other card in place; D (or a click on the
  card) opens any card and closes it again, R opens the free answer (or the decline note), O opens
  its task, Z undoes the last card action. What cannot be taken back (an approval, discarding a burst)
  is armed by the first arrow or swipe and done by the second, or by its number or a click. A held key
  acts once, and a focused button takes Enter itself. Every control acts only on the card it was
  drawn for. N switches between the pile and **Notiert**.
- **Details:** X, S and B as in lists. A task's answer options are at the top of the sheet: one click
  answers and closes it. In the comment field Enter sends and Shift+Enter breaks the line.
- **Administration** uses G P for Projekte, G V for Verlauf and G R for the graph in Alle.
  G M opens Agents, G S opens Einstellungen and G U opens the current project. N opens the agent form on Agents,
  Shift+N opens the project form on Projekte, and 1–3 switch project tabs. +/− zoom the timeline.
  Project, timeline and graph edits use the same undo stack as task edits.
- **Wiki:** Up/Down, Home/End and Left/Right walk the tree, Enter opens. N creates a page, / searches,
  E puts the cursor in the text, Ctrl+S saves, Ctrl+Shift+Up/Down/Left/Right moves the page (in the
  text: the block), Z undoes the last move, archive or restore, Esc leaves the text
  and closes menus and the versions sheet in turn.
- **New task:** Enter creates, Ctrl+Enter creates and keeps the composer open. `@handle`, `#projekt` and
  `!hoch`, `!mittel`, `!niedrig`, `/sales` and `/produkt` in the title set assignee, project, priority and side.

## Headless checks

A pull request that changes `apps/desktop` or `packages/core/src/pairing.ts` runs the tests in CI
(job `desktop`), with the release's own command. Smoke and parity still run locally.

```sh
cargo test --locked
cargo build --locked
ZACK_LANG=de python3 scripts/smoke.py target/debug/zack-desktop
target/debug/zack-desktop --mock --scene inbox --snap out/inbox.png --tree out/inbox.json
```

Rune debug builds include snapshot and scripted input tooling. The smoke script creates `out/`, captures
the mock scenes and checks them through the semantic tree. Pass `--task-drag` to run the focused
task drop scenes and the adjacent board, product side, idea pipeline and wiki drag scenes.
The full suite runs the scripted German checks and opens every registered scene in both languages.
Use `--english-only --out <directory>` for just the English pass. The scripted checks exercise selection,
completion, repeated keyboard creation, pointer swipe and undo, ↓ and ↑ through the pile, Weitergeben, answer
keys, a card grouping three items (extend, then answer), a burst taken in part, undone and discarded, a
key request approved in part and declined with a note, a digest line confirmed, Notiert, meetings
(a card's details, accepting with one's own wording, sharing, deleting, a transcript as a meeting, no
meeting text in any log), withdrawing one's own request, claiming
from the Pinnwand, pulling from Backlog, adding a comment, the sign-in form, and admin forms and
commands. On Linux, headless PNG
capture needs a Vulkan adapter; Mesa's software adapter lavapipe works. Pass
`"$CARGO_TARGET_DIR/debug/zack-desktop"` to the smoke script.

Against a running server, add `--realtime` so network work finishes between frames, for example
`ZACK_URL=http://localhost:4327 target/debug/zack-desktop --realtime --settle --scene team --at 7 --snap out/team.png`.

## Linux performance baseline

Release builds on X11 under Xvfb with Mesa software rendering and 305 seeded tasks on a local
server. Startup uses the median of three fresh launches. The first-data frame shows the **Heute**
heading. Interaction timings include injected input and the first visible pixel change. CPU is
the process's share of one core over 30 seconds. Hidden CPU is sampled with the X11 window
unmapped. RSS is sampled ten minutes after launch.

| Metric | Before | After | Budget |
| --- | ---: | ---: | ---: |
| First frame | 375 ms | 130 ms | 180 ms |
| First data | 692 ms | 407 ms | 500 ms |
| Idle CPU, visible | 5.50% | 0.93% | 2% |
| Idle CPU, hidden | 3.37% | 0.27% | 1% |
| RSS after ten minutes | 292 MiB | 198 MiB | 220 MiB |
| Executable size | 71.64 MB | 56.26 MB | 60 MB |
| Navigate to Alle Aufgaben | 152 ms | 121 ms | 140 ms |
| Open a task | 26 ms | 27 ms | 40 ms |
| Open the palette | 45 ms | 43 ms | 60 ms |
| Open the composer | 106 ms | 41 ms | 65 ms |
| Scroll the long list | 112 ms | 119 ms | 130 ms |

Rune owns GPU selection without a preliminary device creation. Alle Aufgaben mounts visible rows
with overscan, SSE groups bursts before refreshing, and the worker reconciles every two minutes
while the stream is healthy or every 20 seconds after a disconnect. Release binaries omit symbols.

## Platform notes and limits

- **Linux:** GPU headless with Vulkan/lavapipe and native X11 (GPU and `ZACK_PLAIN=1`) were exercised.
  Rune dynamically loads the XKB and Wayland runtimes. Native notifications need a session bus and a
  notification service. The release tarball includes the executable, icon and desktop entry; the entry
  expects `zack-desktop` on `PATH`.
- **macOS:** The bundle targets macOS 13 and later. Glass, traffic-light insets, the menu bar, the Dock
  badge and deep links were neither built nor checked on a Mac; their platform branches are plain `cfg!`
  checks, so they type-check in the Linux build.
- **Windows:** The ZIP contains a portable `Zack.exe`. The update manifest authenticates the
  archive. The workflow tests replacement and launches the packaged app. The window icon is set
  at runtime. Mica, notification activation and SmartScreen behaviour need a Windows desktop check.
- **REST:** The app uses only existing operations. Compact task lists return a 140-character preview;
  the detail panel loads the full body. An audited inbox undo restores both the task change and the
  unread card.
- Agent avatars and borders use a static shimmer, so an idle window draws no frames.
