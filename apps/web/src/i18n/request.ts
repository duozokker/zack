import { createIsomorphicFn, createServerOnlyFn } from "@tanstack/react-start";
import {
  deleteCookie,
  getCookie,
  getRequestHeaders,
  getRequestUrl,
  setCookie,
} from "@tanstack/react-start/server";
import { workspaceLanguage } from "@zack/core";
import { isLanguage, type Language, resolveLanguage } from "@zack/i18n";
import { sessionIdentity } from "../server/auth.server";
import { getRuntime } from "../server/runtime.server";
import { documentLanguage } from "./index";

/**
 * The language of this request, in this order: `?lang=xx` (kept in a cookie
 * so a screenshot script can walk the app in one language; `?lang=auto`
 * forgets it), the person's own choice, the workspace default, the language
 * the browser last used here, the browser's `Accept-Language`, English.
 */
const resolveOnServer = createServerOnlyFn(async (): Promise<Language> => {
  const url = getRequestUrl();
  const asked = url.searchParams.get("lang");
  if (asked === "auto") deleteCookie("zack_lang_force", { path: "/" });
  else if (isLanguage(asked))
    setCookie("zack_lang_force", asked, { path: "/", sameSite: "lax" });
  let own: string | null | undefined;
  let workspace: string | undefined;
  try {
    const headers = getRequestHeaders();
    if (headers.get("cookie")) {
      const identity = await sessionIdentity(headers, false, true);
      if (identity) {
        own = identity.actor.language;
        workspace = await workspaceLanguage((await getRuntime()).db);
      }
    }
  } catch {
    // Not signed in, or the database is not ready: fall through to the browser.
  }
  return readLanguage(own, workspace, asked);
});

export const requestLanguage = createIsomorphicFn()
  .server(() => resolveOnServer())
  .client(() => documentLanguage());

export const readLanguage = createServerOnlyFn(
  (
    own?: string | null,
    workspace?: string,
    asked = getRequestUrl().searchParams.get("lang"),
  ): Language =>
    resolveLanguage({
      forced: isLanguage(asked)
        ? asked
        : asked === "auto"
          ? null
          : getCookie("zack_lang_force"),
      own,
      workspace,
      browser:
        getCookie("zack_lang") ?? getRequestHeaders().get("accept-language"),
    }),
);
