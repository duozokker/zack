// Preloaded so text is set in the real face on first paint: a late swap
// rewraps headers on a phone and moves everything below them.
import sans from "@fontsource-variable/instrument-sans/files/instrument-sans-latin-wght-normal.woff2?url";
import type { QueryClient } from "@tanstack/react-query";
import {
  createRootRouteWithContext,
  HeadContent,
  Outlet,
  Scripts,
} from "@tanstack/react-router";
import { t } from "@zack/i18n";
import { useEffect } from "react";
import { LanguageProvider } from "../i18n";
import { requestLanguage } from "../i18n/request";
import { useKeyboardRoot } from "../keyboard/registry";
import { lookScript } from "../settings/look";
import { bindUiSound } from "../settings/sound";
import styles from "../styles.css?url";
import { Toaster } from "../ui/Toast";
import { TooltipProvider } from "../ui/Tooltip";

// Applies the collapsed rail before first paint, so it never jumps.
const railScript = `try{if(localStorage.getItem("zack.rail")==="collapsed")document.documentElement.dataset.rail="collapsed"}catch(e){}`;
// Installability and the offline page (public/sw.js caches nothing else).
const swScript = `if("serviceWorker"in navigator)addEventListener("load",()=>navigator.serviceWorker.register("/sw.js").catch(()=>{}))`;

export const Route = createRootRouteWithContext<{ queryClient: QueryClient }>()(
  {
    // The language is chosen once per request (see i18n/request.ts).
    beforeLoad: async () => ({ language: await requestLanguage() }),
    head: ({ match }) => ({
      meta: [
        { charSet: "utf-8" },
        {
          name: "viewport",
          content:
            "width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content",
        },
        { name: "theme-color", content: "#04050b" },
        { name: "color-scheme", content: "dark" },
        { name: "mobile-web-app-capable", content: "yes" },
        { name: "apple-mobile-web-app-capable", content: "yes" },
        { name: "apple-mobile-web-app-title", content: "Zack" },
        // The backdrop runs under the status bar; pages pad with the safe area.
        {
          name: "apple-mobile-web-app-status-bar-style",
          content: "black-translucent",
        },
        { name: "application-name", content: "Zack" },
        {
          name: "description",
          content: t(match.context.language, "root.tagline"),
        },
        { property: "og:title", content: "Zack" },
        {
          property: "og:description",
          content: t(match.context.language, "root.tagline"),
        },
        { property: "og:type", content: "website" },
        { property: "og:image", content: "/og.png" },
        { name: "twitter:card", content: "summary_large_image" },
        { title: "Zack" },
      ],
      links: [
        { rel: "stylesheet", href: styles },
        {
          rel: "preload",
          href: sans,
          as: "font",
          type: "font/woff2",
          crossOrigin: "anonymous",
        },
        { rel: "icon", href: "/favicon.svg", type: "image/svg+xml" },
        { rel: "icon", href: "/favicon.ico", sizes: "32x32" },
        {
          rel: "manifest",
          href: `/manifest.webmanifest?lang=${match.context.language}`,
        },
        { rel: "apple-touch-icon", href: "/icons/apple-touch-icon.png" },
      ],
    }),
    component: Root,
  },
);

function Root() {
  useKeyboardRoot();
  useEffect(() => bindUiSound(), []);
  const { language } = Route.useRouteContext();
  return (
    <html lang={language} suppressHydrationWarning>
      <head>
        <HeadContent />
        {/* biome-ignore lint/security/noDangerouslySetInnerHtml: static inline script, no user input */}
        <script dangerouslySetInnerHTML={{ __html: lookScript }} />
        {/* biome-ignore lint/security/noDangerouslySetInnerHtml: static inline script, no user input */}
        <script dangerouslySetInnerHTML={{ __html: railScript }} />
        {/* biome-ignore lint/security/noDangerouslySetInnerHtml: static inline script, no user input */}
        <script dangerouslySetInnerHTML={{ __html: swScript }} />
      </head>
      <body>
        {/* The app's own wallpaper: a blurred still and two slow lights. */}
        <div className="backdrop" aria-hidden="true">
          <i className="light-a" />
          <i className="light-b" />
        </div>
        <LanguageProvider language={language}>
          <TooltipProvider>
            <Outlet />
          </TooltipProvider>
          <Toaster />
        </LanguageProvider>
        <Scripts />
      </body>
    </html>
  );
}
