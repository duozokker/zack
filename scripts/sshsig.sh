#!/bin/sh
# Signs a file with an Ed25519 key in OpenSSH's format, so that a Mac without OpenSSL 3 can check
# it with `ssh-keygen -Y verify -n file`. Writes <file>.sshsig. Needs OpenSSL 3.
#   scripts/sshsig.sh <private-key.pem> <file>
set -eu
key=$1 file=$2
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Fields in this format start with their length in four bytes.
field() {
  size=$(wc -c <"$1")
  printf "$(printf '\\%03o\\%03o\\%03o\\%03o' $((size >> 24 & 255)) $((size >> 16 & 255)) $((size >> 8 & 255)) $((size & 255)))"
  cat "$1"
}
word() { printf %s "$1" >"$tmp/word"; field "$tmp/word"; }

openssl pkey -in "$key" -pubout -outform DER | tail -c 32 >"$tmp/raw"
{ word ssh-ed25519; field "$tmp/raw"; } >"$tmp/public"
openssl dgst -sha512 -binary "$file" >"$tmp/hash"
{ printf SSHSIG; word file; word ''; word sha512; field "$tmp/hash"; } >"$tmp/message"
openssl pkeyutl -sign -inkey "$key" -rawin -in "$tmp/message" -out "$tmp/raw"
{ word ssh-ed25519; field "$tmp/raw"; } >"$tmp/signature"
{
  printf 'SSHSIG\0\0\0\1'
  field "$tmp/public"
  word file
  word ''
  word sha512
  field "$tmp/signature"
} >"$tmp/blob"
{
  echo '-----BEGIN SSH SIGNATURE-----'
  openssl base64 -in "$tmp/blob"
  echo '-----END SSH SIGNATURE-----'
} >"$file.sshsig"
