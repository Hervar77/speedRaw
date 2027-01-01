# Änderungen

Deutsche Fassung von [CHANGELOG.md](../CHANGELOG.md) für die Website. Beide haben immer gleich viele Einträge in derselben Reihenfolge.

## In Arbeit

Seit 0.5.50: 4 neue Funktionen und 3 Korrekturen, das ergibt bisher 0.6.57.

### Neu

- **Farbräume beim Export:** Außer sRGB auch Display P3, Adobe RGB, ProPhoto RGB mit 16 Bit und eigene ICC-Profile.
- **Softproof:** Zeigt beim Entwickeln, wie das Foto auf einem bestimmten Papier aussieht, und markiert Farben, die sich nicht drucken lassen.
- **Autor und Copyright:** Einmal eingetragen, stehen deine Angaben in jedem exportierten JPEG, PNG und TIFF.
- **Wasserzeichen:** Setzt einen Schriftzug oder ein eigenes Bild auf exportierte Fotos.

### Behoben

- Exportierte TIFF-Dateien enthielten keine Aufnahmedaten wie Datum, Kamera und Blende.
- Bei TIFF-Fotos wurden Datum, Kamera und Belichtung nicht angezeigt.
- Der Zielordner und die übrigen Exporteinstellungen waren nach dem Beenden vergessen.

## 0.5.50 (01.01.2027)

### Neu

- **Fokus-Stacking:** Bis zu 100 RAW-Fotos mit unterschiedlichem Fokus zu einem durchgehend scharfen Foto zusammenfügen, gespeichert als DNG.
- **Fotos vergleichen:** Zeigt 2 bis 8 ausgewählte Fotos nebeneinander. Zoomen und Verschieben wirkt auf alle zugleich.

## 0.4.48 (01.01.2027)

### Neu

- **Umstieg von anderen Programmen:** Sterne, Markierungen und Stichwörter kommen jetzt auch aus Dateien von darktable, digiKam und Photo Mechanic und direkt aus JPEG-, TIFF- und DNG-Fotos.
- **Adobe-Einstellungen:** Belichtung, Farben, Kurven, Details und Zuschnitt aus Lightroom Classic und Camera Raw übernehmen, für beliebig viele Fotos. Ein Zeichen am Foto zeigt, wo es welche gibt. Das Ergebnis ist ähnlich, aber nicht gleich.
- **DxO PhotoLab:** Sterne und Stichwörter aus `.dop`-Dateien lesen und Zuschnitt, Horizont, Licht, Farben und Kurven übernehmen.
- **RawTherapee, ART, darktable und Ansel:** Belichtung, Drehung und Zuschnitt übernehmen, aus RawTherapee und ART auch Licht und Farben.
- **Capture One:** Sterne und Stichwörter aus Sessions lesen und Licht, Farben, Kurven, Drehung und Zuschnitt übernehmen.
- **Lightroom-Kataloge:** Sterne, Markierungen, Farben, Stichwörter, Sammlungen und Entwicklungseinstellungen eines ganzen Katalogs übernehmen, auch wenn die Fotos umgezogen sind.
- **Farbmarkierungen:** Fotos mit fünf Farben markieren, danach filtern und für Alben nutzen. Auch Farben aus anderen Programmen werden gelesen.

### Behoben

- Fertige Bilder, die Adobe-Programme in DNG umgewandelt hatten, ließen sich nicht öffnen.
- DNG-Dateien, die Adobe-Programme verkleinert gespeichert hatten, waren viel zu hell.
- Beim Importieren mit Kopieren blieben Dateien anderer Programme zurück und damit auch deren Sterne und Stichwörter.
- RAW-Fotos vieler Kameras waren etwas dunkler als in der Kamera.
- Außerhalb des Programms geänderte Bearbeitungen erschienen manchmal erst, wenn man den Katalog neu öffnete.

## 0.3.36 (01.01.2027)

### Behoben

- Unter Windows mit hellem Design war die Titelleiste anfangs hell und ihre Knöpfe waren nicht zu sehen.
- Die Frage vor dem Entfernen eines Ordners aus dem Katalog vertauschte Name und Anzahl der Fotos.
- Meldungen über ein einzelnes Foto, eine Minute oder eine Stunde standen in der Mehrzahl.
- Einige Texte waren nicht übersetzt, zum Beispiel die Namen von Presets in Meldungen.
- Fotos ohne Datum landeten beim Kopieren in jeder Sprache in einem Ordner mit englischem Namen.

## 0.2.31 (31.12.2026)

### Neu

- **KI-Assistenten:** Assistenten wie Claude können über das Model Context Protocol (MCP) Fotos suchen, entwickeln und exportieren, wenn du es erlaubst.
- **Stichwortvorschläge:** Ein Modell auf deinem Rechner schlägt passende Stichwörter vor.
- **Suche nach Bildinhalt:** Beschreibe in eigenen Worten, was auf dem Foto zu sehen ist.
- **Personen:** speedRaw erkennt Personen wieder, die du benannt hast.
- **Gesichter aussortieren:** Was keine Person ist, entfernst du mit einem Rechtsklick.
- **Automatische Masken:** Motiv, Hintergrund, Himmel oder ein beliebiges Objekt mit einem Klick auswählen.
- **Freistellen:** Das Motiv lässt sich als PNG mit transparentem Hintergrund exportieren.
- **Tonwertumsetzung:** Zur Wahl stehen Standard, Linear, ACES Filmic und AgX.
- **HDR:** Belichtungsreihen aus RAW-Fotos zu einem Bild zusammenführen.
- **KI-Entrauschen:** Zwei Modelle entfernen das Rauschen aus RAW-Fotos.
- **Panorama:** Überlappende RAW-Fotos zusammensetzen, auch in mehreren Reihen.
- **Entfernen (KI):** Störendes übermalen, der Hintergrund wird automatisch ergänzt.
- **Stärke von Presets:** Jedes Preset lässt sich von 0 bis 200 % dosieren.
- **Selbstfüllende Alben:** Sie enthalten immer alle Fotos, die zu einem Filter passen.
- **Filmlooks:** 18 neue Looks nach dem Vorbild von Farb-, Dia- und Schwarzweißfilm und alten Abzügen. Alle Presets sind jetzt nach Gruppen sortiert.
- **Zoom:** Mit dem Mausrad oder dem Knopf *100 %*, auch beim Reparieren und Maskieren.
- **Handbuch im Programm:** Mit F1 öffnen, nach Kapiteln geordnet und durchsuchbar.
- **Linux-Pakete:** Für Debian und Ubuntu, Fedora und openSUSE sowie Arch, dazu ein Flatpak.

### Behoben

- Tiere wurden als Personen erkannt.
- Das Einstellungsfenster änderte beim Wechseln der Seite seine Höhe.
- Das Scrollen durch die Bibliothek ruckelte in großen Fenstern.
- Die Meldung nach einem abgebrochenen Import war in allen Sprachen teilweise deutsch.
- Der Katalog der Vorversion ließ sich nicht öffnen.
- Während ein Modell heruntergeladen wurde, verdeckte das Foto einen Teil der Seitenleiste.
- Beim Wechsel zu *Entfernen (KI)* wurden vorhandene Reparaturen umgewandelt.
- Direkt nach einer Reparatur ließ sich die Pinselgröße nicht mit Umschalt und Mausrad ändern.
- Die manuelle Belichtung hieß auf Deutsch „Handbuch“ statt „Manuell“.
- Neue Stichwörter fehlten in der Übersicht, bis sich im Katalog etwas anderes änderte.
- Unter Windows ließen sich HDR-Fotos und Panoramen nicht speichern.
- Auf Rechnern ohne echte Grafikkarte, zum Beispiel in virtuellen Maschinen, kam die Auswertung der Fotos nicht voran.
- Unter Windows und macOS standen Logo und Name oben im Fenster doppelt.
