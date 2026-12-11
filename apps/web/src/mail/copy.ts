import {
  type MessageKey,
  type MessageParams,
  type PlainKey,
  t,
} from "@zack/i18n";

function phrase<K extends PlainKey>(key: K) {
  return { en: t("en", key), de: t("de", key) };
}

function parameterized<K extends Exclude<MessageKey, PlainKey>>(key: K) {
  return {
    en: (params: MessageParams<K>) => t("en", key, params),
    de: (params: MessageParams<K>) => t("de", key, params),
  };
}

const signIn = {
  subject: phrase("mail.signInSubject"),
  preview: parameterized("mail.signInPreview"),
  heading: phrase("mail.signInHeading"),
  lede: phrase("mail.signInLede"),
  action: phrase("mail.signInAction"),
  codeLabel: phrase("mail.signInCodeLabel"),
  codeHint: phrase("mail.signInCodeHint"),
  ignore: phrase("mail.signInIgnore"),
};

const code = {
  subject: parameterized("mail.codeSubject"),
  preview: phrase("mail.codePreview"),
  heading: phrase("mail.codeHeading"),
  lede: phrase("mail.codeLede"),
};

const invitation = {
  subject: parameterized("mail.invitationSubject"),
  preview: phrase("mail.invitationPreview"),
  heading: parameterized("mail.invitationHeading"),
  lede: phrase("mail.invitationLede"),
  action: phrase("mail.invitationAction"),
  expiry: phrase("mail.invitationExpiry"),
  desktop: phrase("mail.invitationDesktop"),
  desktopLink: phrase("mail.invitationDesktopLink"),
  ignore: phrase("mail.invitationIgnore"),
};

const shared = {
  sentFrom: parameterized("mail.sharedSentFrom"),
  markAlt: phrase("mail.sharedMarkAlt"),
};

export const copy = { signIn, code, invitation, shared };
