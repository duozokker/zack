import { workspaceLanguage } from "@zack/core";
import { isLanguage, type Language, resolveLanguage, t } from "@zack/i18n";
import { sessionIdentity } from "./auth.server";
import { getRuntime } from "./runtime.server";

function cookieValue(cookieHeader: string | null, name: string): string | null {
  if (!cookieHeader) return null;
  const match = new RegExp(`(?:^|;\\s*)${name}=([^;]+)`).exec(cookieHeader);
  return match?.[1] ?? null;
}

export async function manifestLanguage(request?: Request): Promise<Language> {
  if (!request) return "en";
  let asked: string | null = null;
  try {
    asked = new URL(request.url).searchParams.get("lang");
  } catch {
    // Ignore malformed URLs.
  }
  const cookie = request.headers.get("cookie");
  const forced = isLanguage(asked)
    ? asked
    : asked === "auto"
      ? null
      : cookieValue(cookie, "zack_lang_force");
  let own: string | null | undefined;
  let workspace: string | undefined;
  try {
    if (cookie) {
      const identity = await sessionIdentity(request.headers, false, true);
      if (identity) {
        own = identity.actor.language;
        workspace = await workspaceLanguage((await getRuntime()).db);
      }
    }
  } catch {
    // Not signed in or runtime unavailable: fall back to cookie / Accept-Language.
  }
  return resolveLanguage({
    forced,
    own,
    workspace,
    browser:
      cookieValue(cookie, "zack_lang") ??
      request.headers.get("accept-language"),
  });
}

export function buildWebManifest(language: Language) {
  return {
    name: "Zack",
    short_name: "Zack",
    description: t(language, "root.tagline"),
    id: "/",
    start_url: "/",
    scope: "/",
    display: "standalone",
    orientation: "any",
    lang: language,
    dir: "ltr",
    theme_color: "#04050b",
    background_color: "#04050b",
    icons: [
      {
        src: "/icons/icon-192.png",
        sizes: "192x192",
        type: "image/png",
        purpose: "any",
      },
      {
        src: "/icons/icon-512.png",
        sizes: "512x512",
        type: "image/png",
        purpose: "any",
      },
      {
        src: "/icons/icon-maskable-512.png",
        sizes: "512x512",
        type: "image/png",
        purpose: "maskable",
      },
    ],
    shortcuts: [
      {
        name: t(language, "nav.today"),
        url: "/",
        icons: [{ src: "/icons/icon-192.png", sizes: "192x192" }],
      },
      {
        name: t(language, "nav.inbox"),
        url: "/inbox",
        icons: [{ src: "/icons/icon-192.png", sizes: "192x192" }],
      },
    ],
  };
}

export async function webManifestResponse(request?: Request) {
  const language = await manifestLanguage(request);
  return new Response(
    `${JSON.stringify(buildWebManifest(language), null, 2)}\n`,
    {
      status: 200,
      headers: {
        "content-type": "application/manifest+json; charset=utf-8",
        "cache-control": "private, no-cache",
        // i18n-ignore: HTTP header value
        vary: "Cookie, Accept-Language",
      },
    },
  );
}
