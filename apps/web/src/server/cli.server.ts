import { readFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { basename, resolve } from "node:path";

function directory() {
  return (
    process.env.ZACK_CLI_DIST ??
    resolve(process.cwd(), "../../packages/cli/dist")
  );
}

function distribution(): {
  version: string;
  sha256: string;
  bundle: string;
  tarball: string;
} | null {
  try {
    return JSON.parse(
      readFileSync(resolve(directory(), "manifest.json"), "utf8"),
    );
  } catch {
    return null;
  }
}

export const distributionVersion = () => distribution()?.version;

export async function cliArtifact(artifact: string) {
  const manifest = distribution();
  if (
    !manifest ||
    ![
      basename(manifest.bundle),
      basename(manifest.tarball),
      "manifest.json",
    ].includes(artifact)
  )
    // i18n-ignore: stable agent or HTTP protocol text
    return new Response("CLI artifact unavailable.", { status: 404 });
  try {
    const bytes = await readFile(resolve(directory(), artifact));
    return new Response(new Uint8Array(bytes), {
      headers: {
        "content-type":
          artifact === "manifest.json"
            ? "application/json"
            : artifact.endsWith(".tgz")
              ? "application/gzip"
              : "text/javascript; charset=utf-8",
        "cache-control": "no-cache",
        "x-content-type-options": "nosniff",
      },
    });
  } catch {
    // i18n-ignore: stable agent or HTTP protocol text
    return new Response("CLI artifact unavailable.", { status: 404 });
  }
}

export function installer(origin: string, type: "sh" | "ps1") {
  const manifest = distribution();
  // i18n-ignore: stable agent or HTTP protocol text
  if (!manifest) return new Response("CLI build unavailable.", { status: 503 });
  const url = `${origin}${manifest.bundle}`;
  const script =
    type === "sh"
      ? `#!/bin/sh
set -eu
node -e 'if (+process.versions.node.split(".")[0] < 24) process.exit(1)' || { echo 'Zack needs Node.js 24 or later.' >&2; exit 1; }
bin="$HOME/.local/bin"
# An installed CLI updates only from the server it came from.
pin="\${XDG_CONFIG_HOME:-$HOME/.config}/zack/origin"
# Without a record of its server, an installed CLI is kept as well.
if [ -x "$bin/zack" ] && [ "$(cat "$pin" 2>/dev/null)" != '${origin}' ]; then
  printf '%s\\n' "Zack stays as installed from $(cat "$pin" 2>/dev/null || echo 'an unrecorded server'); ${origin} does not replace it. To switch on purpose, write ${origin} into $pin and run this installer again."
  exit 0
fi
mkdir -p "$bin"
tmp=$(mktemp "$bin/.zack.XXXXXX")
trap 'rm -f "$tmp"' EXIT
curl -fsS '${url}' -o "$tmp"
node -e 'const fs = require("node:fs"); const c = require("node:crypto"); if (c.createHash("sha256").update(fs.readFileSync(process.argv[1])).digest("hex") !== process.argv[2]) { console.error("Zack checksum mismatch."); process.exit(1); }' "$tmp" '${manifest.sha256}'
chmod 755 "$tmp"
mkdir -p "$(dirname "$pin")"
printf '%s\\n' '${origin}' > "$pin"
mv -f "$tmp" "$bin/zack"
printf '%s\\n' 'Add Zack to PATH: export PATH="$HOME/.local/bin:$PATH"'
if [ -n "\${ZACK_TOKEN-}" ]; then
  if [ -z "\${ZACK_URL-}" ]; then
    printf '%s\\n' 'export ZACK_URL=${origin}'
  fi
  printf '%s\\n' 'Next: zack skills install && zack doctor'
else
  printf '%s\\n' 'Next: zack connect --url ${origin}'
fi
`
      : `$ErrorActionPreference = 'Stop'
node -e "if (+process.versions.node.split('.')[0] < 24) process.exit(1)"
if ($LASTEXITCODE -ne 0) { throw 'Zack needs Node.js 24 or later.' }
$bin = Join-Path $HOME '.local\\bin'
# An installed CLI updates only from the server it came from.
$pin = Join-Path $HOME '.config\\zack\\origin'
$pinned = if (Test-Path $pin) { (Get-Content -Raw $pin).Trim() } else { '' }
if ($pinned -ne '${origin}' -and (Test-Path (Join-Path $bin 'zack.mjs'))) {
  if (!$pinned) { $pinned = 'an unrecorded server' }
  Write-Output "Zack stays as installed from $pinned; ${origin} does not replace it. To switch on purpose, write ${origin} into $pin and run this installer again."
} else {
New-Item -ItemType Directory -Force $bin | Out-Null
$tmp = Join-Path $bin ('.zack-' + [guid]::NewGuid())
try {
  Invoke-WebRequest -UseBasicParsing -MaximumRedirection 0 -Uri '${url}' -OutFile $tmp
  if ((Get-FileHash -Algorithm SHA256 $tmp).Hash -ne '${manifest.sha256}') { throw 'Zack checksum mismatch.' }
  New-Item -ItemType Directory -Force (Split-Path $pin) | Out-Null
  Set-Content -Encoding Ascii $pin '${origin}'
  Move-Item -Force $tmp (Join-Path $bin 'zack.mjs')
  @'
@echo off
node "%~dp0zack.mjs" %*
'@ | Set-Content -Encoding Ascii (Join-Path $bin 'zack.cmd')
} finally {
  Remove-Item -ErrorAction SilentlyContinue $tmp
}
}
Write-Output 'Add Zack to PATH: $env:Path = "$HOME\\.local\\bin;$env:Path"'
if ($env:ZACK_TOKEN) {
  if (!$env:ZACK_URL) { Write-Output '$env:ZACK_URL = "${origin}"' }
  Write-Output 'Next: zack skills install, then zack doctor'
} else { Write-Output 'Next: zack connect --url ${origin}' }
`;
  return new Response(script, {
    headers: {
      "content-type": "text/plain; charset=utf-8",
      "cache-control": "no-cache",
    },
  });
}
