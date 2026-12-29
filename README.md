# RawDeveloper

A non-destructive raw photo editor in Rust for Windows, Linux and macOS.

- **Two ways to work:** open folders directly, or manage photos in a catalog with albums, keywords, search and filters. Photos stay where they are, or are copied from a card and verified.
- **Editing:** white balance, light, tone curve, color, color mixer, color grading, texture, clarity, dehaze, vignette, grain, sharpening, noise reduction, crop, perspective and automatic alignment.
- **Local adjustments:** masks from brush, gradients, luminance and color ranges. Healing and cloning.
- **Lens correction** with profiles from the Lensfun project. Color fringes are measured in the photo itself.
- **Presets**, copying settings to many photos, and named snapshots.
- **Formats:** raw files of all common cameras, JPEG, PNG, TIFF, HEIC, AVIF and JPEG XL. Export as JPEG, 16-bit TIFF or DNG (lossless conversion of raw files).
- **Fast:** everything runs on the graphics card, or completely on the CPU if there is none.
- **Your files stay yours:** originals are never changed. Edits are stored in XMP files next to the photos (`IMG_1234.CR3.xmp`). There is no cloud and no account.

How to use it: [manual](docs/MANUAL.md), [Handbuch auf Deutsch](docs/MANUAL.de.md).

The Linux version is tested. Windows and macOS are supported in the code, but have not been tried yet.

## Building

You need Rust 1.95 or newer and a C compiler (Linux: gcc or clang, macOS: `xcode-select --install`, Windows: Visual Studio Build Tools with C++).

```bash
cargo run --release -p lrc-app                      # catalog
cargo run --release -p lrc-app -- /path/to/folder   # folder without the catalog
cargo run --release -p lrc-cli -- photo.cr3 photo.jpg --exposure 0.5
cargo test --workspace
```

Installers are described in [docs/RELEASING.md](docs/RELEASING.md), new languages in [docs/TRANSLATING.md](docs/TRANSLATING.md).

`experiments/mask-models` checks whether AI models run on your graphics card. It downloads ONNX Runtime when it is built for the first time.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE). Libraries and their licenses are listed in [THIRD-PARTY.md](THIRD-PARTY.md). Lens profiles come from the [Lensfun project](https://lensfun.github.io/) (CC BY-SA 3.0).
