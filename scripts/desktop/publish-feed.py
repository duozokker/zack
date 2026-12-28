#!/usr/bin/env python3
"""Puts the signed feed of a published release where installed apps look, and proves it is there.

  publish-feed.py <v2-desktop-X.Y.Z>            verify, switch, read back
  publish-feed.py --check <X.Y.Z>               only read what installed apps read. Needs no rights
  publish-feed.py --verify <folder> <tag>       is latest.json in this folder right for these files?
  publish-feed.py --targets <folder> <tag>      the arguments rune-update-sign needs for them

Installed apps keep their address for good. It belongs to one release of its own, CHANNEL below, so no
other release can take it over, whatever GitHub calls "Latest". Needs gh and openssl.
"""
import base64
import hashlib
import importlib.util
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
CHANNEL = "app-updates"
# Every kind of installation, and the file it updates from.
FILES = {
    "darwin-aarch64": "Zack-macos.zip",
    "darwin-x86_64": "Zack-macos.zip",
    "linux-x86_64-zst": "Zack-linux-x64.tar.zst",
    "linux-x86_64-appimage": "Zack-linux-x64.AppImage",
}
# desktop-release.yml writes this into the notes of a release that was built without the update key.
MANUAL = "This version does not update itself."
LIVE, NEXT, OLD = "latest.json", "latest.next.json", "latest.old.json"


def die(text):
    raise SystemExit(f"publish-feed: {text}")


def key_module():
    spec = importlib.util.spec_from_file_location("update_key", HERE / "update-key.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def address():
    """Where the app looks, from the app."""
    source = (HERE / "../../crates/zack-app/src/platform/update.rs").read_text()
    found = re.search(r'^const FEED: &str = "(.*)";$', source, re.M) or die("No address in platform/update.rs.")
    feed = os.environ.get("FEED", found[1])
    want = f"https://github.com/{os.environ.get('GH_REPO', 'duozokker/zack')}/releases/download/{CHANNEL}/{LIVE}"
    if feed != want and not feed.startswith("http://127.0.0.1:"):
        die(f"The app looks at {feed}, which is not {want}.")
    return feed


def downloads(tag):
    return f"{address().removesuffix(f'/{CHANNEL}/{LIVE}')}/{tag}"


def version_of(tag):
    found = re.fullmatch(r"v2-desktop-(\d+\.\d+\.\d+)", tag) or die(f"{tag} is no release of the v2 desktop app.")
    return found[1]


def order(version):
    return tuple(int(n) for n in version.split("."))


# ── What a feed says ──────────────────────────────────────────────────────


def signed(feed, target, meta):
    """The bytes rune-update signs for one target."""
    fields = ["rune-update-v1", "target", feed["app"], feed["artifact"], feed["channel"], str(feed["sequence"]),
              feed["release"]["version"], target, str(meta["size"]), "sha256:" + meta["sha256"]]
    return "".join(f + "\0" for f in fields).encode()


def signature_holds(message, signature):
    key = key_module().pinned(os.environ.get("ZACK_UPDATE_KEY_FILE", HERE / "update-key.pub"))
    if key is None:
        die("scripts/desktop/update-key.pub has no key, so no app can trust a feed.")
    with tempfile.TemporaryDirectory() as d:
        d = pathlib.Path(d)
        (d / "key").write_bytes(bytes.fromhex("302a300506032b6570032100") + key)
        (d / "message").write_bytes(message)
        (d / "signature").write_bytes(base64.b64decode(signature))
        done = subprocess.run(["openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER", "-inkey",
                               d / "key", "-in", d / "message", "-sigfile", d / "signature"], capture_output=True)
    return done.returncode == 0


def read(data, whose):
    """A feed of this app, for every kind of installation, signed with the key installed apps trust."""
    try:
        feed = json.loads(data)
        if (feed["app"], feed["artifact"], feed["channel"]) != ("zack", "desktop", "stable"):
            die(f"{whose} is the feed of something else: {feed['app']} {feed['artifact']} {feed['channel']}.")
        targets, _ = feed["release"]["targets"], order(feed["release"]["version"])
        if set(targets) != set(FILES):
            die(f"{whose} is for {', '.join(sorted(targets)) or 'nothing'}. Expected {', '.join(sorted(FILES))}.")
        for target, meta in targets.items():
            if not signature_holds(signed(feed, target, meta), meta["signature"]):
                die(f"{whose}: the signature for {target} does not belong to update-key.pub. Installed apps refuse it.")
        int(feed["sequence"])
    except (ValueError, KeyError, TypeError, AttributeError) as e:
        die(f"{whose} is not a feed: {e!r}.")
    return feed


def matches(feed, tag, open_file):
    """Every download is the file of this release, byte for byte."""
    if feed["release"]["version"] != version_of(tag):
        die(f"The feed of {tag} names version {feed['release']['version']}.")
    seen = {}
    for target, name in FILES.items():
        meta = feed["release"]["targets"][target]
        if meta["url"] != f"{downloads(tag)}/{name}":
            die(f"{target} downloads {meta['url']}, not {name} of {tag}.")
        if name not in seen:
            size, digest = 0, hashlib.sha256()
            with open_file(name) as f:
                while part := f.read(1 << 20):
                    size += len(part)
                    digest.update(part)
            seen[name] = (size, digest.hexdigest())
        if (meta["size"], meta["sha256"]) != seen[name]:
            die(f"{target}: {name} of {tag} is not the file that was signed.")


# ── GitHub ────────────────────────────────────────────────────────────────


def fetch(url):
    request = urllib.request.Request(url, headers={"Cache-Control": "no-cache"})
    return urllib.request.urlopen(request, timeout=60)


def published(url):
    """A download as a stranger gets it."""
    try:
        return fetch(url)
    except OSError as e:
        die(f"Missing: {url} ({e}).")


def gh(*args):
    return subprocess.run(["gh", *map(str, args)], capture_output=True, text=True)


def api(path, *args):
    """None only if GitHub says that it does not exist. Any other failure ends here."""
    done = gh("api", f"repos/{os.environ['GH_REPO']}/{path}", *args)
    if done.returncode == 0:
        return json.loads(done.stdout) if done.stdout.strip() else {}
    if "HTTP 404" in done.stderr:
        return None
    die(f"GitHub did not answer for {path}: {done.stderr.strip()}")


def assets(tag):
    release = api(f"releases/tags/{tag}")
    return release, {a["name"]: a for a in (release or {}).get("assets", [])}


def content(tag, name):
    with tempfile.TemporaryDirectory() as d:
        done = gh("release", "download", tag, "--pattern", name, "--dir", d)
        if done.returncode:
            die(f"Cannot read {name} of {tag}, so nothing is changed: {done.stderr.strip()}")
        return (pathlib.Path(d) / name).read_bytes()


def rename(asset, name):
    for _ in range(3):
        if gh("api", "-X", "PATCH", f"repos/{os.environ['GH_REPO']}/releases/assets/{asset['id']}", "-f",
              f"name={name}").returncode == 0:
            return True
        time.sleep(pause())
    return False


def remove(asset):
    api(f"releases/assets/{asset['id']}", "-X", "DELETE")


def pause():
    return float(os.environ.get("PAUSE", "15"))


# ── Commands ──────────────────────────────────────────────────────────────


def check(version, data=None, tries=1):
    """What an installed app reads now, waiting for GitHub's cache."""
    feed, why = address(), ""
    for n in range(tries):
        time.sleep(pause() if n else 0)
        try:
            with fetch(feed) as f:
                live = f.read()
        except OSError as e:
            why = str(e)
            continue
        if data is not None and live != data:
            why = "It still serves another file."
            continue
        got = read(live, feed)["release"]["version"]
        if got == version:
            print(f"{feed}: Zack {version}")
            return
        why = f"It names version {got}."
    die(f"{feed} does not serve version {version}. {why} Installed apps stay old.")


def publish(tag):
    version = version_of(tag)
    release, files = assets(tag)
    if release is None or release.get("draft"):
        die(f"{tag} is not published.")
    if LIVE not in files:
        if MANUAL in (release.get("body") or ""):
            print(f"::notice::{tag} was built without the update key. People download it by hand.")
            return
        die(f"{tag} has no {LIVE}, although its notes do not say that it was built without the update key.")
    data = content(tag, LIVE)
    new = read(data, f"{LIVE} of {tag}")
    matches(new, tag, lambda name: published(f"{downloads(tag)}/{name}"))

    channel, there = assets(CHANNEL)
    if channel is None:
        made = gh("release", "create", CHANNEL, "--prerelease", "--latest=false", "--title",
                  "Update channel of the Zack app", "--notes",
                  "Not a version. Installed apps read latest.json here to find the newest one. "
                  "Do not delete or rename this release.")
        if made.returncode:
            die(f"Cannot create {CHANNEL}: {made.stderr.strip()}")
    elif channel.get("immutable"):
        die(f"The release {CHANNEL} is immutable, so its feed can never change. See docs/DEPLOY.md.")
    # A switch that broke off left the feed under its other name.
    name = next((n for n in (LIVE, OLD) if n in there), None)
    if name:
        before = content(CHANNEL, name)
        if before == data and name == LIVE:
            print(f"{tag} is already there.")
            return check(version, data, tries())
        old = read(before, f"{name} of {CHANNEL}")
        if before != data:
            if order(version) <= order(old["release"]["version"]):
                die(f"The channel has version {old['release']['version']}. {version} is not newer.")
            if new["sequence"] <= old["sequence"]:
                die(f"The channel has sequence {old['sequence']}. {new['sequence']} is not higher.")

    # The new file is up before the old one goes. Names change in an instant.
    if NEXT in there:
        remove(there[NEXT])
    with tempfile.TemporaryDirectory() as d:
        file = pathlib.Path(d) / NEXT
        file.write_bytes(data)
        for n in range(3):
            time.sleep(pause() if n else 0)
            if (up := gh("release", "upload", CHANNEL, file, "--clobber")).returncode == 0:
                break
        else:
            die(f"The upload failed, nothing is changed: {up.stderr.strip()}")
    _, there = assets(CHANNEL)
    if content(CHANNEL, NEXT) != data:
        die("GitHub keeps another file than the one sent. Nothing is changed.")
    if LIVE in there:
        if OLD in there:
            remove(there[OLD])
        if not rename(there[LIVE], OLD):
            die("The feed cannot be switched. Nothing is changed.")
    if not rename(there[NEXT], LIVE):
        back = LIVE in there and rename(there[LIVE], LIVE)
        now = "The old one is back." if back else f"{CHANNEL} has no {LIVE} now, so nobody can update."
        die(f"The feed cannot be switched. {now} Run this again.")
    _, there = assets(CHANNEL)
    if OLD in there:
        remove(there[OLD])
    check(version, data, tries())


def tries():
    return int(os.environ.get("TRIES", "20"))


def main(args):
    match args:
        case ["--check", version]:
            check(version)
        case ["--verify", folder, tag]:
            folder = pathlib.Path(folder)
            feed = read((folder / LIVE).read_bytes(), LIVE)
            matches(feed, tag, lambda name: open(folder / name, "rb"))
            print(f"{LIVE}: Zack {feed['release']['version']}, {len(FILES)} targets, signed with update-key.pub")
        case ["--targets", folder, tag]:
            for target, name in FILES.items():
                print(f"--target\n{target}={folder}/{name}@{downloads(tag)}/{name}")
        case [tag] if not tag.startswith("-"):
            publish(tag)
        case _:
            die(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
