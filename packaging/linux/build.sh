#!/bin/sh
# Builds the programs and all packages for Linux in dist/, see pack.sh. Packages for others have to be
# built on Ubuntu 24.04, the oldest supported system. Run from anywhere.
set -eu
cd "$(dirname "$0")/../.."

# The program must not contain the folders of the computer it was built on. The separator allows
# spaces in them.
separator=$(printf '\037')
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home${separator}--remap-path-prefix=$PWD=/src"
cargo build --profile dist --locked -p rd-app -p rd-cli -p rd-mcp -p rd-ai-helper

if ! packaging/linux/check.py target/dist/raw-developer target/dist/raw-developer-cli target/dist/raw-developer-mcp \
    target/dist/raw-developer-ai target/dist/libwebgpu_dawn.so; then
    echo "These files do not run on Ubuntu 24.04. Fine for yourself, not for others." >&2
    [ -z "${CI:-}" ] || exit 1
fi

packaging/linux/pack.sh target/dist
