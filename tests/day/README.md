# Zack day test (`tests/day`)

Independent black-box acceptance suite for the core Zack loop: an agent asks its person a question, the person answers in Zack, and the right session on the right machine continues exactly once with the right answer — and the card says so.

## How it sits beside `scripts/day-test/`

- `scripts/day-test/` (from the `agents` branch) tests single-machine wake paths across Claude Code, Codex, and OpenCode (`claude_idle`, `claude_busy`, `claude_closed`, `after_clear`, `listener_killed`, `codex_*`, `opencode`, and terminal permission cards).
- `tests/day/` adds the missing multi-agent, multi-machine, offline, hosted-session, withdrawal/edit, and exact-crash-boundary stories (`A-hosted`, `E-before`, `E-during`, `E-after`, `F-two-agents`, `G-offline`, `H-withdrawn`, `H-changed`, `I-second-machine`) plus an independent answer-value + `/api/v1/sync` receipt check (`A-claude`) and 13 behavioral stand-in self-checks (`selftest.py`) that prove the oracle catches `duplicate_start`, `wrong_session`, `wrong_machine`, `lost_answer`, and `false_working`.

## What runs

- **Real `zack-server`** backed by a real loopback **Postgres** database.
- **Two isolated homes** per scenario standing for two separate machines (never touching `~/.config/zack`, `~/.claude*`, or `~/.codex*`).
- **Real pinned client binaries** installed from npm (`tests/day/clients.json`): Claude Code (`2.1.358`), Codex (`0.180.0`), and OpenCode (`2.6.7`).
- **Localhost fake model** (`fake_model.py`): no login, no real model, no network outside `127.0.0.1`. Counts every session start, wake turn, machine route, conversation history match, and exact answer token read from Zack.

## One-command run against any commit

```bash
tests/day/install-clients.sh
DATABASE_URL=postgres://zack:zack@127.0.0.1:54517/zack_dc_day_test \
  python3 tests/day/run.py --zack-bin-dir /path/to/binaries --migrations-dir /path/to/migrations
```

Flags:
- `--stories added` (default, CI): runs the 13 stand-in self-checks + the 10 complementary black-box cases (`A-claude`, `A-hosted`, `E-before`, `E-during`, `E-after`, `F-two-agents`, `G-offline`, `H-withdrawn`, `H-changed`, `I-second-machine`).
- `--stories all`: runs all 16 cases covering Stories A through I across Claude Code, Codex, and OpenCode.
- `--strict`: ignores `xfail.json` (every story must pass; use against branches that implement session wake).
