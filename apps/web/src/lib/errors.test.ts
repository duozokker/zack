import { timeAfterNowHint } from "@zack/core/errors";
import { t } from "@zack/i18n";
import { describe, expect, it } from "vitest";
import { loginErrorText, translateError } from "./errors";

describe("translateError", () => {
  it("turns the server's taken-slug conflict into a German next step", () => {
    expect(
      translateError(
        "conflict",
        'Project slug "glutbogen" belongs to the archived project "Glutbogen".',
        undefined,
        "de",
      ),
    ).toBe(
      "„Glutbogen“ liegt im Archiv. Unter Projekte → Archiv holst du es zurück.",
    );
  });

  it("calls only a person's own collection their own keys", () => {
    const taken = (bundle: string) =>
      translateError(
        "conflict",
        `SPEECH_KEY already exists in bundle ${bundle}.`,
        undefined,
        "de",
      );
    expect(taken("personal-0b6f0f3e-5c2a-4c1e-9d3a-2f6b8e1a7c90")).toBe(
      "SPEECH_KEY gibt es schon in deinen eigenen Schlüsseln.",
    );
    expect(taken("personal-abteilung")).toBe(
      "SPEECH_KEY gibt es schon in personal-abteilung.",
    );
  });

  it("never passes an unknown English sentence through", () => {
    expect(
      translateError("conflict", "The run lease has ended.", undefined, "de"),
    ).toBe("Das hat sich gerade geändert. Lade neu und versuch es noch mal.");
    expect(
      translateError(
        "validation",
        "unknownField: Invalid input",
        undefined,
        "de",
      ),
    ).toBe("Das passt so nicht. Prüf deine Eingabe.");
  });

  it("says why a time after now cannot be saved, from the server's hint", () => {
    const message =
      "Start 2026-12-10T09:00:00.000Z, end 2026-12-10T10:00:00.000Z, server time 2026-12-09T17:52:00.000Z.";
    const hint = timeAfterNowHint;
    expect(translateError("validation", message, hint, "en")).toBe(
      "Start and end must be now or earlier.",
    );
    expect(translateError("validation", message, hint, "de")).toBe(
      "Start und Ende dürfen nicht nach jetzt liegen.",
    );
    // An unknown hint stays out of sight: it is written for agents.
    expect(
      translateError("validation", message, "Ask the operator.", "en"),
    ).toBe("That does not fit. Check your input.");
    // Only that one hint, and only on a validation error.
    expect(translateError("conflict", message, hint, "en")).toBe(
      translateError("conflict", message, undefined, "en"),
    );
    expect(
      translateError(
        "validation",
        message,
        "No connection to the server.",
        "en",
      ),
    ).toBe("That does not fit. Check your input.");
  });

  it("tells a person how long a capped field may be", () => {
    expect(
      translateError(
        "validation",
        "name: Too big: expected string to have <=120 characters",
        undefined,
        "de",
      ),
    ).toBe("Zu lang: höchstens 120 Zeichen. Bitte kürzen.");
  });

  it("names the exact field and character excess when text is too long", () => {
    expect(
      translateError(
        "validation",
        "Title is too long: 148/120 characters (limit 120).",
        undefined,
        "de",
      ),
    ).toBe("Titel zu lang: 148/120 Zeichen. Kürze um 28 Zeichen.");
    expect(
      translateError(
        "validation",
        "Body is too long: 845/800 characters (limit 800).",
        undefined,
        "de",
      ),
    ).toBe("Details zu lang: 845/800 Zeichen. Kürze um 45 Zeichen.");
    expect(
      translateError("validation", "title: Too small", undefined, "de"),
    ).toBe("Gib zuerst einen Titel ein.");
  });

  it("keeps messages the server already writes in German", () => {
    const text =
      "Du kannst nur deine eigenen Aufgaben an die Pinnwand zurückgeben.";
    expect(translateError("forbidden", text, undefined, "de")).toBe(text);
  });

  it("does not mistake English that quotes a German name for German", () => {
    expect(
      translateError(
        "conflict",
        "Cannot move „Müller“ while it is busy.",
        undefined,
        "de",
      ),
    ).toBe("Das hat sich gerade geändert. Lade neu und versuch es noch mal.");
    expect(
      translateError(
        "validation",
        "Wähle eine Audiodatei im Format WebM.",
        undefined,
        "de",
      ),
    ).toBe("Wähle eine Audiodatei im Format WebM.");
  });

  it("keeps the size limit when a file is too large", () => {
    expect(
      translateError(
        "validation",
        "Files must be 10 MB or smaller.",
        undefined,
        "de",
      ),
    ).toBe("Dateien dürfen höchstens 10 MB groß sein.");
  });

  it("localizes German server errors for English readers", () => {
    expect(
      translateError(
        "conflict",
        "Dieser Link ist abgelaufen. Lass den Agent einen neuen schicken.",
        undefined,
        "en",
      ),
    ).toBe("This link has expired. Have the agent send a new one.");
    expect(
      translateError(
        "forbidden",
        "Du kannst nur deine eigenen Aufgaben an die Pinnwand zurückgeben.",
        undefined,
        "en",
      ),
    ).toBe("You can only return your own tasks to the pinboard.");
    expect(
      translateError(
        "area_disabled",
        "Zeit ist in diesem Workspace ausgeschaltet. Die Workspace-Leitung kann es unter Einstellungen → Bereiche einschalten.",
        undefined,
        "en",
      ),
    ).toBe(
      "Time is turned off in this workspace. The workspace owner can turn it on under Settings → Areas.",
    );
    expect(
      translateError(
        "validation",
        "Für claude-unknown kennt Zack keinen Preis. Wähle ein Modell aus der Preistabelle, zum Beispiel claude-haiku-5-5.",
        undefined,
        "en",
      ),
    ).toBe(
      "Zack has no price for claude-unknown. Choose a model from the price table, for example claude-haiku-5-5.",
    );
  });
});

describe("language-specific connection and sign-in errors", () => {
  it.each([
    ["No connection to the server.", "errors.offline"],
    ["The server's answer could not be read.", "errors.unreadable"],
    ["Diese E-Mail-Adresse ist nicht zugelassen.", "errors.loginNotAllowed"],
    ["Only sign-in codes are available.", "errors.loginCodesOnly"],
    ["E-Mail-Versand ist nicht eingerichtet.", "errors.mailNotSetUp"],
    ["Die E-Mail konnte nicht gesendet werden.", "errors.mailNotSent"],
    ["Anmeldecode konnte nicht gesendet werden.", "errors.codeNotSent"],
  ] as const)("reads the old error %s in both languages", (message, key) => {
    expect(translateError("internal", message, undefined, "de")).toBe(
      t("de", key),
    );
    expect(loginErrorText({ message }, "Fallback", "en")).toBe(t("en", key));
  });

  it.each([
    ["ZACK_LOGIN_NOT_ALLOWED", "errors.loginNotAllowed"],
    ["ZACK_LOGIN_CODES_ONLY", "errors.loginCodesOnly"],
    ["ZACK_MAIL_NOT_CONFIGURED", "errors.mailNotSetUp"],
    ["ZACK_MAIL_DELIVERY_FAILED", "errors.mailNotSent"],
  ] as const)(
    "uses the sign-in code %s if the server wording changes",
    (code, key) => {
      expect(
        loginErrorText({ code, message: "Other wording." }, "Fallback", "en"),
      ).toBe(t("en", key));
    },
  );
});
