# Changelog

What is new for the people who use speedRaw. Every entry counts one for the last part of the version number, see [docs/RELEASING.md](docs/RELEASING.md). Work on the website, the packaging scripts or the code itself is not listed.

## Not released yet

Since 0.5.50: 4 new features and 3 fixes, which makes 0.6.57 so far.

### New

- **Color spaces for export:** besides sRGB also Display P3, Adobe RGB, ProPhoto RGB with 16 bits, and your own ICC profiles.
- **Soft proof:** shows while developing how the photo will look on a certain paper, and marks colors that cannot be printed.
- **Author and copyright:** enter your details once, and they become part of every exported JPEG, PNG and TIFF.
- **Watermark:** adds a line of text or your own picture to exported photos.

### Fixed

- Exported TIFF files did not contain any capture data, such as date, camera and aperture.
- Date, camera and exposure of TIFF photos were not shown.
- The target folder and the other choices for exporting were forgotten after quitting.

## 0.5.50 (2027-01-01)

### New

- **Focus stacking:** joins up to 100 raw photos with the focus at different distances into one that is sharp all over, as a DNG.
- **Comparing photos:** shows 2 to 8 selected photos side by side. Zooming and moving works on all of them at once.

## 0.4.48 (2027-01-01)

### New

- **Coming from another program:** stars, flags and keywords are also read from files of darktable, digiKam and Photo Mechanic, and from inside JPEG, TIFF and DNG photos.
- **Adobe settings:** takes over exposure, colors, curves, details and crop from Lightroom Classic and Camera Raw, for as many photos as you like. A mark shows which photos have some. The result is similar, not the same.
- **DxO PhotoLab:** reads stars and keywords from `.dop` files and takes over crop, horizon, light, colors and curves.
- **RawTherapee, ART, darktable and Ansel:** takes over exposure, rotation and crop, from RawTherapee and ART also light and colors.
- **Capture One:** reads stars and keywords of sessions and takes over light, colors, curves, rotation and crop.
- **Lightroom catalogs:** takes over stars, flags, colors, keywords, collections and develop settings of a whole catalog, even if the photos have moved.
- **Color labels:** mark photos in five colors, filter by them and use them for albums. They are also read from other programs.

### Fixed

- Finished pictures that Adobe programs had converted to DNG could not be opened.
- DNG files that Adobe programs had saved smaller were much too bright.
- Importing with copying left files of other programs behind, and their stars and keywords with them.
- Raw photos of many cameras were a little darker than in the camera.
- Edits made outside the program were sometimes only shown after opening the catalog again.

## 0.3.36 (2027-01-01)

### Fixed

- On Windows with a light desktop, the title bar was light at first, and its buttons could not be seen.
- The question before removing a folder from the catalog mixed up its name and the number of photos.
- Messages about a single photo, minute or hour used the plural.
- Some texts were not translated, such as the names of presets in messages.
- Photos without a date were copied to a folder with an English name in every language.

## 0.2.31 (2026-12-31)

The first published version, with 18 new features and 13 fixes since 0.1.0, which was never published.

### New

- **AI assistants:** a server for the Model Context Protocol (MCP) lets assistants such as Claude search, develop and export photos, if you allow it.
- **Keyword suggestions** from a model that runs on your own computer.
- **Search by content:** describe in your own words what is in the photo.
- **People:** recognizes people you have named.
- **Not a person:** a right click sorts out faces that belong to nobody.
- **Automatic masks** for the subject, the background, the sky and any object you click.
- **Cut-outs:** export the subject on a transparent background as PNG.
- **Tone mapping:** standard, linear, ACES Filmic or AgX.
- **HDR:** merges raw photos with different exposures.
- **AI noise reduction** for raw photos, with two models to choose from.
- **Panorama:** joins overlapping raw photos, also in several rows.
- **Remove (AI):** paint over what bothers you, and a model fills in the background.
- **Strength of presets** from 0 to 200 %.
- **Albums that fill themselves** with all photos that fit a filter.
- **Film looks:** 18 looks of color, slide and black and white film and of old prints. All presets are sorted into groups.
- **Zoom** with the mouse wheel and a 100 % button, also while healing and masking.
- **The manual** is part of the program, with chapters and search (F1).
- **Packages** for Debian and Ubuntu, Fedora and openSUSE, and Arch, and a Flatpak.

### Fixed

- Animals were taken for people.
- The settings window changed its height with every page.
- The grid stuttered in large windows.
- The message about a canceled import was partly in German in every language.
- Catalogs of the previous version could not be opened.
- The photo covered part of the side panel while a model was downloaded.
- Switching to *Remove (AI)* turned existing repairs into removals.
- Shift and mouse wheel did not change the size right after a repair.
- In German, manual exposure was called "Handbuch" instead of "Manuell".
- New keywords were missing in the overview until something else changed.
- On Windows, HDR photos and panoramas could not be saved.
- Analyzing photos did not get anywhere on computers without a real graphics card, such as virtual machines.
- On Windows and macOS, the logo and the name appeared twice at the top of the window.
