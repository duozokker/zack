import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ViewSwitcher } from "../ui/ViewSwitcher";
import { areaViews } from "./views";

describe("area views", () => {
  it("keeps at most three tabs per area", () => {
    for (const [area, views] of Object.entries(areaViews))
      expect(views.tabs.length, area).toBeLessThanOrEqual(3);
  });

  it("lists every view once", () => {
    for (const [area, views] of Object.entries(areaViews)) {
      const all: string[] = [...views.tabs, ...views.more];
      expect(new Set(all).size, area).toBe(all.length);
    }
  });

  it("renders exactly the listed tabs plus the one menu segment", () => {
    for (const [area, views] of Object.entries(areaViews)) {
      const html = renderToStaticMarkup(
        <ViewSwitcher
          views={views as { tabs: readonly string[]; more: readonly string[] }}
          describe={(id) => ({ label: id })}
          value={views.tabs[0] ?? views.more[0]}
          onChange={() => {}}
          label="Ansicht"
        />,
      );
      const tabs = html.match(/role="tab"/g)?.length ?? 0;
      expect(tabs, area).toBe(views.tabs.length + 1);
    }
  });
});
