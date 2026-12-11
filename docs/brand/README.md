# Brand

The mark is the word ZACK set in blocks on a 7 by 7 grid, in chrome. The app icon is the Z alone
on the product's light: cobalt from the top left, ember in the bottom right corner.

| File                  | What                                                                        |
| --------------------- | --------------------------------------------------------------------------- |
| `wordmark.svg`        | Wordmark, flat silver. Use this wherever a vector is possible.              |
| `wordmark-chrome.png` | Wordmark with the chrome texture, transparent, 2x. For dark posters only.   |
| `wordmark-chrome-small.png` | The same for 40 to 70 px height: one wide reflection, no fine texture. |
| `app-icon.svg`        | App icon, vector, flat silver blocks.                                       |
| `app-icon-1024.png`   | App icon with chrome blocks. Source for the desktop app's icon set.         |
| `banner.png`          | README banner, 1600 x 480.                                                  |
| `render.html`         | The sheet the rasters are captured from; `render.cjs` captures them.        |

In the web app: `apps/web/public/favicon.svg` and `favicon.ico` (the 5 by 5 Z, drawn for 16 to
48 px), `icons/icon-192.png`, `icons/icon-512.png`, `icons/icon-maskable-512.png` (full bleed,
mark inside the safe zone), `icons/apple-touch-icon.png` (180 px, full bleed, iOS rounds it)
and `og.png` (1200 x 630). The in-app wordmark is `apps/web/src/ui/Wordmark.tsx`, built from the
same grid. The download page (`/desktop-app`) shows the chrome itself: `brand/app-icon.webp`
(400 px, from `app-icon-1024.png`) and `brand/wordmark-chrome.webp` (from
`wordmark-chrome-small.png`), both converted with `cwebp -q 90 -alpha_q 100`.

## Rules

- Chrome needs darkness around it. Never place the mark on a light or busy area; on the
  backdrop, put the dark vignette behind it as the banner does.
- Do not recolour, outline, rotate or stretch the blocks. Clear space is two blocks on each side.
- Below 64 px use the favicon drawing, not a scaled-down icon: seven rows of blocks turn to mud.

## Re-rendering the rasters

Chrome is a texture, so those files are rasters. `render.html` lays every one of them out at its
real size (it reads the textures from `../design/mockup` and the font from
`apps/web/node_modules`, so run `bun install` first); `render.cjs` captures them with Playwright:

```sh
PW=/path/to/node_modules/playwright node docs/brand/render.cjs
```

`favicon.cjs` draws `apps/web/public/favicon.ico` from `favicon.svg` the same way, at 16, 32 and
48 px:

```sh
PW=/path/to/node_modules/playwright node docs/brand/favicon.cjs
```
