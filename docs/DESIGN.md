# Zack design: Glut im Glas

For everyone building UI, web and desktop. The system lives in `apps/web/src/styles.css` (tokens
and materials) and `apps/web/src/ui` (components); every piece is on `/styleguide`. The mockup's
styles and textures are kept in `docs/design/mockup`, brand assets in `docs/brand`.

## The idea

The app is a sheet of smoked glass in front of a lit backdrop. The interface itself has no
colour. Colour arrives only as light, and light always means something: a project's bead, an
ember edge on what is urgent, the blue of work in progress. Chrome is kept for what you press
and what you finished, so the block wordmark, the "+" orb and a finished task are one material.

Content is big and almost everything else is hidden until asked for. A task is a headline and a
ring.

## Tokens

"Glut im Glas" is dark: the glass needs darkness behind it. For people who want a quieter tool,
Settings → On this device offers two plain looks, **Schlicht dunkel** and **Schlicht hell**: flat
surfaces like a notebook, no lights, grain, blur or chrome texture, and the same lights toned for
the ground. They are the second design, kept small: `apps/web/src/looks.css` redefines the tokens
below and the `--look-*` variables the glass and chrome utilities read; on the desktop every token
in `apps/desktop/src/theme.rs` reads the look (`theme::pick`), so views use `contrast()`,
`sheet_fill()`, `popover()` and `glut_ink()` instead of `Color::WHITE` or a hex. A screen stays correct in
every look when it uses tokens: `contrast` for white overlays (`border-contrast/35`), `sheet`,
`popover`, `control`, `scrim` for surfaces, `glut-ink` and `strom-ink` for tinted text. Raw
`rgb()` or `white` in a class is right only on a coloured fill (a button in a light, an avatar).

| Token | Value | Use |
| --- | --- | --- |
| `ink` | `#04050b` | The darkness behind everything |
| `text`, `text-2`, `text-3` | `#f6f8fc`, `#e6ecff` at 74 % and 62 % | Headline, secondary, tertiary. Nothing fainter carries text. |
| `strom` | `#6f9dff` | In progress, focus, selection |
| `glut` | `#ff6f4a` | Urgent, needs you, destructive |
| `bernstein` | `#ffc45a` | Blocked |
| `minze` | `#62e6b4` | Approve |
| `silber` | `#dfe6f5` | Chrome as a flat colour |
| Schimmer | cyan, violet, pink, amber | An agent. Nothing else. |
| Beads | eight hues plus silver (`@zack/core/project-identity`) | A project's own light. The server gives each new top-level project one no other active project wears; subprojects wear a lighter or deeper shade of their parent (`ui/hue.ts`). |
| `fill-1/2/3`, `line`, `line-strong` | white at 5.5 / 9 / 14 %, 8 / 15 % | Tints and hairlines on glass |

Type: Instrument Sans Variable at weights 450 / 550 / 650, Geist Mono for ids, keys and tokens;
both are bundled, nothing is fetched at runtime. Sizes: page 46 (42 on phones), panel 22.5,
title 16.5, lede 16, body 15, meta 13.5, eyebrow 12.5. Radii: 6 key, 12 control, 14 row, 18
panel, 22 window, 26 card, 999 capsule. Easing: `--ease-out` for everything that settles,
`--ease-pop` for the done ring and the day block.

## Materials

| Material | Utility | Where |
| --- | --- | --- |
| Clear glass | `glass-clear` | The rail |
| Smoked glass | `glass-smoke` | The work surface |
| Sheet | `glass-sheet` + `rim` | Dialogs, the task panel, menus, the palette |
| Float | `glass-float` | The dock, the "Neue Aufgabe" pill, toasts |
| Tile | `glass-tile` | A card inside a page |
| Lit strip | `glass-lit` | The selected row or item |
| Well | `well` | Anything you type into, code, the player |
| Chrome | `chrome-face`, `chrome-orb`, `chrome` | Primary button, orb, done ring, day blocks, count badge, logo |
| Schimmer | `schimmer-ring`, `--schimmer-line` | Agent avatars, agent comments, the prompt card |

The backdrop is one pre-blurred image (wide and tall crops) with two slow lights on top. Panes
are tints over it and use no `backdrop-filter`, so scrolling costs nothing; only things that
float blur what is behind them. The work surface gets denser toward the bottom and reaches the
edge: the backdrop's brightest part stays behind the rail, never behind rows. On a phone the
page lies directly on the backdrop, which is darkened there, and the ember glows from behind
the top edge.

## Rules

1. A row is a headline and a ring. The ring carries the state: open, in progress (half, Strom),
   blocked (Bernstein), waiting for approval (Glut), an agent at work (Schimmer), done (chrome).
2. Chrome only on the primary action, the orb, the done ring, day blocks, the count badge and
   the logo. One primary action per view.
3. Schimmer only for agents. Agent names are mono and never look like people.
4. Urgency is an edge light (`edge-glut`), never a badge. Blocked is a Bernstein edge and one
   line with the reason. An agent's run uses the same lights: the Schimmer bar while it runs,
   then a dot: Glut when it needs you (approval, an answer), Bernstein when it is blocked, grey
   when it ended without a result.
5. Drafts stay dashed until a human approves them. An agent's records (notes for its own
   work) are visibly agent-made and never count as waiting.
6. One day block per task of today; finishing a task turns its block to chrome.
7. Text holds 4.5:1 against what is actually behind it. Measure from pixels when a new surface
   sits over the lights (screenshot with the text hidden, compare each text box).
8. Every control shows a Strom focus ring on keyboard focus. Nothing depends on hover: on
   touch, row actions are visible and controls grow to 40 px and more.

## Layout

- **Desktop.** Rail of clear glass (240 px, collapses to 64), work surface of smoked glass,
  lists in a centred 760 px column. The task panel is a sheet that floats at the right edge.
  The primary action is the floating "Neue Aufgabe" pill at the bottom centre (`C`); the
  composer rises from it. It floats only where tasks are the point (the lists, Alle, Inbox,
  Projekte). On pages for reading (Wiki, Team, Verlauf, Agents) the same control is parked in
  the rail above the account, so nothing lies over content. Every scroll area leaves room for
  its last item to clear the pill.
- **Phone.** A dock capsule (Heute, Inbox, Backlog, Mehr) with the chrome orb beside it; "Mehr"
  and every panel are bottom sheets that drag down to close. Inputs are 16 px so nothing zooms,
  safe areas are padded, and the composer sits on the keyboard. The graph is a list of links
  there (two tasks joined by the relation); a node canvas needs more room than a phone has.
- **Inbox.** One pile for everything that needs a decision: one card (26 px radius) with two
  hinted behind it, the same frame for every kind. It follows the finger 1:1, shows a stamp
  with the option's name, flies out with its release velocity and the next one is already
  there. Two directions: right is yes (the recommended option), left is no or not now. What
  cannot be undone only arms on a swipe and asks once more. "Liste" is the same cards as
  rows; the choice is remembered per person. Cards, order and keys: `docs/INBOX-CARDS.md`.
- **Timeline.** Newest on top, elapsed time drawn as distance, three zoom levels. Milestones
  carry a Strom ring.
- **Download page** (`/desktop-app`, public). The one place that shows the chrome itself: app
  icon and textured wordmark over the backdrop. One sheet for the visitor's system with one
  chrome action (copy the install command; the download where there is no installer), the
  archive as the second choice, other systems as tiles below.

## Motion

Motion says what happened; it never decorates. Press scales to 0.965 in 140 ms. Sheets, the
panel and the palette settle in 280 to 460 ms on `--ease-out` and can be interrupted at any
point. Finishing a task by click pops the ring to chrome, strikes the title, flashes its day
block and collapses the row; the same action from the keyboard is instant, because nothing may
slow keyboard work. Under `prefers-reduced-motion` movement becomes a short fade and the
backdrop stands still.

## Sound

On by default at a barely-there level, with one per-device switch in Settings ("Sounds on this
device"). Smoked glass and warm wood cues built with Earshot (`scripts/sound/`), shared byte-for-byte
between web and desktop: primary button press, toggle switch, completing a task, clearing an Inbox
card, dropping a drag, copying, async completion and errors. Silent before the first interaction,
while backgrounded or unfocused, and under `prefers-reduced-motion`. Hover, typing and navigation
never sound.

## Copy

Informal, short, no exclamation marks, in both languages. German says "du": "Alles erledigt." when a list is empty.

## Native (desktop app)

Transparent window over macOS vibrancy or Liquid Glass: drop the backdrop image and the pane
blurs, keep the tints as fills. Sheets use the renderer's backdrop blur. Chrome is one texture
with a per-instance offset, animated only on the logo and the orb. The plain looks draw no
material or backdrop: the window paints `ink` and the rail a shade off it. The app icon is
`docs/brand/app-icon-1024.png`.
