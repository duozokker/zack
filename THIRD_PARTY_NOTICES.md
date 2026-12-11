# Third-party notices

Zack is released under the [MIT License](LICENSE). It ships work by other people under their own licences. This file says what that work is and where its licence texts are.

## Code dependencies

| What ships                                                                                                                             | Where the licence texts are                                                                                                                                                                                                                                                                                                   |
| -------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| JavaScript packages in the web app, server, CLI and client                                                                             | [`apps/web/public/third-party-notices.txt`](apps/web/public/third-party-notices.txt), also served by the web app at `/third-party-notices.txt` and shipped as `THIRD_PARTY_NOTICES.txt` in the CLI package and the runner image; the standalone CLI prints the notices of the packages bundled into it with `zack --licenses` |
| Rust crates in the desktop app, including the Rune UI framework and what Rune bundles (the Inter typeface and the Chromium cursor set) | [`apps/desktop/THIRD_PARTY_NOTICES.txt`](apps/desktop/THIRD_PARTY_NOTICES.txt), inside every desktop archive (with the licence and both font licences) and attached to every desktop release                                                                                                                                  |

Both files are generated from the lockfiles by `bun run publish:notices`. `bun run publish:audit` fails when they are stale, and it checks every dependency licence against the list in [`scripts/publication/manifest.json`](scripts/publication/manifest.json).

Licences that need more than an attribution:

- **MPL-2.0.** `dompurify` (taken under Apache-2.0), `lightningcss`, `web-push`, and the `symphonia`, `opuscule` and `spellbook` crates are used unmodified. Their source is available from npm and crates.io at the versions listed in the generated files.
- **EPL-2.0.** `elkjs` 0.12.2 is a dependency of Mermaid and is used unmodified. It is dual-licensed as `EPL-2.0 OR GPL-3.0-or-later`; Zack takes it under EPL-2.0. Its source is available from npm.

## Fonts

| Files                                                                                        | Font                                                                | Licence                                                                                                                                   |
| -------------------------------------------------------------------------------------------- | ------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- |
| `apps/desktop/assets/fonts/GeistMono.ttf`, `apps/web/public/mail/geist-mono.woff2`           | Geist Mono, Copyright 2024 The Geist Project Authors                | SIL Open Font License 1.1, text in [`apps/desktop/assets/fonts/OFL-GeistMono.txt`](apps/desktop/assets/fonts/OFL-GeistMono.txt)           |
| `apps/desktop/assets/fonts/InstrumentSans.ttf`, `apps/web/public/mail/instrument-sans.woff2` | Instrument Sans, Copyright 2022 The Instrument Sans Project Authors | SIL Open Font License 1.1, text in [`apps/desktop/assets/fonts/OFL-InstrumentSans.txt`](apps/desktop/assets/fonts/OFL-InstrumentSans.txt) |

The web app loads the same two families through the `@fontsource` packages, which are listed in the JavaScript notices.

## Sounds

All sound files were rendered for Zack with [Earshot](https://github.com/Leonxlnx/earshot) 1.0.0 (MIT License, Copyright (c) 2026 Leon Lin). Earshot is a build-time tool and does not ship. Every layer comes from Earshot's own synthesized catalogue; nothing is sampled from another product. The recipes and build scripts are in the repository, so every file can be rebuilt.

| Directory                                              | What it is                                                           | How it is built                                      |
| ------------------------------------------------------ | -------------------------------------------------------------------- | ---------------------------------------------------- |
| `apps/desktop/assets/sound/`                           | UI sound sprite for the desktop app                                  | [`scripts/sound/README.md`](scripts/sound/README.md) |
| `apps/web/public/sound/`                               | The same sprite for the web app                                      | [`scripts/sound/README.md`](scripts/sound/README.md) |
| `scripts/sound/`                                       | The packed sprite and the individual takes in `scripts/sound/takes/` | [`scripts/sound/README.md`](scripts/sound/README.md) |
| `scripts/video/sound/cues/`, `scripts/video/sound/ui/` | Cues for the product films                                           | `scripts/video/sound/build.py`                       |

## Images

The logo, the app icon and the favicon were drawn for Zack; their vectors are `docs/brand/*.svg` and `apps/web/public/favicon.svg`. `docs/brand/render.cjs` renders `docs/brand/*.png`, `apps/web/public/icons/*.png` and `apps/web/public/og.png` from them, and `docs/brand/favicon.cjs` renders `apps/web/public/favicon.ico`. The other brand images were made for Zack from the same drawings and textures without a committed render step: `apps/desktop/assets/icon/*.png`, `apps/desktop/assets/images/wordmark-chrome.png`, `apps/web/public/brand/*.webp` (converted from the brand PNGs) and `apps/web/public/mail/{button.jpg,glow.jpg,mark.png}`. The screenshots and films show Zack with invented demo data.

The textures were generated procedurally for Zack on 2026-12-08: a canvas page written for this project drew domain-warped, layered noise through a colour ramp (near black through silver to a highlight for the chrome; deep navy through ultramarine and violet to amber for the backdrops) and was rendered once to the files in `docs/design/mockup/assets/`. No photograph, stock image, image model or third-party asset was involved. The generator page was a working file and was not kept. The app's `chrome.jpg` and `backdrop-*.jpg` in `apps/desktop/assets/images/` and `apps/web/src/assets/` are copies of those files. All of these images are part of Zack's visual design, under the project's licence.

## Container images

The `Dockerfile` installs software from Debian (`git`, `ca-certificates`, `gosu`, `tini`, `ffmpeg`) and, in the `runner` stage only, the Claude Code, Codex and Gemini command-line tools from npm. These are not part of this repository; they come under their own terms when you build the image. The project does not publish container images.
