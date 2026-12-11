import root from "../../../package.json" with { type: "json" };

/** The product version: the `version` in the root package.json, nowhere else. */
export const zackVersion: string = root.version;

/**
 * Split a reported version such as "0.5.0+git.abcdef012345" into the number
 * and a seven character commit. The commit is empty when the build has none.
 */
export function parseVersion(reported: string) {
  const [version = reported, build = ""] = reported.split("+");
  const commit = /^git\.([a-f0-9]{7,})$/i.exec(build)?.[1]?.slice(0, 7) ?? "";
  return { version, commit };
}

/** Join a version and a commit the way the builds report them. */
export function reportedVersion(version: string, commit: string) {
  return commit ? `${version}+git.${commit}` : version;
}

/** "0.5.0 · abcdef0", or just the number when there is no commit. */
export function versionLabel(reported: string) {
  const { version, commit } = parseVersion(reported);
  return commit ? `${version} · ${commit}` : version;
}
