import { readFileSync } from "node:fs";
import { zackVersion } from "@zack/core/mcp";

export { manifest as embeddedManifest } from "@zack/core";

// The build replaces this module. Source invocations in development report
// the same version as the locally served artifact, when one has been built.
function localVersion(): string {
  try {
    const { version } = JSON.parse(
      readFileSync(new URL("../dist/manifest.json", import.meta.url), "utf8"),
    );
    return typeof version === "string" ? version : zackVersion;
  } catch {
    return zackVersion;
  }
}

export const embeddedVersion = localVersion();
