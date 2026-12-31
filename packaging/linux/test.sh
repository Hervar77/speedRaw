#!/bin/sh
# Installs a package and starts all programs, meant for a fresh container of a distribution:
# docker run --rm -v "$PWD:/src:ro" debian:13 /src/packaging/linux/test.sh
# With "install" as argument nothing is started.
set -eu
cd "$(dirname "$0")/../.."
if command -v apt-get >/dev/null; then
    apt-get update -q >/dev/null
    apt-get install -y -q --no-install-recommends ./dist/*.deb >/dev/null
elif command -v dnf >/dev/null; then
    dnf install -y -q ./dist/*.rpm
elif command -v zypper >/dev/null; then
    zypper -q --no-gpg-checks install -y --allow-unsigned-rpm ./dist/*.rpm
else
    pacman -Syu --noconfirm --quiet >/dev/null
    pacman -U --noconfirm ./dist/*.pkg.tar.zst
fi
test -f /usr/share/applications/raw-developer.desktop
if [ "${1:-}" = install ]; then
    ls -l /usr/bin/raw-developer*
    exit
fi
raw-developer --help >/dev/null
raw-developer-mcp --help >/dev/null
raw-developer-cli packaging/icon/icon.png /tmp/icon.jpg --backend cpu
test -s /tmp/icon.jpg
# Ends together with its input, by then the libraries for the models have been loaded.
/usr/lib/raw-developer/raw-developer-ai --models /tmp --cpu </dev/null
echo "works on $(. /etc/os-release; echo "$PRETTY_NAME")"
