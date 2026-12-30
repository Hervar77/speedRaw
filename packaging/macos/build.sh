#!/bin/sh
# Builds dist/raw-developer-<version>-macos-arm64.dmg on a Mac with an Apple chip. Macs with Intel
# processors are not supported.
#
# Signing is optional and controlled by environment variables:
#   SIGN_IDENTITY     name of the "Developer ID Application" certificate in the keychain
#   NOTARY_PROFILE    profile created with "xcrun notarytool store-credentials"
# Without them the app only gets an ad-hoc signature. Other Macs then warn at the first start.
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name="raw-developer-$version-macos-arm64"
target=aarch64-apple-darwin
# Also stops in a terminal or with a Rust that only runs through Rosetta.
if [ "$(uname -m)" != arm64 ] || ! rustc -vV | grep -q "^host: $target\$"; then
    echo "This needs a Mac with an Apple chip and Rust for $target" >&2
    exit 1
fi

# The program must not contain the folders of the computer it was built on. The separator allows
# spaces in them.
separator=$(printf '\037')
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home${separator}--remap-path-prefix=$PWD=/src"
cargo build --profile dist --locked -p rd-app -p rd-mcp
cargo build --profile dist --locked -p rd-ai-helper
ai="libwebgpu_dawn.dylib raw-developer-ai"

stage="target/package/macos"
app="$stage/RawDeveloper.app"
rm -rf "$stage"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/dist/raw-developer target/dist/raw-developer-mcp "$app/Contents/MacOS/"
for part in $ai; do
    # The library is a link into the cache of the build.
    cp -L "target/dist/$part" "$app/Contents/MacOS/"
    chmod 755 "$app/Contents/MacOS/$part"
done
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
    # Libraries first, the app as a whole last.
    for part in $ai raw-developer-mcp; do
        codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$app/Contents/MacOS/$part"
    done
    codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$app"
else
    for part in $ai raw-developer-mcp; do
        codesign --force --sign - "$app/Contents/MacOS/$part"
    done
    codesign --force --sign - "$app"
fi
codesign --verify --deep --strict "$app"

for part in $ai; do
    file="$app/Contents/MacOS/$part"
    # Everything has to be part of the system or of the app.
    otool -L "$file" | tail -n +2 | awk '{print $1}' | while read -r library; do
        case $library in
            /usr/lib/* | /System/Library/*) ;;
            @rpath/*) [ -f "$app/Contents/MacOS/${library#@rpath/}" ] || { echo "$part needs $library" >&2; exit 1; } ;;
            *) echo "$part needs $library" >&2; exit 1 ;;
        esac
    done
    echo "$part: oldest macOS$(otool -l "$file" | awk '$1 == "minos" {print " " $2; exit}')"
done
# Ends by itself without any requests.
echo | "$app/Contents/MacOS/raw-developer-ai" --models target/package --cpu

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
