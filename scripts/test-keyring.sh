#!/usr/bin/env bash
# Run the ignored sign-in tests on a private bus with a throwaway keyring in RAM.
set -euo pipefail
ulimit -c 0
home=$(mktemp -d /dev/shm/zack-keyring.XXXXXXXX)
trap 'rm -rf "$home"' EXIT
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$home" XDG_RUNTIME_DIR="$home" XDG_DATA_HOME="$home/data" XDG_CONFIG_HOME="$home/config"
unset ZACK_CREDENTIAL_STORE GNOME_KEYRING_CONTROL DBUS_SESSION_BUS_ADDRESS DISPLAY WAYLAND_DISPLAY
DBUS_SESSION_BUS_ADDRESS=unix:path=/no-such-test-bus cargo test --locked -p zack-app --lib legacy_desktop_refreshes_without_a_bus -- --ignored
dbus-run-session -- bash -ec '
    head -c 32 /dev/urandom | base64 | gnome-keyring-daemon --unlock --components=secrets >/dev/null
    export ZACK_TEST_PRIVATE_KEYRING=1
    cargo test --locked -p zack-cli --test cli_flows keyring:: -- --ignored --skip keyring::locked --skip keyring::stalled
    cargo test --locked -p zack-cli --test cli_flows keyring::stalled -- --ignored --test-threads=1
    cargo test --locked -p zack-app --lib keyring_ -- --ignored
    cargo test --locked -p zack-cli --test cli_flows keyring::locked -- --ignored
'
# This test locks its collection, so give it a private session of its own.
export XDG_DATA_HOME="$home/offline" XDG_RUNTIME_DIR="$home/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR"
dbus-run-session -- bash -ec '
    head -c 32 /dev/urandom | base64 | gnome-keyring-daemon --unlock --components=secrets >/dev/null
    export ZACK_TEST_PRIVATE_KEYRING=1
    cargo test --locked -p zack-app --lib locked_store_during_an_offline_edit -- --ignored
'
