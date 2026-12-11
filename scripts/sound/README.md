# Zack UI Sound Palette ("Glut im Glas")

Smoked glass and warm wood/felt UI sounds shared byte-for-byte between the web app (`apps/web/public/sound/zack-ui.wav`) and the desktop app (`apps/desktop/assets/sound/zack-ui.wav`).

## Cues

| Role       | Slices in sprite                   | Length |   Peak out | Active RMS |     Centroid | Used for                                                                                               |
| ---------- | ---------------------------------- | -----: | ---------: | ---------: | -----------: | ------------------------------------------------------------------------------------------------------ |
| `press`    | `press_1`, `press_2` (±12 c)       |  45 ms | -23.0 dBFS | -35.0 dBFS | 1960–2015 Hz | Opted-in primary creation/send buttons (`New task`, composer submit, comment send, quick idea submit)  |
| `toggle`   | `toggle` (±10 c)                   |  44 ms | -23.5 dBFS | -35.0 dBFS |       949 Hz | Flipping switches in Settings and Areas (turning sound itself off is silent)                           |
| `complete` | `complete_1`, `complete_2` (±12 c) |  64 ms | -20.9 dBFS | -33.0 dBFS | 1966–2026 Hz | Confirmed completion of a task or review approval to done (including dropping onto Done)               |
| `clear`    | `clear_1`, `clear_2` (±12 c)       |  52 ms | -22.2 dBFS | -33.7 dBFS | 1987–2045 Hz | Answering or clearing an Inbox card (click, shortcut, swipe or Notiert row)                            |
| `drop`     | `drop` (±14 c)                     |  55 ms | -22.5 dBFS | -33.0 dBFS |       884 Hz | Dropping a dragged task onto a non-Done column, idea on the pipeline, wiki page in the tree, or a file |
| `copy`     | `copy` (fixed)                     | 102 ms | -19.1 dBFS | -32.5 dBFS |      1905 Hz | Confirmed clipboard write of a prompt, install command, version, key, link or code block               |
| `success`  | `success` (fixed)                  | 128 ms | -17.9 dBFS | -32.5 dBFS |      1648 Hz | Confirmed completion of an explicit user-initiated async action (never background/live server updates) |
| `error`    | `error` (fixed)                    | 112 ms | -20.1 dBFS | -32.5 dBFS |       431 Hz | Confirmed failure of a user-initiated write/copy (never navigation blockers or background updates)     |

Packed sprite: `zack-ui.wav` — 24 kHz, 16-bit PCM mono WAV, **45.2 KiB** (46,254 bytes).

## Using the cues in video

- **Individual full-rate takes (48 kHz mono WAV, normalized by Earshot to -1 dBFS peak):** `scripts/sound/takes/<cue>.wav` (`press_1.wav`, `press_2.wav`, `toggle.wav`, `complete_1.wav`, `complete_2.wav`, `clear_1.wav`, `clear_2.wav`, `drop.wav`, `copy.wav`, `success.wav`, `error.wav`).
- **Packed product sprite (24 kHz mono WAV) and exact gains:** `scripts/sound/zack-ui.wav` and `scripts/sound/palette.json`.
- **Loudness mixed to in the product:** The takes in `takes/` are normalized near -1 dBFS peak; in the apps they are attenuated by the linear gains in `palette.json` (`0.0694` to `0.1303`, roughly **-23 to -18 dB** below take peak) so they land at **-35.0 to -32.5 dBFS active RMS** (-23.5 to -17.9 dBFS peak). For a product film with music or voiceover, apply the gains in `palette.json` as a starting point (or +3 to +5 dB above product level if mixed against a -16 LUFS narration bed so the clicks remain audible without poking through speech). Apply a gentle 5.5 kHz 2nd-order low-pass if you want the exact smoked-glass roll-off of the packed sprite on the raw 48 kHz takes.
- **Which cue for which on-screen moment:** use `complete_1`/`complete_2` (alternate on consecutive ticks) when finishing a task, `clear_1`/`clear_2` when answering/swiping an Inbox card, `press_1`/`press_2` for primary chrome button presses, `toggle` for switch flips, `drop` for drag-and-drop settle, `copy` for copying a prompt/command, `success` for finished async work, and `error` for an error banner/toast.

## Provenance and licence

- **Build tool:** [Earshot](https://github.com/Leonxlnx/earshot) `1.0.0` by Leon Lin, commit `7a7f7c5c70d4a763a1eca4b3666af7c77e313f97`, **MIT License** (`Copyright (c) 2026 Leon Lin`). Earshot is a build-time tool only and is not a runtime dependency of Zack.
- **Layer origins:** Every layer comes exclusively from Earshot's own catalogue designs (synthesized or learned from public-domain recordings by Earshot); nothing is sampled or copied from any other product:
  - `tick/glass` (`earshot.sounds.ui`) — struck-glass modal synthesis (`press`, `complete`, `clear`, `copy`, `success`)
  - `tick/wood` (`earshot.sounds.ui`) — dry wooden tick (`press`, `toggle`, `complete`, `clear`, `drop`, `copy`, `success`)
  - `tap/glass` (`earshot.sounds.bank`) — soft damped glass-surface body (`press`, `complete`, `success`)
  - `toggle/latch` (`earshot.sounds.bank`) — small mechanical switch latch (`toggle`)
  - `glass/set` (`earshot.sounds.object`) — glass set down on a wooden table (`drop`)
  - `knock/soft` (`earshot.sounds.motion`) — muted rounded low knock (`error`)

## Rebuilding and verifying

Render dependencies are pinned with SHA-256 hashes in `scripts/sound/requirements-render.txt`, and `scripts/sound/recipes/*.json` are read-only inputs to `build.py`. Install into a temporary Python 3.12 virtual environment outside the repository:

```bash
uv venv -p 3.12 /tmp/earshot-venv
uv pip install -p /tmp/earshot-venv/bin/python --require-hashes -r scripts/sound/requirements-render.txt
uv pip install -p /tmp/earshot-venv/bin/python --no-deps \
  "earshot @ git+https://github.com/Leonxlnx/earshot.git@7a7f7c5c70d4a763a1eca4b3666af7c77e313f97"

# Offline byte-for-byte comparison against committed sprite & maps (touches no repo files):
/tmp/earshot-venv/bin/python scripts/sound/build.py --check

# Rebuild takes, sprite, and synced web/desktop assets from committed recipes:
/tmp/earshot-venv/bin/python scripts/sound/build.py
bunx biome check --write scripts/sound apps/web/src/settings/sound-palette.json
```

To also run `measure.py` and `listen.py` (which require `librosa`, `matplotlib`, and CPU-only PyTorch), install the extra groups (`earshot[images,measure,listen]`) in the temporary venv and remove the venv when finished.
