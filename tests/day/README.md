# Zack day test (`tests/day`)

Independent black-box acceptance suite for the core Zack loop: an agent asks its person a question, the person answers in Zack, and the right session on the right machine continues exactly once with the right answer — and the card says so.

## What runs

- **Real `zack-server`** backed by a real loopback **Postgres** database.
- **Two isolated homes** per scenario standing for two separate machines (never touching `~/.config/zack`, `~/.claude*`, or `~/.codex*`).
- **Real pinned client binaries** installed from npm (`tests/day/clients.json`): Claude Code (`2.1.358`), Codex (`0.180.0`), and OpenCode (`2.6.7`).
- **Localhost fake model** (`fake_model.py`): no login, no real model, no network outside `127.0.0.1`. Counts every session start, wake turn, machine route, conversation history match, and exact answer token read from Zack.
- **Stand-in self-check** (`selftest.py`): 18 behavioral and protocol checks against the real `zack-server`, `FakeModelServer`, and `evaluate_story()` oracle proving that a compliant stand-in passes, trailing `system`/`developer` notes never hide wake lines, and faulty stand-ins (`double_start`, `duplicate_handover_card`, `wrong_session`, `wrong_machine`, `lost_answer`, `false_working`) each fail for the exact right code.

## Stories (A through J)

| Group | Cases | What is verified |
|---|---|---|
| **A** | `A-claude`, `A-hosted`, `A-codex`, `A-opencode` | Session ends before answer -> exact asking session resumes once with exact answer and card receipt; hosted `claude -p` never resumes and gets exactly one `open_session` card (`why=hosted`). |
| **B** | `B-claude`, `B-opencode` | Open idle session receives the answer once in place with card receipt. |
| **C** | `C-claude` | Open busy session (held mid-turn at fake model gate) finishes its turn and receives the answer once. |
| **D** | `D-claude` | After `/clear`, the new session `S2` stays untouched while old `S1` resumes once with the answer. |
| **E** | `E-before`, `E-during`, `E-after`, `E-handover-kill` | `SIGKILL` of `zack daemon` before answer, on exact wake callback, after delivery, and during hand-over to the person -> zero lost answers, zero duplicate starts, and exactly one `open_session` card on hand-over. |
| **F** | `F-two-agents`, `F-two-answers` | Two agents answered concurrently -> each wakes once with its own answer (no cross-leak); two questions from one session answered at once -> each answer read once with working receipts for both. |
| **G** | `G-offline` | Machine 1 goes offline while owner answers and workspace `sync_seq` advances -> catches up once on return. |
| **H** | `H-withdrawn`, `H-changed` | Withdrawn question -> 0 wakes and zero receipts; answered question is final (second `request.answer` and `request.stop` return `409 invalid_transition`), changed mind goes on the linked issue via `issue.comment`, and original answer still wakes once. |
| **I** | `I-second-machine` | Two homes signed in as the same `actor_id` (distinct `connection_id`); idle machine 2 gets 0 wakes while machine 1 resumes once. |
| **J** | `J-late-answer` | After deadline passes and agent reads the fallback, a late answer does not wake the session and the card states `"This answer came too late"`. |

## One-command run against any commit

```bash
tests/day/install-clients.sh
DATABASE_URL=postgres://zack:zack@127.0.0.1:54517/zack_dc_day_test \
  python3 tests/day/run.py --stories all --strict --zack-bin-dir /path/to/binaries --migrations-dir /path/to/migrations
```

In CI, these stories run inside the existing `day (claude|codex|opencode)` matrix jobs via `--strict --stories all --client <client>` (with `tests/day/xfail.json` empty).
