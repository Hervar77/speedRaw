# Handbuch

Oben links wechselst du zwischen *Bibliothek* und *Entwickeln*. Über das Menü oben rechts öffnest und importierst du Fotos und erreichst Einstellungen, Hilfe und Programminfos. F1 öffnet dieses Handbuch und eine Übersicht aller Tastenkürzel. Auf dem Mac nimmst du Cmd statt Strg. Beim ersten Start ist das Programm auf Englisch, Deutsch stellst du in den Einstellungen ein.

## Erste Schritte

- **Ordner öffnen:** Klicke links auf *Ordner öffnen …* oder ziehe einen Ordner ins Fenster. Du kannst sofort loslegen, ohne etwas zu importieren.
- **Katalog nutzen:** Klicke links auf *Fotos importieren …*. Deine Fotos bleiben an ihrem Platz oder werden kopiert, zum Beispiel von einer Speicherkarte. Jede Kopie wird geprüft, und auf der Karte wird nichts gelöscht. RAW-Fotos kannst du beim Kopieren verlustfrei in DNG umwandeln, auch das Ergebnis wird mit dem Original verglichen.

Du kannst beides kombinieren: Wenn du ein Foto direkt im Ordner bearbeitest, übernimmt der Katalog die Änderung beim nächsten Start oder mit F5.

## Umstieg von anderen Programmen

speedRaw liest, was andere Programme zu deinen Fotos gespeichert haben, und lässt deren Dateien dabei unverändert:

- **Sterne, Markierungen, Farben und Stichwörter** erscheinen von selbst, wenn du einen Ordner öffnest oder importierst. Das klappt mit Lightroom Classic, Bridge, Camera Raw, darktable, digiKam und Photo Mechanic, sofern sie XMP schreiben, und mit den Dateien von DxO PhotoLab (`.dop`), RawTherapee (`.pp3`), ART (`.arp`) und Sessions von Capture One. Bei JPEG, TIFF und DNG dürfen die Angaben auch im Foto selbst stecken.
- **Entwicklungseinstellungen** aus Lightroom Classic, Camera Raw, DxO PhotoLab, Capture One, RawTherapee, ART, darktable und Ansel: Gibt es welche, trägt das Foto unten rechts ein oranges Zeichen, und eine Leiste über den Fotos bietet die Übernahme an. Für einzelne Fotos wählst du sie aus und klickst mit der rechten Maustaste auf *Einstellungen anderer Programme übernehmen*. *Später* blendet die Leiste bis zum nächsten Start aus, in den Einstellungen lässt sie sich ganz abschalten. Belichtung, Farben, Kurven, Details und Zuschnitt werden übernommen. Das Ergebnis ist nur ähnlich, weil jedes Programm anders rechnet. Masken, Retusche, Kameraprofile und Filmlooks bleiben außen vor, bei PhotoLab außerdem Weißabgleich, Rauschminderung und Smart Lighting, bei Capture One Ebenen und Weißabgleich, bei RawTherapee Weißabgleich und Kurven. Aus darktable lassen sich nur Belichtung, Drehung und Zuschnitt übernehmen, denn die anderen Module arbeiten dort ganz anders. Strg + Z macht alles rückgängig.

**Ein ganzer Katalog aus Lightroom Classic:** Beende Lightroom und wähle oben rechts im Menü *Lightroom-Katalog übernehmen …*, oder ziehe die `.lrcat`-Datei auf das Fenster. speedRaw zeigt, was darin steht und wo die Fotos früher lagen. Sind sie umgezogen, wählst du den neuen Ordner. Auch ein Teil davon genügt: Übernommen werden nur Fotos, die wirklich da sind, bei RAW-Dateien wird zur Sicherheit die Größe verglichen. Sammlungen werden zu Alben, intelligente Sammlungen und virtuelle Kopien bleiben außen vor. Katalog und Fotos werden nicht verändert.

Ohne Katalog geht es auch: Wähle in Lightroom alle Fotos aus und klicke dort auf *Metadaten > Metadaten in Datei speichern*. Dann liegt alles außer den Sammlungen neben den Fotos.

Sobald du in speedRaw etwas änderst, zählt dessen eigene Datei. Fotos, die schon im Katalog sind, behalten ihre Sterne und Stichwörter.

## Alben

Ziehe die ausgewählten Fotos in der Bibliothek nach links auf ein Album. Auf *Neues Album …* gezogen, wird daraus ein neues. Die Dateien selbst werden dabei nicht verschoben, und ein Foto kann in mehreren Alben liegen. Mit Esc brichst du das Ziehen ab. Alben gibt es nur im Katalog, Fotos aus einem Ordner musst du also zuerst importieren.

**Alben, die sich selbst füllen:** Stelle links einen *Filter* ein, zum Beispiel mindestens 4 Sterne und ein Stichwort, und klicke darunter auf *Als Album speichern …*. Ab dann enthält das Album immer alle passenden Fotos, auch solche, die du erst später bewertest oder importierst. Speichern kannst du Suchtext, Sterne, *Ausgewählt* oder *Abgelehnt*, *Bearbeitet* und ein Stichwort, auf Wunsch beschränkt auf einen Ordner. Die Bedingungen änderst du später per Rechtsklick auf das Album. Eine Suche nach Bildinhalt oder Personen lässt sich nicht als Album speichern.

## Aus dem Katalog entfernen

Klicke links mit der rechten Maustaste auf einen Ordner:

- **Aus dem Katalog entfernen:** Der Ordner und seine Fotos verschwinden aus dem Katalog. Die Dateien und deine Bearbeitungen bleiben auf der Festplatte, nur die Zuordnung zu Alben geht verloren.
- **Fehlende Fotos entfernen:** Räumt Einträge auf, deren Dateien du außerhalb des Programms gelöscht hast. Dafür muss der Ordner erreichbar sein.
- **Ordner wurde verschoben:** Zeige dem Katalog den neuen Speicherort, damit nichts verloren geht.

Sobald keines seiner Fotos mehr im Katalog ist, verschwindet ein Ordner von selbst.

## Finden und bewerten

| Taste | Wirkung |
|---|---|
| G, D | Bibliothek, Foto entwickeln |
| R, Umschalt + R | Nach rechts, links drehen |
| 0 bis 5 | Sterne |
| P, X, U | Auswählen, ablehnen, Markierung entfernen |
| 6 bis 9 | Rot, Gelb, Grün oder Blau markieren, noch einmal entfernt die Farbe |
| Strg + F | Suche in Name, Ordner, Kamera, Objektiv, Datum und Stichwörtern |

Mehrere Fotos wählst du aus, indem du beim Klicken Strg oder Umschalt gedrückt hältst. Bewertungen, Stichwörter, Presets und kopierte Einstellungen gelten dann für alle ausgewählten Fotos. Weitere Befehle findest du per Rechtsklick.

Links findest du außerdem den **Filter**. Damit suchst du nach Text, zeigst nur ausgewählte, abgelehnte, bearbeitete oder bewertete Fotos an, legst eine Mindestzahl an Sternen fest und sortierst. Darunter stehen alle **Stichwörter** der geöffneten Fotos mit der jeweiligen Anzahl. Ein Klick auf ein Stichwort zeigt nur die passenden Fotos.

Die Leiste über den Fotos wirkt auf alle ausgewählten Fotos. Du kannst sie nach links und rechts drehen, *Preset anwenden*, *Einstellungen kopieren* und *Einstellungen einfügen*, *Bearbeitung zurücksetzen* und Fotos zu *HDR*, *Panorama* oder mit *Fokus-Stacking* zusammenfügen. Die Dateien selbst bleiben dabei unverändert, auch beim Drehen. Mit dem ersten Knopf blendest du die linke Seite aus. Strg + Z macht in der Bibliothek die letzte dieser Änderungen rückgängig, außer bei Fotos, die du inzwischen weiterbearbeitet hast.

## Rechte Seite der Bibliothek

Sie ist immer sichtbar. Beim Entwickeln erreichst du dieselben Angaben über das Symbol (i).

- **Histogramm:** zeigt alle Farben zusammen, eine einzelne Farbe oder nur die Helligkeit (L).
- **Über- und Unterbelichtung:** Ein Punkt am Mond oder an der Sonne zeigt, dass Teile des Fotos ganz schwarz oder ganz weiß sind. Klicke auf das Symbol, um diese Stellen blau oder rot zu markieren. Mit J schaltest du beides ein und aus.
- **Aufnahme:** Empfindlichkeit, Blende, Zeit, Belichtungskorrektur, Brennweite, Belichtungsprogramm, Messung, Blitz, Format und Position. Was ein Symbol bedeutet, siehst du, wenn du mit der Maus darauf zeigst. Bei Sensoren unter Vollformat steht zusätzlich die auf Kleinbild umgerechnete Brennweite dabei, zum Beispiel *9 mm (24 mm Kleinbild)*.
- **Weitere Angaben aus der Datei** folgen nach Themen: Kamera und Objektiv, Bild und Datei, Beschreibung und Rechte, Aufnahmeort. Was im Foto nicht gespeichert ist, erscheint auch nicht.
- **Stichwörter** kannst du direkt hier hinzufügen und entfernen.
- **Bewertung:** Sterne, Fähnchen und Farben für alle ausgewählten Fotos stehen direkt unter dem Histogramm, beim Entwickeln unter *Informationen* (I). Was eine Farbe bedeutet, entscheidest du selbst, zum Beispiel „drucken“. Mit den Farbpunkten links unter *Filter* siehst du nur die Fotos mit dieser Farbe. Die Tasten 0 bis 9, P, X und U funktionieren überall.
- **Exportieren** steht ganz unten und gilt für alle ausgewählten Fotos.

## Entwickeln

Rechts findest du das Histogramm und darunter die Knöpfe für die einzelnen Bereiche: *Grundlegendes* (E) mit Licht, Farbe, Effekten, Details und Optik, *Kurven und Farbe* (K) mit Gradationskurve, Farbmischer und Color Grading, danach Zuschneiden, Reparieren, Masken und Informationen. Klickst du ein Werkzeug noch einmal an, kehrst du zu den Reglern zurück. Gruppen klappst du mit einem Klick auf ihren Titel ein und aus. Links stehen Presets, Versionen und der Verlauf. Beide Seiten lassen sich mit den äußeren Knöpfen über dem Foto ausblenden, die linke auch mit Umschalt + P, die rechte, indem du noch einmal E oder K drückst.

Mit einem Doppelklick setzt du einen Regler zurück. In der Leiste über dem Foto kannst du Schritte rückgängig machen und wiederholen, Vorher und Nachher vergleichen und das Foto exportieren.

- **Vorher und Nachher:** Zeige nur das unbearbeitete Foto, beide Fassungen neben- oder übereinander oder an derselben Stelle mit einem Schieberegler. Mit V schaltest du den zuletzt benutzten Vergleich ein und aus. Zoomen und Verschieben gelten immer für beide Bilder.
- **Automatisch (Strg + U):** Alle Regler unter *Licht* werden passend zum Foto eingestellt, mit *Nur Belichtung* nur die Belichtung. *Auto* unter *Farbe* ermittelt den Weißabgleich anhand neutraler, also annähernd grauer Stellen. Alle Werte kannst du danach anpassen.

- **Tonwertumsetzung** unter *Licht* legt fest, wie die Helligkeit der Szene auf dem Bildschirm dargestellt wird. *Standard* ähnelt dem Bild aus der Kamera. *Linear* ist flach und dunkel und eignet sich, wenn du ganz von vorn anfangen willst. *ACES Filmic* bringt den kräftigen Kontrast von Film mit, bei weicheren Lichtern als *Standard*. *AgX* wirkt weich und lässt helle, kräftige Farben sanft ins Weiß auslaufen, zum Beispiel bei Sonnenuntergängen oder Bühnenlicht. Bei den letzten beiden brennen die Lichter beim Aufhellen nicht hart aus, sondern werden komprimiert.
- **Zoom:** Mit dem Mausrad zoomst du stufenlos auf die Stelle unter dem Mauszeiger. Hältst du das Mausrad gedrückt, kannst du das Foto verschieben. Auf dem Touchpad wischst du dazu mit zwei Fingern (unter Windows wird damit möglicherweise gezoomt). Das alles geht auch beim Reparieren und Maskieren. Auf 100 % und zurück kommst du mit dem Knopf *100 %* über dem Foto, mit der Leertaste oder mit einem Klick ins Foto, sofern kein Werkzeug aktiv ist. Schärfe und Rauschen beurteilst du am besten bei 100 %.
- **Zuschneiden (C):** Ziehe den Rahmen zurecht und drehe ihn an den Griffen der Ecken. *Gerade*, *Vertikal* und *Voll* richten das Foto automatisch aus.
- **Details:** RAW-Dateien werden automatisch leicht geschärft, und das Farbrauschen wird entfernt. Beides kannst du anpassen.
- **KI-Entrauschen** (nur RAW-Dateien): Entfernt Rauschen deutlich besser als der Regler und lohnt sich etwa ab ISO 3200. Lade dafür einmalig in den Einstellungen unter *Künstliche Intelligenz* ein Modell herunter. Danach wählst du es bei jedem Foto unter *Details* aus. *RawNIND* (58 MB) ist schnell und kommt mit allen Sensoren und mit HDR-Fotos zurecht. *Okeinla* (109 MB) braucht länger und liefert meist etwas sauberere Ergebnisse, unterstützt aber nur Sensoren mit Bayer-Muster, also nicht Fujifilm X-Trans. Probiere am besten beide aus, und verringere die *Stärke*, wenn ein Foto zu glatt wirkt. Mit Grafikkarte dauert es wenige Sekunden, ohne bis zu einer halben Minute. Du kannst währenddessen weiterarbeiten. Die Ergebnisse werden zwischengespeichert.
- **Optik:** Das Objektiv wird automatisch erkannt. *Violette Säume* hilft gegen farbige Ränder vor und hinter der Schärfeebene.

## Masken (M)

Mit einer Maske bearbeitest du nur einen Teil des Fotos. Wähle eine Form und ziehe sie im Foto auf, oder male mit dem Pinsel.

- Alle Masken stehen in einer Liste, ähnlich wie Ebenen. Mit dem Auge blendest du eine Maske aus, mit dem Papierkorb löschst du sie.
- Mit *Hinzufügen*, *Abziehen* und *Schneiden* kombinierst du mehrere Formen. So dunkelst du zum Beispiel nur den hellen Himmel ab, wenn du einen linearen Verlauf mit einem Helligkeitsbereich schneidest.
- Mit O wird die Maske rot angezeigt. Die Pinselgröße änderst du mit Umschalt und Mausrad, mit gedrückter Alt-Taste radierst du.

speedRaw kann Bereiche auch automatisch erkennen. Klicke dafür einmalig unter *Neue Maske* oder in den Einstellungen unter *Masken* auf *Modell herunterladen* (584 MB). Berechnet wird alles auf deinem Rechner.

- *Motiv* erkennt das Hauptmotiv, zum Beispiel Personen, Tiere oder Fahrzeuge. *Hintergrund* wählt alles andere aus. Beides dauert ein paar Sekunden.
- *Himmel* erkennt den Himmel, meist auch in den Lücken zwischen Ästen.
- Bei *Objekt* klickst du an, was du auswählen möchtest. Fehlt ein Teil, klickst du ihn ebenfalls an. Was nicht dazugehört, entfernst du mit Alt und Klick.
- Das Ergebnis ist eine ganz normale Maske, die du mit *Hinzufügen*, *Abziehen* und dem Pinsel verfeinern kannst. Sie wird mit deiner Bearbeitung gespeichert und funktioniert auch auf Rechnern ohne das Modell.

## Reparieren (H)

Klicke auf einen Fleck oder übermale ihn. Eine passende Quelle sucht speedRaw automatisch. Die reparierte Stelle ist weiß umrandet, die Quelle orange. Wenn das Ergebnis nicht passt, verschiebst du eine von beiden. *Reparieren* gleicht Helligkeit und Farbe an, *Klonen* übernimmt die Quelle unverändert. Mit Umschalt und Mausrad änderst du die Größe für die nächste Stelle. Eine schon gesetzte Stelle klickst du an und änderst sie mit dem Regler *Größe*.

Mit *Entfernen (KI)* retuschierst du weg, was nicht ins Bild gehört, etwa Leitungen, Schilder oder Personen im Hintergrund. Ein Modell ergänzt den Hintergrund, die feinen Details stammen aus der Umgebung im selben Foto. Übermale alles, was weg soll, großzügig und mitsamt Schatten. Bleibt am Rand etwas stehen, führt das Modell es sonst fort. Am besten klappt es bei kleinen Objekten vor ruhigem Hintergrund, große Flächen werden schnell unscharf. Wenn du die Markierung verschiebst oder ihre Größe änderst, wird das Ergebnis neu berechnet. Vorhandene Reparaturen bleiben beim Wechsel zu *Entfernen (KI)* erhalten. Sie werden dann nur blass angezeigt und lassen sich erst wieder anklicken, wenn du zurückwechselst.

Das Modell dafür lädst du einmalig in den Einstellungen unter *Künstliche Intelligenz* herunter: das große (208 MB) für die Grafikkarte oder das kleine (93 MB) für den Prozessor. Die Ergebnisse sind gleich gut. Hast du beide, verwendet speedRaw automatisch das passende. Die Retusche wird in der `.xmp`-Datei gespeichert, das fertige Foto sieht deshalb auch auf Rechnern ohne Modell richtig aus.

## Presets, Versionen, Verlauf

Zeige mit der Maus auf ein Preset, um die Wirkung direkt im Foto zu sehen, und klicke, um es anzuwenden. Danach erscheint darunter der Regler *Stärke* (0 bis 200 %), bis du etwas anderes änderst. Die Presets sind in Gruppen sortiert, die du mit einem Klick auf den Titel auf- und zuklappst. *Farbfilm*, *Diafilm*, *Alte Abzüge* und die meisten Presets unter *Schwarzweiß* sind analogen Filmen nachempfunden, einschließlich Korn. Sie sind nach Auge abgestimmt und bilden keinen bestimmten Film exakt nach. Die Belichtung und die übrigen Regler unter *Licht* bleiben dabei unverändert. Mit *Als Preset speichern* sicherst du die aktuellen Einstellungen als eigenes Preset. *Version festhalten* speichert den Stand eines Fotos, damit du später dorthin zurückkehren kannst.

Der *Verlauf* zeigt alle Schritte seit dem Öffnen des Fotos, den neuesten zuerst. Mit einem Klick springst du zu einem Schritt zurück. Die späteren Schritte bleiben erhalten, bis du etwas änderst. Beim Beenden des Programms geht der Verlauf verloren, deine Bearbeitung natürlich nicht. Möchtest du einen Stand behalten, halte ihn als Version fest.

Mit Strg + Umschalt + C kopierst du Einstellungen, mit Strg + Umschalt + V fügst du sie ein, in der Bibliothek bei allen ausgewählten Fotos.

## Export (Strg + E)

Du exportierst als JPEG, PNG oder TIFF mit 16 Bit, in voller Größe oder mit begrenzter langer Kante. Vorhandene Dateien werden nie überschrieben.

Als **Zielordner** dient der Unterordner *Export* neben dem Foto oder, wenn du es so einstellst, immer derselbe Ordner. Ihn und deine übrigen Exporteinstellungen merkt sich speedRaw für das nächste Mal.

Den **Farbraum** wählst du darunter, das passende Farbprofil steckt immer in der Datei:

| Farbraum | Wofür |
|---|---|
| sRGB | Internet, Handys und die meisten Fotolabore. Im Zweifel immer richtig. |
| Display P3 | Kräftigere Farben auf neueren Handys, Apple-Geräten und guten Monitoren |
| Kompatibel zu Adobe RGB (1998) | Druck, wenn das Labor oder Programm danach fragt |
| ProPhoto RGB | Weiterbearbeiten in anderen Programmen, nur als TIFF oder PNG, mit 16 Bit |
| Eigenes Profil … | ICC-Profil aus einer Datei, zum Beispiel vom Labor. Möglich sind Profile für RGB, nicht für CMYK. |

Größer ist nicht automatisch besser: Programme und Labore, die das Profil nicht beachten, zeigen ein Foto in einem großen Farbraum zu blass. Auf deinem Monitor siehst du beim Entwickeln nur Farben innerhalb von sRGB, besonders kräftige können in der Datei also etwas kräftiger sein.

Bei PNG kannst du das *Motiv freistellen*. Dafür brauchst du eine Maske mit einem Motiv oder Objekt, bei mehreren zählt die erste. Alles außerhalb der Maske wird transparent. Deine Korrekturen an der Maske werden übernommen, ihre Regler musst du nicht verändern.

DNG speichert die RAW-Daten verlustfrei und steht deshalb nur für RAW-Fotos zur Verfügung. Deine Bearbeitung wird nicht in die Bilddaten eingerechnet, sondern liegt als `.xmp`-Datei daneben. Andere Programme können diese Bearbeitung nicht lesen.

**Autor und Rechte:** In den Einstellungen unter *Autor und Wasserzeichen* trägst du Name, Copyright, E-Mail, Website und Nutzungsbedingungen ein. Alles ist freiwillig. Die Angaben stehen danach in jedem exportierten JPEG, PNG und TIFF und sind in anderen Programmen lesbar. Das Zeichen © fügst du mit dem Knopf neben dem Feld ein oder tippst `(c)`. Ist das Feld leer, trägt der Knopf gleich die ganze Zeile mit deinem Namen ein. Der Knopf *Jahr* setzt `{year}` ein, daraus wird bei jedem Foto das Jahr der Aufnahme. Lässt du Autor oder Copyright leer, bleibt erhalten, was deine Kamera dort eingetragen hat. Außerdem steht in jeder Datei, dass sie mit speedRaw bearbeitet wurde. Der Aufnahmeort wird nicht mitgegeben.

**Wasserzeichen:** Auf derselben Seite richtest du einen Schriftzug oder ein eigenes Bild ein, am besten ein PNG mit durchsichtigem Hintergrund. Die Position wählst du mit einem Klick in die Vorschau, auch Größe und Deckkraft siehst du dort sofort. Die Größe richtet sich nach dem Foto, das Wasserzeichen wirkt also bei jeder Exportgröße gleich. Beim Exportieren schaltest du es mit *Wasserzeichen hinzufügen* ein. Dein Original bleibt davon unberührt.

DNG-Dateien bekommen beides nicht, sie enthalten nur die unveränderten RAW-Daten.

## Softproof: den Druck vorher ansehen

Papier zeigt weniger Farben als ein Monitor, und Schwarz wirkt darauf schwächer. Mit **S** oder *Softproof* über dem Foto siehst du beim Entwickeln, wie das Foto gedruckt aussieht.

Wähle links in der Leiste das Profil. Unter *Drucker und Papiere auf diesem Rechner* stehen Profile, die dein System oder Druckertreiber mitbringt. Das Profil deines Labors oder Papiers lädst du mit *Eigenes Profil …*, meist gibt es die `.icc`-Datei auf der Website des Anbieters. Auch CMYK-Profile von Druckereien funktionieren hier.

- **Farben markieren:** Farben, die sich nicht drucken lassen, werden magenta. Nimm dort zum Beispiel die Sättigung zurück. Kleine Flächen stören meist nicht.
- **Papier zeigen:** Ahmt den Farbton des Papiers und das schwächere Schwarz nach. Im ersten Moment wirkt das flau, nach kurzer Zeit gewöhnt sich das Auge daran. Auch die Fläche um das Foto bekommt deshalb die Farbe des Papiers.
- **Abstufungen erhalten:** Rückt alle Farben etwas zusammen, damit in kräftigen Farben keine Zeichnung verloren geht. Ohne Häkchen werden nur die Farben ersetzt, die sich nicht drucken lassen, alle anderen bleiben genau. Probiere aus, was dem Foto besser steht.
- **Vergleichen:** Die Vergleichsansichten zeigen dann das Foto ohne und mit Softproof.
- **Exportieren** übernimmt das gewählte Profil, sofern sich Fotos damit speichern lassen. Bei CMYK-Profilen geht das nicht, frage deine Druckerei, welchen Farbraum sie haben möchte.

Verbindlich ist der Softproof nur auf einem kalibrierten Monitor. Die Datei und deine Bearbeitung verändert er nicht.

## HDR aus Belichtungsreihen

Ist der Kontrast einer Szene zu groß für ein einzelnes Foto, nimm mehrere RAW-Fotos mit unterschiedlicher Belichtung auf, zum Beispiel mit der Belichtungsreihe (Bracketing) deiner Kamera. Wähle sie in der Bibliothek aus und klicke in der Leiste über den Fotos auf *HDR*, oder per Rechtsklick auf *Belichtungsreihe zu HDR zusammenführen*.

- Das Ergebnis `NAME-HDR.dng` wird neben den Fotos gespeichert, die Originale bleiben unverändert. Es vereint die Zeichnung in den Lichtern des dunklen Fotos mit den sauberen Schatten des hellen und lässt sich wie jedes andere RAW-Foto entwickeln.
- Als Tonwertumsetzung ist *AgX* voreingestellt, damit die Lichter nicht ausbrennen. *Lichter*, *Tiefen* und *Belichtung* haben hier deutlich mehr Spielraum.
- Freihandaufnahmen werden automatisch zur Deckung gebracht, dabei fällt am Rand etwas weg. Wo sich etwas bewegt hat, wird nur das Foto mit der mittleren Belichtung verwendet.
- Zusammenführen kannst du 2 bis 9 RAW-Fotos derselben Kamera in gleicher Größe, JPEGs dagegen nicht.

## Panorama

Wähle in der Bibliothek 2 bis 30 überlappende RAW-Fotos aus und klicke in der Leiste über den Fotos auf *Panorama*. Die Reihenfolge spielt keine Rolle, und auch mehrreihige Panoramen sind möglich.

- **Projektion:** *Automatisch* passt meistens. *Perspektive* hält gerade Linien gerade, eignet sich aber nur für kleine Bildwinkel. *Zylinder* ist für breite Landschaften gedacht, *Kugel* für Panoramen, die zugleich breit und hoch sind.
- **Tipps für die Aufnahme:** Die Fotos sollten sich etwa zu einem Drittel überlappen. Bleib auf der Stelle stehen und drehe nur die Kamera. Verändere die Brennweite nicht, möglichst auch Belichtung und Fokus. Kleinere Helligkeitsunterschiede gleicht speedRaw aus.
- **Ergebnis:** Es entsteht eine neue Datei `NAME-Pano.dng`, die du wie jedes andere RAW-Foto entwickelst. Der Horizont wird begradigt, und die Übergänge werden um bewegte Objekte herumgelegt. Die ungleichmäßigen Ränder sind nur durch den Zuschnitt verdeckt. Mit *Zuschneiden* kannst du den Ausschnitt wieder vergrößern.
- Objektivfehler sind im Panorama bereits korrigiert, deshalb ist die *Objektivkorrektur* dafür ausgeschaltet. Sehr große Panoramen werden auf 90 Megapixel verkleinert.
- Für ein HDR-Panorama führst du zuerst jede Belichtungsreihe zu einem HDR-Foto zusammen und setzt anschließend diese Fotos zum Panorama zusammen.

## Fotos nebeneinander vergleichen

Von einer Serie soll nur das beste Foto bleiben? Wähle in der Bibliothek 2 bis 8 Fotos aus und drücke **N** oder klicke in der Leiste auf *Vergleichen*. Die Fotos stehen dann groß nebeneinander, so wie du sie bearbeitet hast.

- **Zoomen und verschieben** wirkt auf alle Fotos zugleich. So siehst du sofort, welches am schärfsten ist. Ein Doppelklick oder die Leertaste wechselt zwischen ganzem Foto und 100 %.
- **Ein Foto allein verschieben:** Hat sich das Motiv zwischen den Aufnahmen bewegt, ziehe vergrößert mit gedrückter Strg-Taste (auf dem Mac Cmd), bis dieselbe Stelle zu sehen ist. Danach bewegen sich wieder alle gemeinsam. Strg + Doppelklick setzt das Foto zurück.
- **Bewerten:** Sterne, Fähnchen und Farben gelten nur für das orange umrandete Foto. Ein anderes wählst du mit einem Klick oder den Pfeiltasten. Abgelehnte Fotos werden dunkler.
- **Aussortieren:** Das Kreuz oben rechts im Foto nimmt es aus dem Vergleich, die Datei bleibt erhalten.
- **Zurück** kommst du mit *Zurück zum Raster*, N, G oder Esc. Die übrigen Fotos sind dann noch ausgewählt. Die Eingabetaste öffnet das umrandete Foto zum Entwickeln, mit G kommst du wieder zum Vergleich.

Bei vielen Fotos mit hoher Auflösung braucht der Vergleich viel Arbeitsspeicher, bei acht Fotos mit 45 Megapixeln rund 1,5 GB.

## Fokus-Stacking

Bei Makros, Produktfotos oder Landschaften mit nahem Vordergrund reicht die Schärfe oft nicht von vorn bis hinten. Nimm dann mehrere RAW-Fotos auf, bei denen der Fokus schrittweise weiterwandert. Viele Kameras machen das mit dem *Fokus-Bracketing* selbst. Wähle die Fotos in der Bibliothek aus und klicke in der Leiste darüber auf *Fokus-Stacking*, oder per Rechtsklick auf *Fokusreihe zusammenfügen*.

- **Ergebnis:** Neben den Fotos entsteht die neue Datei `NAME-Focus.dng`, die überall dort scharf ist, wo es mindestens eines der Fotos war. Du entwickelst sie wie jedes andere RAW-Foto, die Originale bleiben unverändert.
- **Tipps für die Aufnahme:** Nimm ein Stativ und lass Blende, Belichtungszeit und ISO gleich. Die Schritte müssen so klein sein, dass sich die scharfen Bereiche überlappen, sonst bleiben unscharfe Streifen. Das Motiv sollte stillhalten, schon Wind kann bei Blüten stören.
- Beim Fokussieren ändert sich der Bildausschnitt ein wenig. speedRaw gleicht das aus, ebenso kleine Verschiebungen. Am Rand fällt dadurch etwas weg.
- Zusammenfügen kannst du 2 bis 100 RAW-Fotos derselben Kamera in gleicher Größe. Bei 30 Fotos kann es eine halbe Minute oder auf langsameren Rechnern einige Minuten dauern, den Fortschritt siehst du oben rechts.

## Stichwörter und Bildinhalt

Stichwortvorschläge und die Suche nach Bildinhalt nutzen ein Modell, das auf deinem Rechner läuft. Klicke dafür in den Einstellungen unter *Stichwörter und Suche nach Bildinhalt* auf *Modell herunterladen*. Es wird einmalig von huggingface.co geladen (972 MB) und funktioniert danach ohne Internet. Mit *Modell entfernen* löschst du es wieder. Ohne das Modell fallen nur diese beiden Funktionen weg.

speedRaw wertet die geöffneten Fotos dann im Hintergrund aus, wenn möglich auf der Grafikkarte. Den Fortschritt siehst du oben rechts. Die Ergebnisse werden gespeichert, sodass jedes Foto nur einmal ausgewertet werden muss.

- **Vorschläge** stehen unter den Stichwörtern der ausgewählten Fotos, die treffsichersten zuerst. Die Zahl zeigt, zu wie vielen dieser Fotos ein Stichwort passt. Mit einem Klick vergibst du es an genau diese Fotos, mit *Alle Vorschläge übernehmen* gleich sämtliche Vorschläge. Mit Strg + A wählst du vorher alle Fotos eines Ordners aus.
- **Suche nach Bildinhalt:** Dafür nutzt du das normale Suchfeld. Schon beim Tippen findet es Namen, Stichwörter und Aufnahmedaten. Drückst du die Eingabetaste, sucht es zusätzlich nach Fotos, auf denen das Beschriebene zu sehen ist. Formuliere einfach in eigenen Worten, zum Beispiel *Reiterin mit roter Jacke*. Zuerst erscheinen Fotos, deren Angaben die Wörter enthalten, danach die ähnlichsten Bilder. Durchsucht werden nur die geöffneten Fotos, für den ganzen Katalog wählst du *Alle Fotos*. Weitere Filter gelten zusätzlich.
- Das Modell kann sich irren und einzelne Tiere nicht auseinanderhalten. Stichwörter werden deshalb nur vergeben, wenn du sie anklickst.

## Personen

speedRaw kann Gesichter finden und Personen wiedererkennen, denen du einen Namen gegeben hast. Die Funktion ist ausgeschaltet, bis du in den Einstellungen unter *Personen* auf *Modell herunterladen* klickst (39 MB).

- **Benennen:** Links unter *Personen* siehst du Gesichter, die auf mehreren Fotos vorkommen. Klicke ein Gesicht an, um die zugehörigen Fotos zu sehen, tippe den Namen ein und drücke die Eingabetaste. Die Gesichter auf dem ausgewählten Foto stehen außerdem rechts unter den Stichwörtern.
- **Stichwörter:** Personen mit Namen werden als Stichwort vorgeschlagen. Klicke links auf eine Person, um ihren Namen allen zugehörigen Fotos auf einmal zuzuweisen.
- **Fehler korrigieren:** Klicke rechts mit der rechten Maustaste auf das Gesicht und wähle *Das ist nicht …*, oder klicke es an und gib den richtigen Namen ein. Je mehr Beispiele speedRaw kennt, desto besser klappt die Erkennung. Unscharfe und sehr kleine Gesichter werden ignoriert. Tiergesichter werden aussortiert, sofern auch das Modell für Stichwörter installiert ist. Taucht trotzdem eines auf, wähle per Rechtsklick *Keine Person, entfernen*. speedRaw merkt sich das und blendet auch ähnliche Gesichter aus. In den Einstellungen kannst du entfernte Gesichter wieder anzeigen.
- **Privatsphäre:** Gesichter und Namen bleiben auf deinem Rechner. Neben den Fotos werden nur die Stichwörter gespeichert, die du selbst vergibst. Mit *Diese Person vergessen* und *Alle Gesichter und Namen löschen* werden die Daten endgültig gelöscht. Überlege vor dem Benennen, ob die Person damit einverstanden wäre.

## KI-Assistenten (MCP)

KI-Assistenten, die das Model Context Protocol (MCP) unterstützen, zum Beispiel Claude, können mit deinen Fotos arbeiten. Sie suchen und bewerten Fotos, vergeben Stichwörter, nutzen Regler, Presets, Zuschnitt, Masken und Reparaturen, sehen sich das Ergebnis an und exportieren es. Das nötige Programm `speedraw-mcp` ist im Paket enthalten und läuft unsichtbar im Hintergrund. Der Assistent startet es selbst, du musst es nur in seinen Einstellungen eintragen:

```json
{
  "mcpServers": {
    "speedraw": {
      "command": "/pfad/zu/speedraw-mcp",
      "args": ["--allow-edit", "--export-folder", "/home/du/Bilder/KI"]
    }
  }
}
```

In Claude Code genügt dieser Befehl: `claude mcp add speedraw -- /pfad/zu/speedraw-mcp --allow-edit`

| Option | Wirkung |
|---|---|
| keine | Fotos im Katalog nur suchen und ansehen |
| `--allow-edit` | Bewertungen, Stichwörter, Alben und Bearbeitungen ändern |
| `--export-folder <Ordner>` | Fotos in diesen Ordner exportieren, sonst nirgendwohin |
| `--folder <Ordner>` | Zusätzlich auf diesen Ordner samt Unterordnern zugreifen, auch außerhalb des Katalogs |
| `--no-catalog` | Kein Zugriff auf den Katalog |
| `--share-location` | Auch den Aufnahmeort weitergeben |

- **Privatsphäre:** Läuft der Assistent in der Cloud, werden die Bilder, die er ansieht, und ihre Aufnahmedaten dorthin übertragen. Solange du keinen Assistenten einrichtest, verlassen deine Fotos den Rechner nicht.
- **Sicherheit:** Der Assistent kann weder Originale verändern noch Fotos löschen. Bevor er ein Foto zum ersten Mal bearbeitet, wird dein bisheriger Stand als Version *Vor KI-Bearbeitung* gesichert.
- **Wenn speedRaw geöffnet ist:** Mit F5 siehst du die Änderungen des Assistenten. Bearbeitet nicht beide gleichzeitig dasselbe Foto, denn es bleibt nur die zuletzt gespeicherte Fassung erhalten.

## Einstellungen

- **Sprache:** Voreingestellt ist Englisch.
- **Farbprofil des Monitors:** In der Regel passt *Vom System*. Wirken die Farben falsch, wähle die Profildatei deines Monitors aus.
- **Objektivkorrektur:** Ist sie eingeschaltet, werden alle RAW-Fotos automatisch korrigiert. Andernfalls werden nur Fotos korrigiert, bei denen du die *Objektivkorrektur* unter *Optik* selbst einschaltest. Das gilt auch für bereits bearbeitete Fotos und für den Export.
- **Rechnen auf:** Die Grafikkarte ist deutlich schneller. Stelle auf den Prozessor um, falls sie Probleme macht.
- **Zweite Seite, *Künstliche Intelligenz*:** Hier lädst du die Modelle für die KI-Funktionen herunter, entfernst sie wieder und schaltest die Auswertung im Hintergrund ein oder aus.

speedRaw merkt sich außerdem, wie du es verlassen hast: Größe, Position und Monitor des Fensters, sichtbare Leisten und aufgeklappte Bereiche, die Größe der Vorschaubilder, die Sortierung und den Kanal im Histogramm. Hattest du zuletzt einen Ordner ohne Katalog geöffnet, erscheint er beim nächsten Start wieder. Ist er nicht erreichbar, wird stattdessen der Katalog angezeigt. Fehlt der letzte Monitor, öffnet sich das Fenster auf einem anderen und wird bei Bedarf verkleinert.

## Speicherorte

| Was | Wo |
|---|---|
| Bearbeitungen, Bewertungen, Stichwörter | `.xmp`-Datei neben jedem Foto |
| Katalog, Absturzberichte | Linux `~/.local/share/speedraw`, macOS `~/Library/Application Support/speedraw`, Windows `%APPDATA%\speedraw` |
| Einstellungen, Presets | Linux `~/.config/speedraw`, macOS und Windows wie oben |
| Vorschaubilder | Cache-Ordner des Systems, jederzeit löschbar |

Das Flatpak hat eigene Ordner: `~/.var/app/org.speedraw.speedRaw` mit `data`, `config` und `cache`.

Ist ein Ordner schreibgeschützt, speichert speedRaw deine Bearbeitungen vorerst im eigenen Datenordner und legt sie neben den Fotos ab, sobald das möglich ist. Denke daran, die `.xmp`-Dateien zusammen mit deinen Fotos zu sichern.

## Hilfe bei Problemen

- **Das Programm startet nicht:** Starte es einfach noch einmal. Nach einem fehlgeschlagenen Start nutzt es den Prozessor und OpenGL, damit lassen sich die meisten Treiberprobleme umgehen.
- **Das Programm ist abgestürzt:** Beim nächsten Start zeigt die Statuszeile, wo der Absturzbericht liegt. Er bleibt auf deinem Rechner. Falls du ihn weitergibst, sieh vorher nach, ob Dateinamen darin stehen.
- **Ein Foto lässt sich nicht öffnen:** Wahrscheinlich ist die Datei beschädigt, oder deine Kamera ist noch zu neu und wird noch nicht unterstützt.
- **Bearbeiten ist gesperrt:** Die `.xmp`-Datei ist beschädigt oder stammt aus einer neueren Programmversion. speedRaw lässt sie absichtlich unverändert, damit nichts verloren geht.
