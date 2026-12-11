import { render } from "@react-email/components";
import type { Language } from "@zack/core/language";
import { copy } from "./copy";
import { InvitationMail, SignInMail } from "./mails";

export type Mail = { subject: string; html: string; text: string };

/** Content width of the card at 600 px, for Outlook's fixed VML button. */
const buttonWidth = 470;

const attribute = (tag: string, name: string) =>
  new RegExp(`${name}="([^"]*)"`).exec(tag)?.[1] ?? "";

/**
 * Turns the Outlook markers from parts.tsx into conditional comments and
 * adds the VML namespaces and Outlook's DPI setting.
 */
function forOutlook(html: string) {
  return html
    .replace(
      "<html ",
      '<html xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" ',
    )
    .replace(
      "</head>",
      "<!--[if mso]><noscript><xml><o:OfficeDocumentSettings><o:PixelsPerInch>96</o:PixelsPerInch></o:OfficeDocumentSettings></xml></noscript><![endif]--></head>",
    )
    .replace(/<zack-mso ([^>]*)><\/zack-mso>/g, (_, attributes: string) => {
      const frame = attribute(attributes, "data-frame");
      if (frame)
        return `<!--[if mso]><table role="presentation" width="${frame}" align="center" cellpadding="0" cellspacing="0" border="0"><tr><td><![endif]-->`;
      if (attributes.includes("data-frame-end"))
        return "<!--[if mso]></td></tr></table><![endif]-->";
      if (attributes.includes("data-button-end")) return "<!--<![endif]-->";
      const href = attribute(attributes, "data-href");
      const label = attribute(attributes, "data-label");
      const image = attribute(attributes, "data-image");
      return `<!--[if mso]><v:roundrect xmlns:v="urn:schemas-microsoft-com:vml" xmlns:w="urn:schemas-microsoft-com:office:word" href="${href}" style="height:54px;v-text-anchor:middle;width:${buttonWidth}px;" arcsize="50%" stroke="f" fillcolor="#dfe6f5"><v:fill type="frame" src="${image}" color="#dfe6f5" /><w:anchorlock/><center style="color:#090b13;font-family:'Segoe UI',Arial,sans-serif;font-size:16px;font-weight:bold;">${label}</center></v:roundrect><![endif]--><!--[if !mso]><!-->`;
    });
}

async function html(element: React.ReactElement) {
  return forOutlook(await render(element));
}

const plain = (...blocks: (string | false | undefined)[]) =>
  `${blocks.filter(Boolean).join("\n\n")}\n`;

export async function signInMail(input: {
  lang: Language;
  origin: string;
  code: string;
  url?: string;
}): Promise<Mail> {
  const { lang, origin, code, url } = input;
  const host = new URL(origin).host;
  const footer = [
    copy.signIn.ignore[lang],
    copy.shared.sentFrom[lang]({ host }),
  ].join("\n");
  if (!url)
    return {
      subject: copy.code.subject[lang]({ code }),
      html: await html(<SignInMail {...input} />),
      text: plain(
        copy.code.heading[lang],
        copy.code.lede[lang],
        code,
        "—",
        footer,
      ),
    };
  return {
    subject: copy.signIn.subject[lang],
    html: await html(<SignInMail {...input} />),
    text: plain(
      copy.signIn.heading[lang],
      copy.signIn.lede[lang],
      `${copy.signIn.action[lang]}: ${url}`,
      `${copy.signIn.codeLabel[lang]}: ${code}`,
      copy.signIn.codeHint[lang],
      "—",
      footer,
    ),
  };
}

export async function invitationMail(input: {
  lang: Language;
  origin: string;
  inviter: string;
  url: string;
}): Promise<Mail> {
  const { lang, origin, inviter, url } = input;
  const t = copy.invitation;
  return {
    subject: t.subject[lang]({ inviter }),
    html: await html(<InvitationMail {...input} />),
    text: plain(
      t.heading[lang]({ inviter }),
      t.lede[lang],
      `${t.action[lang]}: ${url}`,
      t.expiry[lang],
      `${t.desktop[lang]} ${t.desktopLink[lang]}: ${origin}/desktop-app`,
      "—",
      [
        t.ignore[lang],
        copy.shared.sentFrom[lang]({ host: new URL(origin).host }),
      ].join("\n"),
    ),
  };
}
