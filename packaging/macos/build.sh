#!/bin/sh
# Builds dist/raw-developer-<version>-macos-<arch>.dmg on a Mac.
#
# Signing is optional and controlled by environment variables:
#   SIGN_IDENTITY     name of the "Developer ID Application" certificate in the keychain
#   NOTARY_PROFILE    profile created with "xcrun notarytool store-credentials"
# Without them the app only gets an ad-hoc signature. Other Macs then warn at the first start.
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
name="raw-developer-$version-macos-$arch"

# The program must not contain the folders of the computer it was built on. The separator allows
# spaces in them.
separator=$(printf '\037')
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home${separator}--remap-path-prefix=$PWD=/src"
cargo build --profile dist --locked -p rd-app -p rd-mcp

stage="target/package/macos"
app="$stage/RawDeveloper.app"
rm -rf "$stage"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/dist/raw-developer target/dist/raw-developer-mcp "$app/Contents/MacOS/"
sed "s/@VERSION@/$version/" packaging/macos/Info.plist > "$app/Contents/Info.plist"
cp LICENSE THIRD-PARTY.md "$app/Contents/Resources/"

iconset="target/package/icon.iconset"
rm -rf "$iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    double=$((size * 2))
    sips -z $size $size packaging/icon/icon-1024.png --out "$iconset/icon_${size}x${size}.png" > /dev/null
    sips -z $double $double packaging/icon/icon-1024.png --out "$iconset/icon_${size}x${size}@2x.png" > /dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/icon.icns"

if [ -n "${SIGN_IDENTITY:-}" ]; then
    for part in "$app/Contents/MacOS/raw-developer-mcp" "$app"; do
        codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$part"
    done
else
    codesign --force --sign - "$app/Contents/MacOS/raw-developer-mcp" "$app"
fi

ln -s /Applications "$stage/Applications"
mkdir -p dist
rm -f "dist/$name.dmg"
hdiutil create -volname "RawDeveloper" -srcfolder "$stage" -format UDZO "dist/$name.dmg"
if [ -n "${SIGN_IDENTITY:-}" ] && [ -n "${NOTARY_PROFILE:-}" ]; then
    codesign --timestamp --sign "$SIGN_IDENTITY" "dist/$name.dmg"
    xcrun notarytool submit "dist/$name.dmg" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "dist/$name.dmg"
fi
echo "dist/$name.dmg"
