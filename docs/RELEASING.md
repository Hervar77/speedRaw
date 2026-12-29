# Releasing

Pushing a tag such as `v0.1.0` builds all installers on GitHub (`.github/workflows/release.yml`). They can also be built by hand:

| System | Command | Result in `dist/` |
|---|---|---|
| Linux | `packaging/linux/build.sh` | `.tar.gz`, and `.AppImage` if `appimagetool` is installed |
| macOS | `packaging/macos/build.sh` | `.dmg` |
| Windows | `packaging\windows\build.ps1` | `.msi`, needs the WiX Toolset 3 |

By hand (*Actions > Release > Run workflow*) it also builds for a single system. Windows and above all macOS use up many of the free minutes of a private repository.

The Linux build has been tested. The scripts for macOS and Windows have been written but not run yet.

### The program for AI features

`raw-developer-ai` lies next to the program in every installer, without any models.

- **Windows:** ONNX Runtime comes ready-made and expects the shared Visual C++ runtime. The script therefore builds this program separately and adds the runtime files from Visual Studio, as Microsoft allows for its licensed users. They are not updated by Windows, so build with a current Visual Studio.
- **macOS:** only for Macs with Apple chips, because ONNX Runtime with WebGPU is not available ready-made for Intel processors. There the app is built without AI features. The script prints the oldest macOS the program runs on. If it is newer than in `packaging/macos/Info.plist`, only the AI features need it.
- Both scripts stop if a library is missing in the installer or the program does not start.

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
