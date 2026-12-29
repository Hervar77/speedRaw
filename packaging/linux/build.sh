#!/bin/sh
# Builds dist/raw-developer-<version>-linux-<arch>.tar.gz and, if appimagetool is installed or
# given as APPIMAGETOOL, an AppImage as well. Run from anywhere.
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
name="raw-developer-$version-linux-$arch"

# The program must not contain the folders of the computer it was built on. The separator allows
# spaces in them.
separator=$(printf '\037')
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home${separator}--remap-path-prefix=$PWD=/src"
cargo build --profile dist --locked -p rd-app -p rd-cli -p rd-mcp -p rd-ai-helper

stage="target/package/$name"
rm -rf "$stage"
mkdir -p "$stage/bin" "$stage/share/applications" "$stage/share/icons/hicolor/256x256/apps" \
    "$stage/share/icons/hicolor/scalable/apps" "$stage/share/doc/raw-developer"
install -m 755 target/dist/raw-developer "$stage/bin/raw-developer"
install -m 755 target/dist/raw-developer-cli "$stage/bin/raw-developer-cli"
install -m 755 target/dist/raw-developer-mcp "$stage/bin/raw-developer-mcp"
install -m 755 target/dist/raw-developer-ai target/dist/libwebgpu_dawn.so "$stage/bin/"
install -m 644 packaging/linux/raw-developer.desktop "$stage/share/applications/"
install -m 644 packaging/icon/icon.png "$stage/share/icons/hicolor/256x256/apps/raw-developer.png"
install -m 644 packaging/icon/icon.svg "$stage/share/icons/hicolor/scalable/apps/raw-developer.svg"
install -m 644 LICENSE THIRD-PARTY.md README.md docs/MANUAL.md docs/MANUAL.de.md "$stage/share/doc/raw-developer/"

mkdir -p dist
tar -C target/package --owner=0 --group=0 -czf "dist/$name.tar.gz" "$name"
echo "dist/$name.tar.gz"

tool=${APPIMAGETOOL:-$(command -v appimagetool || true)}
if [ -z "$tool" ]; then
    echo "appimagetool not found, no AppImage built" >&2
    exit 0
fi
appdir="target/package/AppDir"
rm -rf "$appdir"
mkdir -p "$appdir"
cp -r "$stage" "$appdir/usr"
cp packaging/linux/raw-developer.desktop packaging/icon/icon.svg "$appdir/"
mv "$appdir/icon.svg" "$appdir/raw-developer.svg"
ln -s usr/bin/raw-developer "$appdir/AppRun"
# Runs without FUSE too, as on build servers.
ARCH=$arch APPIMAGE_EXTRACT_AND_RUN=1 "$tool" "$appdir" "dist/$name.AppImage"
echo "dist/$name.AppImage"
