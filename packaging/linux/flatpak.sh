#!/bin/sh
# Turns the stage of build.sh into a Flatpak in a single file. Usage: flatpak.sh STAGE TARGET
# Nothing has to be downloaded, the runtime is only needed for running it.
set -eu
stage=$1
target=$2
id=io.github.hervar77.RawDeveloper
runtime=25.08
arch=$(uname -m)
app=target/package/flatpak
repo=target/package/flatpak-repo
rm -rf "$app" "$repo"

# As "flatpak build-init" does, which insists on an installed SDK.
mkdir -p "$app/files" "$app/var/tmp"
cat > "$app/metadata" <<END
[Application]
name=$id
runtime=org.freedesktop.Platform/$arch/$runtime
sdk=org.freedesktop.Sdk/$arch/$runtime
END
cp -r "$stage/bin" "$stage/share" "$app/files/"
# Only files named like the program are visible from outside.
cd "$app/files/share"
mv applications/raw-developer.desktop "applications/$id.desktop"
sed -i "s/^Icon=.*/Icon=$id/; s/^StartupWMClass=.*/StartupWMClass=$id/" "applications/$id.desktop"
mv metainfo/raw-developer.metainfo.xml "metainfo/$id.metainfo.xml"
sed -i "s/>raw-developer.desktop</>$id.desktop</" "metainfo/$id.metainfo.xml"
for size in 256x256 scalable; do
    for icon in "icons/hicolor/$size/apps/raw-developer".*; do
        mv "$icon" "icons/hicolor/$size/apps/$id.${icon##*.}"
    done
done
cd - >/dev/null

# Photos can be anywhere, their edits are stored next to them. The network is for models, which are
# only downloaded on request.
flatpak build-finish "$app" --command=raw-developer \
    --socket=wayland --socket=fallback-x11 --share=ipc --device=dri \
    --filesystem=host --share=network
flatpak build-export --arch="$arch" "$repo" "$app"
flatpak build-bundle --arch="$arch" \
    --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo "$repo" "$target" "$id"
