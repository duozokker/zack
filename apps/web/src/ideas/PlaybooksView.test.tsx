import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { LanguageProvider } from "../i18n";
import type { PlaybookItem } from "./model";
import { PlaybooksView } from "./PlaybooksView";

const { actions, select, run } = vi.hoisted(() => ({
  actions: vi.fn(),
  select: vi.fn(),
  run: vi.fn(),
}));

vi.mock("react", async (importOriginal) => {
  const react = await importOriginal<typeof import("react")>();
  return {
    ...react,
    useState(initial: unknown) {
      const [value, setValue] = react.useState(initial);
      return [
        value,
        (next: unknown) => {
          select(next);
          setValue(next);
        },
      ];
    },
  };
});

vi.mock("../ui/Menu", () => ({
  Menu({ items }: { items: { label: string; onSelect(): void }[] }) {
    actions(items);
    return null;
  },
}));
vi.mock("../shell/data", () => ({ useWorkspaceLanguage: () => "de" }));
vi.mock("./queries", () => ({ useIdeaMutations: () => ({ run }) }));

it("shows an English card and passes the original built-in record to edit and copy", () => {
  const original: PlaybookItem = {
    id: "aster-template",
    slug: "markt-wettbewerbscheck",
    name: "Markt- und Wettbewerbscheck",
    createdAt: "2026-12-01T10:00:00Z",
    updatedAt: "2026-12-01T10:00:00Z",
    whenToUse:
      "Ganz am Anfang einer Idee, bevor Zeit in Gespräche, Seiten oder Prototypen fließt.",
    hypothesisTemplate: "Welche Alternativen gibt es?",
    metric: "Anzahl zahlender Kunden",
    defaultThreshold: "Mindestens fünf",
    typicalDurationDays: 1,
    durationLabel: "2–4 Stunden",
    steps: [
      {
        title: "5–10 Wettbewerber und Workarounds mit Preisen erfassen",
        body: null,
        weight: "easy",
        defaultAssignee: "agent",
        dayOffset: 0,
      },
    ],
    notice: null,
    builtIn: true,
    creatorId: null,
    archivedAt: null,
  };
  const html = renderToStaticMarkup(
    <LanguageProvider language="en">
      <PlaybooksView playbooks={[original]} />
    </LanguageProvider>,
  );

  expect(html).toContain("Market and competitor check");
  const items = actions.mock.lastCall?.[0] as {
    label: string;
    onSelect(): void;
  }[];
  items.find(({ label }) => label === "Edit")?.onSelect();
  expect(select).toHaveBeenLastCalledWith(original);
  items.find(({ label }) => label === "Copy")?.onSelect();
  expect(run).toHaveBeenCalledWith(
    "playbook.copy",
    expect.objectContaining({
      slug: original.slug,
      name: "Markt- und Wettbewerbscheck (Kopie)",
    }),
    expect.any(String),
  );
});
