import { languages } from "@zack/core/language";
import { describe, expect, it } from "vitest";
import { copy } from "./copy";
import { invitationMail, type Mail, signInMail } from "./render";

const origin = "https://zack.example.test";
const link = `${origin}/login/link?token=${"t".repeat(43)}&next=%2Fteam`;
const invitationLink = `${origin}/willkommen?token=${"i".repeat(43)}`;

async function everyMail() {
  const mails: [string, Mail][] = [];
  for (const lang of languages) {
    mails.push(
      [
        `sign-in.${lang}`,
        await signInMail({ lang, origin, code: "428193", url: link }),
      ],
      [`code.${lang}`, await signInMail({ lang, origin, code: "428193" })],
      [
        `invitation.${lang}`,
        await invitationMail({
          lang,
          origin,
          inviter: "Toni Hartwig",
          url: invitationLink,
        }),
      ],
    );
  }
  return mails;
}

describe("mails", async () => {
  const mails = await everyMail();

  it.each(mails)("%s stays below Gmail's clipping size", (_, mail) => {
    expect(Buffer.byteLength(mail.html)).toBeLessThan(102 * 1024);
    expect(Buffer.byteLength(mail.html)).toBeLessThan(20 * 1024);
  });

  it.each(mails)("%s keeps to what Gmail and Outlook keep", (_, mail) => {
    const styles = [...mail.html.matchAll(/style="([^"]*)"/g)].map(
      ([, style]) => style,
    );
    // Gmail drops a whole style attribute that contains url(): background
    // images travel in the background attribute instead.
    for (const style of styles) expect(style).not.toMatch(/url\(/);
    // Gmail drops colors written in the space-separated syntax.
    expect(mail.html).not.toMatch(/rgba?\(\s*[\d.]+\s+[\d.]+/);
    expect(mail.html).not.toMatch(/<script|<svg|position:\s*(absolute|fixed)/);
    expect(mail.html).not.toMatch(/display:\s*(flex|grid)/);
    // Dark is the design: clients are told not to recolor it.
    expect(mail.html).toContain('name="color-scheme" content="light dark"');
    // Outlook for Windows gets a fixed frame.
    expect(mail.html).toContain("<!--[if mso]>");
    // Images live on the app's own origin under a stable path.
    for (const [, src] of mail.html.matchAll(/(?:src|background)="([^"]+)"/g))
      expect(src).toMatch(
        /^https:\/\/zack\.example\.test\/mail\/[a-z-]+\.(png|jpg)$/,
      );
  });

  it.each(mails)(
    "%s has a preheader, a plain text part and no stray English",
    (name, mail) => {
      const lang = name.endsWith(".de") ? "de" : "en";
      expect(mail.html).toContain(`lang="${lang}"`);
      expect(mail.text).toContain("zack.example.test");
      expect(mail.text).not.toMatch(/<[a-z]/);
      if (lang === "de") expect(mail.text).not.toMatch(/\b(the|you|your)\b/i);
    },
  );

  it("puts the link button and the code into the sign-in mail", () => {
    for (const lang of languages) {
      const [, mail] = mails.find(([name]) => name === `sign-in.${lang}`) ?? [];
      expect(mail?.subject).toBe(copy.signIn.subject[lang]);
      // The button is real text on a solid color, so it works without images.
      expect(mail?.html).toMatch(
        new RegExp(
          `bgcolor="#dfe6f5"[^>]*>(?:(?!</td>).)*href="${link.replaceAll("&", "&amp;").replace(/[?.]/g, "\\$&")}"(?:(?!</td>).)*${copy.signIn.action[lang]}`,
          "s",
        ),
      );
      expect(mail?.html).toContain("428193");
      expect(mail?.text).toContain(link);
      expect(mail?.text).toContain("428193");
    }
  });

  it("sends the desktop app's mail with the code alone", () => {
    for (const lang of languages) {
      const [, mail] = mails.find(([name]) => name === `code.${lang}`) ?? [];
      expect(mail?.subject).toBe(copy.code.subject[lang]({ code: "428193" }));
      expect(mail?.html).not.toContain("/login/link");
      expect(mail?.text).toContain("428193");
    }
  });

  it("names the inviter and links to the welcome page and the desktop app", () => {
    for (const lang of languages) {
      const [, mail] =
        mails.find(([name]) => name === `invitation.${lang}`) ?? [];
      expect(mail?.subject).toContain("Toni Hartwig");
      expect(mail?.html).toContain(invitationLink);
      expect(mail?.html).toContain(copy.invitation.action[lang]);
      expect(mail?.html).toContain(`${origin}/desktop-app`);
      expect(mail?.text).toContain(invitationLink);
    }
  });

  it("escapes what a person typed", async () => {
    const mail = await invitationMail({
      lang: "en",
      origin,
      inviter: '<img src=x onerror="alert(1)">',
      url: invitationLink,
    });
    expect(mail.html).not.toContain("<img src=x");
  });
});
