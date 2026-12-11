# Zack UI

The design system of the web app: tokens and materials in `src/styles.css`, components here.
The idea and the rules are in `docs/DESIGN.md`. Every piece and state is on `/styleguide` (not
linked in the rail).

## Idea

Glass is structure, chrome is what you press and what you finished, Schimmer is an agent, and
colour is light that means something. If a new screen needs a colour that means nothing, it
does not need the colour.

## Tokens

Tailwind v4 theme variables. The palette is closed (`--color-*: initial`), so only these exist:

| Purpose        | Utilities                                                                                      |
| -------------- | ---------------------------------------------------------------------------------------------- |
| Text           | `text-text`, `text-text-2`, `text-text-3`, `text-on-chrome`                                    |
| Light          | `strom` (progress, focus), `glut` (urgent), `bernstein` (blocked), `minze` (approve), `silber` |
| Tints on glass | `bg-fill-1`, `bg-fill-2`, `bg-fill-3`, `border-line`, `border-line-strong`, `bg-well`          |
| Type           | `text-page`, `text-panel`, `text-title`, `text-lede`, `text-body`, `text-meta`, `text-eyebrow` |
| Weight         | `font-normal` 450, `font-medium` 550, `font-semibold` 650                                      |
| Radii          | `rounded-key`, `-control`, `-card`, `-panel`, `-window`, `-stack`, `rounded-full`              |
| Easing         | `ease-[var(--ease-out)]`, `ease-[var(--ease-pop)]`                                             |

Variants: `hover-fine:` (hover on real pointers only; use it instead of `hover:`),
`pointer-coarse:` (touch sizes), `rail-collapsed:`, `short:` (window under 780 px high),
`standalone:` (installed app).

## Materials

| Utility                                           | Use it for                                                                |
| ------------------------------------------------- | ------------------------------------------------------------------------- |
| `glass-sheet` + `rim`                             | Something modal: dialog, panel, menu                                      |
| `glass-float`                                     | Something that floats over the page: dock, pill, toast                    |
| `glass-tile`                                      | A card inside a page                                                      |
| `glass-lit`                                       | The selected row                                                          |
| `well`                                            | A field, a code block, anything sunken                                    |
| `chrome-face`, `chrome-orb`                       | The one primary action (use `Button variant="primary"` and `Orb`)         |
| `schimmer-ring`                                   | An agent                                                                  |
| `segmented` + `segment`                           | A small toggle inside content (Fokus); page-level views use `PageTabs`    |
| `select-capsule`, `select-field`                  | A native select in a toolbar, in a form                                   |
| `text-lit`                                        | The page title                                                            |
| `edge-glut`, `edge-bernstein`                     | Urgent and blocked edge light on a row or card                            |
| `press`, `tabular`, `no-scrollbar`, `fade-bottom` | Press scale, tabular figures, hidden scrollbar, fade under the phone dock |

Panes (`glass-clear`, `glass-smoke`) belong to the shell. Do not add `backdrop-filter` to
anything that scrolls.

## Components

- **Button, ButtonLink, Orb**: `primary` is chrome and there is one per view; `secondary`,
  `ghost`, `danger`. `ButtonLink` is the same on an `<a>` (downloads). `Orb` is the round
  chrome button (send, play, new task); `<Orb glass>` is the same shape without chrome, for a
  round control next to a primary action (the microphone in the composer).
- **StateRing** and `ringState(task)`: the state of a task. `TaskCheck` in `tasks/` wraps it
  as the checkbox.
- **Bead**: a project's light; take the hue from `useProjects().hue(slug)`.
- **Chip, FieldChip**: a status label; a button that opens a picker.
- **Avatar, ActorName**: people are circles, agents are rounded squares with a Schimmer ring.
- **Input, Textarea, FieldMessage, `field`**: wells with a Strom focus edge. Add
  `data-own-size` to an input that sets its own font size, otherwise phones get 16 px.
- **Dialog** (`placement` center, top or dock), **Sheet** (the task panel: right edge on
  desktop, bottom sheet on phones), **BottomSheet**. All mute page shortcuts while open.
- **Menu, Popover, Tooltip**, and `listItem` / `listHeading` for rows inside a cmdk list.
- **Toast**: `toast(...)`, `undoToast(message, undo)`; `Z` does the same.
- **Wordmark**: the block letters as vector; `mark` for the Z alone.
- **EmptyState** (line, `hint`, `action`), **PageTabs** (the page-level view switch), **ViewSwitcher** (the same with the rare views behind one **Mehr** (More) segment), **Fold** (a quiet "show more" line), **Kbd** (reads keys from the registry, hidden on touch).
- `MetalFill` and `metal-budget` are from the previous design; they still draw the Sales and
  Produkt dots. Use `Bead` in new code.

## Rules

1. A row is a headline and a ring. Put secondary facts in `text-text-2` next to a bead, not in
   badges.
2. One chrome action per view. Everything else is glass.
3. Schimmer only for agents; drafts stay dashed; urgency is an edge light.
4. Text and its background must reach 4.5:1 where it actually sits. `text-text-3` is the
   faintest text there is; do not lower its opacity further.
5. Keep the global focus ring: when a control sets `outline-none`, add
   `focus-visible:outline-solid`.
6. Nothing may depend on hover, and nothing animates on high-frequency keyboard actions.

## Building a new screen

```tsx
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { PageTabs } from "../../ui/PageTabs";

const { tab = "offen" } = Route.useSearch(); // the tab lives in the URL

<PageColumn wide>
  <PageHeader
    title="Ideen"
    meta="12 Ideen · 3 neu"
    actions={<Button icon={<IconPlus />}>Neue Idee</Button>}
    tabs={
      <PageTabs
        label="Ansicht"
        tabs={[
          { id: "open", label: "Open", count: 9 },
          { id: "reviewed", label: "Reviewed" },
          { id: "archive", label: "Archive" },
        ]}
        value={tab}
        onChange={(next) => navigate({ search: { tab: next }, replace: true })}
      />
    }
  />
  <TaskList
    sections={[{ id: "all", tasks }]}
    empty="No ideas yet."
    emptyHint="Capture ideas here before turning them into tasks."
  />
</PageColumn>;
```

### One pattern per job

Every destination looks the same in these places, so the next screen should too:

| Job               | Where and how                                                                                                                                                                                                                         |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Page frame        | `PageColumn` + `PageHeader`. Never your own `mx-auto max-w-*` wrapper: every title starts at the left edge of the centred 824 px column. `wide` grows to the right only (1264 px).                                                    |
| Title row         | Title left, `actions` right (one primary action at most, usually `secondary`). A header always has a `meta` line, even if it only says what the page is for, so the first row starts at the same height everywhere.                   |
| View switch, tabs | `PageTabs` in the header's `tabs` slot, below the meta line. Never in the title row, never on its own row elsewhere. Keep the value in a search param; the row scrolls sideways on a phone and takes arrow keys, Home and End.        |
| Toolbar (filters) | Directly under the header, `pb-5` before the first row (`views/FilterBar.tsx`).                                                                                                                                                       |
| Groups in a list  | An eyebrow heading (`text-eyebrow font-semibold text-text-2`) with a quiet count in `text-text-3`, and a one-line explanation under it when the group is Zack's own idea (`shell/terms.ts`).                                          |
| Inline create     | A quiet "+ Thing in Group" row that turns into a well with `Enter` hint (`projects/CreateProject.tsx`). Errors under it with `FieldMessage`; when the name already exists, offer the way forward (open, restore) instead of an error. |
| Empty state       | `EmptyState`: one line what belongs here, `hint` how it gets here, `action` only when the shell's "Neue Aufgabe" is not the obvious first action.                                                                                     |
| Loading           | Keep the header; reserve the list's space (`min-h-48`). Load what the header shows in the route loader, so it does not grow after first paint.                                                                                        |
| Errors            | `errorText(error)` from `lib/api` always: German, with a next step. Inline under the field with `FieldMessage` (clears when you type), otherwise `toast.error`. Never show `error.message`.                                           |
| Secondary actions | A ghost `…` button with `Menu` at the row's end (visible on touch, on hover with a mouse). Destructive entries use `tone: "danger"`; archiving is not destructive.                                                                    |
| Undo              | Every reversible write offers `undoToast`/`useUndo()`; the toast says where the thing went.                                                                                                                                           |
| Words             | Zack's own terms explain themselves where they appear: a tooltip or a quiet line from `shell/terms.ts`. Add new terms there.                                                                                                          |
| Navigation        | A destination is one line in `shell/nav.ts` (in the right group) plus its key in `keyboard/shortcuts.ts`. The rail, the phone's **Mehr** (More) sheet and the palette read it.                                                        |

- Lists of tasks: `TaskList` (keyboard selection, virtualized, done animation) or `TaskRow`.
- A block of related things: a `glass-tile rounded-[18px]` card. A filter: the chips in
  `views/FilterBar.tsx`.
- Creating a task is the shell's job, and "Neue Aufgabe" has one rule a new person can predict:
  on a wide screen it is always the chrome orb with its label at the foot of the rail, outside
  the scrolling list; on a phone it is the orb beside the dock. Nothing floats over a list,
  board or table. It opens the composer at the bottom of the work surface, seeded from the
  route in `useNewTask()` (a project page seeds the project, the Pinnwand the Pinnwand, the
  Backlog **Für später** (For later)). Do not add a second "new task" button (the Pinnwand's empty state is
  the one exception).
- The rail never pushes a destination out of view. Only the project tree under "Projekte"
  shrinks: it scrolls in its own region (with a fade when more is below), and each area folds
  (remembered per person on this browser, applied before first paint by `shell/rail-tiers`).
  On short windows (`short:`, under 780 px) rows and gaps tighten and group labels become thin
  dividers. Checked with 13
  destinations and 13 projects at 1440 x 900 and 1440 x 700: all destinations visible.
- Toasts sit at the bottom centre of the work surface (right of the rail). While something is
  docked at the bottom (`takeBottom()` from `ui/Toast`, the composer uses it) they move to the
  top, so they never cover its controls. While the detail panel (`Sheet`) is open they centre
  in the space left of it; on a phone, where it fills the screen, they sit just above its
  comment field (`takePanel()`, the `Sheet` calls it).
- Leave room at the end of a scroll area (`PageColumn` has `pb-32`) so the last item clears
  the phone dock.
- Agent runs: `TaskRunStatus`, `TaskRunHistory` and `TeamRuns` in `tasks/AgentRuns.tsx`.
- Detail goes in a `Sheet`, a short choice in a `Dialog` or `BottomSheet`; never a side column
  on phones (`usePhone()`).
- Check it at 1440 x 900 and 390 x 844 before you call it done.

## Keyboard

`src/keyboard/shortcuts.ts` is the single list of shortcuts. Handlers, the `?` overlay, the
palette and menu hints all read from it.

```tsx
useShortcut("task.done", () => actions.complete(task), { scope: "panel" });
useScope("modal", open); // while open, only modal-scoped shortcuts fire
```

## Task blocks

```tsx
const { tasks } = useTasks({ mine: true, statuses: ["todo", "doing"] });
const actions = useTaskActions(); // optimistic, with undo and rollback
```

- `TaskList` `rowActions` renders extra controls per row; the backlog uses it for its menu.
- `useTaskActions().run({ ..., chain })` runs further ops as one action; `Z` undoes them together.
- `useOpenTask()(num)` opens the panel on any page (`?t=12`).
- `useShell().openComposer({ project })` opens the composer prefilled.
- `PickerCommand` and `usePickerOptions` provide the assignee, project, side, weight, priority
  and due pickers.
