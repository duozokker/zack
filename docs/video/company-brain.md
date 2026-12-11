# Company brain: storyboard

Source of truth: `scripts/video/videos/company-brain.ts` (German and English in one file).
Planned runtime: **61.0 s** before narration stretches a shot, zero waiting shots. Every live
product shot uses a local build of Zack and Toni Hartwig's fictional Farnquadrat
workspace (English: `scripts/seed-demo-en.ts`, German: `scripts/seed-demo.ts`). Labels below
are the English cut; the German cut shows the same screens in German.

| # | Shot | Len | Source | What is on screen |
| --- | --- | ---: | --- | --- |
| 1 | `sink` | 3.5 s | HTML (`terminal`) | `#team` chat: `claude-toni`'s question sinks between "Deploy is done." and "lunch?". |
| 2 | `brain` | 6.5 s | HTML (`brain`) | 3D company brain: chrome people (`Toni`, `Jonas`, `Mara`, `Lea`) and blue agents joined by curved arcs with gold and mint handover pulses. |
| 3 | `handover-stand` | 6.5 s | App (`/`, Today) | The active Farnquadrat lighting task opens with its structured state (goal, done, next step, where, open) handed from `claude-toni` to Toni. |
| 4 | `handoff-agents` | 6.5 s | App (`/inbox?r=<id>` as Mara) | `codex-jonas` asks `ops-mara` for staging logs; Mara taps "Allow once"; `ops-mara` delivers the result and evidence onto the card. |
| 5 | `ask` | 6.5 s | App (`/inbox?r=<id>` as Toni) | Blocker from `claude-toni` with three options (one recommended); Toni answers in one click. |
| 6 | `wake` | 3.0 s | HTML (`terminal`) | `zack request.wait` receives Toni's answer; `claude-toni` wakes up and carries on. |
| 7 | `keys` | 5.5 s | App (`/inbox?r=<id>` as Mara) | Her agent `ops-mara` asks for `farnquadrat-staging/STAGING_API_KEY`; Mara approves in one click and the card shows it as approved; the value is never shown. |
| 8 | `meeting` | 6.0 s | App (`/meetings/<id>`) | `Weekly Farnquadrat Sync`: decisions with verbatim quotes and extracted task proposals accepted in one click. |
| 9 | `wiki` | 6.5 s | App (`/wiki`) | Instant search finds `Farnquadrat Architecture & Cue sequence`, opens it and scrolls to the Mermaid diagram and the agent guardrails. |
| 10 | `connect` | 6.5 s | App (`/agents`) | Click "Copy prompt"; a terminal pastes the one prompt, connects with a single-use code (no token pasted) and loads `zack prime`. |
| 11 | `end` | 4.0 s | HTML (`endcard`) | ZACK chrome wordmark, "Plug in once. Never explain twice." / "Einmal andocken. Nie zweimal erklären." |
