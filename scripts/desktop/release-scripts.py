#!/usr/bin/env python3
"""Puts install.sh and install.ps1 beside the files of a release, for people without a server.
They are the scripts that a server gives out, without the address of one.

  release-scripts.py <address of these files> <address of the newest release> <public key, PEM> <folder>
"""
import base64
import pathlib
import sys

base, newest, key, folder = sys.argv[1:]
pem = pathlib.Path(key).read_text().strip()
raw = base64.b64decode("".join(pem.splitlines()[1:-1]))[-32:]
ssh = base64.b64encode(b"\0\0\0\x0bssh-ed25519\0\0\0\x20" + raw).decode()
fill = {"@BASE@": base, "@FROM@": newest, "@KEY@": pem, "@SSH_KEY@": f"ssh-ed25519 {ssh}", "@ORIGIN@": ""}
for name in ("install.sh", "install.ps1"):
    text = (pathlib.Path(__file__).parents[2] / "crates/zack-server/src" / name).read_text()
    for mark, value in fill.items():
        text = text.replace(mark, value)
    (pathlib.Path(folder) / name).write_bytes(text.encode())
