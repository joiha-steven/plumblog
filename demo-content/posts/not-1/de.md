---
slug: warum-der-zeilenabstand-1-5-luegt
title: Warum der Zeilenabstand 1,5 lügt
excerpt: In jedem geerbten Stylesheet steht line-height 1.5. Als Voreinstellung geht das in Ordnung, als Antwort taugt es wenig, denn der richtige Wert wandert mit der Breite der Spalte.
tags: [typography, math]
series: notes-on-type
series_position: 1
status: published
published_at: 2025-07-24T10:00:00Z
pinned: false
kind: post
cover: line-height-chart
comments: true
---
## Die Zahl, die alle abschreiben

Wer zehn Stylesheets aufmacht, findet in neun davon `line-height: 1.5`. Tomasz hat das in der ersten Version unserer Seite genauso gemacht, und es blieb ein Jahr lang stehen, weil nichts kaputt aussah. Dann druckte Ines eine Seite des Journals auf dem Werkstattdrucker aus, hielt sie eine Armlänge weit weg und sagte, die Absätze sähen aus wie Gartenzäune.

Die Zahl ist nicht falsch. Sie ist nur keine Antwort. Sie überlebt, weil niemand nachgemessen hat, und sie überlebt, weil man sie schwer hassen kann. Die Web Content Accessibility Guidelines nennen 1,5 als Zeilenabstand, den Lesende per eigener Einstellung erreichen können sollen, und viele lesen das als Zielwert.[^1] Es ist eine Untergrenze für Menschen, die Hilfe brauchen, und kein Rezept für den Fließtext.

![Drei Textblöcke mit Zeilenabstand 1,2, 1,5 und 1,8 nebeneinander](media:line-height-chart "Derselbe Absatz bei 1,2, 1,5 und 1,8. Der mittlere ist nicht automatisch der beste.")

## Was der Zeilenabstand tatsächlich tut

Der Zeilenabstand ist die Strecke von einer Grundlinie zur nächsten. Ohne Einheit angegeben, ist er ein Vielfaches der Schriftgröße, bei 16px Text und 1,5 also ein Schritt von 24px. Das Auge beendet eine Zeile, springt zurück an den linken Rand und muss auf der nächsten Zeile landen und nicht auf der darunter. Enger Abstand macht diese Landung schwerer. Weiter Abstand lässt die Zeilen auseinanderdriften, bis der Absatz keine zusammenhängende Form mehr ergibt.

Zwei Dinge verschieben die Antwort. Das erste ist die Schrift. Eine Schrift mit großer x-Höhe hat bei gleichem Wert weniger Weißraum zwischen den Zeilen, also will sie mehr. Eine Schrift mit kleiner x-Höhe und langen Oberlängen kommt mit 1,3 aus und wirkt ruhig. Das zweite ist die Länge der Zeile, und die vergessen die meisten.

## Auf die Spaltenbreite kommt es an

Eine lange Zeile schickt das Auge auf einen weiten Rückweg zum Rand. Je weiter der Weg, desto mehr Hilfe braucht es, um die richtige Zeile zu finden, und diese Hilfe ist vertikaler Raum. Eine kurze Zeile mit 35 Zeichen in einer schmalen Spalte braucht kaum etwas. Mit 1,25 verirrt sich niemand.

Wir haben das auf unseren eigenen Seiten gemessen. Das ist eine schwache Stichprobe, nämlich genau eine Website, also nehmt es als Faustregel und nicht als Forschung. Eine Spalte mit 45 Zeichen las sich bei 1,3 angenehm. Eine Spalte mit 75 Zeichen in derselben Schrift brauchte etwa 1,55, bevor Ines aufhörte, die Zeile zu verlieren. Bei 100 Zeichen fühlte sich nichts mehr gut an, und die Lösung war, die Spalte schmaler zu machen.

Die Zeilenlänge, also die Zahl der Zeichen pro Zeile, ist ungefähr die Spaltenbreite geteilt durch die mittlere Zeichenbreite. Bei vielen Textschriften liegt diese bei rund einem halben Geviert, daher:

$$n \approx \frac{w}{0{,}5\,s}$$

Dabei ist $w$ die Spaltenbreite und $s$ die Schriftgröße. Bei 16px ergibt eine Spalte von 600px dann $n \approx 600 / 8 = 75$. Eine Spalte von 360px ergibt bei gleicher Größe 45.

## Eine Faustregel für den Kopf

Auf diese Rechnung haben wir uns geeinigt. Man startet bei 1,25 und addiert für jedes Zeichen über 45 ein Hundertstel, dann begrenzt man das Ergebnis nach oben, damit es nie aus dem vernünftigen Bereich fällt:

$$h = \min\!\left(1{,}7,\; 1{,}25 + \frac{n - 45}{100}\right)$$

Für $n = 45$ kommt 1,25 heraus. Für $n = 75$ kommt 1,55 heraus. Für $n = 100$ kommen 1,7 heraus, und dort hört es auf, weil ab diesem Punkt die Spalte das Problem ist. Das ist kein Gesetz. Es ist eine erste Schätzung, die um wenige Hundertstel neben dem liegt, was unsere Augen gewählt haben, und sie gibt uns einen Ausgangspunkt statt einer abgeschriebenen Konstante.

Auch die Seitenhöhe spielt eine Rolle, wenn man auf den vertikalen Rhythmus achtet. Die Zahl der Zeilen in einem Textbereich der Höhe $H$ ist:

$$\text{Zeilen} = \left\lfloor \frac{H}{s \cdot h} \right\rfloor$$

Wenn die Zeilen zweier Spalten auf gemeinsamen Grundlinien sitzen sollen, muss $s \cdot h$ in beiden dieselbe Zahl sein. Das gelingt leichter, wenn man den Schritt zuerst in Pixeln festlegt und den einheitenlosen Wert daraus ableitet. Ein Schritt von 24px bei 16px Text ist 1,5, bei 17px Text sind es etwa 1,41, und das ist völlig in Ordnung.

## Was wir auf unserer Seite gemacht haben

Wir haben aufgehört, einen einzigen Wert zu benutzen. Die Artikelspalte ist etwa 34rem breit, das ergibt bei unserer Schriftgröße knapp 68 Zeichen, und der Zeilenabstand folgt der Formel von oben, für diese Breite auf 1,5 gerundet. Ja, es ist wieder 1,5. Der Unterschied ist, dass wir wissen, warum, und als wir die Randnotizen schmaler machten, rutschten sie auf 1,35, ohne dass jemand diskutierte.

```css
.prose {
  max-width: 34rem;
  line-height: 1.5;
}

.prose .sidenote {
  max-width: 14rem;
  line-height: 1.35;
}
```

Zwei kleine Gewohnheiten helfen mehr als jede Formel. Eine Seite ausdrucken und fern vom Bildschirm lesen, denn Papier auf Armlänge zeigt Rhythmusfehler, die ein Monitor versteckt. Und den Zeilenabstand nie in einer festen Einheit an ein Elternelement schreiben, weil ein Kind mit größerer Schrift den berechneten Wert erbt und die Zeilen ineinanderlaufen.

Letzte Woche klebte Ines drei Ausdrucke mit 1,3, 1,5 und 1,7 an die Wand und beschriftete jeden mit der Zahl der Zeichen pro Zeile. Auf dem mit 1,3 stand eine 44, und der war ihr Favorit.

[^1]: Das betreffende Erfolgskriterium verlangt, dass nichts kaputtgeht, wenn Nutzende den Zeilenabstand auf mindestens das 1,5-Fache der Schriftgröße setzen. Es beschreibt, was einen Eingriff überstehen muss, und nicht, was Gestaltende wählen sollen.
