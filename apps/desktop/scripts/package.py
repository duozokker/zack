#!/usr/bin/env python3
"""Package a native build and write its release manifest fragment."""
import argparse
from datetime import datetime, timezone
from hashlib import file_digest
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile

from mac_archive import NOTICES, validate_archive

ROOT = Path(__file__).resolve().parents[1]
WORKSPACE = ROOT.parents[1]
ICON = ROOT / "assets/icon/icon-512.png"
# The app's identifier. Keep it equal to APP_ID in src/main.rs.
APP_ID = "io.github.duozokker.zack"
# Apple's grid: the glass body at 824 of 1024 pixels, so the Dock shows it at the system's size.
MAC_ICON = ROOT / "assets/icon/macos-1024.png"
PLATFORMS = ("linux-x64", "macos-universal", "windows-x64")
NOTICE_SOURCES = dict(zip(NOTICES, (
    WORKSPACE / "LICENSE",
    ROOT / "THIRD_PARTY_NOTICES.txt",
    ROOT / "assets/fonts/OFL-GeistMono.txt",
    ROOT / "assets/fonts/OFL-InstrumentSans.txt",
)))


def run(*args):
    subprocess.run(args, check=True)


def mac_bundle_identity(version, commit, update_version):
    return {
        "CFBundleIdentifier": APP_ID,
        "CFBundleExecutable": "zack-desktop",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": os.environ.get("GITHUB_RUN_NUMBER", "1"),
        "ZackCommit": commit,
        "ZackUpdateVersion": update_version,
        "ZackRun": os.environ.get("GITHUB_RUN_ID", "local"),
        "ZackRunAttempt": os.environ.get("GITHUB_RUN_ATTEMPT", "1"),
    }


def verify_adhoc_macho(executable):
    command = ["rcodesign", "verify", "--config-file", "/dev/null", executable]
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if result.returncode == 0:
        return
    # rcodesign 0.29.0 verifies both CodeDirectories but tries to parse the
    # empty CMS slot in each ad-hoc signature. Apple codesign emits it too.
    diagnostics = [line for line in result.stdout.splitlines() if not line.startswith("(the verify command")]
    if result.returncode == 1 and diagnostics == [
        "@0: CMS error: missing further values (at position 0)",
        "@1: CMS error: missing further values (at position 0)",
        "Error: problems reported during verification",
    ]:
        print("rcodesign checked both slices and reported only the expected empty ad-hoc CMS slots.")
        return
    raise SystemExit(f"rcodesign verification failed:\n{result.stdout}")


def macos_zip(archive, binaries, identity, work):
    bundle = work / "Zack.app"
    contents = bundle / "Contents"
    executable = contents / "MacOS/zack-desktop"
    executable.parent.mkdir(parents=True)
    resources = contents / "Resources"
    resources.mkdir()
    for name, source in NOTICE_SOURCES.items():
        shutil.copyfile(source, resources / name)
    cross_build = sys.platform == "linux"
    if cross_build:
        shutil.copyfile(binaries[0], executable)
        # ICNS supports PNG payloads. ic10 is the 512pt @2x representation.
        png = MAC_ICON.read_bytes()
        (resources / "Zack.icns").write_bytes(
            struct.pack(">4sI4sI", b"icns", len(png) + 16, b"ic10", len(png) + 8) + png
        )
    else:
        run("lipo", "-create", *binaries, "-output", executable)
        run("lipo", executable, "-verify_arch", "arm64", "x86_64")
        iconset = work / "Zack.iconset"
        iconset.mkdir()
        for points in (16, 32, 128, 256, 512):
            for factor, suffix in ((1, ""), (2, "@2x")):
                pixels = str(points * factor)
                run("sips", "-z", pixels, pixels, MAC_ICON, "--out",
                    iconset / f"icon_{points}x{points}{suffix}.png")
        run("iconutil", "-c", "icns", iconset, "-o", resources / "Zack.icns")
    executable.chmod(0o755)
    with (contents / "Info.plist").open("wb") as file:
        plistlib.dump({
            **identity,
            "CFBundleName": "Zack",
            "CFBundleDisplayName": "Zack",
            "CFBundleIconFile": "Zack.icns",
            "CFBundleURLTypes": [{
                "CFBundleURLName": APP_ID,
                "CFBundleURLSchemes": ["zack"],
            }],
            "LSMinimumSystemVersion": "13.0",
            "NSHighResolutionCapable": True,
            "NSMicrophoneUsageDescription": "Zack braucht Zugriff auf dein Mikrofon, damit du Sprachnotizen aufnehmen kannst.",
        }, file)
    if cross_build:
        run("rcodesign", "sign", "--config-file", "/dev/null", bundle)
        verify_adhoc_macho(executable)
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED, allowZip64=False) as zipped:
            for path in (bundle, *sorted(bundle.rglob("*"))):
                zipped.write(path, path.relative_to(work))
    else:
        run("codesign", "--force", "--sign", "-", bundle)
        run("codesign", "--verify", "--strict", bundle)
        run("ditto", "-c", "-k", "--keepParent", bundle, archive)


def metadata():
    version = json.loads((WORKSPACE / "package.json").read_text())["version"]
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise SystemExit("Invalid desktop release version")
    with (ROOT / "Cargo.toml").open("rb") as file:
        if tomllib.load(file)["package"]["version"] != version:
            raise SystemExit("Desktop Cargo version differs from the product version")
    commit = subprocess.check_output(
        ["git", "-C", str(WORKSPACE), "rev-parse", "HEAD"], text=True
    ).strip()
    return version, commit


def build_env(_args):
    _, commit = metadata()
    with Path(os.environ["GITHUB_ENV"]).open("a") as file:
        file.write(f"ZACK_DESKTOP_VERSION=0.1.{os.environ['GITHUB_RUN_NUMBER']}\n")
        file.write(f"ZACK_DESKTOP_COMMIT={commit}\n")


def package(args):
    version, commit = metadata()
    update_version = os.environ.get("ZACK_DESKTOP_VERSION", version)
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", update_version):
        raise SystemExit("Invalid desktop updater version")
    run_id = os.environ.get("GITHUB_RUN_ID", "local")
    attempt = os.environ.get("GITHUB_RUN_ATTEMPT", "1")
    args.output.mkdir(parents=True, exist_ok=True)
    extension = "tar.gz" if args.platform == "linux-x64" else "zip"
    archive = args.output.resolve() / f"Zack-{update_version}-{run_id}-{attempt}-{args.platform}.{extension}"
    if args.platform == "macos-universal":
        identity = mac_bundle_identity(version, commit, update_version)
        with tempfile.TemporaryDirectory() as work:
            macos_zip(archive, args.binary, identity, Path(work))
        validate_archive(archive, identity)
    elif args.platform == "linux-x64":
        with tarfile.open(archive, "w:gz") as tar:
            tar.add(args.binary[0], "Zack/zack-desktop")
            tar.add(ICON, f"Zack/{APP_ID}.png")
            tar.add(ROOT / f"scripts/{APP_ID}.desktop", f"Zack/{APP_ID}.desktop")
            for name, source in NOTICE_SOURCES.items():
                tar.add(source, f"Zack/{name}")
    else:
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as zipped:
            zipped.write(args.binary[0], "Zack/Zack.exe")
            for name, source in NOTICE_SOURCES.items():
                zipped.write(source, f"Zack/{name}")
    write_manifest(args.platform, archive, update_version, version, commit)


def write_manifest(platform, archive, update_version, version, commit):
    with archive.open("rb") as file:
        digest = file_digest(file, "sha256").hexdigest()
    manifest = {
        "version": update_version,
        "productVersion": version,
        "commit": commit,
        "date": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "platforms": {platform: {
            "file": archive.name, "size": archive.stat().st_size, "sha256": digest,
        }},
    }
    (archive.parent / "latest.json").write_text(json.dumps(manifest, indent=2) + "\n")


def sign(output):
    """Sign the exact version, platform and byte identity that the native app checks."""
    key = os.environ.get("ZACK_UPDATE_PRIVATE_KEY")
    public = os.environ.get("ZACK_UPDATE_PUBLIC_KEY", "")
    if not key or not re.fullmatch(r"[a-f0-9]{64}", public):
        raise SystemExit("Configure ZACK_UPDATE_PRIVATE_KEY and ZACK_UPDATE_PUBLIC_KEY before publishing.")
    path = output / "latest.json"
    manifest = json.loads(path.read_text())
    with tempfile.TemporaryDirectory() as work:
        private = Path(work) / "key.pem"
        private.touch(mode=0o600)
        private.write_text(key)
        der = subprocess.check_output(["openssl", "pkey", "-in", private, "-pubout", "-outform", "DER"])
        if der != bytes.fromhex("302a300506032b6570032100" + public):
            raise SystemExit("The Ed25519 public key and release secret do not match.")
        message = Path(work) / "message"
        for platform, item in manifest["platforms"].items():
            archive = output / item["file"]
            with archive.open("rb") as file:
                checksum = file_digest(file, "sha256").hexdigest()
            if archive.stat().st_size != item["size"] or checksum != item["sha256"]:
                raise SystemExit(f"Archive differs from manifest: {platform}")
            message.write_bytes("\n".join(("Zack desktop update v1", platform, manifest["version"],
                                           item["file"], str(item["size"]), checksum, "")).encode("ascii"))
            signature = subprocess.check_output(
                ["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", private, "-in", message])
            if len(signature) != 64:
                raise SystemExit("Expected an Ed25519 signature.")
            item["signature"] = signature.hex()
    path.write_text(json.dumps(manifest, indent=2) + "\n")


def update_version(value):
    return tuple(map(int, value.split(".")))


def previous_release(aws, bucket, path):
    result = subprocess.run(
        [*aws, "s3api", "get-object", "--bucket", bucket, "--key", "latest.json", str(path)],
        capture_output=True, text=True,
    )
    if result.returncode == 0:
        return json.loads(path.read_text()), ["--if-match", json.loads(result.stdout)["ETag"]]
    if "(NoSuchKey)" in result.stderr or "(404)" in result.stderr:
        return {"platforms": {}}, ["--if-none-match", "*"]
    raise SystemExit(f"Unable to read the current release pointer: {result.stderr}")


def bucket_client():
    for key in ("R2_ACCOUNT_ID", "R2_BUCKET", "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"):
        if not os.environ.get(key):
            raise SystemExit(f"Configure {key} before publishing")
    endpoint = f"https://{os.environ['R2_ACCOUNT_ID']}.r2.cloudflarestorage.com"
    bucket = os.environ["R2_BUCKET"]
    return ["aws", "--endpoint-url", endpoint, "--no-cli-pager"], bucket


def publish(args):
    if (os.environ.get("GITHUB_REF") != "refs/heads/main" or
            os.environ.get("GITHUB_EVENT_NAME") not in ("push", "workflow_dispatch")):
        raise SystemExit("Desktop publishing requires main")
    aws, bucket = bucket_client()
    pointer = args.output / "latest.json"
    manifest = json.loads(pointer.read_text())
    product_version, commit = metadata()
    version = f"0.1.{os.environ['GITHUB_RUN_NUMBER']}"
    if (manifest["productVersion"] != product_version or manifest["commit"] != commit
            or manifest["version"] != version or len(manifest["platforms"]) != 1):
        raise SystemExit("Expected one desktop archive from this checkout and run.")
    platform, entry = next(iter(manifest["platforms"].items()))
    suffix = "tar.gz" if platform == "linux-x64" else "zip"
    name = f"Zack-{version}-{os.environ['GITHUB_RUN_ID']}-{os.environ['GITHUB_RUN_ATTEMPT']}-{platform}.{suffix}"
    if platform not in PLATFORMS or entry["file"] != name:
        raise SystemExit("Unexpected desktop release archive name.")
    sign(args.output)
    entry = json.loads(pointer.read_text())["platforms"][platform]
    entry.update(version=version, productVersion=product_version, commit=commit, date=manifest["date"])

    # An unreferenced archive is harmless. Only expose it after the upload finishes.
    run(*aws, "s3", "cp", str(args.output / name), f"s3://{bucket}/{name}",
        "--cache-control", "public, max-age=31536000, immutable",
        "--content-disposition", f'attachment; filename="{name}"')
    with tempfile.TemporaryDirectory() as work:
        previous = Path(work) / "previous.json"
        combined = Path(work) / "latest.json"
        for _ in range(10):
            current, condition = previous_release(aws, bucket, previous)
            platforms = {
                kind: {
                    **{key: current[key] for key in ("version", "productVersion", "date", "commit")
                       if key in current},
                    **item,
                }
                for kind, item in current["platforms"].items()
            }
            existing = platforms.get(platform)
            if existing and update_version(existing["version"]) >= update_version(version):
                print(f"{platform} already has build {existing['version']}")
                return
            if existing and existing.get("commit"):
                run("git", "-C", str(WORKSPACE), "merge-base", "--is-ancestor", existing["commit"], commit)
            platforms[platform] = entry
            combined.write_text(json.dumps({"platforms": platforms}, indent=2) + "\n")
            result = subprocess.run(
                [*aws, "s3api", "put-object", "--bucket", bucket, "--key", "latest.json",
                 "--body", str(combined), "--content-type", "application/json",
                 "--cache-control", "no-cache", *condition],
                capture_output=True, text=True,
            )
            if result.returncode == 0:
                print(f"Published {platform} {product_version} ({version}).")
                return
            if "(PreconditionFailed)" not in result.stderr and "(ConditionalRequestConflict)" not in result.stderr:
                raise SystemExit(f"Unable to update the release pointer: {result.stderr}")
        raise SystemExit("Release pointer kept changing; retry the release job.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    build = commands.add_parser("package")
    build.add_argument("platform", choices=PLATFORMS)
    build.add_argument("output", type=Path)
    build.add_argument("binary", nargs="+", type=Path)
    environment = commands.add_parser("build-env")
    signer = commands.add_parser("sign")
    signer.add_argument("output", type=Path)
    upload = commands.add_parser("publish")
    upload.add_argument("output", type=Path)
    args = parser.parse_args()
    if args.command == "package":
        count = 2 if args.platform == "macos-universal" and sys.platform != "linux" else 1
        if len(args.binary) != count:
            parser.error(f"{args.platform} needs {count} binaries")
        package(args)
    elif args.command == "build-env":
        build_env(args)
    elif args.command == "sign":
        sign(args.output)
    else:
        publish(args)


if __name__ == "__main__":
    main()
