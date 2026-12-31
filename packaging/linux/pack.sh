#!/bin/sh
# Puts finished programs into packages in dist/: a .tar.gz, and whatever there are tools for: .deb,
# .rpm and Arch with nfpm (or NFPM), .AppImage with appimagetool (or APPIMAGETOOL), .flatpak with
# flatpak. Usage: pack.sh FOLDER_WITH_PROGRAMS
set -eu
programs=$(realpath "$1")
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
name="speedraw-$version-linux-$arch"
# Without the version, so that links to the latest release always fit (see website/build.py).
file="dist/speedraw-linux-$arch"

stage="target/package/$name"
rm -rf "$stage"
share="$stage/share"
mkdir -p "$stage/bin" "$share/applications" "$share/metainfo" "$share/icons/hicolor/256x256/apps" \
    "$share/icons/hicolor/scalable/apps" "$share/doc/speedraw"
for program in speedraw speedraw-cli speedraw-mcp speedraw-ai libwebgpu_dawn.so; do
    install -m 755 "$programs/$program" "$stage/bin/"
done
install -m 644 packaging/linux/speedraw.desktop "$share/applications/"
sed "s/@VERSION@/$version/; s/@DATE@/$(git log -1 --format=%cs)/" packaging/linux/speedraw.metainfo.xml \
    > "$share/metainfo/speedraw.metainfo.xml"
install -m 644 packaging/icon/icon.png "$share/icons/hicolor/256x256/apps/speedraw.png"
install -m 644 packaging/icon/icon.svg "$share/icons/hicolor/scalable/apps/speedraw.svg"
install -m 644 LICENSE THIRD-PARTY.md README.md docs/MANUAL.md docs/MANUAL.de.md "$share/doc/speedraw/"

mkdir -p dist
tar -C target/package --owner=0 --group=0 -czf "$file.tar.gz" "$name"
echo "$file.tar.gz"

tool=${NFPM:-$(command -v nfpm || true)}
if [ -n "$tool" ]; then
    case $arch in x86_64) arch_name=amd64 ;; aarch64) arch_name=arm64 ;; *) arch_name=$arch ;; esac
    config=target/package/nfpm.yaml
    sed "s|@ARCH@|$arch_name|; s|@VERSION@|$version|; s|@STAGE@|$stage|" packaging/linux/nfpm.yaml > "$config"
    for packager in deb rpm archlinux; do
        case $packager in archlinux) ending=pkg.tar.zst ;; *) ending=$packager ;; esac
        "$tool" package --config "$config" --packager "$packager" --target "$file.$ending"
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
    cp packaging/linux/speedraw.desktop "$appdir/"
    cp packaging/icon/icon.svg "$appdir/speedraw.svg"
    ln -s usr/bin/speedraw "$appdir/AppRun"
    # Runs without FUSE too, as on build servers.
    ARCH=$arch APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --no-appstream "$appdir" "$file.AppImage"
    echo "$file.AppImage"
else
    echo "appimagetool not found, no .AppImage built" >&2
fi

if command -v flatpak >/dev/null; then
    packaging/linux/flatpak.sh "$stage" "$file.flatpak"
    echo "$file.flatpak"
else
    echo "flatpak not found, no .flatpak built" >&2
fi
