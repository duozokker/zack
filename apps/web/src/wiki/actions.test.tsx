import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { LanguageProvider } from "../i18n";
import { useWikiActions } from "./actions";

const { op } = vi.hoisted(() => ({
  op: vi.fn(async () => ({ slug: "neue-seite" })),
}));
vi.mock("../shell/data", () => ({ useWorkspaceLanguage: () => "de" }));
vi.mock("../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/api")>()),
  op,
}));
vi.mock("@tanstack/react-query", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tanstack/react-query")>()),
  useQueryClient: () => ({
    getQueryData: () => [],
    invalidateQueries: async () => {},
  }),
}));
vi.mock("@tanstack/react-router", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tanstack/react-router")>()),
  useNavigate: () => vi.fn(),
}));

const ready = vi.fn<(actions: ReturnType<typeof useWikiActions>) => void>();
function CaptureActions() {
  ready(useWikiActions());
  return null;
}

it("writes the original untitled payload in English and retains explicitly typed titles", async () => {
  renderToStaticMarkup(
    <LanguageProvider language="en">
      <CaptureActions />
    </LanguageProvider>,
  );
  const [actions] = ready.mock.calls[0];
  await actions.create({ open: false });
  await actions.create({ title: "Aster field notes", open: false });
  expect(op).toHaveBeenNthCalledWith(
    1,
    "doc.create",
    expect.objectContaining({ title: "Neue Seite", slug: "neue-seite" }),
  );
  expect(op).toHaveBeenNthCalledWith(
    2,
    "doc.create",
    expect.objectContaining({
      title: "Aster field notes",
      slug: "aster-field-notes",
    }),
  );
});
