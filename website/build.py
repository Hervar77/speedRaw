#!/usr/bin/env python3
"""Builds the website speedraw.org in target/website. Needs nothing but Python. The web server needs PHP.

website/build.py             draft for looking at it, missing details are marked
website/build.py --publish   for uploading, also as target/speedraw-website.zip, stops if anything is missing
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
RELEASED = True
SOURCE = "https://github.com/Hervar77/speedRaw"
# The project on GitHub can be seen by everybody.
PUBLIC = True

# Names of the files in every release, without the version, in the order of the texts.
FILES = [
    [f"speedraw-linux-x86_64.{ending}" for ending in ("deb", "rpm", "pkg.tar.zst", "flatpak", "AppImage", "tar.gz")],
    ["speedraw-windows-x64.msi"],
    ["speedraw-macos-arm64.dmg"],
]

# Programs that collect for AI models or answer with AI.
AI_BOTS = """GPTBot ChatGPT-User OAI-SearchBot ClaudeBot Claude-User Claude-SearchBot Claude-Web anthropic-ai CCBot
Bytespider TikTokSpider PerplexityBot Perplexity-User Meta-ExternalAgent Meta-ExternalFetcher FacebookBot Amazonbot
cohere-ai cohere-training-data-crawler Diffbot ImagesiftBot img2dataset Omgili Omgilibot Webzio-Extended YouBot
DuckAssistBot MistralAI-User PetalBot AI2Bot Timpibot Kangaroo PanguBot ICC-Crawler Scrapy""".split()
# Programs that measure other websites for marketing.
MARKETING_BOTS = """AhrefsBot AhrefsSiteAudit SemrushBot MJ12bot DotBot BLEXBot DataForSeoBot serpstatbot
SeekportBot Barkrowler ZoominfoBot MegaIndex linkdexbot rogerbot""".split()
# Only names in robots.txt: the search of these companies stays allowed, but not the use for AI.
PERMISSIONS = ["Google-Extended", "Applebot-Extended"]

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
TARGET = ROOT / "target" / "website"
PATHS = {
    "en": {"home": "/en/", "manual": "/en/manual/", "changes": "/en/changelog/", "imprint": "/en/legal-notice/", "privacy": "/en/privacy/"},
    "de": {"home": "/de/", "manual": "/de/handbuch/", "changes": "/de/aenderungen/", "imprint": "/de/impressum/", "privacy": "/de/datenschutz/"},
}
MANUALS = {"en": "MANUAL.md", "de": "MANUAL.de.md"}
CHANGES = {"en": "CHANGELOG.md", "de": "docs/CHANGELOG.de.md"}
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


def changes(lang):
    """Only headings and entries, as lib/changelog.php does."""
    lines = (ROOT / CHANGES[lang]).read_text(encoding="utf-8").split("\n")
    return [line for line in lines if line.startswith(("## ", "### ", "- "))]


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
    # Whoever does not care about robots.txt is turned away, unless it pretends to be a browser.
    names = "|".join(re.escape(name) for name in AI_BOTS + MARKETING_BOTS)
    server = (HERE / ".htaccess").read_text(encoding="utf-8")
    (TARGET / ".htaccess").write_text(server.replace("@BOTS@", names), encoding="utf-8")

    template = (HERE / "template.html").read_text(encoding="utf-8")
    home = (HERE / "home.html").read_text(encoding="utf-8")
    histogram = json.loads((HERE / "histogram.json").read_text())
    releases = f"{SOURCE}/releases/latest"
    keys = [json.loads((HERE / f"{lang}.json").read_text(encoding="utf-8")).keys() for lang in PATHS]
    assert keys[0] == keys[1], f"texts of one language only: {keys[0] ^ keys[1]}"
    kinds = [[line.split(" ")[0] for line in changes(lang)] for lang in PATHS]
    assert kinds[0] == kinds[1], "the changelogs of both languages differ in their entries"
    if publish:
        shutil.copytree(HERE / "lib", TARGET / "lib")
        for lang, file in CHANGES.items():
            # For the first visitor, afterwards it is renewed.
            shutil.copyfile(ROOT / file, TARGET / "lib" / f"changelog.{lang}.md")
    for lang, other in (("en", "de"), ("de", "en")):
        texts = json.loads((HERE / f"{lang}.json").read_text(encoding="utf-8"))
        other_name = json.loads((HERE / f"{other}.json").read_text(encoding="utf-8"))["name"]
        t = {k: esc(v) for k, v in texts.items() if isinstance(v, str)}
        paths = PATHS[lang]
        links = [(paths["home"] + "#looks", t["features"]), (paths["manual"], t["manual"])]
        links.append((paths["home"] + "#download", t["download"]))
        # Others would only see an error there as long as the project is private.
        github = PUBLIC or not publish
        links.append((paths["changes"], t["changes"]))
        if github:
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
            others = both | ({"x-default": "/"} if kind == "home" else {})
            alternates = "\n".join(
                f'<link rel="alternate" hreflang="{code}" href="https://speedraw.org{path}">' for code, path in others.items()
            )
            values = common | {"title": title, "body": body, "path": both[lang], "other_path": both[other], "alternates": alternates}
            return fill(template, values)

        button = f'<a class="button" href="#download">{t["download"]}</a>' if RELEASED else ""
        soon = "" if RELEASED else f'<a class="button" href="#download">{t["download_soon"]}</a>'
        looks = "\n      ".join(
            f'<button type="button" value="{i}" aria-pressed="{"true" if i == 0 else "false"}">{esc(name)}</button>'
            for i, name in enumerate(texts["looks"])
        )
        rows = []
        for (system, packages, state), files in zip(texts["rows"], FILES, strict=True):
            cells = [esc(name) for name in packages]
            if RELEASED:
                pairs = zip(cells, files, strict=True)
                cells = [f'<a href="{releases}/download/{file}">{name}</a>' for name, file in pairs]
            rows.append(f'<tr><th scope="row">{esc(system)}</th><td>{", ".join(cells)}</td><td>{esc(state)}</td></tr>')
        body = fill(home, common | {
            "download_button": button or soon,
            "changes_link": f'<p><a href="{paths["changes"]}">{t["changes_link"]}</a></p>',
            "github_button": f'<a class="button quiet" href="{SOURCE}">GitHub</a>' if github else "",
            "download_text": t["download_text"] if RELEASED else t["download_text_soon"],
            "histogram_before": ",".join(map(str, histogram["before"])),
            "histogram_after": ",".join(map(str, histogram["after"])),
            "fact_items": "\n  ".join(f"<p><strong>{esc(a)}</strong>{esc(b)}</p>" for a, b in texts["fact_list"]),
            "look_buttons": looks,
            "more_items": "\n    ".join(f"<div><dt>{esc(a)}</dt><dd>{esc(b)}</dd></div>" for a, b in texts["more"]),
            "merge_items": "\n    ".join(
                f'<div><img src="/assets/{icon}.svg" width="240" height="120" alt=""><h3>{esc(a)}</h3><p>{esc(b)}</p></div>'
                for icon, (a, b) in zip(("focus", "hdr", "panorama"), texts["merge"], strict=True)
            ),
            "switch_head": "".join(f'<th scope="col">{esc(name)}</th>' for name in texts["switch_head"]),
            "switch_rows": "\n      ".join(
                f'<tr><th scope="row">{esc(a)}</th><td>{esc(b)}</td><td>{esc(c)}</td></tr>' for a, b, c in texts["switch_rows"]
            ),
            "download_rows": "\n      ".join(rows),
            "remove_height": "1117",
        })
        write(paths["home"], page("home", t["title"], body))

        text, chapters = markdown((ROOT / "docs" / MANUALS[lang]).read_text(encoding="utf-8"))
        contents = "".join(f'<a href="#{a}">{inline(title)}</a>' for a, title in chapters)
        body = f'<div class="page manual"><nav class="contents" aria-label="{t["contents"]}">{contents}</nav><article>{text}</article></div>'
        write(paths["manual"], page("manual", f'{t["manual_title"]} · speedRaw', body))

        # The web server shows the latest state from GitHub, the draft what is in this folder.
        text = f"<?= changelog('{lang}') ?>" if publish else markdown("\n".join(changes(lang)))[0]
        body = f'<div class="page"><article><h1>{t["changes_title"]}</h1><p>{t["changes_text"]}</p>\n{text}</article></div>'
        text = page("changes", f'{t["changes_title"]} · speedRaw', body)
        if publish:
            up = "/.." * paths["changes"].strip("/").count("/") + "/.."
            write(paths["changes"] + "index.php", f"<?php require __DIR__ . '{up}/lib/changelog.php'; ?>\n{text}")
        else:
            write(paths["changes"], text)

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
            text = f'<h1>{t["missing_title"]}</h1><p>{t["missing"]}</p><p><a href="{paths["home"]}">{t["back"]}</a></p>'
            write("404.html", page("home", t["missing_title"], f'<div class="page">{text}</div>'))

    # The start without a language.
    if publish:
        shutil.copyfile(HERE / "start.php", TARGET / "index.php")
    else:
        write("index.html", '<!doctype html><meta http-equiv="refresh" content="0; url=/de/"><a href="/de/">speedRaw</a>\n')

    # Until the release nobody should find a half-finished page through a search engine.
    if publish:
        bots = "\n".join(f"User-agent: {name}" for name in PERMISSIONS + AI_BOTS + MARKETING_BOTS)
        robots = "# Search engines are welcome, collecting for AI and marketing is not.\n"
        robots += f"User-agent: *\nDisallow: /lib/\n\n{bots}\nDisallow: /\n\nSitemap: https://speedraw.org/sitemap.xml\n"
        pages = "".join(
            "<url><loc>https://speedraw.org" + paths[kind] + "</loc>"
            + "".join(f'<xhtml:link rel="alternate" hreflang="{code}" href="https://speedraw.org{PATHS[code][kind]}"/>' for code in PATHS)
            + "</url>\n"
            for paths in PATHS.values() for kind in ("home", "manual", "changes")
        )
        write("sitemap.xml", '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" '
              f'xmlns:xhtml="http://www.w3.org/1999/xhtml">\n{pages}</urlset>\n')
    else:
        robots = "User-agent: *\nDisallow: /\n"
    write("robots.txt", robots)
    size = sum(f.stat().st_size for f in TARGET.rglob("*") if f.is_file())
    print(f"{TARGET.relative_to(ROOT)}: {size / 1e6:.1f} MB" + (f", still missing: {', '.join(missing)}" if missing else ""))
    if publish:
        archive = shutil.make_archive(str(TARGET.with_name("speedraw-website")), "zip", TARGET)
        print(Path(archive).relative_to(ROOT))
    if publish and not PUBLIC:
        print("without links to GitHub, because PUBLIC is still False")


if __name__ == "__main__":
    build("--publish" in sys.argv)
    if "--serve" in sys.argv:
        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=TARGET)
        print("http://localhost:8421/de/")
        http.server.ThreadingHTTPServer(("127.0.0.1", 8421), handler).serve_forever()
