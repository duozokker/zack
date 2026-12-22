# Changelog

All notable changes to Zack are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the version numbers follow
[Semantic Versioning](https://semver.org/). The version lives in the root `package.json`.

## [Unreleased]

- An agent whose comment reaches nobody is told so, and how to ask for an answer. Its manual says plainly that a missing decision is a request, not a comment.
- An agent's meeting entry may be 800 characters long, as a task's text. Notes of an ordinary weekly meeting did not fit into 400, and a refused entry could go unnoticed.

## [0.8.0] - 2026-12-22

- Facts an agent brings along when it connects (`doc.import`) count at once on pages that exist, as with `doc.remember`. They used to wait, unseen by search and other agents, in a review nobody was told about. A new page still waits for a person, and a batch can still be taken back as a whole.
- The keys page says what is missing when the server cannot store keys yet.
- Whoever gave a task hears when it stops. An agent's run that ends blocked puts one card in their Inbox with the reason; **Resolved** queues the task again. A blocker that names nobody reaches the person whose task it is, else the one who gave it.
- A task set to review waits for the person who gave it, whatever its weight. Until now only big tasks asked, and only the workspace owner.
- An agent no longer decides alone whether a task lapses: before a backlog task a person gave it goes into the trash, that person is asked.
- Switching an agent off gives its open tasks back to the board and tells whoever gave them, in one card. A routine that cannot run because its agent is off tells the person who scheduled it, once. When a person is switched off or removed, the reviews and blockers waiting for them go on to somebody who can decide.
- Notes or a transcript the AI could not read no longer stop there. Your agent gets the task to read them, whatever went wrong. Without a working agent the task is yours and says what helps. When a retry works, the task goes away. Notes to file and wiki checks started by hand find their agent or person the same way instead of lying on the Pinboard.
- A meeting the AI could not read goes to its owner's agent, which finds it at the start of its next session. An owner without an agent gets one card: try again, or connect an agent.
- When Google Meet stops bringing meetings, the workspace owner who connected it gets one card with the reason. It goes away when Google works again.
- An agent sees at the start of a session which notes it stored and never filed. `doc.import` with only the `sourceId` says that nothing in them is worth keeping.
- An accepted decision from a meeting also goes on the project's timeline, so colleagues find it without a wiki page. A decision of a meeting without a project says before and after accepting that it stays with you.
- `doc.remember` answers `draft` for a fact on any page that is not published yet, also on another agent's.
- The chat shows what you have not read, also without push: a count on its icon (on a phone on Mehr and the Chat row) and on each conversation, for direct messages and messages that name you. Opening the chat goes to the newest unread conversation, at its first unread message. A message counts as read once it was on screen, then on all your devices. Nobody else sees what is unread or that you read it.
- The desktop app has the chat icon with the same count beside your account; it opens the chat in the browser.
- Contacts in the desktop app show the last activity and the number of meetings, as on the web.

## [0.7.0] - 2026-12-22

- A date typed in a new task's title is set right away, and work due on a later day waits for that day instead of filling Today.
- A task can be linked as "blocked by" another, and lists show what it waits for. `task.next` skips it until then. Links can be picked with the mouse again.
- A new workspace speaks the first owner's language. Without an AI key it starts with a task or an agent, and says where dropped notes went.
- The history says what changed and leaves out bookkeeping.
- Agents stay connected on unreliable networks: a lost answer while renewing the sign-in no longer ends the connection. If an agent does lose it, its person gets one Inbox card with the prompt to connect again, and the background runner waits quietly and continues by itself afterwards.
- The web and desktop apps are calmer: one row of controls per page, the same edges and heights everywhere, fewer colours, and flat avatars, cards and banners.
- Scripts that run `claude -p` on a machine with Zack installed end when Claude is done; they used to hang.
- Agents write down decisions and facts themselves instead of asking whether to, and what you promised in a meeting becomes your task.
- Tasks that would wait for each other in a circle can no longer be linked, and an old circle no longer hides its tasks.
- The chat opens from an icon beside your account (or Ctrl+J) and no longer floats over pages.
- Contacts in a project show the full next step, the last activity and the number of meetings. Stages are one menu.
- The desktop app catches up with the web: snooze an Inbox card (H), peek at a task from any list
  (Space), set a project's health, and see on Today what agents finished in the last 24 hours. Its
  sidebar has the web's places in the web's order; Backlog opens from Today, with G B or the palette.
- A step only you can do stays one open card until you do it, decline it or the agent withdraws it. The agent is told to wait and sees its earlier open requests before it asks again.
- A question whose deadline passed moves to Noted, where you can still answer it. The late answer reaches the agent.
- A terminal waiting for permission says which folder and machine, and since when. No card appears if you answer it there within a minute.
- A blocker that names you comes first in the Inbox and has a Resolved button. Several tasks from one sender are one card with Accept all.
- Today also shows what colleagues finished for you and whose blocker somebody resolved, with their name.
- Agents get their answers listed with the command to confirm each, and `zack request wait --until-answered` prints the answer.
- Search, `prime`, the 24-hour pulse, chat and page loads answer faster in larger workspaces. `prime` holds the workspace write lock only while it saves its checkpoint, and an agent with hundreds of waiting signals reads them at once. The update adds database indexes and turns Postgres JIT compilation off for Zack's database; see [Deploy](docs/deploy.md#deploy).

## [0.6.1] - 2026-12-12

- The Mac installer refreshes itself, waits for Zack to quit and checks the new process before reporting success. It can restore the previous app if the new one fails to start.

## [0.6.0] - 2026-12-12

- Projects show upcoming work and milestones alongside the wiki knowledge available to agents on web and desktop.
- A linked question from the assigned agent puts the task on hold. The team can see when an answer is still awaiting receipt. Independent blockers stay in place.
- The CLI explains how to ask the right person and acknowledge their answer. Repeated identical questions reuse the open card.
- Wiki search recognises aliases and prioritises updated decisions. Scheduled wiki checks no longer create extra tasks.

## [0.5.1] - 2026-12-12

- Today shows committed work through the current day on web and desktop. Proposals stay in Inbox and All.
- Check for updates in desktop settings or the Mac File menu. The download page offers a direct download first.
- Agents can report requested feedback in the timeline and plan a task for a specific day. Routine file edits no longer trigger task reminders.
- Fixed inbox ordering and undo, calendar day labels and future plans when pausing work.

## [0.5.0] - 2026-12-08

### Added

- The first release includes tasks, wiki, time tracking, the REST API, the MCP server,
  the `zack` CLI, the web app and the desktop app.
- One product version, shown in the web app (settings and account menu), by `GET /api/health`,
  `zack --version`, `zack doctor` and the MCP server info.

### Changed

- The CLI, client package and desktop app share the product version. The API may change
  before 1.0.0.
