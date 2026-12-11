#!/usr/bin/env python3
"""Exercise the packaged desktop updater with two builds and an isolated local signed feed."""
import argparse
from functools import partial
from hashlib import file_digest
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import zipfile

ROOT = Path(__file__).resolve().parents[1]
CURRENT = "0.1.100"
NEXT = "0.1.101"


def run(*args, env=None, capture=False):
    return subprocess.run(args, check=True, cwd=ROOT, env=env, capture_output=capture).stdout


def openssl_path(env):
    if os.name == "nt" and not shutil.which("openssl"):
        return Path(env["ProgramFiles"]) / "Git/usr/bin/openssl.exe"
    if shutil.which("brew"):
        prefix = run("brew", "--prefix", "openssl@3", capture=True).decode().strip()
        return Path(prefix) / "bin/openssl"
    return Path(shutil.which("openssl") or "openssl")


class Handler(SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def package(platform, dest, env, target, toolchain, other_arch):
    command = ["cargo", f"+{toolchain}", "build", "--locked", "--release"]
    if target:
        command += ["--target", target]
    run(*command, env=env)
    binary = ROOT / env.get("CARGO_TARGET_DIR", "target")
    if target:
        binary /= target
    binary /= "release/zack-desktop.exe" if os.name == "nt" else "release/zack-desktop"
    binaries = [binary, other_arch] if other_arch else [binary]
    run(sys.executable, ROOT / "scripts/package.py", "package", platform, dest, *binaries, env=env)
    return next(dest.glob("Zack-*"))


def install_archive(platform, archive, install):
    if platform == "macos-universal":
        run("/usr/bin/ditto", "-x", "-k", archive, install)
        return install / "Zack.app/Contents/MacOS/zack-desktop", "Zack.app/Contents/MacOS/zack-desktop"
    if platform == "windows-x64":
        with zipfile.ZipFile(archive) as zipped:
            zipped.extractall(install)
        return install / "Zack/Zack.exe", "Zack/Zack.exe"
    with tarfile.open(archive) as tar:
        tar.extractall(install, filter="data")
    return install / "Zack/zack-desktop", "Zack/zack-desktop"


def check_install(work, platform, old, new, env):
    exe, entry = install_archive(platform, old, work / "install")
    if platform == "linux-x64":
        with tarfile.open(new) as tar, tar.extractfile(entry) as stream:
            expected = file_digest(stream, "sha256").digest()
    else:
        with zipfile.ZipFile(new) as zipped, zipped.open(entry) as stream:
            expected = file_digest(stream, "sha256").digest()
    marker = work / "ready"
    env = {**env, "ZACK_UPDATE_TEST_READY": str(marker),
           "XDG_CONFIG_HOME": str(work / "config"), "XDG_RUNTIME_DIR": str(work / "runtime")}
    (work / "runtime").mkdir(mode=0o700)
    if os.name == "nt":
        env["LOCALAPPDATA"] = str(work / "config")
    elif platform == "macos-universal":
        env["HOME"] = str(work / "config")
    original = subprocess.Popen([exe], cwd=work, env=env)
    new_pid = None
    try:
        # Startup, poll, background download and click handling run in the old window.
        if original.wait(timeout=100):
            raise RuntimeError("The original Zack process exited unsuccessfully.")
        for _ in range(300):
            if marker.exists():
                fields = marker.read_text().splitlines()
                if len(fields) == 2:
                    reported, pid = fields
                    new_pid = int(pid)
                    break
            time.sleep(0.1)
        else:
            raise RuntimeError("The restarted Zack window did not report readiness.")
        assert reported == NEXT and new_pid != original.pid
        with exe.open("rb") as installed:
            assert file_digest(installed, "sha256").digest() == expected
        parent = exe.parents[3] if platform == "macos-universal" else exe.parent
        for _ in range(150):
            if not list(parent.glob(".zack-update-*")):
                break
            time.sleep(0.1)
        else:
            raise RuntimeError("The previous install was not cleaned after readiness.")
        print(f"{platform}: packaged {CURRENT} downloaded, verified, installed and started {NEXT}")
    finally:
        if original.poll() is None:
            original.kill()
            original.wait()
        if new_pid:
            try:
                os.kill(new_pid, signal.SIGTERM)
            except ProcessLookupError:
                pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=("linux-x64", "windows-x64", "macos-universal"))
    parser.add_argument("--target")
    parser.add_argument("--other-arch", type=Path)
    parser.add_argument("--toolchain", default="1.100.1")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="zack-updater-") as directory:
        work = Path(directory).resolve()
        feed = work / "feed"
        feed.mkdir()
        handler = partial(Handler, directory=feed)
        with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            env = dict(os.environ)
            for name in ("ZACK_URL", "ZACK_TOKEN", "ZACK_MOCK"):
                env.pop(name, None)
            openssl = openssl_path(env)
            key = work / "private.pem"
            key.touch(mode=0o600)
            run(openssl, "genpkey", "-algorithm", "ED25519", "-out", key, env=env)
            public = run(openssl, "pkey", "-in", key, "-pubout", "-outform", "DER", env=env, capture=True)
            env.update(ZACK_UPDATE_PUBLIC_KEY=public[-32:].hex(),
                       ZACK_DOWNLOADS_URL=f"http://127.0.0.1:{server.server_port}",
                       ZACK_UPDATE_INTEGRATION="1", ZACK_DEFAULT_URL="")
            other_arch = args.other_arch.resolve() if args.other_arch else None
            try:
                old = package(args.platform, work / "old", {**env, "ZACK_DESKTOP_VERSION": CURRENT},
                              args.target, args.toolchain, other_arch)
                new = package(args.platform, feed, {**env, "ZACK_DESKTOP_VERSION": NEXT},
                              args.target, args.toolchain, other_arch)
                run(sys.executable, ROOT / "scripts/package.py", "sign", feed,
                    env={**env, "PATH": str(openssl.parent) + os.pathsep + env["PATH"],
                         "ZACK_UPDATE_PRIVATE_KEY": key.read_text()})
                check_install(work, args.platform, old, new, env)
            finally:
                server.shutdown()


if __name__ == "__main__":
    main()
