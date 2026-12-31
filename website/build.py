#!/usr/bin/env python3
"""Builds the website speedraw.org in target/website. Needs nothing but Python.

website/build.py             draft for looking at it, missing details are marked
website/build.py --publish   for uploading, stops if anything is missing
website/build.py --serve     builds the draft and shows it on http://localhost:8421

Name and address are in website/owner.json, which stays on your computer (see owner.example.json)."""

import functools
import html
import http.server
import json
import re
import shutil
import sys
from pathlib import Path

# There is something to download. The links always lead to the latest version, so the website does
# not have to be uploaded again for a new one.
RELEASED = False
SOURCE = "https://github.com/Hervar77/speedRaw"
# The project on GitHub can be seen by everybody.
PUBLIC = False

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
TARGET = ROOT / "target" / "website"
PATHS = {
    "en": {"home": "/", "manual": "/manual/", "imprint": "/legal-notice/", "privacy": "/privacy/"},
    "de": {"home": "/de/", "manual": "/de/handbuch/", "imprint": "/de/impressum/", "privacy": "/de/datenschutz/"},
}
MANUALS = {"en": "MANUAL.md", "de": "MANUAL.de.md"}
esc = functools.partial(html.escape, quote=True)


def fill(template, values):
    def value(match):
        return values[match[1]]

    return re.sub(r"\{\{(\w+)\}\}", value, template)


def inline(text):
    parts = re.split(r"(`[^`]*`)", text)
    for i, part in enumerate(parts):
        if i % 2:
            parts[i] = f"<code>{esc(part[1:-1])}</code>"
        else:
            part = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", html.escape(part, quote=False))
            parts[i] = re.sub(r"\*(.+?)\*", r"<em>\1</em>", part)
    return "".join(parts)


def anchor(title):
    return re.sub(r"[^\w]+", "-", title.lower()).strip("-")


def markdown(text):
    """The few things the manual uses. Returns the page and its chapters."""
    out, chapters, lines, i = [], [], text.split("\n"), 0
    while i < len(lines):
        line = lines[i]
        i += 1
        if not line.strip():
            continue
        if heading := re.match(r"(#+) (.*)", line):
            level, title = len(heading[1]), heading[2]
            if level == 2:
                chapters.append((anchor(title), title))
            out.append(f'<h{level} id="{anchor(title)}">{inline(title)}</h{level}>')
        elif line.startswith("```"):
            end = lines.index("```", i)
            out.append(f"<pre><code>{esc(chr(10).join(lines[i:end]))}</code></pre>")
            i = end + 1
        elif line.startswith("- "):
            items = [line]
            while i < len(lines) and lines[i].startswith("- "):
                items.append(lines[i])
                i += 1
            out.append("<ul>" + "".join(f"<li>{inline(item[2:])}</li>" for item in items) + "</ul>")
        elif line.startswith("|"):
            rows = [line]
            while i < len(lines) and lines[i].startswith("|"):
                rows.append(lines[i])
                i += 1
            cells = [[inline(c.strip()) for c in row.strip("|").split("|")] for row in rows if not row.startswith("|---")]
            head = "".join(f'<th scope="col">{c}</th>' for c in cells[0])
            body = "".join("<tr>" + "".join(f"<td>{c}</td>" for c in row) + "</tr>" for row in cells[1:])
            out.append(f'<div class="scroll"><table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>')
        else:
            out.append(f"<p>{inline(line)}</p>")
    return "\n".join(out), chapters


def write(path, text):
    file = TARGET / path.strip("/") / "index.html" if path.endswith("/") else TARGET / path.strip("/")
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(text, encoding="utf-8")


def build(publish):
    owner_file = HERE / "owner.json"
    owner = json.loads(owner_file.read_text(encoding="utf-8")) if owner_file.exists() else {}
    lines = owner.get("owner") or [""]
    missing = [] if all(line.strip() for line in lines) else ["owner"]
    missing += [] if (owner.get("email") or "").strip() else ["email"]
    if owner == json.loads((HERE / "owner.example.json").read_text(encoding="utf-8")):
        missing = ["owner"]
    if publish and missing:
        sys.exit(f"website/owner.json is incomplete: {', '.join(missing)}. See website/owner.example.json.")
    shutil.rmtree(TARGET, ignore_errors=True)
    shutil.copytree(HERE / "assets", TARGET / "assets")
    shutil.copy(HERE / ".htaccess", TARGET)

    template = (HERE / "template.html").read_text(encoding="utf-8")
    home = (HERE / "home.html").read_text(encoding="utf-8")
    histogram = json.loads((HERE / "histogram.json").read_text())
    releases = f"{SOURCE}/releases/latest"
    keys = [json.loads((HERE / f"{lang}.json").read_text(encoding="utf-8")).keys() for lang in PATHS]
    assert keys[0] == keys[1], f"texts of one language only: {keys[0] ^ keys[1]}"
    for lang, other in (("en", "de"), ("de", "en")):
        texts = json.loads((HERE / f"{lang}.json").read_text(encoding="utf-8"))
        other_name = json.loads((HERE / f"{other}.json").read_text(encoding="utf-8"))["name"]
        t = {k: esc(v) for k, v in texts.items() if isinstance(v, str)}
        paths = PATHS[lang]
        links = [(paths["home"] + "#looks", t["features"]), (paths["manual"], t["manual"])]
        links.append((paths["home"] + "#download", t["download"]))
        # Others would only see an error there as long as the project is private.
        github = PUBLIC or not publish
        changes = f"{SOURCE}/blob/main/CHANGELOG.md"
        if github:
            links.append((changes, t["changes"]))
            links.append((SOURCE, "GitHub"))
        common = t | {
            "lang": lang,
            "home": paths["home"],
            "menu_links": "\n    ".join(f'<a href="{url}">{name}</a>' for url, name in links),
            "other_lang": other,
            "other_name": other_name,
            "imprint_path": paths["imprint"],
            "privacy_path": paths["privacy"],
        }

        def page(kind, title, body):
            both = {code: PATHS[code][kind] for code in PATHS}
            alternates = "\n".join(
                f'<link rel="alternate" hreflang="{code}" href="https://speedraw.org{path}">' for code, path in both.items()
            )
            values = common | {"title": title, "body": body, "path": both[lang], "other_path": both[other], "alternates": alternates}
            return fill(template, values)

        button = f'<a class="button" href="{releases}">{t["download"]}</a>' if RELEASED else ""
        soon = "" if RELEASED else f'<a class="button" href="#download">{t["download_soon"]}</a>'
        looks = "\n      ".join(
            f'<button type="button" value="{i}" aria-pressed="{"true" if i == 0 else "false"}">{esc(name)}</button>'
            for i, name in enumerate(texts["looks"])
        )
        rows = "\n      ".join(
            f'<tr><th scope="row">{esc(a)}</th><td>{esc(b)}</td><td>{esc(c)}</td></tr>' for a, b, c in texts["rows"]
        )
        body = fill(home, common | {
            "download_button": button or soon,
            "changes_link": f'<p><a href="{changes}">{t["changes_link"]}</a></p>' if github else "",
            "github_button": f'<a class="button quiet" href="{SOURCE}">GitHub</a>' if github else "",
            "download_text": t["download_text"] if RELEASED else t["download_text_soon"],
            "histogram_before": ",".join(map(str, histogram["before"])),
            "histogram_after": ",".join(map(str, histogram["after"])),
            "fact_items": "\n  ".join(f"<p><strong>{esc(a)}</strong>{esc(b)}</p>" for a, b in texts["fact_list"]),
            "look_buttons": looks,
            "more_items": "\n    ".join(f"<div><dt>{esc(a)}</dt><dd>{esc(b)}</dd></div>" for a, b in texts["more"]),
            "download_rows": rows,
            "remove_height": "1117",
        })
        write(paths["home"], page("home", t["title"], body))

        text, chapters = markdown((ROOT / "docs" / MANUALS[lang]).read_text(encoding="utf-8"))
        contents = "".join(f'<a href="#{a}">{inline(title)}</a>' for a, title in chapters)
        body = f'<div class="page manual"><nav class="contents" aria-label="{t["contents"]}">{contents}</nav><article>{text}</article></div>'
        write(paths["manual"], page("manual", f'{t["manual_title"]} · speedRaw', body))

        for kind in ("imprint", "privacy"):
            source = (HERE / "legal" / f"{kind}.{lang}.md").read_text(encoding="utf-8")
            gap = {"de": "[FEHLT NOCH]", "en": "[STILL MISSING]"}[lang]
            source = source.replace("{email}", owner.get("email") or gap)
            text, _ = markdown(source)
            address = "<br>".join(map(esc, owner["owner"])) if "owner" not in missing else gap
            text = text.replace("{owner}", address)
            if missing:
                note = {"de": "Entwurf: Es fehlen noch Angaben.", "en": "Draft: some details are still missing."}[lang]
                text = f'<p class="draft">{note}</p>{text}'
            title = t["imprint"] if kind == "imprint" else t["privacy_title"]
            write(paths[kind], page(kind, f"{title} · speedRaw", f'<div class="page"><article>{text}</article></div>'))

        if lang == "en":
            text = f'<h1>{t["missing_title"]}</h1><p>{t["missing"]}</p><p><a href="/">{t["back"]}</a></p>'
            write("404.html", page("home", t["missing_title"], f'<div class="page">{text}</div>'))

    # Until the release nobody should find a half-finished page through a search engine.
    write("robots.txt", "User-agent: *\nDisallow:\n" if publish else "User-agent: *\nDisallow: /\n")
    size = sum(f.stat().st_size for f in TARGET.rglob("*") if f.is_file())
    print(f"{TARGET.relative_to(ROOT)}: {size / 1e6:.1f} MB" + (f", still missing: {', '.join(missing)}" if missing else ""))
    if publish and not PUBLIC:
        print("without links to GitHub, because PUBLIC is still False")


if __name__ == "__main__":
    build("--publish" in sys.argv)
    if "--serve" in sys.argv:
        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=TARGET)
        print("http://localhost:8421/de/")
        http.server.ThreadingHTTPServer(("127.0.0.1", 8421), handler).serve_forever()
