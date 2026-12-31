#!/usr/bin/env python3
"""Writes THIRD-PARTY.md: every library in the program with its license.

Run it after changing dependencies. With --check it only reports whether the file is up to date
and whether all licenses are compatible with the GPL-3.0-or-later.
"""

import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGETS = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "aarch64-apple-darwin"]
COMPATIBLE = {
    "0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0", "CDLA-Permissive-2.0", "ISC",
    "LGPL-2.1", "LGPL-2.1-only", "LGPL-2.1-or-later", "LGPL-3.0-or-later", "MIT", "MIT-0", "MPL-2.0", "OFL-1.1",
    "Ubuntu-font-1.0", "Unicode-3.0", "Unlicense", "Zlib", "bzip2-1.0.6",
}

HEADER = """# Third-party software

The program contains the following libraries. Their source code is available at the given addresses.
This file is written by `packaging/third_party.py`.

Lens profiles come from the [Lensfun project](https://lensfun.github.io/) under CC BY-SA 3.0.

The font Adwaita Sans is based on Inter and comes from the [GNOME project](https://gitlab.gnome.org/GNOME/adwaita-fonts)
under the SIL Open Font License 1.1, see `crates/app/fonts/LICENSE-AdwaitaSans.txt`.

The tone mapping uses the ACES fit by Stephen Hill (MIT), and AgX by Troy Sobotka in the approximation
by Benjamin Wrensch (MIT) with matrices from [three.js](https://github.com/mrdoob/three.js) (MIT).

The program for AI features contains [ONNX Runtime](https://github.com/microsoft/onnxruntime) (MIT)
and [Dawn](https://dawn.googlesource.com/dawn) (BSD-3-Clause). On Windows Microsoft's Visual C++ runtime lies next to it. The models it downloads are
[SigLIP 2](https://huggingface.co/google/siglip2-base-patch16-384) by Google (Apache-2.0),
[YuNet](https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet) (MIT),
[SFace](https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface) (Apache-2.0),
[BiRefNet](https://github.com/ZhengPeng7/BiRefNet) (MIT),
[SAM 2.1](https://github.com/facebookresearch/sam2) by Meta (Apache-2.0),
[skyseg](https://huggingface.co/JianyuanWang/skyseg) (MIT),
[LaMa](https://github.com/advimman/lama) (Apache-2.0) as converted by OpenCV and Carve,
[RawNIND](https://github.com/trougnouf/rawnind_jddc) by Benoit Brummer (GPL-3.0) and
[Okeinla](https://github.com/AyedaOk/okeinla) by Ayeda Okambawa (GPL-3.0, with parts of NAFNet, MIT), both as
converted by [darktable](https://github.com/darktable-org/darktable-ai).

| Library | Version | License | Source |
|---|---|---|---|
"""


def libraries():
    """Everything that ends up in the program on any system, without tools for building and testing."""
    found = {}
    for target in TARGETS:
        command = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target]
        data = json.loads(subprocess.run(command, cwd=ROOT, check=True, capture_output=True).stdout)
        packages = {p["id"]: p for p in data["packages"]}
        nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
        waiting = [i for i in data["workspace_members"]]
        seen = set(waiting)
        while waiting:
            for dep in nodes[waiting.pop()]["deps"]:
                normal = any(k["kind"] is None for k in dep["dep_kinds"])
                if normal and dep["pkg"] not in seen:
                    seen.add(dep["pkg"])
                    waiting.append(dep["pkg"])
        found.update({i: packages[i] for i in seen if i not in data["workspace_members"]})
    return sorted(found.values(), key=lambda p: (p["name"].lower(), p["version"]))


def compatible(expression):
    """Evaluates an SPDX expression. OR needs one compatible side, AND both."""
    expression = expression.replace("/", " OR ")
    expression = re.sub(r"\s+WITH\s+[\w.-]+", "", expression)
    words = re.findall(r"[()]|[\w.+-]+", expression)
    python = [w.lower() if w in ("AND", "OR", "(", ")") else str(w in COMPATIBLE) for w in words]
    return eval(" ".join(python), {"__builtins__": {}})  # only True, False, and, or, parentheses


def main():
    packages = libraries()
    bad = [p for p in packages if not p["license"] or not compatible(p["license"])]
    for p in bad:
        print(f"check the license of {p['name']} {p['version']}: {p['license']}", file=sys.stderr)
    text = HEADER
    for p in packages:
        source = p["repository"] or f"https://crates.io/crates/{p['name']}"
        text += f"| {p['name']} | {p['version']} | {p['license']} | {source} |\n"
    file = ROOT / "THIRD-PARTY.md"
    if "--check" in sys.argv:
        if not file.exists() or file.read_text(encoding="utf-8") != text:
            sys.exit("THIRD-PARTY.md is outdated, run packaging/third_party.py")
    else:
        file.write_text(text, encoding="utf-8")
        print(f"{len(packages)} libraries")
    sys.exit(bool(bad))


main()
