# RawDeveloper

A non-destructive raw photo editor in Rust for Windows, Linux and macOS (Apple chips).

- **Two ways to work:** open folders directly, or manage photos in a catalog with albums (also ones that fill themselves), keywords, search and filters. Photos stay where they are, or are copied from a card and verified.
- **Editing:** white balance, light, tone curve, color, color mixer, color grading, texture, clarity, dehaze, vignette, grain, sharpening, noise reduction, crop, perspective and automatic alignment.
- **Local adjustments:** masks from brush, gradients, luminance and color ranges. Healing and cloning.
- **Lens correction** with profiles from the Lensfun project. Color fringes are measured in the photo itself.
- **Presets** with adjustable strength, among them looks of analog color, slide and black and white film, copying settings to many photos, and named snapshots.
- **Formats:** raw files of all common cameras, JPEG, PNG, TIFF, HEIC, AVIF and JPEG XL. Export as JPEG, PNG, 16-bit TIFF or DNG (lossless conversion of raw files).
- **Panorama:** join overlapping raw photos into one DNG, also several rows. Lens errors, different brightness and moving things are taken care of.
- **HDR:** merge raw photos with different exposures into one DNG, aligned and without ghosts, and choose the tone mapping (standard, linear, ACES Filmic, AgX).
- **Fast:** everything runs on the graphics card, or completely on the CPU if there is none.
- **Keywords and search by content, if you want:** a model that runs on your own computer suggests keywords and finds photos by a description such as “rider in a red jacket”. It is downloaded only when you ask for it in the settings. Recognizing people you have named works the same way.
- **Removing things, if you want:** paint over wires, signs or passers-by, and a model fills in the background.
- **AI noise reduction, if you want:** two models for raw photos, chosen for each photo, with adjustable strength.
- **Automatic masks, if you want:** find the subject, background, sky or any object you click, adjust it on its own, or export the subject on a transparent background.
- **AI assistants, if you want:** a built-in [MCP server](#ai-assistants-mcp) lets assistants such as Claude develop your photos.
- **Your files stay yours:** originals are never changed. Edits are stored in XMP files next to the photos (`IMG_1234.CR3.xmp`).

## AI assistants (MCP)

`raw-developer-mcp` is a server for the [Model Context Protocol](https://modelcontextprotocol.io). It runs locally and without a window, and the assistant starts it itself. An assistant can use it to

- **find** photos in the catalog by date, camera, keyword, rating or album, and read their capture data,
- **look** at photos, enlarge details, and try settings without saving them,
- **develop** them completely: all sliders, curves, color grading, presets, automatic values, crop and alignment, masks and repairs,
- **organize** them with stars, flags, keywords and albums,
- **export** them as JPEG, PNG, TIFF or DNG.

You decide what is allowed. Without options it can only look:

```json
{
  "mcpServers": {
    "raw-developer": {
      "command": "/path/to/raw-developer-mcp",
      "args": ["--allow-edit", "--export-folder", "/home/you/Pictures/AI"]
    }
  }
}
```

Originals are never changed, photos cannot be deleted, and your own edit is kept as a snapshot before the assistant changes a photo for the first time. All options are in the [manual](docs/MANUAL.md#ai-assistants-mcp).

## Privacy

RawDeveloper has no telemetry and does not send any data anywhere. It needs no account and no cloud. Photos, catalog, edits and crash reports stay on your computer.

**All AI features run on your own computer.** Only the models have to be fetched once, when you click *Download model* in the settings, from huggingface.co or github.com. This is the only thing the internet is used for. After that keywords, search, people, masks, removing things and noise reduction work completely offline: no photo, no face, no name and no keyword leaves your computer. Faces and names can be deleted completely at any time. The models run in a separate program, `raw-developer-ai`. The editor itself contains no network code, and without any model it does everything else just the same.

AI assistants are something else, and only connected if you set them up yourself: an assistant connected through `raw-developer-mcp` receives the pictures it looks at and their capture data. If it runs in the cloud, they go to its provider.

## Manual

How to use it: [manual](docs/MANUAL.md), [Handbuch auf Deutsch](docs/MANUAL.de.md).

For Linux there are packages for Debian and Ubuntu, Fedora and openSUSE, and Arch, a Flatpak, an AppImage and a `.tar.gz`. They need Ubuntu 24.04, Debian 13 or anything newer, only the Flatpak also runs on older systems.

The Linux version is tested. Windows and macOS are supported in the code, but have not been tried yet. Macs need an Apple chip (M1 or newer), Intel processors are not supported.

## Building

You need Rust 1.95 or newer and a C compiler (Linux: gcc or clang, macOS: `xcode-select --install`, Windows: Visual Studio Build Tools with C++).

```bash
cargo run --release -p rd-app                      # catalog
cargo run --release -p rd-app -- /path/to/folder   # folder without the catalog
cargo run --release -p rd-cli -- photo.cr3 photo.jpg --exposure 0.5
cargo build --release -p rd-mcp                    # server for AI assistants, see the manual
cargo build --release -p rd-ai-helper              # AI features, has to lie next to the program
cargo test --workspace
```

Installers are described in [docs/RELEASING.md](docs/RELEASING.md), new languages in [docs/TRANSLATING.md](docs/TRANSLATING.md).

`experiments/mask-models` checks whether AI models run on your graphics card. It downloads ONNX Runtime when it is built for the first time.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE). Libraries and their licenses are listed in [THIRD-PARTY.md](THIRD-PARTY.md). Lens profiles come from the [Lensfun project](https://lensfun.github.io/) (CC BY-SA 3.0).
