#!/usr/bin/env bash
# Build the universal Mac archive on an x86_64 Linux host with rustup.
set -euo pipefail

if [[ $# != 1 || $(uname -s -m) != 'Linux x86_64' ]]; then
  echo "Usage on x86_64 Linux: $0 OUTPUT_DIRECTORY" >&2
  exit 2
fi

desktop=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
output=$(realpath -m -- "$1")
cache=${ZACK_MAC_TOOL_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/zack/macos-cross}
mkdir -p -- "$cache"
cache=$(realpath -- "$cache")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

# Cache only the archives. Check every cache hit before unpacking it in isolation.
fetch() {
  local name=${1##*/} url=$1 checksum=$2 destination=$3
  local archive="$cache/$name" download
  if [[ ! -f "$archive" ]] || ! printf '%s  %s\n' "$checksum" "$archive" | sha256sum --status -c; then
    download=$(mktemp "$cache/download.XXXXXX")
    if ! curl --fail --silent --show-error --location --retry 3 "$url" -o "$download" ||
       ! printf '%s  %s\n' "$checksum" "$download" | sha256sum -c; then
      rm -f -- "$download"
      return 1
    fi
    mv -f -- "$download" "$archive"
  fi
  mkdir -- "$work/$destination"
  python3 - "$archive" "$work/$destination" <<'PY'
import sys
import tarfile

with tarfile.open(sys.argv[1]) as archive:
    archive.extractall(sys.argv[2], filter="data")
PY
}

fetch https://github.com/joseluisq/macosx-sdks/releases/download/15.5/MacOSX15.5.sdk.tar.xz \
  c15cf0f3f17d714d1aa5a642da8e118db53d79429eb015771ba816aa7c6c1cbd sdk
fetch https://ziglang.org/download/0.15.2/zig-x86_64-linux-0.15.2.tar.xz \
  02aa270f183da276e5b5920b1dac44a63f1a49e55050ebde3aecc9eb82f93239 zig
fetch https://github.com/rust-cross/cargo-zigbuild/releases/download/v0.24.1/cargo-zigbuild-x86_64-unknown-linux-musl.tar.xz \
  f09b180a517af0e4dd4bffc921bb88e5ab705452a9dd948c61e489b3020c68c2 zigbuild
fetch https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign/0.29.0/apple-codesign-0.29.0-x86_64-unknown-linux-musl.tar.gz \
  dbe85cedd8ee4217b64e9a0e4c2aef92ab8bcaaa41f20bde99781ff02e600002 codesign

export SDKROOT="$work/sdk/MacOSX15.5.sdk"
export MACOSX_DEPLOYMENT_TARGET=13.0
export CARGO_TARGET_DIR
CARGO_TARGET_DIR=$(realpath -m -- "${CARGO_TARGET_DIR:-$work/target}")
export CARGO_ZIGBUILD_CACHE_DIR="$work/zigbuild-cache"
export ZIG_GLOBAL_CACHE_DIR="$work/zig-cache"
export PATH="$work/zig/zig-x86_64-linux-0.15.2:$work/zigbuild/cargo-zigbuild-x86_64-unknown-linux-musl:$work/codesign/apple-codesign-0.29.0-x86_64-unknown-linux-musl:$PATH"
rust_version=${RUST_VERSION:-1.100.1}

cd -- "$desktop"
rustup toolchain install "$rust_version" --profile minimal --target aarch64-apple-darwin,x86_64-apple-darwin
cargo +"$rust_version" zigbuild --locked --release --target universal2-apple-darwin
python3 -B scripts/package.py package macos-universal "$output" \
  "$CARGO_TARGET_DIR/universal2-apple-darwin/release/zack-desktop"
