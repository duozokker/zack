import { Body, Head, Html, Img, Link, Preview } from "@react-email/components";
import type { Language } from "@zack/core/language";
import type { CSSProperties, ReactNode } from "react";
import { copy } from "./copy";

/**
 * The one design every Zack mail wears: near-black canvas, the app's light
 * behind one glass card, chrome only on the mark and the one action. Metal
 * is an image (textures from ./textures, served under /mail), and every
 * image has a solid fallback, so the mail holds up with images blocked.
 *
 * Mail clients strip what they do not know: colours are hex or comma rgba,
 * background images come through the `background` attribute (Gmail drops a
 * whole style attribute that carries `url()`), and Outlook for Windows gets
 * a VML button through the markers `msoOpen` and `msoClose` (see render.ts).
 */

export const ink = "#04050b";
const text = "#f6f8fc";
const text2 = "#b4b9cb";
const text3 = "#9095a8";
const silver = "#dfe6f5";
const onChrome = "#090b13";
/** The card: smoked glass over the light, solid where rgba is unknown. */
const glass = "rgba(17,20,36,0.78)";
const glassSolid = "#0f1220";
const sans =
  "'Instrument Sans',-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,'Helvetica Neue',Helvetica,Arial,sans-serif";
const mono =
  "'Geist Mono',ui-monospace,'SF Mono',SFMono-Regular,Menlo,Consolas,'Liberation Mono','Courier New',monospace";

/** Width the textures were rendered for; the mark is 2x of this size. */
const mark = { width: 183, height: 41 };

const asset = (origin: string, file: string) => `${origin}/mail/${file}`;

const table = {
  role: "presentation",
  cellPadding: 0,
  cellSpacing: 0,
  border: 0,
} as const;

/** Paints a background so Gmail's dark mode on iOS cannot invert it. */
const solid = (color: string): CSSProperties => ({
  backgroundColor: color,
  backgroundImage: `linear-gradient(${color},${color})`,
});

const styles = `
:root { color-scheme: light dark; supported-color-schemes: light dark; }
body { margin: 0 !important; padding: 0 !important; width: 100% !important; background-color: ${ink}; -webkit-text-size-adjust: 100%; -ms-text-size-adjust: 100%; }
table { border-collapse: separate; mso-table-lspace: 0pt; mso-table-rspace: 0pt; }
img { border: 0; outline: none; text-decoration: none; -ms-interpolation-mode: bicubic; }
a[x-apple-data-detectors], #MessageViewBody a { color: inherit !important; text-decoration: none !important; font-size: inherit !important; font-family: inherit !important; font-weight: inherit !important; line-height: inherit !important; }
.zk-link:hover { text-decoration: underline !important; }
@media screen and (max-width: 520px) {
  .zk-stage { padding: 40px 12px 0 !important; }
  .zk-pad { padding: 30px 22px 28px !important; }
  .zk-h1 { font-size: 24px !important; line-height: 29px !important; }
  .zk-code { font-size: 28px !important; letter-spacing: 7px !important; padding-left: 7px !important; }
}
u + .body .zk-screen { background: #000; mix-blend-mode: screen; }
u + .body .zk-difference { background: #000; mix-blend-mode: difference; }
`;
/** Apple Mail loads web fonts; everyone else keeps the fallbacks above. */
const fonts = (origin: string) => `
@font-face { font-family: 'Instrument Sans'; font-style: normal; font-weight: 400 700; src: url('${asset(origin, "instrument-sans.woff2")}') format('woff2'); }
@font-face { font-family: 'Geist Mono'; font-style: normal; font-weight: 400 700; src: url('${asset(origin, "geist-mono.woff2")}') format('woff2'); }
`;
/** Outlook.com and the Outlook apps recolour in dark mode; these undo it. */
const outlookDark = `
[data-ogsc] .zk-text { color: ${text} !important; }
[data-ogsc] .zk-text-2 { color: ${text2} !important; }
[data-ogsc] .zk-text-3 { color: ${text3} !important; }
[data-ogsc] .zk-on-chrome { color: ${onChrome} !important; }
[data-ogsb] .zk-ink { background-color: ${ink} !important; }
[data-ogsb] .zk-glass { background-color: ${glassSolid} !important; }
[data-ogsb] .zk-chrome { background-color: ${silver} !important; }
`;

/** Gmail on iOS turns light text dark; these two layers turn it back. */
function KeepLight({ children }: { children: ReactNode }) {
  return (
    <div className="zk-screen">
      <div className="zk-difference">{children}</div>
    </div>
  );
}

export function Layout({
  lang,
  origin,
  preview,
  footer,
  children,
}: {
  lang: Language;
  origin: string;
  preview: string;
  footer: ReactNode;
  children: ReactNode;
}) {
  return (
    <Html lang={lang} dir="ltr">
      <Head>
        {/* React Email's Head already disables Apple's reformatting. */}
        <meta
          name="format-detection"
          // i18n-ignore: meta directive, not text
          content="telephone=no, date=no, address=no, email=no, url=no"
        />
        {/* "Both": clients keep their hands off the colors, which are dark. */}
        {/* i18n-ignore: color-scheme values, not text */}
        <meta name="color-scheme" content="light dark" />
        {/* i18n-ignore: color-scheme values, not text */}
        <meta name="supported-color-schemes" content="light dark" />
        <style>{styles}</style>
        <style>{fonts(origin)}</style>
        <style>{outlookDark}</style>
      </Head>
      <Body
        className="body zk-ink"
        style={{ margin: 0, padding: 0, ...solid(ink) }}
      >
        <Preview>{preview}</Preview>
        <table
          {...table}
          width="100%"
          bgcolor={ink}
          className="zk-ink"
          style={solid(ink)}
        >
          <tbody>
            <tr>
              <td align="center" style={{ padding: 0 }}>
                <MsoOpen width={600} />
                <table
                  {...table}
                  width="100%"
                  style={{ maxWidth: 600, margin: "0 auto" }}
                >
                  <tbody>
                    <tr>
                      <td
                        className="zk-stage zk-ink"
                        align="center"
                        background={asset(origin, "glow.jpg")}
                        bgcolor={ink}
                        style={{
                          padding: "52px 24px 0",
                          backgroundColor: ink,
                          backgroundPosition: "50% 0",
                          backgroundSize: "600px auto",
                          backgroundRepeat: "no-repeat",
                        }}
                      >
                        <Mark origin={origin} lang={lang} />
                        <Card>{children}</Card>
                      </td>
                    </tr>
                    <tr>
                      <td
                        align="center"
                        className="zk-ink"
                        style={{ padding: "28px 32px 56px", ...solid(ink) }}
                      >
                        <KeepLight>{footer}</KeepLight>
                      </td>
                    </tr>
                  </tbody>
                </table>
                <MsoClose />
              </td>
            </tr>
          </tbody>
        </table>
      </Body>
    </Html>
  );
}

/**
 * The brand mark. The one place it is drawn, so a new mark is one line:
 * the chrome tile wordmark of the app (docs/brand), rendered for 40 px.
 */
export function Mark({ origin, lang }: { origin: string; lang: Language }) {
  return (
    <Img
      src={asset(origin, "mark.png")}
      width={mark.width}
      height={mark.height}
      alt={copy.shared.markAlt[lang].toUpperCase()}
      style={{
        display: "block",
        margin: "0 auto 36px",
        color: silver,
        fontFamily: sans,
        fontSize: 26,
        fontWeight: 700,
        lineHeight: `${mark.height}px`,
        letterSpacing: "0.32em",
        textAlign: "center",
      }}
    />
  );
}

function Card({ children }: { children: ReactNode }) {
  return (
    <table
      {...table}
      width="100%"
      bgcolor={glassSolid}
      className="zk-glass"
      style={{
        ...solid(glass),
        borderRadius: 30,
        border: "1px solid rgba(223,230,245,0.16)",
        borderTopColor: "rgba(255,255,255,0.3)",
        borderBottomColor: "rgba(223,230,245,0.1)",
        boxShadow:
          "inset 0 1px 0 rgba(255,255,255,0.1), 0 40px 90px -24px rgba(0,0,8,0.8)",
      }}
    >
      <tbody>
        <tr>
          <td
            className="zk-pad"
            align="left"
            style={{ padding: "40px 40px 36px" }}
          >
            {children}
          </td>
        </tr>
      </tbody>
    </table>
  );
}

export function Headline({ children }: { children: ReactNode }) {
  return (
    <KeepLight>
      <h1
        className="zk-h1 zk-text"
        style={{
          margin: 0,
          color: text,
          fontFamily: sans,
          fontSize: 27,
          lineHeight: "32px",
          fontWeight: 650,
          letterSpacing: "-0.025em",
        }}
      >
        {children}
      </h1>
    </KeepLight>
  );
}

export function Paragraph({
  children,
  tone = 2,
  size = 16,
  top = 10,
}: {
  children: ReactNode;
  tone?: 1 | 2 | 3;
  size?: 13 | 14 | 16;
  top?: number;
}) {
  return (
    <KeepLight>
      <p
        className={
          tone === 1 ? "zk-text" : tone === 2 ? "zk-text-2" : "zk-text-3"
        }
        style={{
          margin: `${top}px 0 0`,
          color: tone === 1 ? text : tone === 2 ? text2 : text3,
          fontFamily: sans,
          fontSize: size,
          lineHeight: `${size === 16 ? 24 : size === 14 ? 21 : 19}px`,
          fontWeight: 450,
        }}
      >
        {children}
      </p>
    </KeepLight>
  );
}

/**
 * The one action, in chrome. The texture sits behind real text on solid
 * silver, so with images blocked it is still a clear silver button.
 */
export function ChromeButton({
  origin,
  href,
  children,
}: {
  origin: string;
  href: string;
  children: string;
}) {
  return (
    <table {...table} width="100%" style={{ marginTop: 28 }}>
      <tbody>
        <tr>
          <td align="center">
            <MsoButton href={href} label={children} origin={origin} />
            <table {...table} width="100%">
              <tbody>
                <tr>
                  <td
                    align="center"
                    className="zk-chrome"
                    background={asset(origin, "button.jpg")}
                    bgcolor={silver}
                    height={54}
                    style={{
                      backgroundColor: silver,
                      backgroundPosition: "50% 50%",
                      backgroundSize: "100% 100%",
                      backgroundRepeat: "no-repeat",
                      borderRadius: 999,
                      boxShadow:
                        "0 1px 1px rgba(0,0,10,0.5), 0 12px 28px -10px rgba(70,120,255,0.65)",
                    }}
                  >
                    <Link
                      href={href}
                      className="zk-on-chrome"
                      style={{
                        display: "block",
                        padding: "16px 24px",
                        color: onChrome,
                        fontFamily: sans,
                        fontSize: 16,
                        lineHeight: "22px",
                        fontWeight: 650,
                        letterSpacing: "-0.005em",
                        textAlign: "center",
                        textDecoration: "none",
                        borderRadius: 999,
                      }}
                    >
                      {children}
                    </Link>
                  </td>
                </tr>
              </tbody>
            </table>
            <MsoButtonEnd />
          </td>
        </tr>
      </tbody>
    </table>
  );
}

/** The six digits in a well, for the desktop app and other devices. */
export function CodeBlock({ code, label }: { code: string; label?: string }) {
  return (
    <>
      {label && (
        <Paragraph tone={3} size={13} top={30}>
          {label}
        </Paragraph>
      )}
      <table {...table} width="100%" style={{ marginTop: label ? 10 : 26 }}>
        <tbody>
          <tr>
            <td
              align="center"
              bgcolor="#090b15"
              style={{
                ...solid("rgba(0,0,12,0.38)"),
                border: "1px solid rgba(255,255,255,0.09)",
                borderRadius: 16,
                padding: "15px 12px 14px",
              }}
            >
              <KeepLight>
                <span
                  className="zk-code zk-text"
                  style={{
                    display: "inline-block",
                    paddingLeft: 9,
                    color: text,
                    fontFamily: mono,
                    fontSize: 30,
                    lineHeight: "38px",
                    fontWeight: 550,
                    letterSpacing: 9,
                  }}
                >
                  {code}
                </span>
              </KeepLight>
            </td>
          </tr>
        </tbody>
      </table>
    </>
  );
}

/** A quiet link under the card's text. */
export function QuietLink({
  href,
  children,
}: {
  href: string;
  children: string;
}) {
  return (
    <Link
      href={href}
      className="zk-link zk-text"
      style={{
        color: text,
        textDecoration: "underline",
        textDecorationColor: "rgba(246,248,252,0.35)",
        textUnderlineOffset: 3,
      }}
    >
      {children}
    </Link>
  );
}

export function Footer({ lines }: { lines: string[] }) {
  return (
    <>
      {lines.map((line, index) => (
        <p
          key={line}
          className="zk-text-3"
          style={{
            margin: index ? "6px 0 0" : 0,
            color: text3,
            fontFamily: sans,
            fontSize: 12.5,
            lineHeight: "18px",
            fontWeight: 450,
            textAlign: "center",
          }}
        >
          {line}
        </p>
      ))}
    </>
  );
}

/*
 * Outlook for Windows renders with Word: no rounded corners, no background
 * images. It gets a fixed 600 px frame and a VML pill instead of the button
 * table. React cannot write conditional comments, so these render as markers
 * that render.ts turns into them.
 */
function MsoOpen({ width }: { width: number }) {
  return <zack-mso data-frame={width} />;
}
function MsoClose() {
  return <zack-mso data-frame-end="" />;
}
function MsoButton({
  href,
  label,
  origin,
}: {
  href: string;
  label: string;
  origin: string;
}) {
  return (
    <zack-mso
      data-href={href}
      data-label={label}
      data-image={asset(origin, "button.jpg")}
    />
  );
}
function MsoButtonEnd() {
  return <zack-mso data-button-end="" />;
}

declare module "react" {
  namespace JSX {
    interface IntrinsicElements {
      "zack-mso": {
        "data-frame"?: number;
        "data-frame-end"?: string;
        "data-href"?: string;
        "data-label"?: string;
        "data-image"?: string;
        "data-button-end"?: string;
      };
    }
  }
  interface TdHTMLAttributes<T> {
    background?: string;
    bgcolor?: string;
  }
  interface TableHTMLAttributes<T> {
    bgcolor?: string;
  }
}
