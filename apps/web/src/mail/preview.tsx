/**
 * Writes every mail in every language as HTML and plain text, for looking at
 * them in a browser. Usage: bun apps/web/src/mail/preview.tsx <dir> [origin]
 * The origin serves /mail (a running dev server).
 */
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { languages } from "@zack/core/language";
import { invitationMail, signInMail } from "./render";

const [dir = "mail-preview", origin = "http://localhost:4310"] =
  process.argv.slice(2);
await mkdir(dir, { recursive: true });
for (const lang of languages) {
  const mails = {
    "sign-in": await signInMail({
      lang,
      origin,
      code: "428193",
      url: `${origin}/login/link?token=preview`,
    }),
    code: await signInMail({ lang, origin, code: "428193" }),
    invitation: await invitationMail({
      lang,
      origin,
      inviter: "Toni Hartwig", // i18n-ignore: invented sample name for the preview script
      url: `${origin}/willkommen?token=preview`,
    }),
  };
  for (const [name, mail] of Object.entries(mails)) {
    await writeFile(join(dir, `${name}.${lang}.html`), mail.html);
    await writeFile(
      join(dir, `${name}.${lang}.txt`),
      `Subject: ${mail.subject}\n\n${mail.text}`,
    );
    console.log(
      `${name}.${lang}`,
      mail.subject,
      `${Buffer.byteLength(mail.html)} bytes`,
    );
  }
}
