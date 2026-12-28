#!/usr/bin/env python3
"""publish-feed.py and update-key.py against a small GitHub made of folders. Takes a few seconds."""
import base64
import functools
import hashlib
import http.server
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import textwrap
import threading

HERE = pathlib.Path(__file__).resolve().parent
FILES = {
    "darwin-aarch64": "Zack-macos.zip",
    "darwin-x86_64": "Zack-macos.zip",
    "linux-x86_64-zst": "Zack-linux-x64.tar.zst",
    "linux-x86_64-appimage": "Zack-linux-x64.AppImage",
    "windows-x86_64": "Zack-windows-x64.zip",
}
# gh, as far as publish-feed.py uses it. A file named `fail-<n>` in the hub breaks the n-th call
# whose words contain what the file says.
GH = r'''#!/usr/bin/env python3
import json, os, pathlib, shutil, sys
hub = pathlib.Path(os.environ["HUB"]); rel = hub / "releases/download"; a = sys.argv[1:]
words = " ".join(a)
with open(hub / "asked", "a") as f: f.write(words + "\n")
broken = hub / "broken"
if broken.exists():
    what, times = broken.read_text().split("|")
    if what in words:
        if int(times) > 1: broken.write_text(f"{what}|{int(times) - 1}")
        else: broken.unlink()
        sys.exit("gh: Bad Gateway (HTTP 502)")
if a[0] == "api":
    path = next(x for x in a if x.startswith("repos/")).split("/", 3)[3]
    if path.startswith("releases/tags/"):
        d = rel / path.rsplit("/", 1)[1]
        if not d.is_dir() or (d / ".draft").exists(): sys.exit("gh: Not Found (HTTP 404)")
        notes = d / ".notes"
        print(json.dumps({"draft": False, "immutable": (d / ".immutable").exists(),
            "body": notes.read_text() if notes.exists() else "",
            "assets": [{"id": f.stat().st_ino, "name": f.name} for f in d.iterdir() if f.name[0] != "."]}))
    else:
        # An asset keeps its id when its name changes.
        f = next(f for f in rel.glob("*/*") if str(f.stat().st_ino) == path.rsplit("/", 1)[1])
        if "DELETE" in a: f.unlink()
        else:
            to = f.parent / a[-1].removeprefix("name=")
            if to.exists(): sys.exit("gh: Validation Failed (HTTP 422)")
            f.rename(to)
elif a[:2] == ["release", "create"]: (rel / a[2]).mkdir()
elif a[:2] == ["release", "download"]: shutil.copy(rel / a[2] / a[4], pathlib.Path(a[6]) / a[4])
elif a[:2] == ["release", "upload"]: shutil.copy(a[3], rel / a[2] / pathlib.Path(a[3]).name)
else: sys.exit("unknown: " + words)
'''


def sign(seed, message, work):
    (work / "seed").write_bytes(bytes.fromhex("302e020100300506032b657004220420") + seed)
    (work / "message").write_bytes(message)
    subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-keyform", "DER", "-inkey", work / "seed", "-in",
                    work / "message", "-out", work / "signature"], check=True)
    return base64.b64encode((work / "signature").read_bytes()).decode()


def the_latest_is_signed(work):
    """The last step of desktop-release.yml. The line in the README leads to the latest release."""
    text = (HERE / "../../.github/workflows/desktop-release.yml").read_text()
    step = textwrap.dedent(text.split("- name: Open a draft release")[1].split("run: |\n")[1])
    whole = ("install.sh", "install.ps1", "SHA256SUMS.sig", "SHA256SUMS.sshsig")
    for missing in (None, *whole):
        folder = work / f"draft-{missing}"
        (folder / "dist").mkdir(parents=True)
        for name in whole:
            (folder / "dist" / name).write_text("" if name == missing else "x")
        (folder / "gh").write_text('#!/bin/sh\necho "$@" > asked\n')
        (folder / "gh").chmod(0o755)
        env = {"PATH": f"{folder}:{os.environ['PATH']}", "GITHUB_REF_NAME": "v2-desktop-1.0.0", "VERSION": "1.0.0", "UPDATE_KEY": "x"}
        subprocess.run(["bash", "-eo", "pipefail", "-c", step], cwd=folder, env=env, check=True, stdout=subprocess.DEVNULL)
        asked = (folder / "asked").read_text()
        assert "--draft" in asked and ("--prerelease --latest=false" in asked) == (missing is not None), (missing, asked)
        print(f"ok    a release {f'without {missing} never becomes' if missing else 'with everything becomes'} the latest")


def main():
    tmp = tempfile.TemporaryDirectory()
    hub = pathlib.Path(tmp.name)
    rel, work = hub / "releases/download", hub / "work"
    for d in (hub / "bin", rel, work):
        d.mkdir(parents=True)
    the_latest_is_signed(work)
    (hub / "bin/gh").write_text(GH)
    (hub / "bin/gh").chmod(0o755)

    class Quiet(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *_):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(hub)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_port}/releases/download"
    ours, other = bytes(range(32)), bytes(range(1, 33))
    env = {**os.environ, "HUB": str(hub), "PATH": f"{hub}/bin:{os.environ['PATH']}", "GH_REPO": "duozokker/zack",
           "FEED": f"{base}/app-updates/latest.json", "TRIES": "2", "PAUSE": "0",
           "ZACK_UPDATE_KEY_FILE": str(work / "key.pub")}

    def run(script, *args, **more):
        return subprocess.run([sys.executable, "-I", HERE / script, *map(str, args)], env={**env, **more},
                              capture_output=True, text=True)

    def half(seed):
        return run("update-key.py", "half", ZACK_UPDATE_KEY=base64.b64encode(seed).decode()).stdout.strip()

    pin = lambda text: (work / "key.pub").write_text(f"# a comment\n{text}\n")
    pin(half(ours))

    def release(version, sequence, seed=ours, change=lambda feed: None):
        tag = f"v2-desktop-{version}"
        d = rel / tag
        d.mkdir()
        targets = {}
        for target, name in FILES.items():
            (d / name).write_bytes(f"{name} {version}".encode())
            data = (d / name).read_bytes()
            targets[target] = {"url": f"{base}/{tag}/{name}", "size": len(data),
                               "sha256": hashlib.sha256(data).hexdigest()}
        feed = {"schema": 1, "app": "zack", "artifact": "desktop", "channel": "stable", "sequence": sequence,
                "release": {"version": version, "rollout_percent": 100, "targets": targets}}
        change(feed)
        for target, m in targets.items():
            words = ["rune-update-v1", "target", feed["app"], feed["artifact"], feed["channel"], str(feed["sequence"]),
                     feed["release"]["version"], target, str(m["size"]), "sha256:" + m["sha256"]]
            m["signature"] = sign(seed, "".join(w + "\0" for w in words).encode(), work)
        (d / "latest.json").write_text(json.dumps(feed))
        return d

    def live():
        file = rel / "app-updates/latest.json"
        return json.loads(file.read_text())["release"]["version"] if file.exists() else None

    bad = []

    def expect(what, ok, version, done, says=""):
        text = done.stdout + done.stderr
        if ((done.returncode == 0), live()) == (ok, version) and says in text:
            print("ok   ", what)
        else:
            bad.append(what)
            print("FAIL ", what, "\n     ", done.returncode, live(), text)

    publish = lambda v, **more: run("publish-feed.py", f"v2-desktop-{v}", **more)

    # The key.
    seed = lambda s: {"ZACK_UPDATE_KEY": base64.b64encode(s).decode()}
    expect("both halves: the build gets the key", True, None, run("update-key.py", **seed(ours)), half(ours))
    expect("another key ends the release", False, None, run("update-key.py", **seed(other)), "does not belong")
    done = run("update-key.py")
    expect("without the secret updates are off", True, None, done, "Updates are off")
    assert not done.stdout.strip()
    pin("")
    done = run("update-key.py", **seed(ours))
    expect("without a key in the repository too", True, None, done, "Updates are off")
    assert not done.stdout.strip()
    pin(half(ours))

    # The channel.
    d = release("0.2.0", 5)
    (d / ".draft").touch()
    expect("a draft is not published", False, None, publish("0.2.0"), "not published")
    (d / ".draft").unlink()
    expect("the files of the release are checked before it is out", True, None,
           run("publish-feed.py", "--verify", d, "v2-desktop-0.2.0"), "5 targets")
    expect("the first release makes the channel", True, "0.2.0", publish("0.2.0"))
    asked = (hub / "asked").read_text()
    assert "release create app-updates --prerelease --latest=false" in asked
    release("0.2.1", 6)
    expect("the next one replaces the feed", True, "0.2.1", publish("0.2.1"))
    assert [f.name for f in (rel / "app-updates").iterdir()] == ["latest.json"]
    (hub / "asked").unlink()
    expect("the same again", True, "0.2.1", publish("0.2.1"), "already there")
    asked = (hub / "asked").read_text()
    if any(w in asked for w in ("upload", "PATCH", "DELETE")):
        bad.append("the same again writes nothing")
    expect("an older version does not come back", False, "0.2.1", publish("0.2.0"), "not newer")
    release("0.1.9", 9)
    expect("not even with a higher sequence", False, "0.2.1", publish("0.1.9"), "not newer")
    release("0.2.2", 6)
    expect("nor a newer version with an old sequence", False, "0.2.1", publish("0.2.2"), "not higher")
    expect("the check alone agrees", True, "0.2.1", run("publish-feed.py", "--check", "0.2.1"))
    expect("and knows another version", False, "0.2.1", run("publish-feed.py", "--check", "0.2.0"))

    # What must not get in.
    release("0.3.0", 10, seed=other)
    expect("a feed signed with another key", False, "0.2.1", publish("0.3.0"), "Installed apps refuse it")
    for n, system in enumerate(FILES):
        release(f"0.3.1{n}", 10, change=lambda f: f["release"]["targets"].pop(system))
        expect(f"a feed without {system}", False, "0.2.1", publish(f"0.3.1{n}"), "Expected")
    d = release("0.3.2", 10)
    (d / "Zack-linux-x64.tar.zst").write_text("replaced later")
    expect("a file that was replaced", False, "0.2.1", publish("0.3.2"), "not the file that was signed")
    d = release("0.3.3", 10)
    (d / "Zack-linux-x64.AppImage").unlink()
    expect("a missing download", False, "0.2.1", publish("0.3.3"), "Missing")
    release("0.3.4", 10, change=lambda f: f.update(app="other"))
    expect("the feed of another app", False, "0.2.1", publish("0.3.4"), "something else")
    done = run("publish-feed.py", "desktop-v0.6.1")
    expect("a release of something else", False, "0.2.1", done, "no release of the v2 desktop app")
    d = release("0.3.5", 10)
    (d / "latest.json").unlink()
    expect("a release that lost its feed", False, "0.2.1", publish("0.3.5"), "has no latest.json")
    (d / ".notes").write_text("Zack. This version does not update itself.")
    expect("a release for downloads by hand is no error", True, "0.2.1", publish("0.3.5"), "by hand")

    # GitHub on a bad day.
    broken = lambda what, times: (hub / "broken").write_text(f"{what}|{times}")
    release("0.4.0", 11)
    broken("release download app-updates", 1)
    expect("the old feed cannot be read: hands off", False, "0.2.1", publish("0.4.0"), "nothing is changed")
    broken("releases/tags/app-updates", 1)
    expect("the channel does not answer: hands off", False, "0.2.1", publish("0.4.0"), "did not answer")
    broken("release upload", 3)
    expect("the upload fails: the old one stays", False, "0.2.1", publish("0.4.0"), "nothing is changed")
    broken("name=latest.json", 3)
    expect("the switch fails: the old one is back", False, "0.2.1", publish("0.4.0"), "old one is back")
    # The process ended between the two names.
    (rel / "app-updates/latest.json").rename(rel / "app-updates/latest.old.json")
    expect("a half switch still knows the old version", False, None, publish("0.2.0"), "not newer")
    broken("release upload", 1)
    expect("and is repaired, with an upload that is repeated", True, "0.4.0", publish("0.4.0"))
    assert [f.name for f in (rel / "app-updates").iterdir()] == ["latest.json"]

    # The version that is out knows no Windows yet.
    d = release("0.4.1", 11, change=lambda f: f["release"]["targets"].pop("windows-x86_64"))
    (rel / "app-updates/latest.json").write_bytes((d / "latest.json").read_bytes())
    expect("nor does an older one come back over a feed without Windows", False, "0.4.1", publish("0.4.0"), "not newer")
    release("0.4.2", 12)
    expect("the first version for Windows follows one without", True, "0.4.2", publish("0.4.2"))

    release("0.5.0", 13, seed=other)
    pin(half(other))
    expect("a new key in the repository cannot take over", False, "0.4.2", publish("0.5.0"), "Installed apps refuse")
    pin(half(ours))
    release("0.5.1", 13)
    (rel / "app-updates/.immutable").touch()
    expect("an immutable channel is reported", False, "0.4.2", publish("0.5.1"), "immutable")
    done = publish("0.5.1", FEED="https://github.com/duozokker/zack/releases/latest/download/latest.json")
    expect("an app that looks at Latest cannot be published", False, "0.4.2", done, "The app looks at")

    print(f"{len(bad)} failed" if bad else "all good")
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
