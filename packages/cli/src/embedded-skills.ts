import { skillSetBundle } from "@zack/core";
import { embeddedVersion } from "./embedded.ts";

// Replaced at CLI build time by packages/cli/build.ts with the static bundle.
// The CLI installs only skill files it carries itself, never remote skill text.
export const embeddedSkillSet = skillSetBundle(embeddedVersion);
