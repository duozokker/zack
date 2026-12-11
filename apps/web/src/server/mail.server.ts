import {
  type Db,
  languageHint,
  languageOfEmail,
  type Mailer,
} from "@zack/core";
import { matchLanguage } from "@zack/i18n";
import { invitationMail, type Mail, signInMail } from "../mail/render";

const development = process.env.NODE_ENV !== "production";

/** The public origin mails link to and load their images from. */
export function mailOrigin() {
  return new URL(
    process.env.BETTER_AUTH_URL ??
      (development ? "http://localhost:4310" : "http://invalid"),
  ).origin;
}

export class MailError extends Error {
  constructor(
    public readonly code:
      | "ZACK_MAIL_NOT_CONFIGURED"
      | "ZACK_MAIL_DELIVERY_FAILED",
    message: string,
  ) {
    super(message);
  }
}

/**
 * ZACK_MAIL_LOG=1 writes mails, sign-in codes included, to the server log
 * instead of sending them: for a server on your own machine without a mail
 * account. It applies only while no Resend key is set and the server's own
 * address is a loopback address; with a key, mail is sent as usual.
 */
function logsMailLocally(key: string | undefined) {
  if (process.env.ZACK_MAIL_LOG !== "1" || key) return false;
  const host = new URL(mailOrigin()).hostname;
  if (
    host === "localhost" ||
    host === "[::1]" ||
    /^127(?:\.\d{1,3}){3}$/.test(host)
  )
    return true;
  throw new MailError(
    "ZACK_MAIL_NOT_CONFIGURED",
    "ZACK_MAIL_LOG works only when BETTER_AUTH_URL is a loopback address.",
  );
}

/**
 * Sends one mail through Resend. In development without a key the mail is
 * written to the console instead, links and codes included.
 */
async function deliver(to: string, mail: Mail, idempotencyKey?: string) {
  const key = process.env.RESEND_API_KEY;
  const from = process.env.RESEND_FROM;
  if (logsMailLocally(key)) {
    console.info(`Zack mail to ${to}: ${mail.subject}\n${mail.text}`);
    return;
  }
  if (!key && development) {
    console.info(`Zack mail to ${to}: ${mail.subject}\n${mail.text}`);
    return;
  }
  if (!key || !from)
    throw new MailError(
      "ZACK_MAIL_NOT_CONFIGURED",
      // i18n-ignore: stable agent or HTTP protocol text
      "Email sending is not set up.",
    );
  const response = await fetch("https://api.resend.com/emails", {
    method: "POST",
    headers: {
      // i18n-ignore: HTTP authorization header
      authorization: `Bearer ${key}`,
      "content-type": "application/json",
      ...(idempotencyKey ? { "idempotency-key": idempotencyKey } : {}),
    },
    body: JSON.stringify({
      from,
      to: [to],
      subject: mail.subject,
      html: mail.html,
      text: mail.text,
    }),
    signal: AbortSignal.timeout(10_000),
  }).catch(() => null);
  if (!response?.ok)
    throw new MailError(
      "ZACK_MAIL_DELIVERY_FAILED",
      // i18n-ignore: stable agent or HTTP protocol text
      "The email could not be sent.",
    );
}

/** The sign-in mail: link and code, or the code alone for the desktop app. */
export async function sendSignIn(
  db: Db,
  input: { to: string; code: string; url?: string },
  headers?: Headers,
) {
  const lang =
    matchLanguage(languageHint(headers)) ??
    (await languageOfEmail(db, input.to));
  await deliver(
    input.to,
    await signInMail({ lang, origin: mailOrigin(), ...input }),
  );
}

export function webMailer(): Mailer {
  return {
    async invitation({ to, language, inviter, token, idempotencyKey }) {
      const origin = mailOrigin();
      await deliver(
        to,
        await invitationMail({
          lang: language,
          origin,
          inviter,
          url: `${origin}/willkommen?token=${token}`,
        }),
        idempotencyKey,
      );
    },
  };
}
