<p align="center">
  <img src="packaging/icon/icon.png" width="128" height="128" alt="speedRaw icon: a glowing aperture on a dark tile">
</p>

<h1 align="center">speedRaw</h1>

<h3 align="center">The quick way from raw file to finished photo.</h3>

<p align="center">
  <b>A fast, non-destructive raw developer and photo library, written in Rust.</b><br>
  Runs on the graphics card, works without the cloud, and never touches your originals.
</p>

<p align="center">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written_in-Rust-e56c30?style=flat-square&logo=rust&logoColor=white">
  <img alt="Linux, Windows and macOS" src="https://img.shields.io/badge/Linux_%C2%B7_Windows_%C2%B7_macOS-3a3a3d?style=flat-square">
  <a href="LICENSE"><img alt="License: GPL 3.0 or later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-3a3a3d?style=flat-square"></a>
  <img alt="Latest version" src="https://img.shields.io/github/v/release/Hervar77/speedRaw?style=flat-square&label=version&color=f5a246">
  <br>
  <img alt="AI: optional, runs on your own computer" src="https://img.shields.io/badge/AI-optional_%C2%B7_runs_locally-e56c30?style=flat-square">
  <img alt="MCP server included" src="https://img.shields.io/badge/MCP-included-3a3a3d?style=flat-square">
  <img alt="No telemetry, no account, no cloud" src="https://img.shields.io/badge/no-telemetry_%C2%B7_account_%C2%B7_cloud-3a3a3d?style=flat-square">
</p>

<p align="center">
  <img src="docs/images/hero.webp" alt="The Develop view of speedRaw: a mountain lake with its reflection, presets on the left, histogram and light sliders on the right, more photos in the filmstrip" width="100%">
</p>

<p align="center">
  <a href="#develop">Develop</a> ·
  <a href="#film-looks">Film looks</a> ·
  <a href="#masks">Masks</a> ·
  <a href="#remove-things">Remove things</a> ·
  <a href="#focus-stacking-hdr-and-panoramas">Focus stacking, HDR, panoramas</a> ·
  <a href="#library">Library</a> ·
  <a href="#compare-photos">Compare</a> ·
  <a href="#switching-from-other-programs">Switching</a> ·
  <a href="#ai-assistants-mcp">AI assistants</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#download">Download</a> ·
  <a href="#building">Building</a> ·
  <a href="docs/MANUAL.md">Manual</a> ·
  <a href="docs/MANUAL.de.md">Handbuch</a>
</p>

## Develop

speedRaw never writes to your originals. Edits go into a small XMP file next to the photo (`IMG_1234.CR3.xmp`), move along with it, and can be changed at any time.

- **Start with one click:** light and white balance can be set automatically, crooked horizons and converging lines are straightened, and the lens is recognized and corrected with the profiles of the Lensfun project.
- **Then go as deep as you like:** tone curves, an eight-color mixer, color grading, clarity and dehaze, sharpening, film grain, and four ways of tone mapping (standard, linear, ACES Filmic, AgX).
- **High ISO:** two optional models remove noise from raw photos far better than a slider can.
- **See the print in advance:** the soft proof shows a photo with the profile of your lab or paper, including its tone, and marks colors that cannot be printed.
- **Change your mind:** compare before and after with a slider, jump to any step in the history, keep versions of a photo as snapshots, and copy settings to a whole series.

**Formats:** raw files of all common cameras, JPEG, PNG, TIFF, HEIC, AVIF and JPEG XL. Export as JPEG, PNG or 16-bit TIFF in sRGB, Display P3, Adobe RGB, ProPhoto RGB or with your own ICC profile, or as DNG, which keeps the raw data without loss. Your name, copyright and a watermark can be added on the way.

## Film looks

29 presets come with the program, sorted into short groups. Among them are looks of color film, slide film, black and white film and old prints, including their grain. Hover to preview one, click to apply it, and set its strength from 0 to 200 %. They are our own designs made by eye, not measurements of particular films.

<p align="center">
  <img src="docs/images/looks.webp" alt="The same mountain valley six times: original, warm portrait film, cinema film for the night, historic slide film, early black and white film, instant picture" width="100%">
</p>

## Masks

Limit any adjustment to a part of the photo with a brush, linear and radial gradients, or a range of brightness or color. Add, subtract and intersect them as you like. With an optional model, speedRaw finds the subject, the background, the sky, or any object you click.

<p align="center">
  <img src="docs/images/masks.webp" alt="A fox in the snow, found automatically: the mask covers it in red down to the fine hairs" width="100%">
  <br>
  <sub>One click on <i>Subject</i>. The mask is saved with your edit and also works on computers without the model.</sub>
</p>

## Remove things

Paint over wires, signs or passers-by, and an optional model fills in the background. The fine detail comes from the surroundings in the same photo. For dust and small spots there are healing and cloning, without any model.

<p align="center">
  <img src="docs/images/remove.webp" alt="Before and after: a dead tree trunk in front of a forest has disappeared" width="100%">
</p>

## Focus stacking, HDR and panoramas

Select the shots, click once, and get a new DNG file that you develop like any other raw photo.

| | Joins | Good to know |
|---|---|---|
| **Focus stacking** | 2 to 100 raw photos with the focus at different distances | Sharp from front to back, for macro, products and landscapes. The change in size while focusing is evened out, and broken sensor pixels are removed. |
| **HDR** | 2 to 9 raw photos with different exposures | Handheld series are aligned, and moving things appear only once. |
| **Panorama** | 2 to 30 overlapping raw photos, also in several rows | Seams run around moving things, and different brightness is evened out. |

## Library

Work directly in your folders without importing anything, or use the catalog to keep track of everything. Photos stay where they are, or are copied from a card and verified.

<p align="center">
  <img src="docs/images/library.webp" alt="The Library with rated photos in a grid, folders, albums, filters and keywords on the left, histogram, rating, keywords with suggestions and capture data on the right" width="100%">
</p>

- **Sort out quickly** with stars, flags, color labels and keywords, all from the keyboard.
- **Albums that fill themselves:** save a filter as an album, and it always contains every photo that fits.
- **Search in your own words, if you want:** a model on your computer finds photos of “a rider in a red jacket” and suggests keywords. It can also recognize people you have named.

## Compare photos

Put 2 to 8 photos next to each other to find the best one of a series. They zoom and move together, and if the subject has moved between the shots, you can shift a single photo. Stars and flags are for the one you clicked.

<p align="center">
  <img src="docs/images/compare.webp" alt="Two photos of the same valley side by side: on the left in black and white around 1920, on the right in color in 2021" width="100%">
  <br>
  <sub>The valley of Grinnell Glacier around 1920 and in 2021.</sub>
</p>

## Switching from other programs

speedRaw reads what other programs have stored with your photos and leaves their files as they are.

| Program | Organizing | Developing |
|---|---|---|
| Lightroom Classic | The whole catalog: stars, flags, colors, keywords and collections | Light, colors, curves, details, crop |
| Camera Raw, Bridge | Stars, colors, keywords | Light, colors, curves, details, crop |
| Capture One | Stars and keywords of sessions | Light, colors, curves, rotation, crop |
| DxO PhotoLab | Stars, keywords | Light, colors, curves, horizon, crop |
| RawTherapee, ART | Stars | Light, colors, rotation, crop |
| darktable, Ansel | Stars, keywords | Exposure, rotation, crop |
| digiKam, Photo Mechanic | Stars, keywords | – |

Every program computes differently, so the result looks similar, but not the same. Masks and retouching are left out. More in the [manual](docs/MANUAL.md#coming-from-another-program).

<sub>All product names and trademarks belong to their respective owners. speedRaw is not affiliated with them, and they neither support nor endorse it.</sub>

## AI assistants (MCP)

`speedraw-mcp` is a server for the [Model Context Protocol](https://modelcontextprotocol.io). It lets assistants such as Claude work with your photos: search, look at them, develop them, organize and export. It runs locally and without a window, and the assistant starts it itself.

You decide what is allowed. Without options it can only look:

```json
{
  "mcpServers": {
    "speedraw": {
      "command": "/path/to/speedraw-mcp",
      "args": ["--allow-edit", "--export-folder", "/home/you/Pictures/AI"]
    }
  }
}
```

Originals are never changed, photos cannot be deleted, and your own edit is kept as a snapshot before the assistant changes a photo for the first time. All options are in the [manual](docs/MANUAL.md#ai-assistants-mcp).

## Privacy

**No telemetry, no account, no cloud.** Photos, catalog, edits and crash reports stay on your computer.

**All AI features are optional and run on your own computer.** speedRaw is complete without them. A model is only fetched when you click *Download model* in the settings, once, from huggingface.co or github.com. This is the only thing the internet is used for. After that everything works offline: no photo, no face, no name and no keyword leaves your computer. Faces and names can be deleted completely at any time. The models run in a separate program, `speedraw-ai`, and the editor itself contains no network code.

**AI assistants are something else**, and only connected if you set them up yourself: an assistant connected through `speedraw-mcp` receives the pictures it looks at and their capture data. If it runs in the cloud, they go to its provider.

## Download

**[Get the latest version](https://github.com/Hervar77/speedRaw/releases/latest)**, or [build speedRaw yourself](#building).

| System | Packages | State |
|---|---|---|
| **Linux** | `.deb`, `.rpm`, Arch, Flatpak, AppImage, `.tar.gz` | In daily use during development. Installing is tested on Ubuntu 24.04, Debian 13, Fedora, openSUSE Tumbleweed and Arch |
| **Windows** | `.msi` | Tried on Windows 11 |
| **macOS** | `.dmg` for Apple chips (M1 or newer) | Builds, all tests pass, but nobody has tried the app yet |

The Linux packages need Ubuntu 24.04, Debian 13 or anything newer. The Flatpak brings its own base, so it is meant for older systems too. A graphics card makes everything faster, but is not required.

The manual is part of the program: press <kbd>F1</kbd>. You can also read it here in [English](docs/MANUAL.md) or [German](docs/MANUAL.de.md).

## Building

You need Rust 1.95 or newer and a C compiler (Linux: gcc or clang, macOS: `xcode-select --install`, Windows: Visual Studio Build Tools with C++).

`./run.sh` (Linux, macOS) or `.\run.cmd` (Windows) builds the program and its AI features if something has changed, and starts it. A folder can be given as an argument. Or directly with cargo:

```bash
cargo run --release -p rd-app                      # catalog
cargo run --release -p rd-app -- /path/to/folder   # folder without the catalog
cargo run --release -p rd-cli -- photo.cr3 photo.jpg --exposure 0.5
cargo build --release -p rd-mcp                    # server for AI assistants
cargo build --release -p rd-ai-helper              # AI features, has to lie next to the program
cargo test --workspace
```

`./clean.sh` or `.\clean.cmd` deletes everything that was created by building, including finished installers in `dist`.

What has changed is in the [changelog](CHANGELOG.md). Installers are described in [docs/RELEASING.md](docs/RELEASING.md), new languages in [docs/TRANSLATING.md](docs/TRANSLATING.md). `experiments/mask-models` checks whether AI models run on your graphics card. It downloads ONNX Runtime when it is built for the first time.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE). Libraries and their licenses are listed in [THIRD-PARTY.md](THIRD-PARTY.md). Lens profiles come from the [Lensfun project](https://lensfun.github.io/) (CC BY-SA 3.0).

The photos on this page are in the public domain. Where they come from is listed in [docs/images](docs/images/README.md).
