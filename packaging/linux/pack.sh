#!/bin/sh
# Puts finished programs into packages in dist/: a .tar.gz, and whatever there are tools for: .deb,
# .rpm and Arch with nfpm (or NFPM), .AppImage with appimagetool (or APPIMAGETOOL), .flatpak with
# flatpak. Usage: pack.sh FOLDER_WITH_PROGRAMS
set -eu
programs=$(realpath "$1")
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
name="raw-developer-$version-linux-$arch"

stage="target/package/$name"
rm -rf "$stage"
share="$stage/share"
mkdir -p "$stage/bin" "$share/applications" "$share/metainfo" "$share/icons/hicolor/256x256/apps" \
    "$share/icons/hicolor/scalable/apps" "$share/doc/raw-developer"
for program in raw-developer raw-developer-cli raw-developer-mcp raw-developer-ai libwebgpu_dawn.so; do
    install -m 755 "$programs/$program" "$stage/bin/"
done
install -m 644 packaging/linux/raw-developer.desktop "$share/applications/"
sed "s/@VERSION@/$version/; s/@DATE@/$(git log -1 --format=%cs)/" packaging/linux/raw-developer.metainfo.xml \
    > "$share/metainfo/raw-developer.metainfo.xml"
install -m 644 packaging/icon/icon.png "$share/icons/hicolor/256x256/apps/raw-developer.png"
install -m 644 packaging/icon/icon.svg "$share/icons/hicolor/scalable/apps/raw-developer.svg"
install -m 644 LICENSE THIRD-PARTY.md README.md docs/MANUAL.md docs/MANUAL.de.md "$share/doc/raw-developer/"

mkdir -p dist
tar -C target/package --owner=0 --group=0 -czf "dist/$name.tar.gz" "$name"
echo "dist/$name.tar.gz"

tool=${NFPM:-$(command -v nfpm || true)}
if [ -n "$tool" ]; then
    case $arch in x86_64) arch_name=amd64 ;; aarch64) arch_name=arm64 ;; *) arch_name=$arch ;; esac
    config=target/package/nfpm.yaml
    sed "s|@ARCH@|$arch_name|; s|@VERSION@|$version|; s|@STAGE@|$stage|" packaging/linux/nfpm.yaml > "$config"
    for packager in deb rpm archlinux; do
        "$tool" package --config "$config" --packager "$packager" --target dist/
    done
else
    echo "nfpm not found, no .deb, .rpm and Arch package built" >&2
fi

tool=${APPIMAGETOOL:-$(command -v appimagetool || true)}
if [ -n "$tool" ]; then
    appdir="target/package/AppDir"
    rm -rf "$appdir"
    mkdir -p "$appdir"
    cp -r "$stage" "$appdir/usr"
    cp packaging/linux/raw-developer.desktop "$appdir/"
    cp packaging/icon/icon.svg "$appdir/raw-developer.svg"
    ln -s usr/bin/raw-developer "$appdir/AppRun"
    # Runs without FUSE too, as on build servers.
    ARCH=$arch APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --no-appstream "$appdir" "dist/$name.AppImage"
    echo "dist/$name.AppImage"
else
    echo "appimagetool not found, no .AppImage built" >&2
fi

if command -v flatpak >/dev/null; then
    packaging/linux/flatpak.sh "$stage" "dist/$name.flatpak"
    echo "dist/$name.flatpak"
else
    echo "flatpak not found, no .flatpak built" >&2
fi
