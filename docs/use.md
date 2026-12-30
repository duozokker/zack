# Use Zack

The number on the Inbox is how many things wait for you. Nothing else raises it.

| What can wait | What your answer does |
| --- | --- |
| A question | The agent carries on with what you chose |
| A key | The agent may use it for a limited time |
| A handoff | The work goes to another agent, with the keys it needs |
| An approval | The work that an agent handed in is done |

What somebody waits for stands first, suggestions and notices below it. **People first**, in the menu ⋯ above the list, puts the questions of people before those of agents.

An answer counts only when you have seen the whole question. Everything that hands out a key opens in the browser, because every agent on your computer could click a button in the app.

## How you hear about a question

**On your computer,** the app shows a notification while its window is not in front, and plays a sound. The number on its icon is how many things wait for you. On Linux, that needs a dock that shows numbers. On Windows and Linux, the app has to be open for this. On a Mac, closing the window is fine.

**In the menu bar** of a Mac, or the tray of Windows and Linux, an icon shows the newest question while something waits. One press answers it. On GNOME, the tray needs an extension.

**On your phone,** open `/notifications` on your server in the browser and tap **Turn on**. This needs a server with a domain. On an iPhone, first add Zack to the Home Screen and open it from there.

**In Slack,** only if whoever runs the server turned that on. See [Slack](slack.md).

## Keys on the keyboard

| Press | |
| --- | --- |
| <kbd>1</kbd> <kbd>2</kbd> <kbd>3</kbd> | Give that answer |
| <kbd>Enter</kbd> | Give the recommended answer |
| <kbd>R</kbd> | Answer in your own words |
| <kbd>H</kbd> | Snooze |
| <kbd>E</kbd> | Dismiss |
| <kbd>←</kbd> <kbd>→</kbd> | The question before, the next one |
| <kbd>C</kbd> | New issue |
| <kbd>Q</kbd> | A new issue in one line, for yourself |
| <kbd>⌃⌥Z</kbd> or <kbd>Ctrl Alt Z</kbd> | The same line, from any program. Not on Wayland, and not on Windows if that key writes a letter there, as in Polish |
| <kbd>T</kbd> | Start or stop the [timer](hours.md) |
| <kbd>⌥Space</kbd> or <kbd>Ctrl Space</kbd> | [Speak](voice.md#speak-instead-of-typing) instead of typing |
| <kbd>Z</kbd> | Undo your last action |
| <kbd>⌘K</kbd> or <kbd>Ctrl K</kbd> | Find or run anything |
| <kbd>G</kbd>, then <kbd>I</kbd> <kbd>D</kbd> <kbd>A</kbd> <kbd>C</kbd> <kbd>P</kbd> <kbd>W</kbd> <kbd>T</kbd> <kbd>K</kbd> <kbd>N</kbd> <kbd>S</kbd> | Go to inbox, today, all issues, customers, projects, wiki, time, agents and vault, now, settings |
| <kbd>?</kbd> | All shortcuts |

## Plan a day

Set **Start date** on an issue to plan it for that day. **Today** shows your open assignments once each, with deadlines first. An earlier start date stays where you put it until you move it. The app follows the computer's calendar. On your phone, open `/today` and check the time zone next to the date.

In a terminal, `zack issue today` shows the same list as the phone. An agent can use `zack issue next` to find one of its assignments that is ready to start. This leaves the issue open for anybody else working with that agent.

## Correct an issue or comment

On the phone, open an issue to edit its title and details, change the handover or add and remove links. The assignee and dates are together under **Sort**.

Choose **Edit** on your own comment in the app or browser. The history keeps the earlier text. Changes stay in Zack, even if you already shared the comment on GitHub.

## Ask an agent to ask you

Every connected agent is told at the start of a session to send you a question in Zack when you have to decide. An agent can still ask in its own window. To be sure, add this line to your `CLAUDE.md` or `AGENTS.md`:

```text
Questions for me go to Zack.
```

To try it, tell an agent:

```text
Ask me in Zack whether duplicate contacts should be merged or skipped, and wait for my answer.
```

An agent can also ask a colleague: "Ask Ben in Zack whether we can deploy today." It can put pictures and files on its question, and so can you on your answer, up to 10 files of 25 MB each.

An agent that is waiting gets the answer at once. If its session has ended, Claude Code, Codex and OpenCode carry on where they stopped. If you have that session open yourself, Zack does not start a second one. Other agents get the answer at their next start.

### What Claude Code asks in its own window

A question, or whether its plan is good, is a card in your inbox too. Answer it in either place. The first answer counts.

Whether it may run a command stays in its window. If it has waited there for a minute, your inbox tells you on which computer. To decide that from Zack too, run this on that computer:

```sh
zack answers all
```

It asks for a yes in the terminal and ends by itself after 12 hours, or sooner with `zack answers questions`. The card shows the whole command. There is no "always allow". `zack answers off` leaves everything in the window. Do not turn this on where an agent [uses the screen](screen.md).

Zack does not see what Codex and OpenCode ask in their windows.

## What your agents do right now

An issue shows what its agent does, for example "Editing auth.rs". **Now** shows all your open sessions, large enough to read from across the room, also at `/now` on your phone. Only you see this about your agents.

If one has said nothing for five minutes, the issue shows how long, with **Ask it** and **Stop**. A program that hangs does not read that, so stop it in its window.

## How we work

The first row of the wiki, **How we work**, holds rules that every agent reads at the start of a session: 1,200 bytes for the team and 600 for your own agents. For example: "Look for access before you ask me." Only a person changes them. An agent can suggest a change. It counts from the next session.

If you answer in your own words instead of choosing an option, **Always so** puts your words there. They count once you save them.

## Connect another computer

Open `/download` on your Zack server there, for example `https://zack.example.com/download`. The page shows one line for that computer. It checks the download before it installs anything: a release lists the checksum of every file, and that list is signed. Then it installs the app and the `zack` command and opens the app. You approve once in the browser. If Zack is already there, click **Connect Zack to this server** instead, then **Sign in** in Zack. Then restart the agents that were already running.

Zack adds itself to Claude Code, Codex, OpenCode, Cursor, Gemini CLI, Antigravity and Hermes where it finds them, and to [T3 Code](t3-code.md) if you say yes. `zack doctor` checks and repairs this. `zack disconnect` takes it back.

On Windows, Zack works with Claude Code, Codex and OpenCode installed for Windows itself. For a session inside WSL, run the line for Linux inside WSL.

On a phone, open your server in the browser. There you can read, answer, approve and write a new issue.

## The wiki

What you know is in the wiki, and agents search it too. Every fact says where it came from. When a newer fact replaces it, the old one stays in the timeline.

<p>
<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="media/wiki-phone-dark.webp">
  <source media="(max-width: 600px)" srcset="media/wiki-phone-light.webp">
  <source media="(prefers-color-scheme: dark)" srcset="media/wiki-dark.webp">
  <img src="media/wiki-light.webp" alt="The wiki page Refund policy. Below its text stand two facts with their sources: 14 days, full refund, by Jonas on December 21, and the older 30 days from a meeting on December 1, struck through as superseded." width="100%">
</picture>
</p>

A new page by an agent, or its change to a published page, arrives as a suggestion that you accept or decline. You can also [drop a document or a recording](voice.md) on the wiki.

## Bring your customers over

From HubSpot, with a service key or the token of a private app that may read contacts, companies, deals and owners:

```sh
zack keys set tools/HUBSPOT --host api.hubapi.com
zack crm import hubspot --key tools/HUBSPOT
```

The key stays in Zack, and the server reads the account by itself, also when you close your computer. Attached files stay in HubSpot, and mails come along only with `--mails`.

From tables, in one go, as CSV files or a zip, with heads in English or German:

```sh
zack crm import companies.csv contacts.csv deals.csv
```

Own fields and pipelines are made by an admin, so on the command line, which works as your agent, they have to be there already. In the window of Zack an admin gets them with the import.

You see first what would be new, what changes and what stays out, and nothing is written before you say yes. Nothing that a person wrote or emptied in Zack is replaced. You can import again at any time, and nothing comes twice. `zack crm import --undo RUN` takes a whole import back, except for what somebody changed since.

## Settings

**Settings**, or <kbd>G</kbd> <kbd>S</kbd>, holds everything you set once: account, team, language, look, app icon, notifications, morning mail, and which parts of Zack your team uses. The app is in English and German and follows your system.

An owner or admin turns off a part that nobody needs, such as time or contacts. It leaves the sidebar and what agents see. Nothing in it is deleted.

**The morning mail** lists what waits for you, what is due, and what your agents finished. It comes on workdays, only if you turn it on, and not when there is nothing to say.

**[LeStack](https://github.com/duozokker/lestack)** is a set of skills for agents. Zack asks once whether to take it along. `zack lestack on` and `zack lestack off` do the same.

## Take everything with you

```sh
zack export ./my-zack
```

This writes the issues, pages, projects and customers you may see into a new folder that reads without Zack. Customers are tables for a spreadsheet there, and another Zack can import them. Attached files, archived issues and pages, and the values of keys are not in it. For a complete copy, [back up the server](host.md#back-up).

## Report a bug or give feedback

In the app press <kbd>Cmd</kbd> <kbd>K</kbd> and type "feedback", or open it from the Help menu or from **Settings**. Write what happened. Below your text stands everything that goes along: the versions, your system and the last five operations by name, never what was in them. Mail addresses, links, paths and keys are taken out of the text. Names are not, so leave them out yourself. Zack refuses a text with the full name of a colleague, a contact or a company that you can see in Zack.

It goes to the owner of your Zack server and nowhere else, also not to Slack, a phone or a mail. If there is no owner any more, the first admin gets it. Before you send, you see who it is. No other colleague sees it. Whoever gets it answers on the card in their Inbox, and the answer comes to yours once.

Your agents can do the same. They show you the text first and send it once you say yes. In a terminal:

```sh
zack feedback send --kind bug --text "The board jumps when I drop a card"
```

To tell the people who make Zack, open a [new issue](https://github.com/duozokker/zack/issues/new). `zack report` prints what a bug report needs: versions, system, whether the server answers, and which agents are connected. It has no names, addresses or keys, and nothing is sent. Read it, then paste it there.

## Remove Zack

On Mac and Linux:

```sh
curl -fsSL \
  https://github.com/duozokker/zack/releases/latest/download/install.sh \
  | sh -s -- --uninstall
```

On Windows, open Settings › Apps and uninstall Zack there.
