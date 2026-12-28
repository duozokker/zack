#!/usr/bin/env bash
# Turns built binaries into what people download. Runs on the system it packages for.
#
#   scripts/desktop/package.sh macos   <zack-app> <zack>       Zack.dmg, Zack-macos.zip
#   scripts/desktop/package.sh windows <zack-app.exe> <zack.exe>  Zack-windows-x64-setup.exe, .zip
#   scripts/desktop/package.sh linux   <zack-app> <zack>       Zack-linux-x64.tar.gz, .tar.zst, .AppImage
#
# Files land in dist/. Needs `rune` (rune-cli of the pinned revision) on PATH, on macOS also
# dmgbuild, on Linux appimagetool and desktop-file-utils for the AppImage.
#
# macOS signs with APPLE_SIGN_IDENTITY, or ad hoc without it. With APPLE_NOTARY_KEY (a file),
# APPLE_NOTARY_KEY_ID and APPLE_NOTARY_ISSUER_ID it also notarizes and staples.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
system=${1:?macos, windows or linux} app=${2:?path of zack-app}
crate=crates/zack-app
assets=$crate/assets
dist=${DIST:-dist}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$dist"

bundle() {
  rune bundle --manifest-path "$crate/Cargo.toml" --bin-path "$app" --out-dir "$work/out" "$@"
}

case $system in
macos)
  cli=${3:?path of zack}
  identity=${APPLE_SIGN_IDENTITY:--}
  # The command line tool is signed first. Signing the app seals it.
  sign=(codesign --force --sign "$identity")
  if [ "$identity" != - ]; then sign+=(--options runtime --timestamp); fi
  cp "$cli" "$work/zack"
  "${sign[@]}" --identifier io.github.duozokker.zack.cli "$work/zack"
  notarize=()
  if [ -n "${APPLE_NOTARY_KEY:-}" ]; then notarize=(--notarize); fi
  bundle --format app --icon "$assets/icon/zack.icns" --resource "$work/zack:bin/zack" \
    --category public.app-category.productivity --sign-identity "$identity" ${notarize[@]+"${notarize[@]}"}
  zack=$work/out/Zack.app
  codesign --verify --deep --strict "$zack"
  ditto -c -k --sequesterRsrc --keepParent "$zack" "$dist/Zack-macos.zip"
  # An update needs the zip only.
  [ -z "${NO_DMG:-}" ] || exit 0
  APP="$zack" ASSETS="$assets/icon" dmgbuild -s scripts/desktop/dmg.py Zack "$dist/Zack.dmg"
  "${sign[@]}" "$dist/Zack.dmg"
  if [ -n "${APPLE_NOTARY_KEY:-}" ]; then
    xcrun notarytool submit "$dist/Zack.dmg" --wait --key "$APPLE_NOTARY_KEY" \
      --key-id "$APPLE_NOTARY_KEY_ID" --issuer "$APPLE_NOTARY_ISSUER_ID"
    xcrun stapler staple "$dist/Zack.dmg"
  fi
  ;;
windows)
  # The command lies beside the app. The folder is on the search path of whoever installs it.
  # Below the repository, or the shell turns `/tmp/a:b` into a list of two paths.
  cli=${3:?path of zack.exe, from the root of the repository}
  bundle --format win-zip,win-setup --icon "$assets/icon/zack.ico" --resource "$cli:zack.exe" \
    --resource "$assets/icon/notification-icon.png:notification-icon.png"
  # The setup is the app with the package behind it. This word tells it so, also when the end is missing.
  setup=$dist/Zack-windows-x64-setup.exe
  LC_ALL=C sed -b 's/zack-app is: app/zack-app is: set/' "$work"/out/*setup*.exe > "$setup"
  LC_ALL=C grep -qa 'zack-app is: set' "$setup"
  cp "$work"/out/*.zip "$dist/Zack-windows-x64.zip"
  ;;
linux)
  cli=${3:?path of zack}
  id=io.github.duozokker.zack
  bundle --format linux-dir --category "Office;ProjectManagement"
  # The layout `zack-app --install-linux` copies: bin, share. It also works from any folder as it is.
  dir=$work/Zack
  mkdir -p "$dir"
  mv "$work"/out/*-linux-*/usr/* "$dir/"
  cp "$cli" "$dir/bin/zack"
  mkdir -p "$dir/share/icons"
  cp -R "$assets/icon/hicolor" "$dir/share/icons/hicolor"
  entry=$dir/share/applications/$id.desktop
  sed -i '/^Icon=/d; /^Name=/a Icon=zack-app' "$entry"
  chmod 755 "$dir"/bin/*
  pack=(tar --owner=0 --group=0 --sort=name)
  "${pack[@]}" -C "$work" -czf "$dist/Zack-linux-x64.tar.gz" Zack
  # The updater unpacks this one and expects bin/ at its top.
  "${pack[@]}" -C "$dir" --zstd -cf "$dist/Zack-linux-x64.tar.zst" bin share
  if command -v appimagetool >/dev/null; then
    tree=$work/Zack.AppDir
    mkdir -p "$tree"
    cp -R "$dir" "$tree/usr"
    cp "$entry" "$tree/"
    cp "$assets/icon/hicolor/256x256/apps/zack-app.png" "$tree/"
    ln -s zack-app.png "$tree/.DirIcon"
    ln -s usr/bin/zack-app "$tree/AppRun"
    # Without a runtime of its own, appimagetool downloads whatever is newest.
    ARCH=x86_64 appimagetool --no-appstream ${APPIMAGE_RUNTIME:+--runtime-file "$APPIMAGE_RUNTIME"} \
      "$tree" "$dist/Zack-linux-x64.AppImage"
  else
    echo "appimagetool is not installed, no AppImage" >&2
  fi
  ;;
*)
  echo "unknown system: $system" >&2
  exit 2
  ;;
esac
ls -l "$dist"
