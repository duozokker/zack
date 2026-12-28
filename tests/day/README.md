# Zack day test (`tests/day`)

Black-box acceptance suite for the core Zack loop: an agent asks its person a question, the person answers in Zack, and the right session on the right machine continues exactly once with the right answer — and the card says so.

## What runs

- **Real `zack-server`** backed by a real loopback **Postgres** database.
- **Two isolated homes** per scenario standing for two separate machines (never touching `~/.config/zack`, `~/.claude*`, or `~/.codex*`).
- **Real pinned client binaries** installed from npm (`tests/day/clients.json`): Claude Code, Codex, and OpenCode.
- **Localhost fake model** (`fake_model.py`): no login, no real model, no network outside `127.0.0.1`. Counts every session start, wake turn, machine route, conversation history match, and answer text read from Zack.

## Stories A to I

- **A** (`A-claude`, `A-codex`, `A-opencode`): agent on machine 1 asks and its session ends; person answers; exactly one session continues on machine 1, once, with the right answer, and the card says so.
- **B** (`B-claude`, `B-opencode`): session is still open and idle when answered.
- **C** (`C-claude`): session is open and busy mid-turn when answered.
- **D** (`D-claude`): user ran `/clear` so the old session id is stale; the cleared session must never receive the old answer.
- **E** (`E-before`, `E-during`, `E-after`): `zack daemon` is killed (`SIGKILL`) before, during, and after delivery; no answer is lost and nothing starts twice.
- **F** (`F-two-agents`): two agents ask two questions, answered simultaneously; each wakes once with its own answer.
- **G** (`G-offline`): machine 1 goes offline while the answer arrives and workspace events advance, then comes back later and catches up once.
- **H** (`H-withdrawn`, `H-changed`): question withdrawn before answering, and answer changed/withdrawn after answering.
- **I** (`I-second-machine`): a second machine has the same agent signed in; only machine 1 wakes, machine 2 stays silent.

## Stand-in self-check (`selftest.py`)

Runs against the real `zack-server`, Postgres, `fake_model.py`, and the exact same `evaluate_story()` oracle:

- `good` stand-in must pass all stories.
- `double_start` stand-in must fail with `duplicate_start`.
- `wrong_session` stand-in must fail with `wrong_session` (Story D) and `wrong_machine` (Story I).
- `lost_answer` stand-in must fail with `lost_answer`.
- `false_working` stand-in must fail with `false_working`.

## Running locally

```bash
tests/day/install-clients.sh
DATABASE_URL=postgres://zack:zack@127.0.0.1:54517/zack_dc_day_test \
  python3 tests/day/run.py --zack-bin-dir target/debug
```

Pass `--strict` to ignore `xfail.json` (used once session wake lands on `main`).
