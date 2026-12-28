# Zack v2 design system

Reference implementation: `approved.html`. All sizes are logical points. Rune names checked against `anomalyco/rune` at `cd14bcb` (the revision in the local cargo cache), pin yours before relying on them.

1 Tokens · 2 Type · 3 Space, radius, lines, depth · 4 Rune mapping · 5 Motion · 6 Layout · 7 Components · 8 Screens · 9 Keyboard · 10 States and copy · 11 Checks

## 1 Tokens

`#RRGGBB @ a` is a fill with alpha `a`, drawn over what is below. Everything else is opaque. A component uses a token only for the job in its last column. No hex values in view code.

### 1.1 Surfaces and lines

| Token | Pure Light | Obsidian Dark | True Black | Subtle Glass | Use |
|---|---|---|---|---|---|
| `canvas` | `#FAFAFB` | `#0B0C0F` | `#000000` | ground | Window and sidebar |
| `panel` | `#FFFFFF` | `#0F1115` | `#000000` | `#0E1117` @ 0.54 | Main panel |
| `recess` | `#FAFAFB` | `#0B0C0F` | `#000000` | `#000000` @ 0.14 | Inbox right pane, diagram ground |
| `elevated` | `#FFFFFF` | `#12141A` | `#0A0B0D` | `#C9D8F0` @ 0.08 | Decision card, board card, connect box |
| `overlay` | `#FFFFFF` | `#181B22` | `#101215` | `#262D39` @ 0.8 | Palette, peek, menu, popover, toast, capsule |
| `hover` | `#111215` @ 0.035 | `#FFFFFF` @ 0.04 | `#FFFFFF` @ 0.06 | `#C9D8F0` @ 0.06 | Pointer over a row or control |
| `pressed` | `#111215` @ 0.07 | `#FFFFFF` @ 0.08 | `#FFFFFF` @ 0.11 | `#C9D8F0` @ 0.12 | Held |
| `selected` | `#111215` @ 0.055 | `#FFFFFF` @ 0.07 | `#FFFFFF` @ 0.1 | `#C9D8F0` @ 0.12 | Current nav item, tab, menu row |
| `cursor` | `#111215` @ 0.085 | `#FFFFFF` @ 0.085 | `#FFFFFF` @ 0.12 | `#C9D8F0` @ 0.15 | List row the keyboard is on, with a 2 pt `accent.mark` tick on its left edge |
| `line` | `#111215` @ 0.08 | `#FFFFFF` @ 0.08 | `#FFFFFF` @ 0.12 | `#FFFFFF` @ 0.12 | Every divider and container edge |
| `line2` | `#111215` @ 0.14 | `#FFFFFF` @ 0.14 | `#FFFFFF` @ 0.2 | `#FFFFFF` @ 0.2 | Control edges, overlay edges |
| `draft` | `#111215` @ 0.11 | `#FFFFFF` @ 0.11 | `#FFFFFF` @ 0.16 | `#FFFFFF` @ 0.16 | Dashed edge of a draft |
| `scrim` | `#111215` @ 0.22 | `#000000` @ 0.42 | `#000000` @ 0.6 | `#0A0C0F` @ 0.42 | Behind palette, peek, dialogs |
| `field` | `#FFFFFF` | `#FFFFFF` @ 0.03 | `#FFFFFF` @ 0.04 | `#000000` @ 0.18 | Text inputs |
| `control` | `#FFFFFF` | `#FFFFFF` @ 0.04 | `#FFFFFF` @ 0.05 | `#C9D8F0` @ 0.07 | Secondary button, option |
| `plate` | `#F1F2F4` | `#1E2229` | `#1A1C20` | `#3A424E` | Avatar, roadmap bar, inline code |
| `group` | `#FFFFFF` | `#0F1115` | `#000000` | none | Sticky group header. Glass: no fill, `backdrop_blur(16)` |
| `drawer` | `#FFFFFF` | `#12141A` | `#0A0B0D` | `#262D39` @ 0.88 | Issue inspector |

**Glass ground.** The window root paints `gradient(#2E3746, #12161E)` top to bottom. Sidebar has no fill of its own. The ground never moves. The panel is a 54% tint, so the ground stays visible through it from top to bottom. That is what sets Glass apart from Obsidian Dark. `backdrop_blur(22)` on `overlay` and `drawer` only. With reduced transparency Rune skips the blur; the 0.8 and 0.88 tints keep text readable without it.

**Glass edge.** Main panel, decision card, connect box, drawer, overlays and the selection capsule get one child on the top edge, 1 pt high, inset 10 pt left and right: `linear_gradient(PI/2, [(0.0, white@0), (0.1, white@.44), (0.36, white@.34), (0.62, white@.52), (0.88, white@.38), (1.0, white@0)])`. That is the only metal in the app.

### 1.2 Ink

Number in brackets: lowest contrast against panel, card, overlay and sidebar of that theme, each also with `selected` and `cursor` on top. For `idle`: against the panel and its rows.

| Token | Pure Light | Obsidian Dark | True Black | Subtle Glass | Use |
|---|---|---|---|---|---|
| `ink` | `#111215` (15.0) | `#F2F3F5` (12.2) | `#FFFFFF` (13.6) | `#F4F5F7` (7.6) | Titles, body |
| `ink2` | `#4A4D55` (6.8) | `#B4B8C0` (6.8) | `#B8BCC4` (7.1) | `#C9CED6` (5.2) | Secondary text, nav, icons on buttons |
| `ink3` | `#5C606A` (5.0) | `#9A9FA9` (5.1) | `#9A9FA9` (5.1) | `#BBC1CA` (4.6) | Meta, placeholders, idle icons. Nothing fainter carries text |
| `idle` | `#80848A` (3.2) | `#747A85` (3.6) | `#767C87` (3.9) | `#9096A1` (3.7) | Glyphs only: todo ring, checkbox |

### 1.3 Status

Same meaning and hue in every theme and with every accent. Lightness moves only where the surface needs it. Reference hues: needs `#E05A2B`, working `#D9962B`, blocked `#A8977A`, done `#23A566`.

| Token | Pure Light | Obsidian Dark | True Black | Subtle Glass | Use |
|---|---|---|---|---|---|
| `needs.glyph` | `#E05A2B` | `#E05A2B` | `#E05A2B` | `#ED7046` | Needs you, urgent, off track: rings and dots, 3:1 |
| `needs.ink` | `#C23E00` | `#F0683A` | `#ED6638` | `#FFA182` | text, 4.5:1 |
| `needs.solid` | `#CF4A17` | `#CF4A17` | `#CF4A17` | `#CF4A17` | fill under white text |
| `working.glyph` | `#BA7C05` | `#D9962B` | `#D9962B` | `#D9962B` | Somebody is at work. Nothing else: rings and dots, 3:1 |
| `working.ink` | `#946101` | `#D9962B` | `#D9962B` | `#E9AD51` | text, 4.5:1 |
| `working.solid` | `#A36B00` | `#A36B00` | `#A36B00` | `#A36B00` | fill under white text |
| `blocked.glyph` | `#97866A` | `#A8977A` | `#A8977A` | `#A8977A` | Blocked, at risk: rings and dots, 3:1 |
| `blocked.ink` | `#79694D` | `#A8977A` | `#A8977A` | `#C9B99F` | text, 4.5:1 |
| `blocked.solid` | `#857458` | `#857458` | `#857458` | `#857458` | fill under white text |
| `done.glyph` | `#119C5E` | `#23A566` | `#23A566` | `#2CA96C` | Done, on track: rings and dots, 3:1 |
| `done.ink` | `#027C48` | `#25A667` | `#23A566` | `#62CC93` | text, 4.5:1 |
| `done.solid` | `#078850` | `#078850` | `#078850` | `#078850` | fill under white text |

### 1.4 Accents

Reference values Steel `#6B84A8`, Ember `#E05A2B`, Cobalt `#3B6FF5`, Emerald `#23A566`, Indigo `#6E6BF2` appear as they are in the swatches. White text on them misses 4.5:1 (Emerald reaches 3.2), so fills use `solid`: same hue, darker until white text passes. Steel, the default, has a margin: 5.9:1 on Pure Light and 6.4:1 on the dark themes, 7.0:1 and 7.6:1 under the pointer. The quieter second line on a filled button is white @ 0.92 on Steel (5.3:1 and 5.7:1), 0.94 on Ember, 0.88 on the others.

| Token | Pure Light | Obsidian Dark | True Black | Subtle Glass | Use |
|---|---|---|---|---|---|
| `steel.solid` | `#4C658C` | `#486085` | `#486085` | `#486085` | Primary fill, white text |
| `steel.solid_hover` | `#435A7E` | `#3F5577` | `#3F5577` | `#3F5577` | Primary, pointer over |
| `steel.mark` | `#6B84A8` | `#6B84A8` | `#6B84A8` | `#7E96B9` | Focus ring, selected edge, 3:1 |
| `steel.ink` | `#546C8F` | `#7993B7` | `#7993B7` | `#A1BADC` | Wiki links, 4.5:1 |
| `steel.tint` | `#6B84A8` @ 0.1 | `#6B84A8` @ 0.18 | `#6B84A8` @ 0.18 | `#6B84A8` @ 0.18 | Selected rows, focus halo |
| `ember.solid` | `#C54111` | `#C54111` | `#C54111` | `#C54111` | Primary fill, white text |
| `ember.solid_hover` | `#B53A0D` | `#B53A0D` | `#B53A0D` | `#B53A0D` | Primary, pointer over |
| `ember.mark` | `#E05A2B` | `#E05A2B` | `#E05A2B` | `#ED7046` | Focus ring, selected edge, 3:1 |
| `ember.ink` | `#C23E00` | `#F0683A` | `#ED6638` | `#FFA182` | Wiki links, 4.5:1 |
| `ember.tint` | `#E05A2B` @ 0.1 | `#E05A2B` @ 0.18 | `#E05A2B` @ 0.18 | `#E05A2B` @ 0.18 | Selected rows, focus halo |
| `cobalt.solid` | `#2F5FE0` | `#2F5FE0` | `#2F5FE0` | `#2F5FE0` | Primary fill, white text |
| `cobalt.solid_hover` | `#2754CC` | `#2754CC` | `#2754CC` | `#2754CC` | Primary, pointer over |
| `cobalt.mark` | `#3B6FF5` | `#3B6FF5` | `#3B6FF5` | `#6391FD` | Focus ring, selected edge, 3:1 |
| `cobalt.ink` | `#2F61E6` | `#5C8DFF` | `#5A8BFF` | `#97B7FE` | Wiki links, 4.5:1 |
| `cobalt.tint` | `#3B6FF5` @ 0.1 | `#3B6FF5` @ 0.18 | `#3B6FF5` @ 0.18 | `#3B6FF5` @ 0.18 | Selected rows, focus halo |
| `emerald.solid` | `#067A47` | `#067A47` | `#067A47` | `#067A47` | Primary fill, white text |
| `emerald.solid_hover` | `#056B3E` | `#056B3E` | `#056B3E` | `#056B3E` | Primary, pointer over |
| `emerald.mark` | `#119C5E` | `#23A566` | `#23A566` | `#2CA96C` | Focus ring, selected edge, 3:1 |
| `emerald.ink` | `#027C48` | `#25A667` | `#23A566` | `#62CC93` | Wiki links, 4.5:1 |
| `emerald.tint` | `#23A566` @ 0.1 | `#23A566` @ 0.18 | `#23A566` @ 0.18 | `#23A566` @ 0.18 | Selected rows, focus halo |
| `indigo.solid` | `#5C57DB` | `#5C57DB` | `#5C57DB` | `#5C57DB` | Primary fill, white text |
| `indigo.solid_hover` | `#504BC8` | `#504BC8` | `#504BC8` | `#504BC8` | Primary, pointer over |
| `indigo.mark` | `#6E6BF2` | `#6E6BF2` | `#6E6BF2` | `#8688FE` | Focus ring, selected edge, 3:1 |
| `indigo.ink` | `#5F59DF` | `#8284FF` | `#8183FF` | `#ABB2FF` | Wiki links, 4.5:1 |
| `indigo.tint` | `#6E6BF2` @ 0.1 | `#6E6BF2` @ 0.18 | `#6E6BF2` @ 0.18 | `#6E6BF2` @ 0.18 | Selected rows, focus halo |

**Ember or Emerald as accent.** Shape keeps them apart from status. Accent appears only as a filled button, focus ring, selected edge, checkbox and link. Status appears only as a ring, a dot, the Inbox count, the urgent mark, or the "Needs" line. Never draw an accent dot or a status button.

### 1.5 Project beads

| Token | Pure Light | Obsidian Dark | True Black | Subtle Glass | Use |
|---|---|---|---|---|---|
| `bead.tide` | `#4F8FA8` | `#4F8FA8` | `#4F8FA8` | `#629DB6` | Project identity |
| `bead.clay` | `#B87558` | `#B87558` | `#B87558` | `#C6876A` | Project identity |
| `bead.moss` | `#7C904F` | `#7D9150` | `#7D9150` | `#8A9C5F` | Project identity |
| `bead.plum` | `#9A76A8` | `#9A76A8` | `#9A76A8` | `#AA89B8` | Project identity |
| `bead.ochre` | `#A4843B` | `#A8883F` | `#A8883F` | `#B0914D` | Project identity |
| `bead.rose` | `#B96F86` | `#B96F86` | `#B96F86` | `#C78096` | Project identity |
| `bead.slate` | `#7C8798` | `#7C8798` | `#7C8798` | `#8B96A7` | Project identity |
| `bead.pine` | `#4C957C` | `#4C957C` | `#4C957C` | `#5EA28A` | Project identity |

8 × 8, radius 2.5. A square bead is identity, a round dot is state. The server gives a new project the first unused bead. A bead never tints text, bars or backgrounds.

## 2 Type

Inter Variable (embedded in Rune, nothing to load) and Geist Mono for key names and code only. Issue IDs are Inter with tabular numbers.

| Role | Size / line | Weight | Tracking | Where |
|---|---|---|---|---|
| `page` | 24 / 32 | 600 | -0.48 | Wiki title |
| `title` | 20 / 28 | 600 | -0.30 | Project title |
| `question` | 18 / 26 | 600 | -0.22 | Decision card, issue title in the inspector |
| `section` | 16 / 24 | 600 | -0.16 | Wiki heading, peek and dialog title |
| `read` | 15 / 25 | 400 | -0.09 | Wiki text, max 680 wide |
| `context` | 14 / 22 | 400 | -0.08 | Card context, issue description |
| `body` | 13 / 20 | 400, 500, 600 | -0.08 | Everything else. 500 for titles and controls, 600 for headers |
| `meta` | 12 / 18 | 400 | -0.07 | Time, labels, hints, table heads |
| `key` | 11 / 16 | 500 | 0 | Key caps, Inbox count (600) |
| `mono` | 12 / 18 | 400 | 0 | `STRIPE_RESTRICTED_KEY`, diagram source. 13 inside wiki text |

Tracking in points. Tabular numbers for IDs, times, counts, dates and countdowns. Sentence case, no all caps, no eyebrow labels. One line plus ellipsis in rows; board titles three lines, cut at a whole word; questions wrap balanced and are never cut.

## 3 Space, radius, lines, depth

- **Space:** 2, 4, 6, 8, 10, 12, 16, 20, 24, 28, 32. Inside a group 6 to 10, between groups 24 or more. Groups of an issue list stand 12 apart.
- **Radius:** 2.5 bead · 4 checkbox, key cap, label, code · 5 agent badge · 6 row, button, tab, segment · 8 option, field, large button, board card, Handoff Stand · 10 main panel · 12 decision card, connect box, overlays · 999 search pill, filter chip, person badge.
- **Lines:** 1 pt, `line` for structure, `line2` for anything you can press or type into. Rune snaps to device pixels.
- **Draft edge:** 1 pt `draft`, `border_dash(2, 3)`, inset 4 pt top and bottom of the row, so two drafts in a row stand 8 apart. The draft box in the inspector keeps `idle`, `border_dash(3, 3)`.
- **Checkbox and status rings:** 1.5 pt.
- **Icons:** Lucide, 24 grid at 16 pt, 14 in buttons and chips, 12 in meta. Stroke 1.5 pt (`icon_stroke_scale(1.125)`). `currentColor`, outline only. Never a text character as an icon.

| Depth | Pure Light | Obsidian Dark | True Black | Subtle Glass |
|---|---|---|---|---|
| Decision card | `shadow(1, 2, #111215 @ .05)` | none | none | `shadow(12, 32, black @ .3)` |
| Overlay, drawer | `shadow(1, 2, #111215 @ .06)`, `shadow(12, 32, #111215 @ .12)` | `shadow(1, 2, black @ .4)`, `shadow(16, 40, black @ .45)` | none, `line2` carries it | `shadow(1, 2, black @ .36)`, `shadow(24, 56, black @ .5)` |

Nothing else has a shadow.

## 4 Rune mapping

| Contract | Rune |
|---|---|
| Fill, hairline, one-sided line | `.fill(c)`, `.border(1.0, c)`, `.border_sides([0,0,1,0], c)` |
| Dashed draft | `.border(1.0, draft).border_dash(2.0, 3.0)` |
| Glass pane | `.backdrop_blur(22.0).fill(overlay)` |
| Glass ground and edge | `.gradient(top, bottom)`, `.linear_gradient(angle, stops)` |
| Hover, press | `.hover_fill(hover)`, `.press_fill(pressed)` |
| Tooltip | `.help(words).help_keys(keys)`, look set once per view with `cx.help_look` |
| Issue list | one `virtual_rows` list for all groups, sticky group headers, stable key = issue ID, half a view built around what is in sight |
| Overlays | rune-kit `Dialog`, `Popover`, `Menu`, `ToastStack`, `Sheet` |
| Diagram | rune-mermaid, node fill `elevated`, node edge `line2`, arrows `idle` |
| Keyboard action | `tx.instant()` |

Suggested `Kit` mapping: `bg_deep` canvas · `bg_base` panel · `layer_01` elevated · `layer_02` overlay · `text_base` ink · `text_muted` ink2 · `text_faint` ink3 · `icon_muted` ink3 · `border_muted` line · `border_base` line2 · `border_focus` accent.mark · `bg_accent` accent.solid · `submit_hover` accent.solid_hover · `hover`, `pressed`, `scrim` as named. `success` done · `warning` working · `danger` needs.

Not allowed because Rune or the budget cannot carry them: blend modes, CSS filters, blur under scrolling lists, animated gradients, per-row shadows.

## 5 Motion

An action lands whole in its own frame: every handler calls `tx.instant()`. Nothing else moves unless it is in this table, and only when the pointer asked for it. By keyboard everything takes one frame.

| Trigger | Motion |
|---|---|
| Any keyboard action, theme switch, screen change, tab, board, palette, peek, closing anything | none, same frame |
| Hover | fill in at once, out in 100 ms |
| Small button held by pointer | scale 0.98, 120 ms |
| Option, row, tab, segment, sidebar line held by pointer | `pressed` fill, no scale |
| Popover, menu, team drawer by pointer | content from scale 0.97 at the trigger corner and fade, 120 ms |
| Chevron at "Handled" by pointer | turns a quarter, 120 ms. The rows are simply there |
| Next question after an answer by pointer | 6 pt up and fade, 160 ms |
| Issue inspector by pointer | content 16 pt from the right and fade, 180 ms |
| Toast | text 8 pt up and fade, 200 ms, stays 7 s, a new toast replaces the old |
| An agent connects while you watch | its row comes last and fades in once, 200 ms. No other row moves |
| Card in the hand | solid, and the place it left at 40 %. It lands without a glide |

A layer that opens has its surface at once, and only what it holds comes in. A surface that fades lets the page show through, and two texts stand in each other.

One curve: ease-out `cubic-bezier(.23, 1, .32, 1)`, no springs. `views/motion.rs` is the only file that names a curve or a duration, and a test says so. Reduced motion: fades only. No loops anywhere, including "working" states.

### 5.1 Sound

Five sounds, on by default, one switch "Sounds" under the accents (`S` while the popover is open), remembered on the device.

| Moment | Sound |
|---|---|
| Your answer is sent, by pointer or key | short dry tap, 0.1 s |
| Somebody else asks you something | one soft note, 0.9 s, at most once in 10 s |
| A card you dropped stands in another column, after what that column asks first | wooden tick, 0.1 s |
| An agent connects | two rising notes, 0.7 s |
| The server refuses a change | two low knocks, 0.6 s |

Never on hover, navigation, opening, closing or typing, and never while a workspace loads. Files in `crates/zack-app/assets/sounds`, 48 kHz mono, peak between -22 and -15 dBFS. The system's volume and mute apply. No audio device stays open while nothing sounds.

## 6 Layout

| Part | Size |
|---|---|
| Window | default 1440 × 900, minimum 760 × 560 on desktop |
| Sidebar | 220 wide, 8 pt side padding. Collapsed 52, icons, Inbox count at the icon, the wordmark's first letter on top |
| Sidebar header | 52 high. Wordmark 16 high (72.6 wide), left edge 16. New issue and collapse, 28 × 28, right |
| macOS | Traffic lights sit in a 28 pt strip above the sidebar header; the strip is a drag region |
| Search pill | 32 high, 10 below it |
| Nav row | 30 high, project row 28, 1 apart, 12 between groups |
| Dock | Agents & Vault, Theme, then presence strip 42 high, 6 above it |
| Board | 5 columns `minmax(216, 1fr)`, 8 apart, 12 padding, then the Done rail, 44 wide. Fits 1440 without scrolling |
| Main panel | 8 from top, right and bottom, 0 from the sidebar, radius 10 |
| Panel header | 44 high, padding 16 left, 10 right. One row for title, tabs and tools |
| Filter bar | 40 high or more when the chips wrap, only while a filter is active that the open view does not hold |
| Issue row | 36 high, 8 outside margin, 8 inside |
| Group header | 32 high, sticky, ring aligned with the row rings at 40 |
| Table row | 44 high, table head 26 |
| Inbox | list 340, rest is the card pane. Card max 592, 32 from the top |
| Page width | wiki 680, project page 824, tables 1080 |
| Page tree | 220 |
| Inspector | 480, over the list, full panel height |
| Palette | 600 wide, 14% from the top, input 48, results 36, with a sentence below 54, list max 430 |
| Peek and new issue | 560 wide, 14% from the top, max 72% high |
| Menu | 200 to 300 wide, rows 32 |
| Theme popover | 320 wide, above the dock |
| Team drawer | 320 wide, above the presence strip, rows 40, max 70% high |

**Narrow.** Below 1100: labels and PR chips leave the rows, Inbox list 300. Tabs that do not fit move into "More" (section 7).

**Phone, below 760.**
- *Bottom bar* 56 high with five labeled tabs: Inbox, Issues, Projects, Wiki, Agents. Icon 20, caption 11 / 14 500. The current tab is `ink`, the others `ink3`. No fill behind it.
- *Top bar* 44 high: screen title, search, `+`. Both targets 44 × 44. `+` is New issue, on Projects it is New project. Tabs of a screen collapse into one menu button beside the title. My Issues and List/Board are in the Issues menu, Vault in the Agents menu. Search on an empty field also offers My Issues, Views and Theme.
- *Inbox* shows the list or the card. Rows end in a `›` chevron (`ink3`) and no row looks selected. The card has "‹ Inbox" in the top bar. Key caps are hidden.
- Rows keep ring, ID, title, priority and badge. Board columns are 280. The inspector takes the full width. Tables scroll sideways. On the roadmap the project names stay fixed at the left and today is in view.
- Targets are at least 44 high in both bars and 36 elsewhere.

## 7 Components

**Status ring** 14 × 14. Shape carries the state without color.

| State | Shape | Color |
|---|---|---|
| Needs you | ring, solid dot in the middle | needs |
| Working | ring, right half filled | working |
| Blocked | ring, horizontal bar | blocked |
| Todo | ring | idle |
| Backlog | ring dashed 1.8 / 1.8 | idle |
| Done | filled disc, check | done |

**From stored status to shown state.** `docs/API_CONTRACT.md` stores seven statuses. The UI shows one state, first match wins:

| Stored | Shown |
|---|---|
| `done` | Done |
| `canceled` | Folded into the Done group: disc in `idle` with a cross |
| open question, key request or handoff to a person | Needs you |
| a visible open `blocks` edge points at it | Blocked |
| `in_review` | Needs you for the reviewer, Working for everyone else |
| `in_progress` | Working |
| `todo` | Todo |
| `triage`, `backlog` | Backlog |

The status menu offers Working, Todo, Backlog, Done. Needs you and Blocked follow from questions and relations; dropping a card on them asks for the question or the blocking issue. `approved.html` sets them directly, the app must not.
Also: `unknown` health is a hollow `idle` dot with "No update". A label's stored `color` is ignored. A pending `draft` proposal is a dashed row. In the Handoff Stand, `open` is "Needs", `where` is a line "Where" after Next when set, `goal` shows only in the full issue above Done.

**Priority** 16 × 16. Three bars, 1 to 3 filled in `ink2`, rest `line2`. Urgent: `needs.solid` square, radius 3.5, white exclamation mark. None: dashed line in `idle`.

**Badge** 18 (28 in a handoff). Person: circle, one letter. Agent: square, radius 5, two lowercase letters. Fill `plate`, edge `line2`, text `ink2` 600. State dot only in the presence strip: 7 pt bottom right with a 1.5 pt cutout ring in the sidebar color. Badges there are 4 apart and never overlap.

**Buttons** 28 high, 36 for the one action of a page, 22 for the micro button inside a row or card (12 pt text, radius 6, `control` with `line2`; only "Approve" on drafts). Filled: `accent.solid`, white. Secondary: `control` with `line2`. Quiet: no edge, `ink2`. Text action in tables: 12 / 500, no edge, `hover` fill, and its word ends on the column edge. One filled button per screen.

**Option** min 40 high, radius 8, 6 apart, full width. Key cap, label, consequence on the right in `meta`, at least 16 apart. When the option is narrower than 460, the consequence goes to a second line under the label, on all options of the card. First option is the recommended one and filled. Checked multi-choice: `accent.tint` with `accent.mark` edge, and one filled "Confirm Germany, Austria" button below.

**Segment** 28 high, inner 22, one `line2` edge around all parts, no track. Used for List/Board, access time, health, Sales/Product. The active part is `selected` with radius 3 and no edge, never accent. Idle words are `ink3`.

**Tab** 26 high, active `selected`. A 1 × 16 divider in `line2` separates the screen title from the tabs. Tabs that do not fit go into a "More" menu at the end; when the active one is in there, the button carries its name. **Label** 18 high, 5 inside, `plate`, no edge, gray, no colored dots. **Filter chip** 22 high with a close mark. **Issue chip** 22 high: ring, ID, title, and always shows the live status.

**Key cap** 18 high, radius 4, 1 pt `line`; on a filled button `on_line`. **Tooltip** the overlay surface, 12 pt, keys as caps. Only where a word is missing: icon buttons and the folded sidebar, there to the right. **Search hits** in the palette stand in `ink` 600, the rest of the line in `ink2`.

**Baselines** 12 pt text in a centered row beside 13 pt text sits 0.5 pt lower (`low`, `low20` in `widgets.rs`), so both stand on one line.

**Field** min 36 high. Focus: `accent.mark` edge and a 3 pt `accent.tint` halo. **Focus ring** elsewhere: 2 pt `accent.mark`, 1 pt outside, keyboard only.

**Health** 6 pt dot and words. On track = done, At risk = blocked (sand, because amber means at work), Off track = needs. Overview and Roadmap show dot and word, the word in `ink`. The sidebar shows the word alone, 12 pt, right-aligned, in `blocked.ink` or `needs.ink`, and only for At risk and Off track. A dot never stands alone.

**Progress ring** 16, 2 pt stroke, `ink2` on `line2`, always beside "2 of 10". At zero only the track.

**Capsule** 44 high, bottom center, 16 from the edge: count, Status, Assign, Priority, Project, close.

**Toast** 44 high, bottom right, 20 from the edges; 84 from the bottom while the inspector or the capsule is open. Says what happened and who goes on, with Undo. Exception: anything that changes who has a key has no Undo. After a grant the toast offers "Open Vault".

**Draft badge** 18 high, radius 4, 1 pt `line2`, `ink2`, 11 / 500, the word "Draft". It stands where the number will be.

**Confirm in place** For Revoke only. First click turns the text into "Revoke now" (`needs.ink`) and "Keep". Keep lies where Revoke was, so a double click never revokes. `Esc` or a click elsewhere cancels.

## 8 Screens

**Sidebar.** Order is fixed: search, Inbox, My Issues, All Issues, Projects with its projects, Views, Wiki & Memory, dock. Inbox count: open questions to you, hidden at 0. Presence strip: up to three badges and "3 waiting · 2 active" (German "3 warten · 2 aktiv"); it counts agents, so it can differ from the Inbox when a person asks. Waiting agents come first. Offline adds one line above the dock.

**Inbox.** Needs you, newest first; Quiet is folded and never counts. Quiet holds finished work, comments and your past decisions with Undo. Past key decisions link to the Vault instead.
- *Decision:* who asks, issue chip, question, one or two sentences of context with a number, options, reply field, Snooze and Done, what it unblocks.
- *Key approval:* one row per key (checkbox, name, right), access time, "Approve 3 keys", Decline. Access time is `15 m | 30 m | 1 h | 8 h | 24 h` everywhere: `1 h` is preselected for a key request, `8 h` for a handoff. The number follows the checkboxes. Values are never shown.
- *Handoff:* from → to with machines, then Key, Access, Done, Next in one box, then Release with key, Release without key, Keep it.
- *After an answer:* the next card is there at once, the toast names who continues, the issue, agent, presence strip, vault and wiki facts change in the same frame. A decision with lasting meaning becomes a fact and supersedes the old one.
- *Approval is bound to what was on screen.* If keys, agent, machine or time change before the click arrives, the server rejects it and the card returns with the change marked.
- *Done without an answer* sets the issue to Blocked and tells the agent. It never disappears silently.

**Issues.** Row order: checkbox (on hover, cursor or selection), ring, ID, title, draft mark, labels, PR, project, priority, badge, updated. Groups in the order of the ring table with Backlog before Done; Done is folded. Hover moves the cursor, so `Space` always peeks what you look at. The Filter button also holds Group by (status, person, project, priority, milestone, none) and Sort by (priority, due date, newest, recently changed); right-click on a group header offers both, too. Each list keeps its own on this device. Issues without a value are the last group before Done, and Done stays one group whatever the list is grouped by. 
*Agent drafts* have a dashed edge, the Draft badge instead of a number, "by hermes-fra" and the Approve micro button, in the list and on the board. Approval assigns the next number and the toast names it. A number is never reused, also not after Undo. Until then status, priority, assignee and project are fixed ("Approve the draft first"), the card cannot be dragged, and Copy link gives a proposal link.
*Moving:* a row or card goes up and down inside its priority, onto another group, or onto a project in the sidebar. A 2 pt line in `accent.mark` shows where it lands: at the pointer inside the priority, at its sorted place in another group. Where a drop is impossible there is no line and no fill, and letting go changes nothing. The place it left is hollow at 40 %, a selection moves as one with one undo. The order is set by hand only while the list is sorted by priority.
*Views:* a changed filter inside a view offers Update view beside the chips. Days (due this week, overdue) are not saved, and the button says so: Save view without “Overdue”.
*Board:* five open states side by side, own scroll, drag or `S`. Done is a 44 rail with ring and count, a click unfolds it, a card can be dropped on it. When the columns do not fit, a 48 pt fade on the cut side and a slim scrollbar show that there is more.

Inspector: ID and PR, title, properties, **Handoff Stand** (Done, Next, Needs, From), description, sub-issues, relations, activity, comment. Undo stands beside every agent write that changed a value.

**Projects.** Overview table, Roadmap, Cycles as tabs. Roadmap: lanes 48, bars 24 in `plate`, done part `selected`, milestones as 10 pt diamonds (filled when reached), today as a 1.5 pt ink line. Left column: bead, name, health dot and word. Beside each bar the next milestone and its date, "Next Webhooks verified Dec 30", on the left when the bar runs to the edge. If that date has passed: "Previews, due Dec 19", "8 days late" in `needs.ink`, and a dashed `needs.glyph` box from the end of the bar to today. A one-line legend below. "New project" is a secondary button in the header: name, goal, lead, target date. Project page: goal, health, progress, lead, date, milestones, issues. `Sales | Product` only on projects marked as a product. Cycles tab only if the workspace uses cycles; its bar is gray, not colored by state. The API keeps cycles per project; the tab joins cycles with the same dates into one list.

**Wiki & Memory.** Header: "Wiki / Payments", who edited last, History and "3 backlinks"; both jump down the page. The page itself is the compiled truth and is edited in place. Below a line: Timeline and facts, newest first, date, fact, source. Superseded facts stay, struck through, with the date. Then "Linked from". `[[` opens the page menu at the caret. Diagram and source toggle in the block's corner.

**Agents & Vault.** Agents: one box with Copy connect prompt, then the table. After copying, the button turns secondary and the text says what happens next; the agent appears on its own. Code works once, for 10 minutes. State words: Working, Waiting, Handing off, Idle. Vault: active access with time left, Extend to machine, Revoke; below it the collections. Granting, extending, revoking a key, removing an agent and adding a key have no Undo, because the server cannot take them back (`docs/ARCHITECTURE.md`). Revoke and removing an agent ask once in place.
*Add key* opens a sheet: name, value, collection. The value goes from this device straight to the vault, signed with the device's Ed25519 installation proof, and is cleared when the sheet closes. It is never shown again. The same sheet shows `zack keys set payments/STRIPE_KEY` with Copy. If the app is not bound to a device, the sheet has only the command.

**`⌘K`.** Empty: the actions of what is open or selected under its name, then used last (5), places, commands. Typed: everything on this device, commands, contacts, projects, issues, pages, views, facts, agents, a group that has the word only inside another word later, then "New issue". The exact number wins, then the beginning of a word, then what was used recently. What only the server finds joins below as "In the text", with the sentence and the match in it. Rows on screen never move until the next letter, so `Enter` runs the row that was read. Offline one gray line says "Only what is on this device". Submenus open in the same window, `Backspace` on the empty field goes back.

**Right-click** shows the same rows with the same keys in the same order. On one of several selected issues it is about all of them, "4 issues" stands above. Beside the selection it is about that row alone.

**`?`** lists the keys of those rows, this screen first. There is no second list to keep up to date.

**`Shift+V`.** Four theme tiles drawn from the real tokens, five swatches. Applies at once, stays per device. First start follows the system: light or Obsidian Dark, Steel.

## 9 Keyboard

| Where | Key | Action |
|---|---|---|
| Everywhere | `⌘K` / `Ctrl+K` | Search or run |
| | `C` | New issue |
| | `Z` | Undo. Directly after a key change it says "Key changes have no undo". Undoing older work never brings a grant back |
| | `Shift+V` | Theme. Then `1` to `4`, `←` `→` for the accent, `S` for the sounds |
| | `[` | Collapse sidebar |
| | `?` | Shortcuts |
| | `Esc` | Close the top layer, then clear selection, then go up |
| | `G` then `I` `M` `A` `P` `V` `W` `K` | Inbox, My Issues, All Issues, Projects, Views, Wiki, Agents & Vault |
| Inbox | `J` `K` or `↓` `↑` | Next, previous |
| | `1` `2` `3` (`4`) | Take that answer; toggles in multi-choice |
| | `Enter` | Take the recommended answer; confirms multi-choice |
| | `R` | Reply, `Enter` sends |
| | `H` | Snooze, then `1` hour, `2` tomorrow, `3` Monday |
| | `E` | Done |
| | `Space` | Peek the issue |
| Issues | `J` `K` or `↓` `↑` | Move. Moves the open inspector or peek too |
| | `Space` | Peek |
| | `Enter` | Open |
| | `X`, `Shift+↓` `↑`, `Shift+click` | Select |
| | `S` `P` `A` | Status, priority, assign, for the selection or the row |
| | `⌥↑` `⌥↓` | Move up or down inside the priority |
| | `F` | Filter |
| | `V` | List or board. `←` `→` changes the column |
| Menus | `1` to `9`, `↓` `↑`, `Enter` | Choose |

Single keys do nothing while a text field has focus.

## 10 States and copy

Rows marked "spec only" are not drawn in `approved.html`. The offline line is: `⌘K`, type "offline".

| State | What shows |
|---|---|
| Inbox empty | "Nobody is waiting for you" and how many agents work |
| No match | "No issue matches" and Clear filters |
| First sync (spec only) | Frame and sidebar at once, rows as they arrive. No skeletons, no spinner in the content |
| Offline | "Offline, 2 changes queued" above the dock. Everything keeps working except approvals of keys, which say "Needs a connection" |
| App not bound to a device | Add key shows only the command. `⌘K`, type "unbound" |
| Rejected write (spec only) | Value returns, toast says why and offers Retry |
| Agent gone (spec only) | Wake column says "Offline since 14:20". Its open questions stay |
| Access ending (spec only) | Under 10 minutes the time turns `needs.ink` |
| Long text | Rows cut with ellipsis, full text in peek |

Copy: short plain sentences, the verb on the button names the action, no exclamation marks, no "please". Source language English, German with "du". German runs about 30% longer: options go to two lines, tabs go into More, before anything is cut.

## 11 Checks

Measured on `approved.html` in Chromium on Dec 27, 2026, after the cold-read fixes:
- **Contrast from pixels at 1440:** 5,332 text boxes, 19 states in 4 themes with Steel, plus 5,040 boxes in 3 states with the other four accents: none below 4.5:1. Lowest with Steel 4.52 (Inbox count, white on `needs.solid`), lowest overall 4.50 (white on `indigo.solid`). At 390: 948 boxes, 6 states, 4 themes, lowest 4.52. A deliberately wrong gray was caught, so the check can fail.
- **Glass, calculated:** text 4.6 or better and glyphs 3.05 or better on 20 modelled surfaces.
- **Overflow at 1440, 1024 and 390:** 56 views, 4,144 text boxes. No sideways page scroll, no text cut without an ellipsis. Board at 1440: 1210 of 1210 wide. At 1024 (1188 of 794) and 390 (1508 of 390) it scrolls inside its frame, with fades.
- **German length:** every string stretched by 30%, 39 states at the three widths: no page overflow, no text outside its button.
- **Interaction:** 95 of 95 checks pass.

Not checked yet: rendering in Rune, glass on real GPUs, screen readers, real German wording, and a second cold read by an independent judge. The first one said `NEEDS_POLISH`; until the next one passes, `ui-rebalance-gate` is open.
