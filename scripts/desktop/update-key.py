#!/usr/bin/env python3
"""The key updates are signed with. update-key.pub in this folder is the only truth about it.

  update-key.py          prints the key a build may trust, or nothing if updates are off
  update-key.py half     prints the public half of the seed in ZACK_UPDATE_KEY

The first form needs both halves: the line in update-key.pub, and the seed in ZACK_UPDATE_KEY that
belongs to it. A seed that does not belong to it ends the release, before anything is built.
"""
import base64
import binascii
import os
import pathlib
import subprocess
import sys

FILE = pathlib.Path(__file__).with_name("update-key.pub")


def raw(text, what):
    try:
        key = base64.b64decode(text.strip(), validate=True)
    except binascii.Error:
        key = b""
    if len(key) != 32:
        raise SystemExit(f"{what} is not 32 bytes in base64.")
    return key


def pinned(file=FILE):
    """The key in the repository, or None while there is none."""
    lines = [l.strip() for l in pathlib.Path(file).read_text().splitlines()]
    lines = [l for l in lines if l and not l.startswith("#")]
    if len(lines) > 1:
        raise SystemExit(f"{file} names more than one key.")
    return raw(lines[0], str(file)) if lines else None


def half(seed):
    # RFC 8410: an Ed25519 key in PKCS#8 is this prefix and the seed, and its public half ends the DER.
    private = bytes.fromhex("302e020100300506032b657004220420") + seed
    done = subprocess.run(["openssl", "pkey", "-inform", "DER", "-pubout", "-outform", "DER"],
                          input=private, capture_output=True, check=True)
    return done.stdout[-32:]


def main():
    seed = os.environ.get("ZACK_UPDATE_KEY", "").strip()
    if sys.argv[1:] == ["half"]:
        print(base64.b64encode(half(raw(seed, "ZACK_UPDATE_KEY"))).decode())
        return
    key = pinned(os.environ.get("ZACK_UPDATE_KEY_FILE", FILE))
    if seed and key and half(raw(seed, "ZACK_UPDATE_KEY")) != key:
        raise SystemExit("ZACK_V2_UPDATE_PRIVATE_KEY does not belong to scripts/desktop/update-key.pub. "
                         "Installed apps would refuse every update signed with it.")
    if seed and key:
        print(base64.b64encode(key).decode())
    else:
        missing = "a key in scripts/desktop/update-key.pub" if seed else "the secret ZACK_V2_UPDATE_PRIVATE_KEY"
        print(f"::warning::Updates are off in this build: {missing} is missing.", file=sys.stderr)


if __name__ == "__main__":
    main()
