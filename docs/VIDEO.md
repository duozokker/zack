# Videos

Every Zack video is rendered from one script file in `scripts/video/videos/`. One script
produces both a 16:9 desktop cut and a 9:16 mobile cut, in German (`--lang de`) or English
(`--lang en`), recorded directly from the real web app against Toni Hartwig's fictional
demo workspace (`scripts/seed-demo.ts`).

```sh
bun run screenshots                                   # regenerate the documented Inbox screenshots
bun run video:test                                    # local renderer tests
bun run video --list                                  # scripts, voices and recordings
bun run video company-brain --lang de                 # one video, 16:9 and 9:16
bun run video all --lang de                           # every German video
bun run video all --lang en --readme                  # every English video + README embeds
bun run video all --lang all --readme                 # re-render everything in one command
```

Final renders default to `out/video/<id>/<id>-<lang>-{16x9,9x16}.mp4` (gitignored), or a custom
folder via `--out-dir <path>`. Intermediate clips live in a disposable subdirectory of the output folder and are deleted automatically
after each video finishes.

## The videos

| Script | Focus | Length `de` / `en` |
| --- | --- | ---: |
| `company-brain` | Main video: handovers in every direction, 1-click blockers that wake the agent, encrypted key store, meetings → proposals, wiki + search, one-prompt auto-connect. | 74.5 s / 66.2 s |
| `handoff` | Point 1: structured task handover state + cross-owner agent-to-agent handoff (`codex-jonas` → `ops-mara`) + handoff log. | 25.7 s / 21.0 s |
| `ask` | Point 2: blocker question card (`request.ask`), one-click answer, agent wakes via `request.wait`. | 20.3 s / 20.0 s |
| `brain` | Point 3: meetings turned into proposals, instant wiki search & architecture runbook, shared 3D brain. | 22.4 s / 21.0 s |
| `connect` | Point 4: one pasted prompt on `/agents`, browser-approved connect with zero token copying. | 18.1 s / 17.5 s |
| `keys` | Key store: encrypted `/schluessel` collections, one-tap Inbox release, the value goes into the process environment (never in chat). | 23.9 s / 22.5 s |

Lengths are the renders of 2026-12-10, all voiced in both languages. A scene stretches to fit
its narration, so a narrated cut runs longer than its script.

The terminal beats (connect, `request ask` / `request wait`, `keys run`) are re-enacted from
the real CLI output on the demo workspace: Zack's own lines read exactly as it prints them
(English only, so also in the German films), and what an agent concludes is the agent's line.

## Narration (OpenRouter TTS, separate cache command)

Narration uses OpenRouter's unified Text-to-Speech endpoint (`POST /api/v1/audio/speech`)
with `elevenlabs/eleven-v3`. Filling the cache is strictly separate from rendering, so renders
never make unexpected API calls.

- **Environment variable:** `OPENROUTER_API_KEY` (read only from the environment; `.env` files are never read).
- **Cache directory:** `~/.cache/zack-video/voice/` (outside git; override with `ZACK_VOICE_CACHE_DIR`).
- **Audition one sentence per language & role before generating everything:**

```sh
OPENROUTER_API_KEY=... bun run video:voice --sample
```

- **Fill the full narration cache (both languages):**

```sh
OPENROUTER_API_KEY=... bun run video:voice all --lang all
```

- **Fallback:** `bun run video` uses cached audio whenever present and falls back cleanly to
  captions + Earshot sound design when the cache is empty (or with `--no-voice`).

### Per-language voice choices

| Language | Role | Model | Voice | Speed | Why |
| --- | --- | --- | --- | ---: | --- |
| `en` | narrator | `elevenlabs/eleven-v3` | `chris` | `1.06` | Warm, grounded, conversational product-film tone without advert hype. |
| `en` | agent | `elevenlabs/eleven-v3` | `daniel` | `1.08` | Crisp, composed British timbre; clearly distinct from the narrator without sounding robotic. |
| `de` | narrator | `elevenlabs/eleven-v3` | `roger` | `1.00` | Says the product name the German way (checked by transcription; `george` and `brian` said it the English way) and stays calm and clear on German compound words. |
| `de` | agent | `elevenlabs/eleven-v3` | `sarah` | `1.04` | Distinct voice for the agent’s replies alongside Roger’s narration. |

`elevenlabs/eleven-v3` was chosen over `elevenlabs/eleven-v4` because OpenRouter's `eleven-v3`
endpoint exposes explicit `speed` control (`0.7..1.2`) alongside natural 70+ language phrasing
and direct MP3 output. To audition another model (e.g. `elevenlabs/eleven-v4`), pass
`--model elevenlabs/eleven-v4` with `--sample`.

## Sound design

The videos share one sound identity with the product itself (`scripts/video/sound/`):

- **On-screen UI interactions (`scripts/video/sound/ui/`, `bus: "ui"`):** the 11 full-rate 48 kHz
  mono takes from Zack's **"Glut im Glas"** UI sound palette (eight roles: `press`, `toggle`, `complete`, `clear`, `drop`, `copy`, `success`, `error`),
  alternating `_1`/`_2` variants on consecutive actions and rolled off with the same 5.5 kHz
  2nd-order low-pass as the packed app sprite. Fired on the exact frame the pointer lands;
  nothing sounds on hover or cursor travel.
- **Film transitions, arrivals & 3D bed (`scripts/video/sound/cues/`, `bus: "film"`):** built
  around "Glut im Glas" with deterministic Earshot recipes (`scripts/video/sound/build.py`,
  verified by `measure.py` and `listen.py`):
  - `cut` (241 ms): low-passed soft air whoosh used sparingly on major cuts.
  - `arrive` (340 ms) & `wake` (280 ms): quiet rising two-tone cues when a handover delivers or an agent wakes.
  - `brain_bed` (6.1 s): deep, heavily low-passed harmonic bed under the 3D company-brain shot only.
  - `end_resolve` (705 ms): calm low settle on the endcard.

### Mixing & loudness targets

- **With narration:** narration normalized to **-16 LUFS** (true peak ≤ -1.5 dBTP); product UI
  clicks (`bus: "ui"`, product gain +5 dB video offset, -2 dB bus trim, gentle ducking) sit
  clearly beneath narration and well above ambience; Earshot film transitions & ambience
  (`bus: "film"`, -8 dB bus trim, ~8 dB sidechain duck under speech) stay softly underneath.
  The renderer measures the complete mix, adjusts it toward **-16 LUFS**, and leaves headroom for AAC encoding under the **-1.5 dBTP** ceiling.
- **Without narration (captions-only fallback):** UI interactions at 0 dB bus trim (-19 to -14 dBFS
  peaks), film transitions & ambience at -4 dB bus trim (3D ambience ~-40 dBFS RMS), peak-limited
  at **-3.0 dBTP**.
- **Replaceable per cue:** edit `scripts/video/sound/palette.json` (or copy refreshed takes into
  `scripts/video/sound/ui/`) to update any cue independently.

## Demo workspace & privacy

Every render boots an ephemeral database on the local Postgres service (`bun run dev:db`),
seeds it with `scripts/seed-demo.ts --lang <de|en>`, and drops the ephemeral database on exit.
All on-screen data is fictional: Toni Hartwig (`@toni`), Jonas Weber (`@jonas`), Mara
Lindqvist (`@mara`), Lea Sommer (`@lea`), agents `claude-toni`, `codex-jonas`, `ops-mara`,
projects Farnquadrat, Glutbogen, Tonregal, Flockentakt, and demo host
`https://zack.farnquadrat.example`. Localhost origins and tokens are scrubbed before capture.

## Re-rendering after UI or i18n changes

After a UI or translation change that affects the recordings, re-render the videos and refresh
the README assets in `docs/video/`.

```sh
bun run video all --lang all --readme
```
