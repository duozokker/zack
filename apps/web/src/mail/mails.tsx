import type { Language } from "@zack/core/language";
import { copy } from "./copy";
import {
  ChromeButton,
  CodeBlock,
  Footer,
  Headline,
  Layout,
  Paragraph,
  QuietLink,
} from "./parts";

type Base = { lang: Language; origin: string };
const host = (origin: string) => new URL(origin).host;

/**
 * Sign-in: one button to the sign-in page and, below it, the code
 * for the desktop app and other devices. Without a link (the desktop app
 * asked) it is the code alone.
 */
export function SignInMail({
  lang,
  origin,
  code,
  url,
}: Base & { code: string; url?: string }) {
  const t = url ? copy.signIn : copy.code;
  return (
    <Layout
      lang={lang}
      origin={origin}
      preview={
        url ? copy.signIn.preview[lang]({ code }) : copy.code.preview[lang]
      }
      footer={
        <Footer
          lines={[
            copy.signIn.ignore[lang],
            copy.shared.sentFrom[lang]({ host: host(origin) }),
          ]}
        />
      }
    >
      <Headline>{t.heading[lang]}</Headline>
      <Paragraph>{t.lede[lang]}</Paragraph>
      {url ? (
        <>
          <ChromeButton origin={origin} href={url}>
            {copy.signIn.action[lang]}
          </ChromeButton>
          <CodeBlock code={code} label={copy.signIn.codeLabel[lang]} />
          <Paragraph tone={3} size={13} top={10}>
            {copy.signIn.codeHint[lang]}
          </Paragraph>
        </>
      ) : (
        <CodeBlock code={code} />
      )}
    </Layout>
  );
}

export function InvitationMail({
  lang,
  origin,
  inviter,
  url,
}: Base & { inviter: string; url: string }) {
  const t = copy.invitation;
  return (
    <Layout
      lang={lang}
      origin={origin}
      preview={t.preview[lang]}
      footer={
        <Footer
          lines={[
            t.ignore[lang],
            copy.shared.sentFrom[lang]({ host: host(origin) }),
          ]}
        />
      }
    >
      <Headline>{t.heading[lang]({ inviter })}</Headline>
      <Paragraph>{t.lede[lang]}</Paragraph>
      <ChromeButton origin={origin} href={url}>
        {t.action[lang]}
      </ChromeButton>
      <Paragraph tone={3} size={13} top={14}>
        {t.expiry[lang]}
      </Paragraph>
      <Paragraph tone={2} size={14} top={26}>
        {t.desktop[lang]}{" "}
        <QuietLink href={`${origin}/desktop-app`}>
          {t.desktopLink[lang]}
        </QuietLink>
      </Paragraph>
    </Layout>
  );
}
