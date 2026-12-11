import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { extractRust } from "../scripts/extract-rust.ts";
import { extractWeb } from "../scripts/extract-web.ts";
import { check, rustFnSpan } from "../scripts/tools.ts";
import { compile, emitRust, emitTypeScript, rustName } from "../src/compile.ts";
import {
  formatDayMonth,
  formatDuration,
  formatMoney,
  formatNumber,
  matchLanguage,
  resolveLanguage,
  t,
  translator,
} from "../src/index.ts";
import { MessageError, parse } from "../src/message.ts";
import { helpers } from "../src/runtime.ts";

describe("the catalogue", () => {
  it("is consistent and its generated files are current", () => {
    // Also the ratchet: converted areas have both languages and no literals.
    expect(check()).toEqual([]);
  });

  it("answers in either language and falls back to English", () => {
    expect(t("en", "login.title")).toBe("Sign in to Zack");
    expect(t("de", "login.title")).toBe("Bei Zack anmelden");
    expect(translator("de")("settings.signedInAs", { handle: "toni" })).toBe(
      "Angemeldet als @toni",
    );
    // @ts-expect-error a misspelt key does not compile
    expect(() => t("en", "login.titel")).not.toThrow();
    // @ts-expect-error a variable that the message does not have does not compile
    t("en", "settings.signedInAs", { nickname: "toni" });
  });

  it("keeps built-in playbook copy out of the retired webIdeas template namespace", () => {
    const dir = resolve(import.meta.dirname, "../messages");
    const messages = (file: string) =>
      JSON.parse(readFileSync(resolve(dir, file), "utf8")) as Record<
        string,
        { en: string; de: string }
      >;
    const builtIns = Object.entries(messages("serverPlaybooks.json"))
      .filter(([key]) => /^serverPlaybooks\.[^.]+\./.test(key))
      .map(([, value]) => value);
    const retired = Object.entries(messages("webIdeas.json")).filter(
      ([key]) =>
        key.startsWith("webIdeas.template") && key !== "webIdeas.templates",
    );
    for (const language of ["en", "de"] as const) {
      const copy = new Set(builtIns.map((value) => value[language]));
      expect(
        retired
          .filter(([, value]) => copy.has(value[language]))
          .map(([key]) => key),
      ).toEqual([]);
    }
  });
});

describe("message syntax", () => {
  it("compiles variables, plurals and choices for both languages", () => {
    const messages = compile({
      demo: {
        "demo.count": {
          en: "{count, plural, =0 {No tasks} one {# task} other {# tasks}} for {name}",
          de: "{count, plural, =0 {Keine Aufgaben} one {# Aufgabe} other {# Aufgaben}} für {name}",
        },
        "demo.kind": {
          en: "{kind, select, idea {Idea} other {Task}} {num}",
          de: "{kind, select, idea {Idee} other {Aufgabe}} {num}",
        },
        "demo.braces": {
          en: "Use \\{braces\\} like this",
          de: "Klammern \\{so\\}",
        },
      },
    });
    const source = emitTypeScript(messages);
    expect(source).toContain("count: number; name: string | number");
    expect(source).toContain("kind: string");
    const rust = emitRust(messages);
    expect(rust).toContain("pub fn demo_count_in");
    expect(rust).toContain("count: i64");
    expect(rustName("login.signInButton")).toBe("login_sign_in_button");
  });

  it("rejects what would be wrong at runtime", () => {
    expect(() => parse("{count, plural, one {#}}")).toThrow(MessageError);
    expect(() => parse("Hello {name")).toThrow(MessageError);
    expect(() => parse("Hello }")).toThrow(MessageError);
    expect(() =>
      compile({
        demo: {
          "demo.a": {
            en: "{n, plural, one {#} other {#}}",
            de: "{n, select, a {x} other {y}}",
          },
        },
      }),
    ).toThrow(/differs between languages/);
    expect(() => compile({ demo: { "other.a": { en: "x" } } })).toThrow(
      /must start with "demo\."/,
    );
    expect(() => compile({ demo: { "demo.a": {} } })).toThrow(/no text/);
  });

  it("rejects collisions with Rust's explicit-language function in either key order", () => {
    const entry = { en: "Title", de: "Titel" };
    expect(() =>
      compile({ demo: { "demo.title": entry, "demo.titleIn": entry } }),
    ).toThrow(/Rust name clashes/);
    expect(() =>
      compile({ demo: { "demo.titleIn": entry, "demo.title": entry } }),
    ).toThrow(/Rust name clashes/);
  });

  it("writes the decoded text, not the catalogue's escapes, in both languages", () => {
    const messages = compile({
      demo: { "demo.keys": { en: "Press \\{Enter\\} and \\#", de: "Taste" } },
    });
    expect(emitTypeScript(messages)).toContain(
      '"demo.keys": "Press {Enter} and #"',
    );
    expect(emitRust(messages)).toContain('"Press {Enter} and #"');
  });

  it("gives variables names Rust accepts", () => {
    const messages = compile({
      demo: {
        "demo.hello": {
          en: "Hello {type} {l} {int}",
          de: "Hallo {type} {l} {int}",
        },
      },
    });
    const rust = emitRust(messages);
    expect(rust).not.toMatch(/\btype:/);
    expect(rust).toContain("v_type");
    expect(rust).toContain("v_l");
  });

  it("picks the same plural branch in both languages, for 1 and -1 too", () => {
    expect(() => parse("{n, plural, =01 {one} other {many}}")).toThrow(
      MessageError,
    );
    const h = helpers("en");
    expect(h.plural(1, { one: "a", other: "b" })).toBe("a");
    expect(h.plural(-1, { one: "a", other: "b" })).toBe("a");
    expect(h.plural(2, { one: "a", other: "b" })).toBe("b");
    const rust = emitRust(
      compile({
        demo: {
          "demo.n": {
            en: "{n, plural, one {x} other {y}}",
            de: "{n, plural, one {x} other {y}}",
          },
        },
      }),
    );
    expect(rust).toContain(".abs() == 1");
  });

  it("takes only a select's own branches", () => {
    const h = helpers("en");
    expect(h.select("toString", { yes: "y", other: "o" })).toBe("o");
    expect(h.select("yes", { yes: "y", other: "o" })).toBe("y");
  });

  it.each([
    ["Hello {name}", "Hallo"],
    ["Hello {name}", "Hallo {person}"],
    [
      "{kind, select, yes {Yes} other {No}}",
      "{kind, select, no {Nein} other {Ja}}",
    ],
  ])("rejects mismatched placeholders or selectors", (en, de) => {
    expect(() => compile({ demo: { "demo.a": { en, de } } })).toThrow(
      /differs? between languages/,
    );
  });

  it("requires both languages in every catalogue", () => {
    expect(() => compile({ demo: { "demo.a": { de: "Hallo" } } })).toThrow(
      /no text for en/,
    );
    expect(() =>
      compile({ demo: { "demo.a": { en: "Hello", de: " " } } }),
    ).toThrow(/no text for de/);
  });
});

describe("who gets which language", () => {
  it("goes: forced, own, workspace, browser, English", () => {
    expect(resolveLanguage({ forced: "de", own: "en", workspace: "en" })).toBe(
      "de",
    );
    expect(resolveLanguage({ own: "en", workspace: "de", browser: "de" })).toBe(
      "en",
    );
    expect(resolveLanguage({ own: null, workspace: "de", browser: "en" })).toBe(
      "de",
    );
    expect(
      resolveLanguage({ workspace: "auto", browser: "de-DE,de;q=0.9" }),
    ).toBe("de");
    expect(
      resolveLanguage({ workspace: "auto", browser: "fr-FR,fr;q=0.9" }),
    ).toBe("en");
    expect(resolveLanguage({})).toBe("en");
  });

  it("reads Accept-Language by weight and system locales", () => {
    expect(matchLanguage("fr;q=0.9, de;q=0.8, en;q=0.5")).toBe("de");
    expect(matchLanguage("de_DE.UTF-8")).toBe("de");
    expect(matchLanguage("nl, fr")).toBeUndefined();
    expect(matchLanguage("de;q=0")).toBeUndefined();
  });
});

describe("formats", () => {
  it("writes dates, numbers, money and durations for the language", () => {
    const day = new Date("2026-12-07T12:00:00Z");
    expect(formatDayMonth("en", day)).toBe("7 Dec");
    expect(formatDayMonth("de", day)).toMatch(/^7\. Dez/);
    expect(formatNumber("en", 1234.5)).toBe("1,234.5");
    expect(formatNumber("de", 1234.5)).toBe("1.234,5");
    expect(formatMoney("en", 123450)).toMatch(/1,234\.50/);
    expect(formatMoney("de", 123450)).toMatch(/1\.234,50/);
    expect(formatDuration("en", 90)).toBe("1 h 30 min");
    expect(formatDuration("en", 45)).toBe("45 min");
  });
});

describe("the extractor", () => {
  const source = `
import { useT } from "../i18n";
export function Card({ name, count }: { name: string; count: number }) {
  return (
    <section aria-label="Übersicht" className="flex gap-2 text-meta">
      <h1>Hallo {name}, willkommen!</h1>
      <input placeholder="Suchen …" type="text" />
      {count > 1 ? "Mehrere Aufgaben" : "Eine Aufgabe"}
      <p>{/* i18n-ignore */}Zack</p>
      <hr />
      <button title="Schließen">×</button>
    </section>
  );
}
const items = [{ label: "Heute", icon: "x" }];
const klass = "rounded-full px-3";
toast.error("Das ging schief.");
`;
  it("finds the words people read and not the classes", () => {
    const found = extractWeb("demo.tsx", source).map((f) => f.message);
    expect(found).toEqual([
      "Übersicht",
      "Hallo {name}, willkommen!",
      "Suchen …",
      "Mehrere Aufgaben",
      "Eine Aufgabe",
      "Schließen",
      "Heute",
      "Das ging schief.",
    ]);
  });

  it("finds an expression directly inside a JSX fragment", () => {
    const source = 'export function Card() { return <>{"Hello there"}</> }';
    expect(
      extractWeb("demo.tsx", source).map((finding) => finding.message),
    ).toEqual(["Hello there"]);
  });

  it("finds fragments composed in toast and undo messages", () => {
    const source = [
      `toast(ok ? t("saved") : \`\${name} gespeichert.\`);`,
      'offerUndo(t("item") + " entfernt", undo);',
      `toast(\`\${name} · \${day}\`);`,
    ].join("\n");
    expect(
      extractWeb("demo.tsx", source).map((finding) => finding.message),
    ).toEqual(["{name} gespeichert.", "{t} entfernt"]);
  });

  it("finds Rust strings that are words, not ids or tests", () => {
    const rust = `
const LABEL: &str = "Heute";
fn view() {
    ui.label("Anmelden");
    let id = "sign-in";
    println!("Starte Server");
    let hint = format!("{} Aufgaben", n);
}
#[cfg(test)]
mod tests { fn t() { assert_eq!(x, "Neue Aufgabe"); } }
`;
    const found = extractRust("demo.rs", rust);
    expect(found.map((f) => f.message)).toEqual([
      "Heute",
      "Anmelden",
      "\\{\\} Aufgaben",
    ]);
    expect(found.map((f) => Boolean(f.manual))).toEqual([true, false, true]);
  });
});

describe("a converted function in a mixed file", () => {
  it("finds a function's body past braces in strings and characters", () => {
    const source = [
      "fn other() { let a = 1; }",
      "fn target(x: &str) -> String {",
      "    let open = \"{\"; let c = '}'; // }",
      '    format!("{x}")',
      "}",
      "fn after() {}",
    ].join("\n");
    const span = rustFnSpan(source, "target");
    expect(source.slice(span?.start, span?.end)).toMatch(
      /^\{[\s\S]*format!\("\{x\}"\)\n\}$/,
    );
    expect(rustFnSpan(source, "missing")).toBeUndefined();
  });
});
