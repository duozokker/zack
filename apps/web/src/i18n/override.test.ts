import { afterEach, expect, it, vi } from "vitest";
import { clearLanguageOverride, rememberLanguage } from "./index";

afterEach(() => vi.unstubAllGlobals());

it.each(["save", "sign-in switch"])(
  "clears a forced language on %s",
  (choice) => {
    const cookies: string[] = [];
    const replaceState = vi.fn();
    const state = { key: "original" };
    const doc = {
      set cookie(value: string) {
        cookies.push(value);
      },
      documentElement: { lang: "de" },
    };
    vi.stubGlobal("document", doc);
    vi.stubGlobal("window", {
      location: {
        href: "https://zack.example.test/login?lang=de&next=%2Finbox#top",
      },
      history: { replaceState, state },
    });

    if (choice === "save") clearLanguageOverride();
    else rememberLanguage("en");

    expect(cookies[0]).toMatch(/^zack_lang_force=; path=\/; max-age=0/);
    expect(replaceState).toHaveBeenCalledWith(
      state,
      "",
      new URL("https://zack.example.test/login?next=%2Finbox#top"),
    );
    if (choice === "sign-in switch") {
      expect(cookies[1]).toMatch(/^zack_lang=en;/);
      expect(doc.documentElement.lang).toBe("en");
    } else {
      expect(cookies).toHaveLength(1);
    }
  },
);
