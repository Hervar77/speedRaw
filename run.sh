#!/bin/sh
# Builds speedRaw if something has changed, and starts it (Linux and macOS).
# Arguments are passed on to the program: ./run.sh /path/to/folder
set -eu
if ! command -v cargo >/dev/null 2>&1; then
    echo "cargo not found. Install Rust from https://rustup.rs and open a new terminal." >&2
    exit 1
fi
# No cd, so that relative paths in the arguments still work.
root=$(cd "$(dirname "$0")" && pwd)
# Otherwise a library of the AI program is missed there and everything is built again each time.
mkdir -p "$root/target/release/deps"
# AI features are a program of their own, which lies next to speedRaw. Everything else works without.
cargo build --release --manifest-path "$root/Cargo.toml" -p rd-ai-helper ||
    echo "The program for AI features could not be built, speedRaw starts without them." >&2
exec cargo run --release --manifest-path "$root/Cargo.toml" -p rd-app -- "$@"
