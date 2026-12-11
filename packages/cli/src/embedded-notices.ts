import { readFileSync } from "node:fs";

// The build replaces this module with Zack's licence and the notices of every
// package bundled into zack.mjs (`zack --licenses` prints them). From a
// checkout the licence is read from the repository.
function fromCheckout(): string {
  try {
    return `${readFileSync(new URL("../../../LICENSE", import.meta.url), "utf8")}
Running from a checkout: the notices of the JavaScript packages are in
apps/web/public/third-party-notices.txt.
`;
  } catch {
    return "Zack is MIT-licensed; see LICENSE in the repository.\n";
  }
}

export const embeddedNotices = fromCheckout();
