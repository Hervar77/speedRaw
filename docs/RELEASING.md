# Releasing

Pushing a tag such as `v0.2.31` builds all installers on GitHub (`.github/workflows/release.yml`) and puts them into a draft of the release, together with `packaging/release-notes.md` and the latest section of the changelog. As long as files are missing, its title says so. Check the draft on GitHub, then publish it there: from that moment the website offers these files. Their names never contain the version, because the links on the website rely on that. The installers can also be built by hand:

| System | Command | Result in `dist/` |
|---|---|---|
| Linux | `packaging/linux/build.sh` | `.tar.gz`, also `.deb`, `.rpm` and `.pkg.tar.zst` (Arch) with [nfpm](https://nfpm.goreleaser.com), `.AppImage` with `appimagetool`, `.flatpak` with `flatpak` |
| macOS (Apple chips) | `packaging/macos/build.sh` | `.dmg` |
| Windows | `packaging\windows\build.ps1` | `.msi`, needs the WiX Toolset 3 |

By hand (*Actions > Release > Run workflow*) it also builds for a single system.

### Linux

- The oldest supported system is **Ubuntu 24.04**. Packages for others have to be built there, as on GitHub: programs run on newer systems than the one they were built on, not on older ones. The ready-made ONNX Runtime needs at least this version as well. `packaging/linux/check.py` stops the build on GitHub if anything newer is needed. Older systems can use the Flatpak, which brings its own base.
- `packaging/linux/pack.sh` only makes the packages. GitHub first runs it with placeholders, because building the programs takes more than 20 minutes.
- `packaging/linux/test-all.sh` installs the packages on fresh systems with Ubuntu, Debian, Fedora, openSUSE and Arch, and starts all programs. It needs docker.
- The dependencies are in `packaging/linux/nfpm.yaml`. Most libraries are only opened when needed, so no tool finds them by itself.
- The Flatpak may read and write all of your files, because edits are stored next to the photos. It keeps its catalog and settings in `~/.var/app/org.speedraw.speedRaw`, apart from those of the other packages. Raise `runtime` in `flatpak.sh` once a year.

### Other systems

The scripts for macOS and Windows run on GitHub. The Windows installer has been tried in a virtual machine without a graphics card, the app for macOS not yet on a real Mac.

### The program for AI features

`speedraw-ai` lies next to the program in every installer, without any models.

- **Windows:** ONNX Runtime comes ready-made and expects the shared Visual C++ runtime. The script therefore builds this program separately and adds the runtime files from Visual Studio, as Microsoft allows for its licensed users. They are not updated by Windows, so build with a current Visual Studio. ONNX Runtime needs at least the 2026 version, older ones stop with "unresolved external symbol __std_…".
- **macOS:** the app is only built for Macs with Apple chips. The script stops on other Macs and prints the oldest macOS the program runs on. If it is newer than in `packaging/macos/Info.plist`, only the AI features need it.
- Both scripts stop if a library is missing in the installer or the program does not start.

## Before publishing

1. **Name:** check that nobody else uses it for similar software. In the source code it is only in `APP_NAME` and `APP_FOLDER` (`crates/core/src/lib.rs`). The files in `packaging/` repeat it.
2. **Version:** raise `version` in `Cargo.toml`. It has three parts, such as `1.4.12`: the middle one goes up by one with every release, the last one by the number of new features and fixes since the last version. The last one is never reset, so three changes after `0.1.12` make `0.2.15`. The first one is only changed on purpose. The entries in `CHANGELOG.md` are what is counted: add one with every new feature and fix, and its translation in `docs/CHANGELOG.de.md`, and give the section its version and date before the release.
3. **Licenses:** run `packaging/third_party.py` after changing dependencies.
4. **Patents:** HEIC uses HEVC, which is covered by patents in some countries. Clarify this before selling the program.

## Website

`website/build.py` creates speedraw.org in `target/website`, in English and German, with the manual from `docs/`. It needs nothing but Python. `--serve` shows a draft on this computer.

1. Fill in `website/owner.json` with name, address and email (see `owner.example.json`). The file stays on your computer and is not part of the repository.
2. For the first release, set `RELEASED` to `True` at the top of `website/build.py`.
3. Run `website/build.py --publish`. It stops if anything is missing.
4. Empty the folder of the web server, then upload everything in `target/website` (or the contents of `target/speedraw-website.zip`), including the hidden files `.htaccess`. The web server needs PHP 8.

The download always leads to the latest version, and the web server fetches the changelog from GitHub once an hour (`website/lib/changelog.php`), so nothing has to be uploaded for a new release. Only upload again if the texts or the manual have changed.

The browser of a visitor loads nothing from other servers and uses no cookies. Keep it that way, the privacy policy says so.

## Signing

Without a signature Windows and macOS warn at the first start. You need your own certificates. The scripts only read these variables, nothing is stored in the repository:

| System | Variable | Meaning |
|---|---|---|
| macOS | `SIGN_IDENTITY` | "Developer ID Application" certificate in the keychain (Apple Developer Program) |
| macOS | `NOTARY_PROFILE` | profile from `xcrun notarytool store-credentials` |
| Windows | `SIGN_THUMBPRINT` | thumbprint of a code signing certificate in the certificate store |
