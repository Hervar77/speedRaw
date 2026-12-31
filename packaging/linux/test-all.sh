#!/bin/sh
# Installs the packages in dist/ on fresh systems, needs docker. Usage: test-all.sh [install]
cd "$(dirname "$0")/../.." || exit 1
failed=
for system in ubuntu:24.04 debian:13 fedora:latest opensuse/tumbleweed archlinux:latest; do
    echo "=== $system"
    docker run --rm -v "$PWD:/src:ro" --entrypoint /src/packaging/linux/test.sh "$system" "$@" ||
        failed="$failed $system"
done
[ -z "$failed" ] || { echo "Failed on:$failed" >&2; exit 1; }
