import { reportedVersion, versionLabel, zackVersion } from "@zack/core/version";

/** Set by vite.config.ts from the commit this build was made from. */
declare const __ZACK_COMMIT__: string | undefined;

export const buildCommit =
  typeof __ZACK_COMMIT__ === "string"
    ? __ZACK_COMMIT__.slice(0, 7).toLowerCase()
    : "";

export { zackVersion };

/** "0.5.0 · abc1234": what a person quotes when they report a problem. */
export const buildLabel = versionLabel(
  reportedVersion(zackVersion, buildCommit),
);
