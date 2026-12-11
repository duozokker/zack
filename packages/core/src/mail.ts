import type { Language } from "./language.ts";

/** An invitation to send. The mailer turns the token into the link. */
export type InvitationMail = {
  to: string;
  language: Language;
  inviter: string;
  token: string;
  /** Stable per sending, so a retried request never mails twice. */
  idempotencyKey: string;
};

/**
 * Renders and delivers Zack's mails. The web server registers the real one
 * (React Email through Resend); tests pass a fake through the op context.
 */
export type Mailer = {
  invitation(mail: InvitationMail): Promise<void>;
};

/** Kept on the global object, like the web runtime, so a reloaded module still finds it. */
const slot = globalThis as typeof globalThis & { zackMailer?: Mailer };
export function registerMailer(mailer: Mailer) {
  slot.zackMailer = mailer;
}
export function configuredMailer(ctx: { mailer?: Mailer }) {
  return ctx.mailer ?? slot.zackMailer;
}
