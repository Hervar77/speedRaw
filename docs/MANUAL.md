# Manual

At the top left you switch between the *Library* and *Develop*. The menu at the top right contains commands for opening and importing, the settings, the help and information about the program. Press F1 for this manual and a list of all keys. On a Mac, use Cmd instead of Ctrl.

## Getting started

- **Open a folder:** click *Open folder …* on the left or drop a folder onto the window. You can edit right away, nothing is imported.
- **Use the catalog:** click *Import photos …* on the left. Photos either stay where they are, or are copied, for example from a card. Every copy is verified, and nothing is deleted from the card. While copying, raw photos can be converted to DNG. The conversion is lossless, and every DNG is compared with its original.

Both ways can be mixed. If you edit a photo directly in its folder, the catalog picks up the change at the next start or when you press F5.

## Coming from another program

speedRaw reads what other programs have stored with your photos, without changing their files:

- **Stars, flags, color labels and keywords** appear by themselves when you open or import a folder. This works with Lightroom Classic, Bridge, Camera Raw, darktable, digiKam and Photo Mechanic, as long as they write XMP, and with the files of DxO PhotoLab (`.dop`), RawTherapee (`.pp3`), ART (`.arp`) and sessions of Capture One. In JPEG, TIFF and DNG photos the information may also be inside the photo.
- **Develop settings** of Lightroom Classic, Camera Raw, DxO PhotoLab, Capture One, RawTherapee, ART, darktable and Ansel: photos that have some carry an orange mark at the bottom right, and a bar above the photos offers to take them over. For single photos, select them and right click, *Take over settings of other programs*. *Later* hides the bar until the next start, and you can turn it off in the settings. Exposure, colors, curves, details and crop are taken over. The result is only similar, because each program computes differently. Masks, retouching, camera profiles and film looks are left out, and with PhotoLab also white balance, noise reduction and Smart Lighting, with Capture One layers and white balance, with RawTherapee white balance and curves. From darktable only exposure, rotation and crop can be used, because its other modules work in a different way. Ctrl + Z undoes it.

**A whole catalog of Lightroom Classic:** quit Lightroom, then choose *Take over Lightroom catalog …* in the menu at the top right, or drop the `.lrcat` file onto the window. speedRaw shows what is in it and where the photos used to be. If they have moved, choose the new folder. A part of them is enough, only photos that are really there are taken over, and the size of raw files is compared to be sure. Collections become albums. Smart collections and virtual copies are left out. Neither the catalog nor your photos are changed.

Without the catalog, select all photos in Lightroom and choose *Metadata > Save Metadata to File* there, so that everything except for the collections is next to the photos.

As soon as you change something in speedRaw, its own file counts. Photos that are already in the catalog keep their stars and keywords.

## Albums

Drag the selected photos from the library onto an album on the left, or onto *New album …* to create an album from them. The files stay where they are, and a photo can be in several albums. Esc cancels dragging. Albums exist only in the catalog, so photos from a folder have to be imported first.

**Albums that fill themselves:** set a *Filter* on the left, for example at least 4 stars and a keyword, then click *Save as album …* below it. From then on the album always contains all photos that fit, including those you rate or import later. Text, stars, *Picked* or *Rejected*, *Edited* and a keyword can be kept, for a single folder if you like. A right click on the album changes the conditions. Searches for picture content and people cannot be saved as an album.

## Removing from the catalog

Right click a folder on the left:

- **Remove from catalog:** takes the folder with all its photos out of the catalog. The files and their edits stay on disk, only the albums are forgotten.
- **Remove missing photos:** for files you have deleted outside the program. Only possible while the folder is reachable.
- **Folder was moved:** tells the catalog the new place, so that nothing is lost.

A folder disappears by itself as soon as it has no photos left in the catalog.

## Finding and rating

| Key | Effect |
|---|---|
| G, D | Library, develop photo |
| R, Shift + R | Rotate right, left |
| 0 to 5 | Stars |
| P, X, U | Pick, reject, remove flag |
| 6 to 9 | Red, yellow, green or blue label, once more removes it |
| Ctrl + F | Search in name, folder, camera, lens, date and keywords |

Select several photos with Ctrl or Shift and a click. Ratings, keywords, presets and copied settings then apply to all of them. A right click opens more commands.

The left side also contains the **filter**: a search field, photos that are picked, rejected, edited or rated, a minimum number of stars, and the order. Below it are all **keywords** of the photos that are open. A click shows only the photos with this keyword. The numbers say how many photos there are.

The bar above the photos in the library applies to all selected photos: rotating left and right, *Apply preset*, *Copy settings*, *Paste settings*, *Reset edits*, *HDR*, *Panorama* and *Focus stacking*. Rotating leaves the files alone, like all edits. The first button hides the left side. Ctrl + Z in the library takes back the last of these changes. Photos you have edited further in the meantime are left alone.

## Right side of the library

It is always visible. While developing, the same information is behind the symbol (i).

- **Histogram:** all colors together, one of them, or the luminance (L).
- **Clipping warning:** a dot appears at the moon or the sun if parts of the photo are completely black or white. Click the symbol to mark these areas in blue or red, or press J for both.
- **Shot:** sensitivity, aperture, time, exposure compensation, focal length, exposure program, metering, flash, format and position. Hover over a symbol to see its meaning. If the sensor is smaller than full frame, the focal length below also shows the full-frame value, for example *9 mm (24 mm full frame)*.
- **Everything else in the file** follows in groups: camera and lens, image and file, description and rights, location. Entries that are missing in the photo are left out.
- **Keywords** can be changed right there.
- **Rating:** stars, flags and color labels for all selected photos, right below the histogram. Labels are free to mean what you like, such as “to print”. The colors on the left under *Filter* show only photos with that label. While developing, the group is with the information (I). The keys 0 to 9, P, X and U work everywhere.
- **Export** is the last section of the library, for all selected photos.

## Developing

The right side contains the histogram, and below it a row of buttons to switch between: *Basic adjustments* (E) with light, color, effects, detail and optics, *Curves and colors* (K) with tone curve, color mixer and color grading, then crop, healing, masks and information. A second click on a tool leads back to the sliders. Click a title to collapse a group. The left side contains presets, snapshots and the history. The buttons at both ends of the bar above the photo hide and show the two sides, so do Shift + P for the left one and a second E or K for the right one.

Double-click a slider to reset it. The bar above the photo contains undo, redo, the comparison of before and after, and the export.

- **Before and after:** only the photo before, both side by side, both on top of each other, or both in the same place with a slider to drag. V switches the comparison used last on and off. Zooming and moving always affect both pictures.
- **Automatic (Ctrl + U):** sets all sliders under *Light* to match the photo. *Only exposure* leaves the others alone. *Auto* under *Color* finds the white balance from the nearly gray parts of the photo. All values can be changed afterwards.

- **Tone mapping** under *Light* decides how the light of the scene becomes brightness on the screen. *Standard* looks similar to the picture of the camera. *Linear* is flat and dark, for editing from scratch. *ACES Filmic* has the firm contrast of film, with softer bright areas than *Standard*. *AgX* is soft and leads bright, strong colors gently to white, for example in sunsets or stage light. With the last two, bright areas are compressed when you raise the exposure, instead of being cut off.
- **Zoom:** the mouse wheel zooms smoothly at the pointer. Hold it down and drag to move the photo, on a touchpad swipe with two fingers (on Windows this may zoom instead). This also works while healing and masking. Switch to 100 % and back with the button *100 %* above the photo, the space bar, or a click into the photo unless a tool needs the click. Judge sharpness and noise at 100 %.
- **Crop (C):** drag the frame, or the grips at the corners to rotate. *Level*, *Vertical* and *Full* align the photo automatically.
- **Detail:** raw files are sharpened slightly and freed from color noise automatically. Both can be changed.
- **AI noise reduction** (raw files only): removes noise much better than the slider, useful from about ISO 3200. Download a model once in the settings under *Artificial intelligence*, then choose it under *Detail* for each photo. *RawNIND* (58 MB) is fast and supports all sensors and merged HDR photos. *Okeinla* (109 MB) is slower and usually a little cleaner, but only supports the usual sensors (Bayer, not Fujifilm X-Trans). Try both, and lower the *Strength* if a photo looks too smooth. It takes a few seconds on the graphics card and up to half a minute without one, you can go on working meanwhile. Results are kept in the cache.
- **Optics:** the lens is detected automatically. *Purple fringes* helps with colored edges in front of and behind the focus.

## Masks (M)

A mask limits sliders to a part of the photo. Choose a shape and drag in the photo, or paint with the brush.

- The masks form a list like layers: the eye hides a mask, the trash can deletes it.
- *Add*, *Subtract* and *Intersect* combine several shapes. A linear gradient intersected with a luminance range darkens only the bright sky, for example.
- O shows the mask in red. Shift and the mouse wheel change the brush size, Alt erases.

The program can also find areas by itself. To use this, click *Download model* once under *New mask* or in the settings under *Masks* (584 MB). Everything is computed on your computer.

- *Subject* finds what stands out, such as people, animals or vehicles. *Background* is everything else. This takes a few seconds.
- *Sky* finds the sky, including gaps between branches in most cases.
- *Object*: click something in the photo. If a part is missing, click it as well. A click with Alt takes something out again.
- The result is a mask like any other. Use *Add* or *Subtract* with the brush to correct it. It is stored with your edits and also works on computers without the model.

## Healing (H)

Click on a spot or paint over it. A suitable source is found automatically. White marks the spot, orange its source. Drag either of them if the result does not fit. *Heal* adapts brightness and color, *Clone* copies without changes. Shift and the mouse wheel change the size for the next spot, the slider *Size* also that of a selected one.

*Remove (AI)* makes things disappear that do not belong in the picture, such as wires, signs or people in the background. A model imagines what is behind them, the fine details come from the surroundings in the same photo. Paint generously over everything that has to go, its shadow included: the model continues whatever is left at the edge. It works best for small things in front of a calm background, large areas easily become blurred. If you move or enlarge the marked area, it is computed again. Existing repairs stay as they are when you switch to *Remove (AI)*. They are only shown faintly then, and can be clicked again after switching back.

Download a model for it once in the settings under *Artificial intelligence*: the large one (208 MB) for the graphics card or the small one (93 MB) for the processor. Their results are equally good. If you have both, the program takes the one that fits your settings. The result is kept in the `.xmp` file, so a finished photo also looks right on computers without the model.

## Presets, snapshots, history

Hover over a preset to preview it. The presets are sorted into groups, a click on the title opens or closes one. *Color film*, *Slide film*, *Old prints* and most of *Black and white* resemble analog film including its grain. They are designs of our own made by eye, not measurements of particular films, and leave your exposure and the other sliders under *Light* alone. After the click a slider *Strength* from 0 to 200 % appears below it until you change something else. *Save as preset* stores the current sliders. *Take snapshot* keeps the current state of a photo so that you can return to it.

The *history* lists every step since the photo was opened, the latest at the top. Click a step to go there. The later ones stay until you change something. The history is forgotten when you quit, your edits are not. Take a snapshot of a state you want to keep.

Ctrl + Shift + C copies settings, Ctrl + Shift + V pastes them, in the library to all selected photos.

## Export (Ctrl + E)

JPEG, PNG or TIFF with 16 bits, at full size or limited to a long edge. Existing files are never overwritten.

The **target folder** is the subfolder *Export* next to the photo or, if you choose so, always the same folder. speedRaw remembers it and your other choices for the next time.

Choose the **color space** below. The matching color profile is always part of the file:

| Color space | For |
|---|---|
| sRGB | The internet, phones and most photo labs. Always right if you are not sure. |
| Display P3 | Stronger colors on newer phones, Apple devices and good monitors |
| Compatible with Adobe RGB (1998) | Printing, if the lab or program asks for it |
| ProPhoto RGB | Going on working in other programs, only as TIFF or PNG, with 16 bits |
| Own profile … | An ICC profile from a file, for example from a lab. It has to be for RGB, not for CMYK. |

Larger is not automatically better: programs and labs that ignore the profile show a photo in a large color space too pale. While developing, you only see colors within sRGB, so very strong ones can be a little stronger in the file.

PNG can *cut out the subject*: only what the first mask with a subject or object shows remains, the rest is transparent. Create that mask first. Corrections you made to the mask count too, its sliders are optional.

DNG keeps the original raw data without loss, so it is only available for raw photos. Your edits do not change the picture data. They are stored next to it as an `.xmp` file, which only this program understands.

**Author and rights:** in the settings under *Author and watermark*, enter your name, copyright, email, website and terms of use. All of it is optional. It is part of every exported JPEG, PNG and TIFF from then on, and other programs can read it. Insert the sign © with the button next to the field, or type `(c)`. If the field is empty, the button fills in the whole line with your name. The button *Year* inserts `{year}`, which becomes the year in which each photo was taken. If you leave author or copyright empty, what your camera has noted there is kept. Every file also says that it was edited with speedRaw. The place where the photo was taken is not passed on.

**Watermark:** on the same page, set up a line of text or your own picture, best a PNG with a transparent background. Choose the place with a click into the preview, which also shows size and opacity right away. The size depends on the photo, so the watermark looks the same at every export size. Turn it on with *Add watermark* when exporting. Your original is not touched.

DNG files get neither, they only contain the unchanged raw data.

## Soft proof: seeing the print in advance

Paper shows fewer colors than a monitor, and black looks weaker on it. Press **S** or click *Soft proof* above the photo to see while developing how the photo will look in print.

Choose the profile on the left of the bar. *Printers and papers on this computer* lists the profiles that came with your system or printer driver. Load the one of your lab or paper with *Own profile …*, the `.icc` file is usually on the website of the company. CMYK profiles of print shops work here, too.

- **Mark colors:** colors that cannot be printed become magenta. Take back the saturation there, for example. Small areas usually do not matter.
- **Show paper:** imitates the tone of the paper and its weaker black. This looks dull at first, until your eyes have adjusted. The area around the photo gets the color of the paper for this reason.
- **Keep gradations:** moves all colors a little closer together, so that strong colors keep their detail. Without it, only colors that cannot be printed are replaced and all others stay exact. Try what suits the photo better.
- **Comparing:** the comparison views then show the photo without and with soft proof.
- **Exporting** takes the chosen profile along, if photos can be saved with it. This is not possible with CMYK profiles, ask your print shop which color space they want.

The soft proof is only reliable on a calibrated monitor. It changes neither the file nor your edits.

## HDR from several exposures

If a scene has more contrast than one photo can hold, take several raw photos with different exposures, for example with the bracketing function of the camera. Select them in the library and click *HDR* in the bar above the photos, or right click and choose *Merge exposures to HDR*.

- The result is a new DNG file next to the photos, `NAME-HDR.dng`. The originals stay as they are. It has the details of the dark photo in bright areas and the clean shadows of the bright photo, and is developed like any other raw photo.
- It starts with the tone mapping *AgX*, so that the bright areas are visible. *Highlights*, *Shadows* and *Exposure* now have much more room.
- Photos taken by hand are moved onto each other. What is missing at the edges is cut off. Where something has moved, only the photo with the middle exposure counts.
- 2 to 9 raw photos from the same camera and with the same size are possible. JPEGs cannot be merged.

## Panorama

Select 2 to 30 overlapping raw photos in the library and click *Panorama* in the bar above the photos. The order does not matter, several rows are possible too.

- **Projection:** *Automatic* fits in most cases. *Perspective* keeps straight lines straight, but only works for narrow views. *Cylinder* is for wide landscapes, *Sphere* for views that are wide and high at the same time.
- **Taking the photos:** let them overlap by about a third. Turn the camera on the spot instead of walking, keep the focal length, and if possible also exposure and focus. Different brightness is evened out.
- **The result** is a new DNG file, `NAME-Pano.dng`, that is developed like any other raw photo. The horizon is leveled. Borders go around things that have moved. The uneven edges are only hidden by the crop, use the crop tool to show more of them.
- Lens errors are already corrected, so *Lens correction* stays off for this photo. Very large panoramas are reduced to 90 megapixels.
- For a panorama with a wide range of brightness, merge each exposure series to HDR first and then join the results.

## Comparing photos side by side

To find the best photo of a series, select 2 to 8 photos in the library and press **N** or click *Compare* in the bar above the photos. They are shown large next to each other, with your edits.

- **Zooming and moving** works on all photos at once, so you see right away which one is the sharpest. A double click or the space bar switches between the whole photo and 100 %.
- **Moving one photo alone:** if the subject has moved between the shots, zoom in and drag while holding Ctrl (Cmd on a Mac) until the same spot is visible. After that, all of them move together again. Ctrl + double click puts the photo back.
- **Rating:** stars, flags and colors are only for the photo with the orange frame. Choose another one with a click or the arrow keys. Rejected photos become darker.
- **Sorting out:** the cross in the upper right corner of a photo takes it out of the comparison, the file stays.
- **Back** to the library with *Back to the grid*, N, G or Esc. The remaining photos are still selected then. Enter opens the photo with the frame for developing, and G leads back to the comparison.

Many photos with a high resolution need a lot of memory, about 1.5 GB for eight photos with 45 megapixels.

## Focus stacking

In macro and product photos, or landscapes with something close in front, often not everything is in focus. Take several raw photos then and move the focus a little further each time. Many cameras do this on their own with *focus bracketing*. Select the photos in the library and click *Focus stacking* in the bar above the photos, or right click and choose *Join focus series*.

- **The result** is a new DNG file next to the photos, `NAME-Focus.dng`. It is sharp wherever at least one of the photos was. You develop it like any other raw photo, and the originals stay as they are.
- **Taking the photos:** use a tripod and keep aperture, exposure time and ISO. The steps have to be small enough for the sharp areas to overlap, otherwise blurred stripes remain. Nothing should move, even wind can be too much for flowers.
- Focusing changes the size of the picture a little. This is evened out, and so are small shifts. What is missing at the edges is cut off.
- 2 to 100 raw photos from the same camera and with the same size are possible. 30 photos can take half a minute, or some minutes on slower computers. The progress is shown at the top right.

## Keywords and picture content

Both work with a model that runs on your computer. In the settings under *Keywords and search by content* click *Download model*. It is fetched once from huggingface.co (972 MB) and works offline afterwards. Without it nothing changes, and *Remove model* deletes it again.

The program then analyzes the photos that are open in the background, on the graphics card if possible. The progress is shown at the top right. Results are kept, so each photo is analyzed only once.

- **Suggestions** are below the keywords of the selected photos, the most certain first. The number says how many of the selected photos a keyword fits. A click adds it to exactly those, *Add all suggestions* adds everything. To give keywords to a whole folder, press Ctrl + A first.
- **Search by content:** the normal search field does both. While you type, it finds names, keywords and capture data. Press Enter to also find photos that show what you typed. You can describe it in your own words, for example *rider in a red jacket*. Photos that contain the words come first, then the pictures that fit best. Only the photos that are open are searched, so choose *All photos* for the whole catalog. Other filters apply as well.
- The model makes mistakes, and it cannot tell individual animals apart. Nothing is added without your click.

## People

The program can find faces and recognize people you have named. This is switched off until you click *Download model* under *People* in the settings (39 MB).

- **Naming:** the group *People* on the left shows faces that appear in several photos. Click one to see its photos, type the name and press Enter. Faces in the selected photo are also on the right below the keywords.
- **Keywords:** people you have named are suggested as keywords. Click a person on the left to add the name to all of their photos at once.
- **Mistakes:** right click a face on the right and choose *This is not …*, or click it and type another name. The more examples there are, the better it works. Blurred or very small faces are left out. Animals have faces too: they are left out if the model for keywords is downloaded as well. If one is still shown, right click it and choose *Not a person, remove*. The program remembers this and also leaves out faces that look like it. The settings can show removed faces again.
- **Privacy:** faces and names are only stored on your computer, and never written into photos. Only keywords you add are. *Forget this person* and *Delete all faces and names* really delete them. Before naming others, consider whether they would agree.

## AI assistants (MCP)

An assistant that supports the Model Context Protocol, such as Claude, can work with your photos: search and rate them, add keywords, develop them completely with sliders, presets, crop, masks and repairs, look at the result and export it. The program `speedraw-mcp` belongs to the package and needs no window. The assistant starts it itself, you only enter it in the settings of the assistant:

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

In Claude Code this does the same: `claude mcp add speedraw -- /path/to/speedraw-mcp --allow-edit`

| Option | Effect |
|---|---|
| none | The assistant can only search and look at photos of the catalog |
| `--allow-edit` | Rating, keywords, albums and edits |
| `--export-folder <folder>` | Exporting, only into this folder |
| `--folder <folder>` | Also use this folder outside the catalog, with its subfolders |
| `--no-catalog` | Do not use the catalog |
| `--share-location` | Also tell where photos were taken |

- **Privacy:** an assistant in the cloud receives the pictures it looks at and the capture data. Without this setup your photos never leave your computer.
- **Safety:** originals are never changed, and nothing can be deleted. Before the assistant changes a photo for the first time, your state is kept as a snapshot called *Before AI edit*.
- **Open window:** press F5 to see the changes. Do not edit the same photo at the same time, the last one to save wins.

## Settings

- **Language:** English is the default.
- **Color profile of the monitor:** usually *From the system* is right. If the colors look wrong, choose the profile of your monitor as a file.
- **Lens correction:** normally corrects all raw photos automatically. If you turn it off, only photos with *Lens correction* switched on under *Optics* are corrected. This also applies to photos you have already edited and to exports.
- **Compute on:** the graphics card is much faster. Choose the processor if the graphics card causes trouble.
- **Second page, *Artificial intelligence*:** download and remove the models for keywords, people and masks, and switch the analysis on and off.

The program also remembers its window (size, position, maximized or not, monitor) and the interface: visible panels and the width of the left one, expanded sections, size of the thumbnails, sorting and histogram channel. A folder that was open without the catalog opens again at the next start if it can still be reached, otherwise the catalog appears. If the monitor is no longer connected, the window opens on another one and shrinks if necessary.

## Where your data is stored

| What | Where |
|---|---|
| Edits, ratings, keywords | `.xmp` file next to each photo |
| Catalog, crash reports | Linux `~/.local/share/speedraw`, macOS `~/Library/Application Support/speedraw`, Windows `%APPDATA%\speedraw` |
| Settings, presets | Linux `~/.config/speedraw`, macOS and Windows as above |
| Thumbnails | cache folder of the system, can be deleted at any time |

The Flatpak has folders of its own: `~/.var/app/org.speedraw.speedRaw` with `data`, `config` and `cache`.

If a folder is read-only, edits are kept in the program's data folder and move next to the photo once that is possible. Back up the `.xmp` files together with your photos.

## If something goes wrong

- **The program does not start:** start it again. After a failed start it runs on the CPU and uses OpenGL, which avoids most driver problems.
- **It crashed:** the status bar shows where the report is. Reports stay on your computer. Check them for file names before you pass them on.
- **A photo cannot be opened:** only that photo is affected. Very new cameras may not be supported yet.
- **Editing is locked:** the `.xmp` file is damaged or comes from a newer version. It is left unchanged on purpose.
