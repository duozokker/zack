import { realpathSync, unlinkSync as unlinkSyncRaw } from "node:fs";
import * as fs from "node:fs/promises";
import {
  basename,
  dirname,
  isAbsolute,
  join,
  relative,
  resolve,
} from "node:path";

/**
 * The CLI's only door to change the filesystem: every write, mkdir, rename
 * and removal below a home directory (skills and their ledger, harness
 * files, hooks, config, caches, the runner's files, the CLI update) and
 * everywhere else goes through these functions, so the guard below sees each
 * one. home-fs.test.ts fails when another file imports a mutating fs call.
 *
 * Outside tests nothing changes. Zack's vitest configuration sets
 * ZACK_TEST_HOME for the whole test process (not vi.stubEnv, which
 * unstubAllEnvs can take away mid-flight) to a fresh directory outside the
 * real home; then a change whose resolved destination is not inside it is
 * refused.
 */
export function guardHomeWrite(target: unknown) {
  const testHome = process.env.ZACK_TEST_HOME;
  if (!testHome) return;
  if (typeof target !== "string" && !(target instanceof URL)) return;
  const root = realDestination(testHome);
  const path = realDestination(
    target instanceof URL ? new URL(target).pathname : target,
  );
  const rel = relative(root, path);
  if (rel === "" || (!rel.startsWith("..") && !isAbsolute(rel))) return;
  throw new Error(
    `Zack refuses to change ${path} under test: it is outside ZACK_TEST_HOME (${root}).`,
  );
}

/** The real path a change would land on: its deepest existing ancestor's. */
function realDestination(path: string) {
  let current = resolve(path);
  const rest: string[] = [];
  for (;;) {
    try {
      return join(realpathSync(current), ...rest.reverse());
    } catch {
      const parent = dirname(current);
      if (parent === current) return resolve(path);
      rest.push(basename(current));
      current = parent;
    }
  }
}

// biome-ignore lint/suspicious/noExplicitAny: wraps fs functions of every shape
type Fn = (...args: any[]) => any;
/** `fn`, refusing first when an argument at `at` is outside the test home. */
const guarded = <F extends Fn>(fn: F, at: readonly number[] = [0]) =>
  ((...args: Parameters<F>) => {
    for (const index of at) guardHomeWrite(args[index]);
    return fn(...args);
  }) as F;

export const writeFile = guarded(fs.writeFile);
export const appendFile = guarded(fs.appendFile);
export const mkdir = guarded(fs.mkdir);
export const mkdtemp = guarded(fs.mkdtemp);
export const rename = guarded(fs.rename, [0, 1]);
export const rm = guarded(fs.rm);
export const rmdir = guarded(fs.rmdir);
export const unlink = guarded(fs.unlink);
export const unlinkSync = guarded(unlinkSyncRaw);
export const link = guarded(fs.link, [1]);
export const symlink = guarded(fs.symlink, [1]);
export const chmod = guarded(fs.chmod);
export const copyFile = guarded(fs.copyFile, [1]);
export const cp = guarded(fs.cp, [1]);
/** fs.open, guarded when the flags write, create or append. */
export const open = ((
  path: Parameters<typeof fs.open>[0],
  flags?: Parameters<typeof fs.open>[1],
  mode?: Parameters<typeof fs.open>[2],
) => {
  if (flags !== undefined && (typeof flags === "number" || /[wa+]/.test(flags)))
    guardHomeWrite(path);
  return fs.open(path, flags, mode);
}) as typeof fs.open;
