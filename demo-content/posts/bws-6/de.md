---
slug: backups-die-man-wirklich-zurueckgespielt-hat
title: Backups, die man wirklich zurückgespielt hat
excerpt: Tomasz beschreibt die Datensicherung für die Website der Werkstatt und die eine Regel, auf die es ankommt. Ein Backup zählt erst, wenn es jemand zurückgespielt hat.
tags: [software, backups, tools]
series: building-the-workshop-site
series_position: 6
status: published
published_at: 2026-01-15T08:00:00Z
pinned: false
kind: post
cover: backup-restore
comments: true
---
## Das Backup, das keins war

Das ganze letzte Jahr hindurch hatten wir ein Backup. Ich weiß das, weil jede Nacht ein Skript lief, eine Datei schrieb und mir eine muntere Nachricht schickte, es sei fertig. Die Datei war 0 Byte groß. Elf Wochen lang.

Entdeckt habe ich es zufällig. Ich suchte eine alte Fassung eines Beitrags und öffnete dafür den Backup-Ordner. Elf Wochen nächtlicher Dateien, alle leer. Ich hatte einen Ordner verschoben, das Skript zeigte auf einen Pfad, den es nicht mehr gab, und meldete trotzdem Erfolg, weil der fehlgeschlagene Befehl nicht der letzte im Skript war.

Verloren ging nichts, denn die Website ist ein Ordner voller Textdateien, der außerdem in der Versionsverwaltung liegt. Aber elf Wochen lang war unser Sicherheitsnetz bloße Dekoration. Am besten erinnere ich mich daran, wie unverdrossen die Nachricht versicherte, alles sei in Ordnung.

## Was ein Backup ist

Eine Datei, die noch nie zurückgespielt wurde, ist eine Hoffnung. Ein Backup ist eine Kopie, mit der man schon einmal etwas wiederhergestellt hat, und das lässt sich nur durch Ausprobieren herausfinden. Ich betrachte inzwischen die Wiederherstellung als das eigentliche Produkt und die Kopie als Nebenprodukt.

![Zweistufiges Schema: ein Datenbankkasten wird in einen Tresor kopiert und dann in einen frischen Kasten zurückgespielt](media:backup-restore "Schritt eins kopiert in den Tresor. Schritt zwei, den wir elf Wochen lang ausgelassen haben, spielt in einen frischen Kasten zurück und prüft das Ergebnis.")

## Die Routine

Unsere Routine ist klein. Jede Nacht packt das Skript den Website-Ordner und den Suchindex in ein einziges Archiv, legt eine Prüfsumme daneben und kopiert beides auf eine zweite Platte und in einen Speicher-Bucket in einem anderen Land. Beim ersten Fehler bricht das Skript ab.

```bash
#!/usr/bin/env bash
set -euo pipefail

stamp=$(date +%Y-%m-%d)
archive="site-$stamp.tar.gz"

tar -czf "$archive" -C "$HOME/workshop" site
sha256sum "$archive" > "$archive.sha256"

# Ein Archiv mit null Byte ist ein Fehler, kein Erfolg.
test -s "$archive" || { echo "empty archive" >&2; exit 1; }

cp "$archive" "$archive.sha256" /Volumes/second-disk/backups/
echo "ok $archive $(stat -f %z "$archive") bytes"
```

Zwei Zeilen darin stammen direkt aus den elf leeren Wochen. `set -euo pipefail` hält das Skript beim ersten Problem an, und die Zeile mit `test -s` weist eine leere Datei zurück. Die Schlussmeldung nennt jetzt die geschriebene Byte-Zahl, sodass ein leeres Archiv schon in der Nachricht auffiele und nicht erst im Ordner.

> [!WARNING]
> Eine Prüfsumme beweist, dass die kopierte Datei die ist, die man erzeugt hat. Sie beweist nicht, dass die Datei etwas taugt. Unsere leeren Archive haben das gezeigt, denn ihre Prüfsummen stimmten tadellos.

## Die Übung

Am ersten Montag im Monat spiele ich das neueste Archiv in einen neuen Ordner zurück und öffne die Website von dort aus. Das tue ich auf einem anderen Rechner als dem, der das Backup erzeugt hat, denn ein Backup, das sich nur auf dem eigenen Rechner zurückspielen lässt, ist gar nicht getestet. Die Checkliste liegt im Ordner neben dem Skript.

- [x] Neuestes Archiv wählen und die Größe mit der der Vorwoche vergleichen
- [x] Prüfsumme kontrollieren
- [x] In einen leeren Ordner auf dem anderen Laptop entpacken
- [x] Die Website aus den entpackten Dateien bauen
- [ ] Drei Seiten und ein Foto im Browser öffnen
- [ ] Nach einem Wort aus dem neuesten Beitrag suchen
- [ ] Datum und Dauer auf der Karte notieren

Die abgehakten Punkte sind das, was ich im Dezember erledigt habe. Die letzten drei sind offen, weil ich diesen Beitrag vor ihrem Abschluss getippt habe, und ich hake sie ehrlich ab. Ich stoppe die ganze Übung: Sie dauert bei mir 14 Minuten, davon etwa 6 für das Herunterladen des Archivs aus dem Bucket.

## Was die Übung gefunden hat

Im Lauf eines Jahres hat sie drei Dinge zutage gefördert, mehr als ich erwartet hatte. Die Wiederherstellung enthielt die Schriftdateien nicht, weil ich sie außerhalb des Website-Ordners abgelegt hatte. Außerdem war die Kopie im Bucket wegen eines abgelaufenen Schlüssels zwei Tage im Rückstand. Der letzte Fund war klein: Die Checkliste ging davon aus, dass auf dem anderen Laptop das Build-Werkzeug installiert ist, und das war es nicht.

Keines dieser Probleme wäre in einer Nachricht aufgetaucht, die meldet, alles sei in Ordnung. Sie tauchten auf, weil jemand das Archiv entpackt und versucht hat, eine Seite daraus zu lesen, auf einer Maschine, der niemand gesagt hatte, was sie erwartet.

Einen Ausdruck der Checkliste habe ich in der Werkstatt, an das Regal über dem Leim geklemmt. Ines behauptet, es sei das einzige meiner Dokumente, das sie je bis zum Ende gelesen habe. Sie sagt, das liege daran, dass es kurz ist und Kästchen zum Abhaken hat.
