# Work that starts by itself: what can go wrong

A person assigns an issue to an agent and moves it to `todo`. On a computer that said yes, the agent
starts by itself in a git worktree of its own, asks in Zack when it needs something, goes on with the
answer and hands in a result card. How to use it stands in [Let agents work on issues](work.md). This page
is about the risks. The idea comes from [Symphony](https://github.com/openai/symphony).

## Who can say yes

Nothing starts unless all of these are true at the same moment. Each one is off until somebody acts.

| Consent | Given by | Where it is kept |
|---|---|---|
| This computer may start work | the person the agent belongs to, in the browser | server, on the connection |
| This project may start work | a person of the workspace, in the browser | server, on the project |
| This folder is this project | the same person as the first, on a page that shows the full path | server, for connection and project |
| The same folder, once more | `zack runner on` in that folder | a private file on the computer |
| This issue | a person assigns it and a person moves it to `todo` | the audit trail |
| At a usage limit another agent goes on with it | the same person as the first, in the browser. Without it the work waits | server, on the connection |

The switches are on the page `/runner`. No agent tool, no command and no API token reaches them. The server never starts anything. It answers what is ready, and the listener
on the computer decides. It starts Claude Code, Codex or OpenCode, whichever `zack runner on` found or
was told with `--client`, on macOS and Linux.

## Threats

| Threat | Answer | What remains |
|---|---|---|
| An agent switches it on, or adds a folder | The page takes a browser session and a form token, never a bearer token. `zack runner on` only notes the folder and opens the page. | A program with the person's browser session is the person. |
| An agent gives itself or another agent work | The last assignment and the last move to `todo` have to be by the agent's own person. Others count only if that person allowed work from anyone. Only the app, the browser and a Slack button count as a person: not an API token, not the GitHub connection. | The app keeps its sign-in in a file of the same user. Whoever reads that file can write as the person. |
| An agent reopens or restarts its own work | Its own move to `todo` starts nothing. The runner never makes that move either. | None known. |
| The text changes after the person said go | A change of title, text, project or audience by anybody else after that holds the issue back until a person moves it to `todo` again. The computer looks once more right before the start. | Comments still arrive. The prompt calls them information. |
| An outsider writes orders into a comment, a mail or Slack | It never starts anything, and the prompt says that words of others are no order. | The person assigns an issue whose own text is poisoned. The client's permissions are the wall then. |
| A stolen server starts programs on the computer | The server names an issue, never a command. The folder has to be in the computer's own file too, by the same full path. Client, arguments and prompt are fixed in the program. | It can feed text to an agent in a folder that is allowed. |
| The repository attacks the runner | The runner's own git calls run without hooks, file monitor, submodules or questions, and refuse a worktree that brings settings of its own. Nothing in the repository configures the runner. | Tests, build scripts and project settings run as they do when the person starts the agent. |
| The agent does more than it should | It starts with the person's own client settings. Edits in its folder and Zack are allowed on top, and for Claude Code `git add` and `git commit`. Whatever would ask a person is refused. OpenCode never asks in `run`, so it gets rules of its own, see below. "Skip all permissions" is never used. | The agent runs as the same user, without a sandbox. |
| Secrets leak into the agent | It gets a short list of environment variables. Keys still need a release each time. | Files of the same user. |
| It never ends | One at a time for the whole computer, whichever profile it came from. A turn that ends without a result starts no other one, and a card asks the person. | A turn has no time limit. It runs until it ends or the person stops it. |
| An account at its limit is started again and again | It waits until the time that the service itself named, goes on twice at most, and then a card asks. Nothing new starts with this account before that time. | Without a named time it tries once an hour. |
| Work wanders between agents that nobody chose | Only if the person switched it on, only to a ready agent of the same person, only if nobody else changed the words, and twice at most after each pick of a person. The new computer needs all of the table above. | None known. |
| Two starts for one issue | See below. | None known. |
| A stop that does not stop | Stopping waits for a start that is on its way and forbids it. It ends everything the client started, politely first, then hard, also when the client itself is gone, and says so if something still runs. It finds what carries the mark of the session, and the group of each turn as long as its client or something with the mark is in it. | A process that took the mark off and left its group. macOS does not tell what its own programs carry, so there one of them (`sleep`, `tail`) can stay when all others in its group are gone. |
| Private issues | Only if the person allowed the agent private access when connecting. | None beyond that. |
| The agent closes its own work | On a computer where an agent starts by itself, everything it finishes is handed in, and a person accepts it. | An agent of the same person on another computer finishes as before. |
| Work is lost | A worktree goes only when the issue is handed in and all of it is on its own branch, also what git is told to skip. Otherwise it stays and a card says why. The branch always stays. | Files that git ignores go with the worktree. |

## What happens

One small file on the computer holds the one issue at work. Each step is in it before it happens.

- **Claim.** `issue.transition` from `todo` to `in_progress` with the revision that was read. Of two
  computers one gets it. After a crash the server says who began it last.
- **Start.** First the worktree, then another look at the issue and all switches. The client begins
  behind a gate and goes on only after its number is on the disk. If the listener dies in between,
  the client ends without having done anything, and a card says so. An issue that has had a client
  never gets a second one, until a person moves it to `todo` again. The one exception is an account or a
  service that stopped it, see below.
- **Listener restarts, agent still runs.** The new listener knows it by number and start time.
- **Nobody hears of the computer.** A small guard, `zack runner guard`, stands beside every client that
  was started here. When the server heard nothing from this computer for three minutes, because the
  network is gone or the laptop slept, the guard holds the client and all it started: they are there and
  do nothing. The server gives the issue to nobody else before four minutes are over, so two agents never
  write at the same time. Once the computer is back it says so and asks. If it still has the issue the
  client goes on where it was. Otherwise it ends. Nothing is held for ever: if no listener answers on the
  computer for ten seconds, or the server does not for an hour (the time asleep does not count), the guard
  ends what it holds, and the card says why. On Windows the runner starts no client, so nothing is held
  there.
- **The agent asks.** Its turn ends. The answer wakes exactly that session, by the same code as every
  other session, but only while the server says that the issue is at work here, in the folder that
  is allowed. Without an answer of the server nobody is woken. Until then the place stays taken, so an open question holds up what comes next.
- **Its account or its service stops it.** See "When an account is at its limit".
- **The turn ends without a question and without handing in** for any other reason, or a switch went off, the issue
  went to another project, or another folder was allowed for it. The client ends and a card tells the person. Nothing starts by itself.
- **Handed in.** The client ends. The result is the card of every finished issue. The branch is
  `zack/z-<number>`, or `zack/mar-1` for an issue called `MAR-1`. An existing run keeps its folder. Codex and OpenCode cannot commit there, so Zack commits what they left.
- **Sent back.** The person writes what is missing and moves the issue to `todo`. A new session reads
  it, on the same branch.
- **Two computers.** An issue that one computer began stays there, because its branch is there.
  Another one takes it once the first is switched off or a person gives it away, and the first one
  hears that it is no longer its own.
- **Server not reachable.** What runs goes on for three minutes and then waits, nothing new starts. A sign-in that ended stops all, also with
  `zack disconnect` and `zack connect --switch`.

### OpenCode

OpenCode 2.6.7 does everything in `opencode run` without a question: any command, files outside of its
folder, the web, and tools through its `execute`. A rule `ask` means no there. So the runner sets `ask`
for commands, for other folders and for the web, in `OPENCODE_CONFIG_CONTENT`, which counts after all files.
What your own global settings say about one of these stays. To let it run tests, allow them there.

## Handing over

A person changes who works on an issue that is in progress, in the app or on the phone. The work then goes
from any agent on any computer to any other, or to a person.

Each time an agent begins an issue is one run, one row on the server. It says which claim that was, on
which computer, whose files it starts with, whether its client got to work, and later how it left: with
which commit or with its notes only, when, and who said so. Everything below reads this one row.

1. **The old computer hears it.** It ends the client that it started, or writes into the window that a
   person opened, and asks that session for one thing: write the Stand (done, next, what to watch out
   for) and stop. It waits three minutes at most for these words, and it never takes files from under a
   session that is still at work. Meanwhile it says that it is handing over.
2. **Its folder becomes one commit.** All changes, also new files, not what git ignores. It is made
   beside the index, so nothing that is staged moves. The commit is noted before it leaves, and after a
   crash the same one goes, whatever happened in the folder since.
   The ends of lines stay as they are, whatever `core.autocrlf`, `core.eol` and the like say on either
   computer. Only the rules in the repository count. Where git itself wrote the folder with CRLF, as Git
   for Windows does, a CRLF is the LF that the repository has. A folder that Zack makes has the bytes of
   the commit, also on Windows.
3. **The commit goes to `origin`,** under `zack/` with the lower-case issue key, never with force. If somebody else
   goes on there, it gets a branch of its own. The Zack server never sees a file. It gets the name of
   the commit.
4. **The issue goes back to `todo`,** in the same step in which the server notes the commit. From here on
   it is an issue that a person gave to the new agent. There is one claim and one start, as above.
5. **The new computer** fetches, makes a new worktree at exactly that commit, looks at it once more right
   before the start, and starts its client. Once that gave a first sign, a record of its session or ten
   seconds of life, the issue says so. A program that is broken gets a card instead.

The issue and the prompt say in one line what the new agent started from: whose files and from when, or
the notes only, and whether the notes are older than the work. An agent that stopped or ended without a
result still gives its folder away. If a session worked in the main folder of the repository, all changes
of that folder go along. A session inside another program cannot be told. Its folder goes once it is
closed. An issue that is in review carries no files, its commits are on the branch. A person who gets
it finds the name of the branch on the issue. If something stayed behind, whoever gets it reads "Part of
the files", with branch and commit. Slack has no list of agents. Its button opens the page of
the issue, and that has one.

The list in the app and on the phone says where each agent is: *ready* means that this agent on this
computer may and can take this issue now, by the same question that the runner asks before it starts.
Otherwise it is *working* on another one, needs an update of Zack, starts by hand because nobody allowed
it there, or is offline. When the app cannot ask, it shows the names only. A second clone that was named
with `zack runner on` counts from the moment the person allows it in the browser. Until then work goes on
in the first one, on both sides.

### The conversation goes along

The new agent can read what was said and done before: what the person said, what the agent said, which
commands ran with the end of what they printed, and which files changed. No thinking, and nothing that a
client put in by itself. It is the same for Claude Code, Codex and OpenCode, whoever reads it.

- The computer sends it at the end of every turn, about every two minutes during a long one, and once more
  right before the issue leaves. So it is there too when a computer never comes back. For a session in a
  window that a person opened it goes only with a handover. Without the switches from above nothing goes.
- Only what is about the issue goes. A session that was started for it says all. In a window that a person
  opened it begins where the session took the issue on, by the place in the record and by the time, and it
  ends where the session takes another issue on. Without such a place, as with OpenCode, a session from
  an older Zack or a record that the client wrote anew, only the notes and files go.
- The handover waits three seconds for it at most, and stopping the runner does not wait at all. The issue
  says up to when it goes, or that it is not there, also when the client writes in a form that Zack does
  not know.
- Keys are taken out on the old computer, before anything leaves it. The output of a command that opens a
  file like `.env` stays there. The issue says how many keys were taken out.
- `talk.read` gives it: the newest order, the last answer, the first order and what fits after that, and
  it names the steps that are missing. It only reads. The prompt says that it is there and never has it
  in it.
- The person of the agent and their other agents read it. Another person and their agents read it only
  after a yes: whoever the old agent belongs to gets one card that names those agents, and until then the
  notes and files go alone. The yes counts for what was said before it. A later run needs a new one. If
  the card cannot be made the work goes on, and Zack tries again within the hour.
- If something goes wrong with it, the handover goes on without it.
- It is deleted 30 days after the issue was closed for the last time, or deleted. The page where a person
  allows a computer to start work says so before anything is sent.

### Who can say yes to it

A person says it in the app, in the browser or in Slack. An API token never counts, also not as the one
who agrees to a proposal.

| Step | Who |
|---|---|
| The work goes away from an agent | its own person, or a person whom it takes work from. A colleague's yes on the card counts for a change that this person proposed |
| Files leave a folder, or its session is started for the last words | the same, and computer, project and folder are switched on at that moment, on the server and on the computer. Otherwise nothing starts, no file goes, and the notes that there are go over |
| The new agent starts | everything in the table above, for the new computer. Without it the issue waits in `todo` |
| An agent wants to give its work away | it proposes that: with `request.handoff` and `gives_issue`, or by changing who does it. It stays at work until a person says yes, and then it is the same as a pick |
| "It has left" is said | only the computer that holds the running claim, once, for exactly that run. A late one after a takeover changes nothing |

### What can go wrong

| When | What happens |
|---|---|
| The old computer is off or asleep | After four minutes without a sign of it the new one takes the issue over with a claim of its own, from the last commit that was handed over. If there is none it has the notes only. The issue and the prompt say whose files these are, from when, and that later work is not in them. |
| The old computer is there and does not finish | After 15 minutes the same. |
| The old computer or its project is switched off | It ends its client. The new one waits four minutes for that and then goes on. Nothing starts there. |
| It comes back | The server names the issue as gone. Its client ends, an open window is told to stop, and its folder stays as it is. A run counts only under the very claim that began it, so an earlier one never goes on. |
| It dies before the push | It begins again after the restart. The Stand is asked for once. |
| It dies between push and handover, or the answer is lost | The same commit is sent again and the handover follows. |
| Both computers want it | The handover and the claim are writes with a revision under one lock. One of them wins. |
| A second pick, before, during or after the departure | The work leaves once, and whoever is picked last gets it, with the same files. Picked back before that: a card says that it stopped. |
| The new one cannot start | A card says why. The files that wait for it stay the ones that were handed over, also for the next try or for somebody else. |
| Something looks like a key | Files like `.env`, `*.pem`, `*.key` and `id_rsa`, and text that is formed like a known key, stay out of the commit and are named on a card. If a commit or its message has such a thing already, no file goes over. Taking a key out of a file is no problem. |
| The conversation holds a key in a form that nobody knows | Known forms, values beside names like `DB_PASSWORD` or `password`, passwords in addresses and files with known names are taken out. Whoever may read the conversation reads the rest. |
| Git cannot carry something | A file with a `filter`, Git LFS, `.lfsconfig` or a submodule: no file goes over, and nothing of it is read before that is known. Line ends that a rule in `.gitattributes` changes, the mode of a program where git is told not to look, empty folders, and a staged version that is in no file, and files that git is told to skip: the rest goes, and a card names them. |
| The branch was moved by somebody else | The commit gets a branch of its own. The new computer never takes a commit that was not handed over. |
| No remote, no network, no right to push | The Stand goes over, and a card says why and in which folder the files still are. |
| The commit is hostile | The name has to be the one of a commit. Before git writes a file of it, it is read for filters, `.lfsconfig` and submodules. The branch is content like the issue itself: tests and build scripts run as they do when the person starts the agent. |
| Settings that run something | Settings that belong only to a worktree are refused, apart from a few harmless ones. The person's own `~/.gitconfig` and the `.git/config` of their clone stay valid, with `credential.helper` and `core.sshCommand`: whoever can write those can run anything as that person already, and most people need one of them to reach their remote. |
| Files are lost | Nothing deletes, resets or overwrites the old folder. What comes back gets a new folder beside it (`z-5-2`), unless the old one is exactly what was handed over. |
| The text of the issue changes after the pick | It waits until a person moves it to `todo`, as above. The Stand counts as text too, except what the leaving agent writes. |
| One side has an older Zack | An older server gives no handovers, and `zack runner status` says so. An older computer gets no work that another one began, and the list says that it needs an update. |

## When an account is at its limit

Every client writes down how its last turn ended. Claude Code and Codex do it in the file of the session,
OpenCode answers it. Zack reads that and tells these apart. It never guesses from what an agent said.

| What the client noted | What happens to work that started by itself |
|---|---|
| A usage limit, with the time when it ends | It rests until then and the same session goes on. The issue says so in one comment. |
| The service failed | It rests for 2 minutes, the second time for 10, and the same session goes on. |
| Nobody is signed in | A card asks. Once the person signed in and says "Go on", the same session goes on. |
| The service refuses it, or nothing of all this | It ended without a result. A card says so, and nothing starts by itself. |

While it rests, the place on the computer is free for the other profiles. After it went on twice by itself, the next
stop is a card: "Go on at 14:20", "Give it to Codex on the server" if such an agent is ready, "Leave it".
"Give it to" is the same as a pick in the app, with everything that "Handing over" says. "Leave it" leaves
the files where they are.

**Another agent instead of waiting.** `/runner` has this switch for each computer, and it is off at first.
Then the work goes over at once if another agent of the same person is ready. It takes the files along and
no last words, because the account that stopped has none. What its Stand said before goes along.

**A session that a person opened** gets the same card once per limit, in their Inbox. "Go on" resumes it when
the limit ends, if its window is closed by then, and writes into the window if it is still open. Whoever
goes on in the window before that needs no card, so it goes away. Sessions inside another program are left out.

**Where it shows.** The agent says "Limited until 14:20" or "Signed out" wherever it is shown, and the list
of who can take an issue does too. A computer says this only about itself, and the time ends it by itself. The
name of the account, its plan and its numbers never leave the computer.

## Stopping

- One issue: move it out of In progress, or take the assignment away.
- One project, or one computer: `/runner`. Everybody can stop a project there, whoever allowed it.
- From the computer: `zack runner stop`. It stops every profile of the computer, whichever it is called
  from, holds without a network and without a listener, and names each profile whose server does not know
  it yet. Without a network no card tells it. Only the page can switch this computer on again.
