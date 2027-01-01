# Architektur- und Etappenplan

Stand: 2026-12-28. Name: „speedRaw“ (speedraw.org), bis zum 2026-12-31 „RawDeveloper“.

## 1. Ziel

Nicht-destruktiver RAW-Entwickler mit Fotoverwaltung für Windows, Linux und macOS (nur Apple-Chips, Intel-Macs werden nicht unterstützt).

- **Bedienung:** ein Hauptfenster mit den Bereichen Bibliothek und Entwickeln, links und rechts einklappbare Leisten.
- **Zwei gleichwertige Arbeitsweisen:** Fotos in einen lokalen SQLite-Katalog importieren oder Ordner direkt öffnen und ohne Import bearbeiten.
- **Bearbeitungen stehen in beiden Fällen in XMP-Sidecars** neben den Bildern. Originale bleiben unverändert.
- **GPU zuerst, CPU als vollwertiger Rückfall:** Standard ist die Grafikkarte. Ohne brauchbare GPU läuft jede Funktion auch allein auf der CPU, mit gleichem Ergebnis, nur langsamer.
- **KI lokal:** Entrauschen, Maskieren und Retuschieren kommen später, die Architektur ist von Anfang an darauf ausgelegt.
- **Modernes Erscheinungsbild:** eigenständig, ruhig, dunkel, flüssig animiert, gestochen scharf auf HiDPI.
- **Keine Cloud**, kein Konto.

Nicht Teil des Plans: Cloud-Sync, Mobile, Buch/Diashow/Web, Plug-in-Schnittstelle, Video.
Tethering, Drucken und Karte sind erst nach Etappe 7 ein Thema.

## 2. Grundsatzentscheidungen

| Bereich | Wahl | Begründung |
|---|---|---|
| UI | `egui`/`eframe` 0.38 | MIT/Apache, alle drei Plattformen, eigene wgpu-Ausgabe lässt sich direkt einbetten |
| GPU | `wgpu` **30** | Vulkan, DX12 und Metal mit einem Code. Version 31 ist aktuell, eframe 0.38 verlangt aber `^30.0`; nur mit gleicher Version teilen sich UI und Pipeline Gerät und Texturen |
| RAW | `rawler` 0.8 | Reines Rust, gepflegt (dnglab-Projekt), kein C++-Build auf drei Plattformen |
| Katalog | `rusqlite` 0.44, SQLite mitgebaut | Eine Datei, robust, Volltextsuche enthalten |
| Farbmanagement | `moxcms` | Reines Rust, für Monitor- und Exportprofile |
| Objektivkorrektur | [Lensfun](https://lensfun.github.io/) über den Rust-Port `lensfun` 0.7 | Datenbank und Rechenverfahren des Originals, ohne C++-Build. Der Port ist Beta und hat bisher eine Version, deshalb austauschbar gekapselt (siehe Abschnitt 4) |
| Metadaten | `kamadak-exif` lesen, `xmp_toolkit` für XMP | `xmp_toolkit` bindet Adobes C++-Toolkit ein. Falls der Build stört: eigener XMP-Teil mit XML-Parser |
| Export | `image`, `turbojpeg`, `tiff`, `ravif` | JPEG, TIFF 16 Bit, PNG, AVIF |
| KI (Etappe 7) | `ort` (ONNX Runtime) | Ein Modellformat für alle Plattformen, GPU-Backends je System (siehe Abschnitt 5). Derzeit nur Vorabversionen, deshalb hinter eigener Schnittstelle in `ai/` |

**Verworfen:** Slint (GPL, kostenfreie Lizenz mit Bedingungen oder kommerziell), gpui (stark auf Zed zugeschnitten), iced (letzte Version Dezember 2025), Tauri/Web-UI (Bilddaten müssten durch die Webview).

**Lizenzfolge:** `rawler` steht unter LGPL-2.1, `lensfun` unter LGPL-3.0-or-later. Rust linkt statisch. Bei einem Open-Source-Projekt ist das unproblematisch; bei Closed Source müssen Nutzer die Bibliotheken austauschen können. Das vor einer kommerziellen Nutzung juristisch klären. Beide liegen deshalb hinter eigenen Schnittstellen.

## 3. Aufbau

```
crates/
  core/       Bearbeitungsmodell (EditState), Fotos, Fehler. Keine UI, keine GPU
  raw/        RAW/JPEG/TIFF -> lineares Bild + Metadaten (kapselt rawler)
  pipeline/   Bildverarbeitung mit GPU- (wgpu/WGSL) und CPU-Backend, Farbmanagement
  sidecar/    XMP lesen/schreiben, Änderungen erkennen, Konflikte
  library/    Gemeinsame Schnittstelle PhotoSource: Ordner oder Katalog
  catalog/    SQLite, Migrationen, Import, Suche
  previews/   Vorschau-Cache und Hintergrundaufträge
  ai/         Modelle laden und ausführen, GPU-Backend wählen (ab Etappe 5)
  lens/       Objektivkorrektur mit Lensfun, Farbsäume messen
  upright/    Linien erkennen, automatisch ausrichten
  export/     Ausgabeformate, Größe, Schärfung, Metadaten
  app/        egui-Oberfläche
  cli/        Entwickeln und Export ohne UI, auch für Tests
```

`app` und `cli` hängen von den anderen ab, nie umgekehrt.

### Threads

Der UI-Thread liest nie Dateien und dekodiert nie. Aufträge laufen in einem Worker-Pool mit Prioritäten (sichtbares Bild vor sichtbarem Raster vor Rest) und sind abbrechbar. Katalogschreibzugriffe laufen über genau einen Thread.

### Bearbeitungsmodell

`EditState` ist eine versionierte, serialisierbare Struktur: nur Parameter, keine Pixel. Daraus folgen Rückgängig, Verlauf, Kopieren/Einfügen, Presets, Versionen und Vorher/Nachher. Jede Version hat eine feste Prozessnummer, damit alte Bearbeitungen nach Änderungen an der Pipeline gleich aussehen.

## 4. Bild-Pipeline

Intern: linear, 16-Bit-Float, Rec.2020-Primärfarben, szenenbezogen (Werte über 1,0 bleiben erhalten).

1. Schwarz-/Weißpunkt, Weißabgleich (Kameraraum)
2. Lichter-Rekonstruktion, Demosaicing (Bayer zuerst, danach X-Trans)
3. Rauschminderung
4. Kameraraum -> Arbeitsfarbraum
5. Objektivkorrektur, Geometrie, Zuschnitt
6. Belichtung, Kontrast, Lichter, Tiefen, Weiß, Schwarz
7. Struktur, Klarheit, Dunst entfernen
8. Tonwertabbildung, Gradationskurve
9. Farbmischer, Color Grading, Dynamik, Sättigung
10. Lokale Masken (eigene Parameter für Schritte 6, 7 und 9)
11. Schärfen, Vignette, Körnung
12. Monitor- oder Exportprofil

- **Zwischenstände** werden nach 2, 5 und 9 gehalten. Ein Farbregler rechnet dann nicht das Demosaicing neu.
- **Beim Ziehen** wird nur die Ansichtsauflösung gerechnet, bei 100 % nur der sichtbare Ausschnitt in Kacheln.
- **Export** nutzt dieselben Shader in voller Auflösung, gekachelt mit Überlappung.
- **Zwei Backends, eine Schnittstelle:** GPU über `wgpu` (Vulkan, DirectX 12, Metal), CPU in Rust auf allen Kernen (`rayon`). Jeder Schritt wird in beiden umgesetzt und gegeneinander getestet; ohne CPU-Fassung gilt er nicht als fertig. Das CPU-Backend braucht keinen Grafiktreiber.
- **Auswahl:** automatisch die GPU, sonst CPU. Umschaltbar in den Einstellungen und per `--backend auto|gpu|cpu`. Fällt die GPU im Betrieb aus, übernimmt die CPU.
- **Auf der CPU** wird beim Ziehen eines Reglers in reduzierter Auflösung gerechnet und nach dem Loslassen verfeinert.
- **Fenster ohne GPU:** egui braucht eine Grafikschnittstelle. Dafür dient ein Software-Treiber: WARP unter Windows (Teil des Systems), Mesa llvmpipe/lavapipe unter Linux (meist installiert, sonst Paketabhängigkeit). Macs haben immer Metal.
- **Mehrere GPUs:** Standard ist die schnelle Karte, in den Einstellungen umschaltbar.
- **Speicher:** festes VRAM-Budget mit Verdrängung alter Zwischenstände; große Bilder in Kacheln. Bei Verlust des GPU-Geräts (Treiberneustart, Ruhezustand) wird es neu aufgebaut, ohne Bearbeitungen zu verlieren.

**Farbaussehen:** Die Kameramatrizen liefern neutrale Farben. Adobes Profile und exakte Regler-Mathematik sind nicht frei verfügbar. Ziel ist ein vergleichbares Bediengefühl, kein pixelgleiches Ergebnis. Eigene DCP-Profile des Nutzers können später geladen werden.

### Objektivkorrektur mit Lensfun

- **Umfang:** Verzeichnung, seitliche Farbfehler, Vignettierung.
- **Erkennung:** Kamera, Objektiv, Brennweite und Blende aus den Metadaten, dann Suche in der Datenbank. Ist der Treffer nicht eindeutig oder fehlt er, wählt der Nutzer selbst; die Wahl wird je Kamera-Objektiv-Kombination gemerkt.
- **Berechnung:** Lensfun rechnet auf der CPU nur ein grobes Verschiebungsgitter je Farbkanal und eine Vignettierungskurve, das aktive Backend (GPU oder CPU) interpoliert und wendet sie an. Gitter nur bei Änderung von Objektivdaten oder Zuschnitt neu. Verzeichnung, Farbfehler, Drehung und Perspektive laufen in **einem** Abtastschritt, damit das Bild nur einmal weichgezeichnet wird. Die Vignettierung wird davor korrigiert.
- **Regler:** Korrektur an/aus, Profilwahl, Stärke für Verzeichnung und Vignettierung, manuelle Korrektur ohne Profil.
- **Doppelte Korrektur vermeiden:** Manche JPEGs sind schon in der Kamera korrigiert, manche RAWs enthalten eigene Korrekturdaten. JPEGs starten deshalb mit ausgeschalteter Korrektur. Herstellerdaten aus RAW und DNG sind eine spätere zweite Quelle.
- **Sidecar:** speichert Profil, Stärke und Datenbankstand, damit eine neuere Datenbank alte Bearbeitungen nicht stillschweigend verändert.
- **Datenbank:** mitgeliefert, zusätzlich eigener Ordner für neuere oder selbst kalibrierte Profile. Das letzte offizielle Release (0.3.4) ist von Juli 2023, das Repository wird aber weiter gepflegt; neue Objektive kommen daher aus dem Repository-Stand.
- **Rückfall:** Trägt der Port nicht, wird die originale C-Bibliothek hinter derselben Schnittstelle eingebunden.
- **Lizenz:** Code LGPL-3.0, Datenbank CC BY-SA 3.0. Lensfun im Info-Dialog nennen, geänderte Profile unter gleicher Lizenz weitergeben.

## 5. KI-Funktionen

Umgesetzt in Etappe 7, aber diese Festlegungen gelten ab Etappe 0, damit nichts umgebaut werden muss.

| Funktion | Platz in der Pipeline | Was gespeichert wird |
|---|---|---|
| Entrauschen | Ersetzt Schritte 2 und 3: Sensordaten hinein, lineares Bild heraus | Stärke und Modellversion; Ergebnis im Cache, neu berechenbar |
| Masken (Motiv, Himmel, Person, Objekt) | Liefert eine Maske wie Pinsel oder Verlauf für Schritt 10 | Maske komprimiert im Sidecar |
| Retusche (Entfernen, Füllen) | Nach Schritt 5, vor den Farbreglern | Maske und kleine Vorlage des Modells im Sidecar, feine Pixel aus der Umgebung |

- **Masken** sind im Bearbeitungsmodell eine Liste kombinierbarer Quellen. KI ist dort nur eine weitere Quelle und mit dem Pinsel korrigierbar.
- **Reproduzierbar:** Erzeugte Masken und Pixel werden gespeichert, nicht bei jedem Öffnen neu berechnet. Ein neues Modell verändert alte Bearbeitungen nicht.
- **GPU-Backends:** CUDA (NVIDIA), DirectML (Windows), CoreML (macOS), ROCm oder WebGPU als weitere Kandidaten für Linux. Welche davon mit `ort` zuverlässig laufen, klärt der Technologietest in Etappe 5.
- **CPU-Rückfall:** `ort` führt dieselben Modelle auch auf der CPU aus. Das dauert deutlich länger, deshalb mit Zeitschätzung vor dem Start und, wo verfügbar, einem kleineren Modell.
- **Datenweg:** zunächst Kopie zwischen `wgpu` und KI-Laufzeit über den Hauptspeicher. Für Einzelbilder ist das vertretbar; direktes Teilen von GPU-Speicher ist eine spätere Optimierung.
- **Ablauf:** immer im Hintergrund, mit Fortschritt und Abbruch, auch als Stapel. KI und Anzeige teilen sich das VRAM-Budget.
- **Modelle** werden einzeln bei Bedarf und nach Zustimmung geladen, per Hash geprüft. Fotos verlassen den Rechner nicht.

## 6. Datenhaltung: Ordner und Katalog

| | **Ordner direkt** | **Katalog** |
|---|---|---|
| Import nötig | Nein | Ja (Originale bleiben am Ort oder werden kopiert) |
| Bearbeiten, Export, Presets, Versionen | Ja | Ja |
| Bewertung, Flag, Stichwörter | Ja, im Sidecar | Ja, im Sidecar und im Index |
| Suche und Filter | Im geöffneten Ordner | Über alle Fotos |
| Alben | Nein | Ja |
| Ordner nicht erreichbar | Nicht sichtbar | Vorschau und Metadaten bleiben sichtbar |

Raster, Entwickeln und Export kennen nur `PhotoSource` und verhalten sich deshalb in beiden Fällen gleich. „Zum Katalog hinzufügen“ übernimmt einen geöffneten Ordner samt vorhandener Sidecars.

### Wenn ein Foto in beiden vorkommt

**Das Sidecar gilt, der Katalog ist Index und Zwischenspeicher.** Wird ein katalogisiertes Bild direkt im Ordner bearbeitet, ist es dasselbe Bild mit derselben Bearbeitung.

- Der Katalog merkt sich den Hash des zuletzt gelesenen Sidecars. Weicht er ab, wird neu eingelesen: bei Ordnerüberwachung sofort, sonst beim Start oder Öffnen.
- Haben sich Katalog **und** Sidecar unabhängig geändert (z. B. Laufwerk war offline), wird nichts überschrieben: Das Sidecar bleibt aktuell, der Katalogstand wird als zusätzliche Version gesichert, und das Bild bekommt einen Hinweis.
- Fehlt ein Sidecar, bleibt der Katalogstand erhalten und wird nicht als „zurückgesetzt“ gedeutet.

### Sidecars

- Name: vollständiger Dateiname plus `.xmp`, z. B. `IMG_1234.CR3.xmp`. So kollidieren RAW und JPEG gleichen Namens nicht.
- Vorhandene Adobe-Dateien (`IMG_1234.xmp`) werden gelesen, aber nie überschrieben. Nachteil: Adobe-Programme sehen unsere Bewertungen dadurch nicht automatisch; eine Option dafür kann später folgen.
- Bewertung, Stichwörter und Titel in Standardfeldern, Reglerwerte und Versionen in eigenem Namensraum. Unbekannte Felder bleiben beim Schreiben erhalten. Adobes `crs:`-Werte werden nur angenähert.
- Geschrieben wird verzögert nach der letzten Änderung und atomar (temporäre Datei, dann umbenennen).
- Schreibgeschützte Ordner: Bearbeitungen landen im lokalen Anwendungsordner, mit sichtbarem Hinweis und Übertragung per Klick, sobald Schreiben möglich ist.

### Katalog

Tabellen: `folders`, `photos` (Pfad, Kurzhash, Aufnahmedaten, Bewertung, Flag, Bearbeitung als JSON, Zustand des Sidecars), `versions`, `albums`, `album_photos`, `keywords`, `photo_keywords`. Presets liegen als Dateien im Anwendungsordner, damit beide Arbeitsweisen sie nutzen.

- Vorschaubilder liegen für beide Arbeitsweisen in einem gemeinsamen Cache und sind jederzeit neu erzeugbar.
- Löschen geht nur über den Papierkorb des Systems, das Sidecar geht mit.
- WAL-Modus, Schema-Migrationen mit automatischer Sicherung davor.

## 7. Oberfläche

```
+--------------------------------------------------------------+
| Suche                      Filter                    Export  |
+----------+--------------------------------------+-------+----+
| Katalog  |                                      | Panel | W  |
|  Alben   |      Raster / Einzelbild / Vergleich | Licht | e  |
| Ordner   |                                      | Farbe | r  |
|          |                                      | ...   | kz.|
+----------+--------------------------------------+-------+----+
| Filmstreifen            Bewertung  Flag  Zoom                |
+--------------------------------------------------------------+
```

- Linke Leiste: oben der Katalog mit Alben und Import, darunter der Dateibaum für direkten Ordnerzugriff. Katalogisierte Bilder tragen dort ein kleines Symbol.
- Rechte Leiste: Presets, Bearbeiten, Zuschneiden, Entfernen, Maskieren; unten Stichwörter und Info.
- Tasten nach Gewohnheit: G Raster, D Detail, E Bearbeiten, C Zuschneiden, V Vorher/Nachher, Leertaste oder Z Zoom, F Filmstreifen, 0–5 Bewertung, P/X/U Flag.
- **Gestaltung:** ein eigenes Designsystem (Farben, Abstände, Schrift, Icons, Regler) statt der egui-Standardoptik. Neutrale Grautöne rund ums Bild, damit Farben nicht verfälscht wirken; eine Akzentfarbe; kurze Übergänge beim Ein- und Ausblenden von Panels. Keine Adobe-Assets.
- Jeder Regler zeigt seine Wirkung sofort am Bild. Langsame Aufgaben blockieren nie die Bedienung.
- Texte von Anfang an übersetzbar (Deutsch und Englisch).

## 8. Etappen

Jede Etappe endet mit einem benutzbaren Programm.

### Etappe 0: Fundament und Risikotest
Workspace, CI für drei Plattformen, `cli`, das eine RAW-Datei dekodiert, auf GPU oder CPU demosaict und als JPEG ausgibt; Fenster, das dieselbe Textur in egui zeigt; automatische Backend-Wahl beim Start; Stilprobe mit einem Panel und eigenen Reglern.
**Fertig, wenn:** RAW-Dateien von mindestens drei Herstellern farblich plausibel erscheinen und CI überall grün ist. Hier entscheidet sich, ob `rawler` und egui tragen, auch optisch.

**Stand 2026-12-28:** Code fertig und unter Linux geprüft (GPU und CPU). Alle Testaufnahmen werden geladen, Hochformat stimmt. Mittlere Abweichung zum Kamera-JPEG (ΔE76, noch ohne Objektivkorrektur):

| Kamera | Aufnahmen | ISO | ΔE | Grundhelligkeit |
|---|---|---|---|---|
| Sony RX100 VII (DSC-RX100M7A) | 99 | 100–5000 | 7,7 | 0 |
| Canon EOS R6 Mark II | 35 | 3200–20000 | 9,6 | +0,3 Blenden |
| Sony Alpha 6500 (ILCE-6500) | 289 (73 verglichen) | 100–3200 | 4,1 | +0,5 Blenden |
| Canon EOS 70D | 17 | 100 | 4,3 | +0,45 Blenden |
| Sony Alpha 6300 (ILCE-6300) | 35 | 100–2500 | – | +0,6 Blenden |
| Sony Alpha 7 IV (ILCE-7M4) | 21 | 100 | – | +0,6 Blenden |

Offen: ein dritter Hersteller (bisher Sony und Canon) und der erste CI-Lauf für Windows und macOS.

**Erkenntnis:** Jede Kamera braucht eine eigene Grundhelligkeit (`BASELINE_EXPOSURE` in `crates/raw/src/camera.rs`, DNG-Dateien bringen sie mit). Unbekannte Kameras starten mit +0,45 und können etwas zu hell oder zu dunkel sein. Die Form der Grundkurve passt dagegen bei allen vier Kameras. Später lässt sich der Wert automatisch aus dem eingebetteten JPEG schätzen.

**Erkenntnis:** Kompaktkameras mit starkem Weitwinkel zeigen ohne Objektivkorrektur schwarze Ecken. Lensfun kennt die RX100 VII; die Korrektur sollte deshalb schon in Etappe 2 kommen.

### Etappe 1: Betrachter (umgesetzt)
Ordner direkt öffnen (`PhotoSource` für Ordner), Raster mit Vorschaubildern (eingebettete JPEGs zuerst), Einzelansicht mit Zoom, Filmstreifen, Tastatursteuerung.
**Fertig, wenn:** ein Ordner mit 5.000 Bildern ohne Ruckeln scrollt.

**Stand 2026-12-28:** Erfüllt unter Linux. 5.000 Bilder scrollen mit 60 Bildern je Sekunde (Rechenzeit je Bild im Median unter 1 ms, 99 % unter 5 ms), auch mit leerem Cache.

- Vorschauen liegen im Cache-Ordner des Systems (höchstens 4 GB) und lassen sich jederzeit löschen. Sie zeigen das JPEG der Kamera, noch nicht die eigene Bearbeitung; das folgt mit den Sidecars in Etappe 2.
- Von RAW-Dateien wird für die Vorschau nur der Anfang gelesen, das spart auf Netzlaufwerken den größten Teil der Übertragung.
- Beim Zoom wird nur der sichtbare Ausschnitt in voller Auflösung entwickelt.
- Zurückgestellt: Vorausladen der Nachbarfotos in der Einzelansicht.

### Etappe 2: Entwickeln (umgesetzt)
Weißabgleich, Licht-Regler, Gradationskurve, Dynamik/Sättigung, Histogramm, Rückgängig, Vorher/Nachher, Objektivkorrektur mit Lensfun, Zuschneiden/Drehen, XMP-Sidecars, Bewertung und Flags, JPEG/TIFF-Export.
**Fertig, wenn:** ein Foto ohne Katalog von RAW bis JPEG bearbeitet werden kann und die Bearbeitung nach Neustart aus dem Sidecar zurückkommt. **Erste wirklich nutzbare Version (MVP).**

**Stand 2026-12-28:** Erfüllt unter Linux, der Ablauf ist als Test festgehalten (`edits_survive_a_restart`).

- **Lichter und Tiefen** wirken nach der Helligkeit der Umgebung. Ein kantenerhaltender Filter auf einem kleinen Bild liefert die Karte dafür (`pipeline/src/local.rs`).
- **Geometrie:** Zuschnitt, Drehung und Objektivkorrektur laufen in einem Abtastschritt. Ändert sich daran etwas, wird das Bild neu ausgerichtet, sonst nur neu entwickelt.
- **Lensfun:** Alle vier Testkameras werden erkannt. Die Doku des Rust-Ports nennt die Richtung der Korrektur falsch herum, richtig ist `reverse = false`.
- **Chromatische Aberration** wird direkt am Foto gemessen (`lens/src/fringes.rs`), auch ohne Objektivprofil. Nur wenn das nicht gelingt, gilt das Profil. Längsfehler (violette Säume vor und hinter der Schärfe) haben einen eigenen Regler, siehe Etappe 4.
- **Perspektive** (aus Etappe 4 vorgezogen): Regler für vertikal und horizontal, dazu „Gerade“, „Vertikal“ und „Voll“ als Automatik über erkannte Linien (`crates/upright`). Ein stärkerer Eingriff wird nur gewählt, wenn er deutlich mehr Linien geraderückt.
- **Drehen beim Zuschneiden** über Griffe an den Ecken, wahlweise bewegt sich das Foto oder der Rahmen.
- **TIFF** (16 Bit) entsteht immer auf der CPU, die GPU gibt nur 8 Bit aus.
- **Sidecars** werden 0,8 s nach der letzten Änderung, beim Wechsel des Fotos und beim Schließen gespeichert. Nicht lesbare oder neuere Dateien werden nie überschrieben, das Bearbeiten ist dann gesperrt.
- **Zurückgestellt:** Kamera-Objektiv-Zuordnung merken, Profile aus eigenem Ordner, Objektivdaten aus dem RAW, Adobes `crs:`-Werte lesen, EXIF im TIFF, eingebettete Farbprofile von JPEGs.

### Etappe 3: Verwaltung (umgesetzt)
SQLite-Katalog, Import (auch von Karte, mit Dublettenprüfung), Alben, Stichwörter, Suche, Filter, Stapelexport, Abgleich mit Sidecars samt Konfliktbehandlung.
**Fertig, wenn:** 50.000 Fotos flüssig filterbar sind, eine direkt im Ordner gemachte Bearbeitung im Katalog erscheint und verschobene Ordner wieder zugeordnet werden können.

**Stand 2026-12-28:** Erfüllt unter Linux, alle drei Punkte sind als Tests festgehalten. 50.000 Fotos scrollen mit 60 Bildern je Sekunde.

- **Datei:** `catalog.sqlite` im Datenordner des Nutzers, `--catalog` wählt eine andere. Vor jeder Umstellung des Aufbaus entsteht eine Sicherung.
- **Suche und Filter** laufen im Speicher über die geladene Liste statt über einen FTS5-Index. Das ist auch bei 50.000 Fotos schnell genug und gilt genauso für direkt geöffnete Ordner.
- **Abgleich** beim Start und mit F5, noch keine laufende Überwachung der Ordner. Erkannt werden Änderungen an Zeit und Größe des Sidecars.
- **Konflikte:** Das Sidecar gilt, der Stand des Katalogs bleibt unter „Frühere Stände“ und lässt sich wiederherstellen. Ein leerer oder nicht erreichbarer Ordner gilt nie als gelöscht.
- **Import mit Kopieren** prüft jede Kopie, überschreibt nichts und löscht nichts auf der Karte. Dubletten werden dabei am Inhalt erkannt, beim Aufnehmen an Ort und Stelle am Pfad.
- **Stichwörter** stehen als `dc:subject` im Sidecar und sind für andere Programme lesbar.
- **Alben, die sich selbst füllen** (`crates/catalog/src/rule.rs`): Die Spalte `rule` in `albums` hält die Bedingungen des Filters als JSON fest, der Inhalt wird bei jeder Abfrage neu bestimmt.
- **Zurückgestellt:** Stichwort-Hierarchien, Album-Reihenfolge von Hand, automatisches Aufnehmen neuer Fotos in bekannten Ordnern.

### Etappe 4: Volle Bearbeitung (umgesetzt)
Farbmischer, Color Grading, Struktur/Klarheit/Dunst, Schärfen, Rauschminderung, Farbsäume entfernen (Längsfehler), Vignette, Körnung, Presets, Einstellungen auf viele Bilder übertragen, Versionen.

**Stand 2026-12-28:** Umgesetzt und unter Linux geprüft, auf GPU und CPU. Gemessen mit einem 24-MP-RAW und fast allen Reglern: Ansicht (2560 Pixel) 10 ms auf der RTX 5080, 90 ms auf der Intel-Grafik und 190 ms auf der CPU, beim Ziehen eines Reglers auf der CPU 23 ms, ganzes Foto 0,1 s und 0,9 s.

- **Detailstufe** (`pipeline/src/detail.rs`, `detail.wgsl`): Rauschminderung, Schärfen, Struktur und violette Säume in einem Durchgang über fünf Größenstufen. Sie rechnet nur den sichtbaren Ausschnitt, große Exporte in Streifen.
- **Rauschen** wird einmal je Foto an rund 50 Proben gemessen (`noise.rs`). Messwerte je Kamera und ISO sind damit unnötig.
- **Automatik:** RAWs bekommen Schärfe 40 und Farbrauschen 25. Bearbeitungen aus älteren Fassungen (`process_version` 1) bleiben davon unberührt.
- **Farbmischer und Color Grading** arbeiten in Oklab. Der Mischer wirkt vor der Sättigung und steuert so auch Schwarzweiß.
- **Körnung und Vignette** hängen an der vollen Bildgröße, Ansicht und Export sehen gleich aus.
- **Presets** sind einzelne JSON-Dateien im Einstellungsordner (`speedraw/presets`). Eigene sind in Gruppen eingebaut (`crates/presets/src/built_in.rs`), darunter seit dem 2026-12-31 Film-Looks nach Augenmaß mit neutralen Namen.
- **Übertragen** mit Strg + Umschalt + C und V, im Raster auf alle gewählten Fotos, mit Auswahl der Reglergruppen.
- **Versionen** stehen im Sidecar (`lrc:Snapshots`) und im Katalog.
- **Vorschaubilder** entstehen ohne Detailstufe, bei 512 Pixeln ist davon nichts zu sehen.
- **Zurückgestellt:** Adobe-Presets (XMP) und Profile einlesen, Preset-Ordner, Farbe per Klick ins Foto mischen.

### Etappe 5: Lokale Anpassungen (umgesetzt)
Pinsel, linearer und radialer Verlauf, Luminanz- und Farbbereich, Masken kombinieren, Reparaturpinsel und Klonen. Dazu ein Technologietest: ein kleines Maskenmodell auf der GPU aller drei Plattformen, bevor das Maskenmodell festgeschrieben wird.

**Stand 2026-12-28:** Umgesetzt und unter Linux geprüft, auf GPU und CPU. Der Technologietest lief bisher nur unter Linux.

- **Masken** (`core/src/local.rs`): bis zu 16 je Foto, jede aus beliebig vielen Teilen, die sich hinzufügen, abziehen oder schneiden. Punkte zählen im unbeschnittenen Foto, deshalb bleiben Masken bei Zuschnitt, Drehung und Perspektive am Motiv. Schaltet man die Objektivkorrektur um, verschieben sie sich um deren Betrag.
- **Rechnung** (`pipeline/src/mask.rs`, `mask.wgsl`): Eine eigene Stufe bestimmt je Pixel und Maske die Deckkraft, danach addieren Detailstufe und Entwicklung die Maskenregler zu denen des Fotos. Pinselstriche werden mit 2048 Pixeln langer Kante gemalt.
- **Bereiche** nach Helligkeit und Farbe beziehen sich auf das unbearbeitete Foto und ändern sich deshalb nicht mit den Reglern.
- **Reparieren und Klonen** (`pipeline/src/retouch.rs`) ändern das Foto vor Objektivkorrektur und Reglern. Das rechnet immer die CPU, betroffen sind nur kleine Stellen. Die Quelle wird automatisch gesucht und lässt sich verschieben.
- **Sidecar:** `process_version` 3, seit den gefundenen Masken 4. Ältere Programmstände sperren solche Dateien, statt Masken zu verlieren.
- **KI-Masken** kommen in Etappe 7 als weitere Form dazu: ein gespeichertes Bild, das wie die Pinselstriche eingelesen wird. Modell, Rechnung und Verknüpfung müssen sich dafür nicht ändern.
- **Technologietest** (`experiments/mask-models`): ONNX Runtime über `ort` mit WebGPU, das es fertig für Linux, Windows und Macs mit Apple-Chip gibt, nicht für Macs mit Intel-Prozessor. Ein kleines Netz mit 1024 x 1024 Pixeln braucht 12 ms auf der RTX 5080, 85 ms auf der Intel-Grafik und 38 ms auf der CPU. Auf der RTX stimmten alle Läufe mit der CPU überein. Auf der Intel-Grafik waren mehrere Programmstarts durchgehend falsch, vermutlich der Treiberfehler unten. Folge für Etappe 7: WebGPU als gemeinsamer Weg, vor der Nutzung eine Probe gegen die CPU, auf schwacher Grafik gleich die CPU.
- **Intel-Grafik unter Linux:** Überlappen sich mehrere Aufträge, liefert der Treiber (Mesa 26.3 mit `xe`) gelegentlich Bilder mit fremden Daten. Die Pipeline arbeitet dort deshalb streng nacheinander.
- **Zurückgestellt:** Pinsel, der sich selbst an Kanten hält, mehrere Farbproben je Farbbereich, Vorgaben für Masken.

### Etappe 6: Veröffentlichungsreife (umgesetzt, Windows und macOS noch ungetestet)
Installer (MSI, DMG, AppImage/Flatpak), Signierung, Monitorprofile auf allen Plattformen, Farbmanagement-Tests, Absturzsicherheit, HEIC/JPEG XL/AVIF, Übersetzungen, Doku.

**Stand 2026-12-29:** Unter Linux umgesetzt und geprüft. Der Code für Windows und macOS (Monitorprofile, Installer) ist geschrieben, aber dort noch nie gelaufen.

- **Sprache:** Quelltext, Kommentare, Bezeichner und Doku sind Englisch, Englisch ist auch die Standardsprache. Deutsch ist die erste Übersetzung (`locales/de.json`). Weitere Sprachen gehen ohne neuen Build. Ein Test meldet fehlende und veraltete Texte. Nur dieser Plan bleibt deutsch.
- **Keine Rücksicht auf alte Stände:** Der Katalog heißt `catalog.sqlite` und beginnt neu, frühere Umstellungen sind entfallen.
- **Formate:** HEIC (`heic-decoder`), AVIF (`re_rav1d`) und JPEG XL (`jxl-oxide`), alle in reinem Rust. Eingebettete Farbprofile werden jetzt bei allen fertigen Bildern umgerechnet. Aus Kacheln zusammengesetzte AVIF-Dateien fehlen noch.
- **Beschädigte Dateien:** 3.600 zufällig zerstörte Dateien führen zu keinem Absturz.
- **Abstürze:** Berichte liegen nur lokal. Nach einem gescheiterten Start läuft das Programm auf der CPU und mit OpenGL.
- **Monitorprofile:** Unter Linux über colord, außer der Wayland-Compositor verwaltet die Farben selbst. Zusätzlich lässt sich eine Profildatei wählen. Ein Test prüft den Farbabstand auf einem Display-P3-Monitor (unter 1).
- **Pakete:** tar.gz und AppImage, DMG, MSI. Signieren ist vorbereitet, dafür sind eigene Zertifikate nötig.
- **Lizenz:** GPL-3.0-or-later, alle Bibliotheken sind damit vereinbar (`THIRD-PARTY.md`).
- **Offen vor einer Veröffentlichung:** Name, Zertifikate, Test auf Windows und macOS, HEVC-Patente.

### Etappe 7: KI und Zusammenfügen
KI-Entrauschen, KI-Masken (Motiv, Himmel, Person, Objekt), KI-Retusche, alles lokal auf der GPU, ersatzweise auf der CPU; HDR und Panorama. Modelle nur mit passender Lizenz.

**Stand 2026-12-29:** Stichwortvorschläge, Suche nach Bildinhalt, Personen und Masken sind umgesetzt und unter Linux geprüft. Belichtungsreihen lassen sich seit dem 2026-12-30 zu HDR zusammenführen (`crates/export/src/hdr.rs`, Ausrichten in `align.rs`), geprüft mit Reihen, die aus echten RAW-Fotos nachgestellt wurden. KI-Entrauschen mit RawNIND und Okeinla ist seit dem 2026-12-30 eingebaut (`crates/ai/src/denoise.rs`, `crates/ai-helper/src/denoise.rs`). Panoramen gibt es seit dem 2026-12-31 (`crates/export/src/panorama`). Dinge entfernen mit LaMa geht seit dem 2026-12-31 (`crates/pipeline/src/fill.rs`, `crates/ai-helper/src/fill.rs`): Das Modell liefert eine Vorlage mit 512 × 512 Pixeln, die Einzelheiten werden in voller Auflösung aus der Umgebung geholt. Die kleine Fassung läuft auf dem Prozessor, die große auf der Grafikkarte. Die Installer für Windows und macOS nehmen das KI-Programm auf, sind aber noch nie gebaut worden.

- **Eigenes Programm** (`ai-helper`): Nur dort stecken ONNX Runtime und Netzwerkcode. Modelle kommen erst auf Klick, mit Prüfsumme. Ergebnisse der GPU werden vor der Nutzung mit der CPU verglichen.
- **Masken:** Motiv mit BiRefNet lite, Himmel mit skyseg, beide auf der CPU (rund 4 und 0,3 Sekunden). Objekte mit SAM 2.1 small, nach dem ersten Klick unter einer halben Sekunde. Das Modell sieht das ganze Foto aufrecht, unbearbeitet und mit 1536 Pixeln langer Kante. Danach werden die Kanten am Foto ausgerichtet.
- **Speicherung:** `Shape::Picture`, ein graues PNG im Sidecar, bezogen auf das unbeschnittene Foto in Sensorlage.
- **Freistellen:** PNG mit der ersten Motiv- oder Objektmaske als Transparenz, rechnet immer die CPU.

### Etappe 8: Fokus-Stacking (umgesetzt)
Eine Reihe mit verschobenem Fokus wird zu einem durchgehend scharfen Foto, als DNG wie bei HDR und Panorama.

- **Vorhanden:** Ausrichten (`align.rs`), weiche Nähte aus dem Panorama, lineares DNG speichern.
- **Neu:** Schärfe je Bildbereich bestimmen, leichte Größenänderung beim Fokussieren ausgleichen, Kanten zwischen scharf und unscharf sauber überblenden.
**Stand 2027-01-01:** `crates/export/src/focus.rs`. Jedes Foto wird auf seinen Nachbarn ausgerichtet und in Details verschiedener Größe zerlegt, je Stelle gewinnt das schärfste. Defekte Sensorpunkte werden über die Reihe erkannt und ersetzt. Geprüft mit vier echten Reihen zu 30 Fotos (Panasonic GX9, iPhone 12), im Vergleich auf Augenhöhe mit Helicon Focus. 20 Megapixel brauchen rund 0,6 Sekunden je Foto. Eine sicher aus der Hand fotografierte Reihe fehlt noch.

**Zurückgestellt: Pixel-Shift.** Jeder Hersteller speichert die Aufnahmen anders, und nur wenige Kameras liefern sie einzeln. Lohnt sich erst, wenn jemand Testreihen hat.

### Etappe 9: Farbprofile für Export und Druck (geplant)
1. **Export mit Farbprofil (umgesetzt 2027-01-01):** außer sRGB auch Display P3, Adobe RGB, ProPhoto RGB (16 Bit) und eigene ICC-Profile für RGB (`crates/export/src/color.rs`). Große Farbräume rechnet immer die CPU, weil die GPU nur 8 Bit sRGB liefert. Mit LittleCMS nachgemessen: innerhalb von sRGB im Mittel 0,7 von 255 Stufen Abweichung.
2. **Softproof beim Entwickeln (umgesetzt 2027-01-01, `Color::proof` in `crates/export/src/color.rs`, Leiste in `crates/app/src/proof.rs`):** Profil von Drucker und Papier wählen, Art der Umrechnung (wahrnehmungsorientiert oder relativ farbmetrisch, Tiefenkompensation), Papierweiß zeigen, nicht druckbare Farben markieren. Vergleich mit und ohne Softproof nebeneinander. Der Export bietet dasselbe Profil an.

- **Vorhanden:** Arbeitsfarbraum Rec.2020 linear, Monitorprofile (`display/`), ICC lesen und umrechnen mit `moxcms`.
- **Zuerst klären:** ob `moxcms` CMYK- und Druckprofile mit Tabellen in beide Richtungen zuverlässig umrechnet; Abgleich mit LittleCMS. Für die Anzeige muss der Softproof auch auf der GPU vor dem Beschneiden auf sRGB ansetzen.
- **Zum Testen:** freie Profile liegen unter Linux oft in `/usr/share/color/icc/colord` (FOGRA, SWOP). Schön wären zusätzlich echte Profile von einem Labor oder Papierhersteller.

**Zurückgestellt: Drucken aus dem Programm.** Auf jedem System anders, und der Treiber darf nicht ein zweites Mal umrechnen. Nur mit echten Druckern zum Testen sinnvoll.

## 9. Tests

- **Pipeline:** Referenzbilder mit Farbabstand (ΔE) statt Bytevergleich, da GPUs leicht abweichen. GPU und CPU müssen innerhalb enger Toleranz übereinstimmen. In CI läuft das GPU-Backend auf einem Software-Adapter.
- **RAW:** kleine Sammlung frei lizenzierter Dateien, außerhalb des Repos, per Hash geladen.
- **Katalog:** Migrationstest von jeder alten Version, Test auf Abbruch mitten im Schreiben.
- **Objektivkorrektur:** Abgleich des Rust-Ports mit der originalen C-Bibliothek an unseren Testobjektiven; Gitter-Interpolation höchstens 0,1 Pixel neben der exakten Rechnung.
- **Sidecars:** Schreiben und Lesen ohne Verlust, fremde Felder bleiben erhalten, jeder Konfliktfall aus Abschnitt 6 einzeln.
- **Leistung:** Zielwerte auf der Entwicklungsmaschine: Reglerbewegung unter 16 ms GPU-Zeit bei 4K-Ansicht, Raster mit 60 fps. Zusätzlich auf integrierter Grafik messen, sonst täuscht die RTX 5080.

## 10. Größte Risiken

| Risiko | Gegenmaßnahme |
|---|---|
| Kamera fehlt in `rawler` | Schnittstelle in `raw/`, LibRaw als zweites Backend möglich; DNG als Ausweg |
| Objektiv fehlt in Lensfun | Eigene Profile laden, manuelle Regler, später Herstellerdaten aus dem RAW |
| Farben wirken schlechter als bei Adobe | Ab Etappe 0 Vergleichsbilder, eigenes Standardprofil, DCP-Import |
| Monitorprofile je Plattform verschieden, v. a. Wayland | sRGB als Rückfall, volle Umsetzung in Etappe 6 |
| egui begrenzt das Aussehen | Stilprobe in Etappe 0, eigenes Designsystem; `app/` ist austauschbar |
| Zwei Backends bedeuten doppelte Umsetzung je Schritt | Gemeinsame Parameter und Konstanten, automatischer Vergleichstest, Schritte klein halten |
| KI-Laufzeit je GPU-Hersteller unterschiedlich gut | Technologietest in Etappe 5, Backend austauschbar in `ai/` |
| Gute KI-Modelle ohne passende Lizenz | Lizenz vor Integration prüfen, Modelle austauschbar halten |
| Umfang wächst | Etappenziele oben gelten; Neues kommt in spätere Etappen |

## 11. Offene Entscheidungen

1. **Lizenz:** Open Source (Vorschlag: GPL-3.0) oder Closed Source? Spätestens vor der Veröffentlichung nötig, siehe Abschnitt 2.
2. **Kameras:** Welche Modelle müssen zuerst funktionieren? Bestimmt die Testdateien in Etappe 0.
3. **Name** des Programms.
