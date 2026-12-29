# Releasing

Pushing a tag such as `v0.1.0` builds all installers on GitHub (`.github/workflows/release.yml`). They can also be built by hand:

| System | Command | Result in `dist/` |
|---|---|---|
| Linux | `packaging/linux/build.sh` | `.tar.gz`, and `.AppImage` if `appimagetool` is installed |
| macOS | `packaging/macos/build.sh` | `.dmg` |
| Windows | `packaging\windows\build.ps1` | `.msi`, needs the WiX Toolset 3 |

The Linux build has been tested. The scripts for macOS and Windows have been written but not run yet.

## Before publishing

1. **Name:** check that nobody else uses it for similar software. In the source code it is only in `APP_NAME` and `APP_FOLDER` (`crates/core/src/lib.rs`). The files in `packaging/` repeat it.
2. **Version:** raise `version` in `Cargo.toml`.
3. **Licenses:** run `packaging/third_party.py` after changing dependencies.
4. **Patents:** HEIC uses HEVC, which is covered by patents in some countries. Clarify this before selling the program.

## Signing

Without a signature Windows and macOS warn at the first start. You need your own certificates. The scripts only read these variables, nothing is stored in the repository:

| System | Variable | Meaning |
|---|---|---|
| macOS | `SIGN_IDENTITY` | "Developer ID Application" certificate in the keychain (Apple Developer Program) |
| macOS | `NOTARY_PROFILE` | profile from `xcrun notarytool store-credentials` |
| Windows | `SIGN_THUMBPRINT` | thumbprint of a code signing certificate in the certificate store |
