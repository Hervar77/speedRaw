#!/usr/bin/env python3
"""Takes the screenshots for the website and the start page on GitHub again, in high resolution.

Needs Linux with X11 or XWayland, Pillow, a release build (cargo build --release -p rd-app -p rd-mcp
-p rd-ai-helper), and the models for masks and keywords, downloaded in the settings of the program.
Your own catalog and settings are not used. The photos are in the public domain and fetched from
Wikimedia Commons once, they are kept in target/website-photos."""

import json
import os
import re
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
PHOTOS = ROOT / "target" / "website-photos"
WORK = ROOT / "target" / "website-work"
FOLDER = WORK / "Photos" / "National Parks"
# The same valley about a hundred years apart, for comparing photos side by side.
PAIR = WORK / "Photos" / "Grinnell Glacier"
BIN = ROOT / "target" / "release"
AGENT = {"User-Agent": "photo-editor-docs/1.0 (documentation screenshots)"}
# Higher does not fit on a screen with 1600 lines.
SCALE = 1.6

# File, stars, picked, sliders, keywords in English and German.
SHOTS = {
    "lake": ("Avalanche Lake, Glacier National Park.jpg", 5, True,
             {"exposure": 0.35, "highlights": -55, "shadows": 48, "contrast": 8, "clarity": 18, "texture": 12, "dehaze": 10, "vibrance": 28},
             ["Lake", "Mountains", "Reflection"], ["See", "Berge", "Spiegelung"]),
    "grinnell": ("Grinnell Glacier from Lake Josephine in 2021 (54209695358).jpg", 4, False,
                 {"exposure": 0.25, "highlights": -40, "shadows": 45, "clarity": 15, "vibrance": 30, "dehaze": 8},
                 ["Mountains", "River", "Forest"], ["Berge", "Fluss", "Wald"]),
    "winter": ("Lake Sherburne in Many Glacier (55139007835).jpg", 3, False,
               {"highlights": -30, "shadows": 35, "clarity": 15, "vibrance": 22},
               ["Lake", "Mountains", "Winter"], ["See", "Berge", "Winter"]),
    "fox": ("What is for Dinner -- Vulpes vulpes (2008, 8661745544).jpg", 5, True,
            {"contrast": 8, "texture": 18, "vibrance": 12},
            ["Fox", "Snow", "Winter"], ["Fuchs", "Schnee", "Winter"]),
    "squirrel": ("Cute and Hungry (8663625764).jpg", 4, False,
                 {"exposure": 0.15, "shadows": 20, "vibrance": 15},
                 ["Squirrel", "Snow", "Winter"], ["Eichhörnchen", "Schnee", "Winter"]),
    "aurora": ("Aurora Seen From Space by NASA.jpg", 5, True,
               {"exposure": 0.2, "vibrance": 12, "noise_reduction": 40},
               ["Aurora", "Space"], ["Polarlicht", "Weltall"]),
    "oldgrinnell": ("Grinnell Glacier from Lake Josephine circa 1920 (54209702639).jpg", 3, False,
                    {"contrast": 10, "clarity": 15},
                    ["Mountains", "Black and white"], ["Berge", "Schwarzweiß"]),
    "southern-lights": ("Aurora Australis From ISS.JPG", 4, False, {"vibrance": 10},
                        ["Aurora", "Space"], ["Polarlicht", "Weltall"]),
}


def fetch():
    """2560 pixels are enough for the window and spare the server."""
    PHOTOS.mkdir(parents=True, exist_ok=True)
    wanted = {name: shot[0] for name, shot in SHOTS.items() if not (PHOTOS / f"{name}.jpg").exists()}
    if not wanted:
        return
    query = {"action": "query", "titles": "|".join(f"File:{t}" for t in wanted.values()), "prop": "imageinfo",
             "iiprop": "url|extmetadata", "iiurlwidth": 2560, "format": "json"}
    url = "https://commons.wikimedia.org/w/api.php?" + urllib.parse.urlencode(query)
    pages = json.load(urllib.request.urlopen(urllib.request.Request(url, headers=AGENT), timeout=30))["query"]["pages"]
    found = {page["title"].removeprefix("File:"): page["imageinfo"][0] for page in pages.values()}
    for name, title in wanted.items():
        info = found[title]
        assert info["extmetadata"]["LicenseShortName"]["value"] == "Public domain", title
        for pause in (3, 20, 60):
            time.sleep(pause)
            try:
                data = urllib.request.urlopen(urllib.request.Request(info["thumburl"], headers=AGENT), timeout=60).read()
                break
            except urllib.error.HTTPError as error:
                print(name, error, flush=True)
        else:
            sys.exit("Wikimedia Commons is busy, try again later.")
        assert data[:2] == b"\xff\xd8", name
        (PHOTOS / f"{name}.jpg").write_bytes(data)
        print("fetched", name, len(data) // 1000, "kB", flush=True)


def environment(lang):
    base = WORK / lang
    settings = base / "config" / "speedraw" / "settings.json"
    if not settings.exists():
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({"language": lang, "use_gpu": True, "ai": True}))
        data = base / "data" / "speedraw"
        data.mkdir(parents=True)
        own = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local" / "share")
        (data / "models").symlink_to(own / "speedraw" / "models")
    # Wayland does not draw windows that are covered by others.
    return os.environ | {"XDG_CONFIG_HOME": str(base / "config"), "XDG_DATA_HOME": str(base / "data"),
                         "XDG_CACHE_HOME": str(base / "cache"), "WAYLAND_DISPLAY": "", "WINIT_X11_SCALE_FACTOR": str(SCALE)}


class Editor:
    """Develops the photos with the server for assistants."""

    def __init__(self):
        command = [BIN / "speedraw-mcp", "--allow-edit", "--no-catalog", "--folder", WORK]
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                        text=True, env=environment("en"))
        self.count = 0
        self.ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "screenshots", "version": "1"}})
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message):
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()

    def ask(self, method, params):
        self.count += 1
        self.send({"jsonrpc": "2.0", "id": self.count, "method": method, "params": params})
        while True:
            answer = json.loads(self.process.stdout.readline())
            if answer.get("id") == self.count:
                return answer["result"]

    def call(self, tool, **arguments):
        result = self.ask("tools/call", {"name": tool, "arguments": arguments})
        assert not result.get("isError"), result


def prepare(lang):
    shutil.rmtree(FOLDER, ignore_errors=True)
    FOLDER.mkdir(parents=True)
    editor = Editor()
    for name, (_, stars, picked, sliders, english, german) in SHOTS.items():
        photo = FOLDER / f"{name}.jpg"
        shutil.copy(PHOTOS / photo.name, photo)
        photos = [str(photo)]
        editor.call("edit_photos", photos=photos, sliders=sliders)
        editor.call("rate_photos", photos=photos, rating=stars, **({"flag": "pick"} if picked else {}))
        editor.call("tag_photos", photos=photos, add=english if lang == "en" else german)
        sidecar = Path(f"{photo}.xmp")
        # The state before the assistant would be listed as a snapshot.
        sidecar.write_text(re.sub(r'\n\s*lrc:Snapshots="[^"]*"', "", sidecar.read_text()))
    shutil.rmtree(PAIR, ignore_errors=True)
    PAIR.mkdir()
    for name in ("oldgrinnell", "grinnell"):
        for ending in (".jpg", ".jpg.xmp"):
            shutil.copy(FOLDER / f"{name}{ending}", PAIR)
    editor.process.stdin.close()
    editor.process.wait(20)


def screenshot(lang, view, photo, height, folder=FOLDER):
    target = WORK / "window.png"
    target.unlink(missing_ok=True)
    (WORK / lang / "data" / "speedraw" / "crashes" / "running").unlink(missing_ok=True)
    command = [BIN / "speedraw", folder / photo, "--view", view, "--window", str(height), "--screenshot", target]
    subprocess.run(command, env=environment(lang), check=True, timeout=60, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    image = Image.open(target).convert("RGB")
    red, green, _ = image.getpixel((image.width // 2, image.height // 2))
    assert view != "subject" or red > 2 * green, "the mask is not visible"
    assert image.size == (round(1360 * SCALE), round(height * SCALE)), f"the window was only {image.size}"
    # The round corners of the window are black in the picture.
    mask = Image.new("L", (image.width * 4, image.height * 4), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, mask.width - 1, mask.height - 1), 14.5 * SCALE * 4, fill=255)
    image.putalpha(mask.resize(image.size, Image.BOX))
    return image


def main():
    fetch()
    shutil.rmtree(WORK, ignore_errors=True)
    assets, docs = ROOT / "website" / "assets", ROOT / "docs" / "images"
    for lang in ("en", "de"):
        prepare(lang)
        pictures = {"library": screenshot(lang, "info", "", 780)}
        if lang == "en":
            pictures["hero"] = screenshot(lang, "edit", "lake.jpg", 860)
        pictures["masks"] = screenshot(lang, "subject", "fox.jpg", 860)
        pictures["compare"] = screenshot(lang, "survey", "", 560, PAIR)
        for name, image in pictures.items():
            if name != "hero":
                image.save(assets / f"{name}-{lang}.webp", quality=86, method=6)
            if lang == "en":
                image.resize((1800, image.height * 1800 // image.width), Image.LANCZOS).save(docs / f"{name}.webp", quality=86, method=6)
            print(lang, name, image.size, flush=True)
    shutil.rmtree(WORK)


if __name__ == "__main__":
    main()
