@@ 1 0
# 1. Dein erstes Programm

Dieser Kurs beginnt bei null und endet bei Threads, einer Datenbank, einem Webserver und direkten Windows-Aufrufen.
Die Testsuite führt jedes vollständige Programm aus, und darunter steht, was es ausgegeben hat.

Du brauchst Windows 10 oder neuer, 64 Bit, und einen Texteditor. Keine weiteren Werkzeuge.

## Was ein Programm ist

Ein Programm ist eine Textdatei mit Anweisungen. Der **Compiler** `mink` liest die Datei und macht daraus eine
`.exe`, die Windows allein ausführen kann.

## Installieren

Lade das Installationsprogramm von der Download-Seite und starte es, oder, wenn du Node.js hast:
@@ 1 1
Öffne ein neues Terminal und prüfe:
@@ 1 2
## Hallo

Speichere dies als `hello.mink`:
@@ 1 4
Führe es aus:
@@ 1 5
Oder baue ein Programm, das du weitergeben kannst:
@@ 1 6
Was die Teile bedeuten:

- `fn main()` ist eine **Funktion** namens `main`. Dort beginnt jedes Programm.
- `{ }` enthält die Anweisungen der Funktion.
- `rt_print_str("...")` gibt einen Text in einer eigenen Zeile aus. Die `rt_`-Namen sind in die Sprache eingebaut.
- Jede Anweisung endet mit `;`.
- `//` beginnt einen Kommentar, eine Notiz für Menschen, die der Compiler überspringt.

## Wenn etwas falsch ist

Der Compiler erklärt Fehler mit einem Code. Dieses Programm benutzt einen Namen, den es nicht gibt:
@@ 1 8
Die Bedeutung eines Codes liest du mit:
@@ 1 9
Weiter: [Werte, Entscheidungen und Schleifen](02-basics.md).
@@ 2 0
# 2. Werte, Entscheidungen, Schleifen und Funktionen

## Werte und Namen

`let` gibt einem Wert einen Namen. Ein Name kann sich nur ändern, wenn du `mut` (veränderlich) schreibst.
@@ 2 2
Die Grundtypen:

| Typ | Enthält | Beispiel | Ausgabe mit |
| --- | --- | --- | --- |
| `Int` | ganze Zahlen, 64 Bit | `42` | `rt_print_int` |
| `Bool` | ja oder nein | `true` | `rt_str_from_bool`, dann `rt_print_str` |
| `Float` | Kommazahlen | `2.5` | `rt_print_float` |
| `Str` | Text | `"mink"` | `rt_print_str` |

Der Compiler ermittelt den Typ. Du kannst ihn auch hinschreiben: `let n: Int = 3;`.

## Rechnen und Vergleichen
@@ 2 4
`/` zwischen ganzen Zahlen verwirft den Rest, `%` liefert den Rest.

## Entscheidungen
@@ 2 6
`if` kann auch einen Wert liefern: `let sign = if n < 0 { -1 } else { 1 };`

## Schleifen

`for` durchläuft einen Bereich. `0..3` endet vor 3; `0..=3` schließt 3 ein. `while` wiederholt, solange etwas wahr ist.
`loop` wiederholt bis `break`. `continue` springt zum nächsten Durchlauf.
@@ 2 8
## Funktionen

Eine Funktion nimmt Werte entgegen und kann einen zurückgeben. Die Typen der Parameter und des Ergebnisses
schreibst du mit `->`.
@@ 2 10
Funktionen können sich selbst aufrufen (Rekursion):
@@ 2 12
## Der Exitcode

`main` darf eine Zahl zurückgeben. `0` heißt Erfolg; andere Programme und Skripte können sie lesen.
@@ 2 14
Probier es: Gib die Zahlen von 1 bis 30 aus, aber `-1` statt der Vielfachen von 3.

Weiter: [Text und Speicher](03-memory.md).
@@ 3 0
# 3. Text und Speicher

Dieses Kapitel behandelt die eine Regel, die überrascht: **Du gibst frei, was du belegst**. MINK hat keine
Speicherbereinigung. Dafür bleiben Programme klein und vorhersehbar, und Compiler und Laufzeit sagen dir, wenn du
etwas falsch machst.

## Zwei Arten von Text

Ein Literal wie `"hello"` gehört zum Programm. Text, der *zur Laufzeit entsteht* (zusammengefügt, umgewandelt, aus
einer Datei gelesen), belegt Speicher und gehört dem, der ihn hält.
@@ 3 2
Zahlen werden mit `rt_str_from_int`, `rt_str_from_float` und `rt_str_from_bool` zu Text:
@@ 3 4
Beachte die Reihenfolge: `n` wird benutzt und dann freigegeben. Reiche nie eine frisch erzeugte Zeichenkette direkt in
einen anderen Aufruf, denn dann hat nichts einen Namen, um sie freizugeben.

## Freigeben vergessen

Dieses Programm hat ein Leck. Es läuft und stoppt dann mit Fehler E-R06 und Exitcode 106:
@@ 3 6
## Besitz: immer nur ein Besitzer

Wird Text an deine eigene Funktion übergeben, **wandert** er dorthin. Ihn danach zu benutzen ist ein Compilerfehler:
@@ 3 8
Soll eine Funktion nur schauen, ohne zu übernehmen, verleihe mit `&` und lies mit `*`:
@@ 3 10
Eingebaute Funktionen, die nur lesen (`rt_print_str`, `rt_str_len`, `rt_str_byte`, `rt_str_eq`), leihen nur, du kannst
den Text also weiter benutzen. Eine Funktion, die Text zurückgibt, überträgt den Besitz an den Aufrufer.

## Aufräumen, das man nicht vergisst: defer

`defer { ... }` läuft, wenn der Block verlassen wird, egal auf welchem Weg:
@@ 3 12
Soll `defer` etwas freigeben, das dir gehört, übergib es mit `defer move`:
@@ 3 14
## In Text hineinschauen
@@ 3 16
Weiter: [eigene Typen](04-data.md).
@@ 4 0
# 4. Eigene Typen

## Arrays

Eine feste Anzahl Werte eines Typs. Wer außerhalb eines Arrays liest, stoppt das Programm, statt Unsinn zu lesen.
@@ 4 2
## Structs: Werte, die zusammengehören
@@ 4 4
## Tupel

Ein paar Werte, ohne einen Typ zu benennen:
@@ 4 6
## Enums: eine von mehreren Formen

Eine Variante kann Daten tragen. `match` wählt den Fall, und der Compiler prüft, dass du alle abgedeckt hast.
@@ 4 8
## match mit Zahlen

Muster können Listen oder Bereiche sein und eine Bedingung haben. `_` steht für alles andere.
@@ 4 10
## Generics: eine Funktion, viele Typen
@@ 4 12
## Closures: kleine Funktionen an Ort und Stelle
@@ 4 14
Weiter: [Sammlungen und Module](05-collections-modules.md).
@@ 5 0
# 5. Sammlungen und Module

## Vec: eine Liste, die wächst

Eine Sammlung ist ein Handle, das du freigeben musst. Operationen, die sie verschieben können, geben dir das Handle
zurück, weise das Ergebnis also immer zu.
@@ 5 2
## Map: nach Schlüsseln nachschlagen
@@ 5 4
## Set: jeder Wert nur einmal
@@ 5 6
## Ein Programm auf Dateien verteilen

`mod name;` lädt `name.mink` aus demselben Ordner. `pub` markiert, was ein Modul anderen zeigt.

`shapes.mink`:
@@ 5 7
`main.mink`, daneben:
@@ 5 9
Alle Module teilen sich einen Namensraum, zwei Module können also keine Funktion mit demselben Namen definieren. Ab der
Version nach 1.0.5 kann ein nicht mit `pub` markiertes Element eines solchen Moduls nicht als `shapes::item` benannt
werden.

## Die Standardbibliothek

Dasselbe `mod` lädt die Module, die mit MINK kommen:

| Modul | Wofür |
| --- | --- |
| `strings` | suchen, schneiden, trimmen, ersetzen |
| `math` | Potenzen, Wurzeln, Grenzen, größter gemeinsamer Teiler |
| `collections` | weitere Helfer für Listen, Maps und Sets |
| `filesystem` | Dateien, Ordner, Pfade |
| `json`, `csv`, `encoding` | gängige Formate |
| `time`, `random` | Uhren und Zufallszahlen |
| `process`, `environment` | andere Programme und Einstellungen |
| `threads`, `tasks` | mehreres gleichzeitig tun |
| `network`, `http`, `httpserver`, `tls` | das Netzwerk |
| `sqlite` | eine kleine Datenbank |
| `hashing`, `crypto`, `zlib`, `zip` | Hashes und Kompression |

Jede Funktion steht in der Referenz der Standardbibliothek.

Weiter: [mit der Standardbibliothek arbeiten](06-standard-library.md).
@@ 6 0
# 6. Alltägliche Arbeit

Viele Bibliotheksfunktionen **übernehmen** den Text, den du übergibst. Brauchst du ihn noch, gib ihnen eine Kopie mit
`rt_str_concat(text, "")`.

## Text
@@ 6 2
## Mathematik
@@ 6 4
## Dateien

Schreiben, lesen, dann löschen. Den gelesenen Text musst du freigeben.
@@ 6 6
## JSON

Das eingelesene Dokument liegt in einem Speicherblock, den du bereitstellst, der Arena.
@@ 6 8
## Argumente der Kommandozeile
@@ 6 10
Probiere `mink build` und dann `.\main.exe --verbose --out data.txt`. `mod cli` kommt mit der Version nach 1.0.5.

## Zufallszahlen und Prüfungen

Ein Startwert macht Zufallszahlen wiederholbar. `assert` stoppt das Programm, wenn etwas nicht wahr ist.
@@ 6 12
## Ein anderes Programm starten
@@ 6 14
Weiter: [MINK für Fortgeschrittene](07-advanced.md).
@@ 7 0
# 7. MINK für Fortgeschrittene

## Threads

Ein Thread führt eine Funktion neben dem restlichen Programm aus. Er bekommt die Adresse eines Speicherblocks.
Eine Sperre verhindert, dass zwei Threads gleichzeitig dieselbe Zahl ändern.
@@ 7 2
`rt_alloc`, `rt_mem_load`, `rt_mem_store` und `rt_free` arbeiten mit rohem Speicher. Jedes Wort hat 8 Byte.

## Tasks: async und await
@@ 7 4
## Webserver und Client in einem Programm
@@ 7 6
## Eine Datenbank

`mod sqlite` ist eine kleine, in MINK geschriebene SQL-Engine. Jeder Aufruf nimmt die Datenbank und gibt sie zurück.
@@ 7 8
## Windows direkt aufrufen

Jede Funktion einer Windows-Bibliothek lässt sich aufrufen. Du lädst die Bibliothek, suchst die Funktion, legst die
Argumente in einen Block von mindestens vier Wörtern und sagst, wie viele es sind. Hier wird die Bildschirmbreite
erfragt.
@@ 7 10
## Wie schnell ist es?

Der Compiler schreibt direkt Maschinencode. Array- und Rechencode ist vielfach schneller als Python und noch langsamer
als Go und Rust; die Zahlen stehen auf der Seite mit den Messungen.

Weiter: [wie ein Profi arbeiten](08-professional.md).
@@ 8 0
# 8. Wie ein Profi arbeiten

## Die Werkzeuge

| Befehl | Wirkung |
| --- | --- |
| `mink run main.mink` | kompilieren und ausführen |
| `mink build main.mink` | `main.exe` schreiben |
| `mink check main.mink` | Fehler finden, ohne zu bauen |
| `mink test main.mink` | alle Funktionen namens `test_*` ausführen |
| `mink fmt .` | alle Dateien des Ordners ins eine MINK-Format bringen |
| `mink explain E-S10` | Bedeutung eines Fehlercodes |
| `mink repl` | Zeile für Zeile ausprobieren |
| `mink lsp` | der Sprachserver für Editoren |

## Tests
@@ 8 2
Mit `mink test main.mink` läuft `test_double`.

## Ein größeres Projekt

Halte `main.mink` kurz und gib jedem Thema mit `mod` eine eigene Datei. `mink init` schreibt eine `mink.toml` mit
Projektname und Abhängigkeiten; `mink add`, `mink install` und `mink update` verwalten sie, und `mink env` hält
getrennte Paketsätze.

## Gewohnheiten, die sich lohnen

- Gib Text dort frei, wo du ihn erzeugt hast, oder übergib ihn an genau einen Besitzer, der es tut.
- Nimm `&Str`-Parameter für Funktionen, die nur lesen.
- Gib jeder gewählten Zahl mit `const` einen Namen.
- Führe `mink fmt` und `mink test` aus, bevor du Code teilst.
- Stoppt ein Programm mit einem Laufzeitcode, nutze `mink explain`: Die Meldung nennt die Zeile.

## In der nächsten Version

Dies liegt im Repository, aber nicht in 1.0.5:

- **Fenster mit Knöpfen** (`mod ui`), ein Infobereich-Symbol und Kontextmenüs, von MINK selbst gezeichnet.
- **`mink build --debug`**, damit Visual Studio oder VS Code durch deinen Quelltext steppen können.
- **`mink doc`**, Dokumentation aus deinen Kommentaren.
- **Paketdateien** (`mink pack`, `mink search`) und `mod cli`, `mod ini`, `mod winreg`, `mod clip`, `mod html`.

## Spickzettel

| Schreibweise | Bedeutung |
| --- | --- |
| `let x = 1;` | ein Wert, der sich nicht ändert |
| `let mut y = 1;` | ein Wert, der es darf |
| `fn f(a: Int) -> Int {}` | eine Funktion |
| `if c {} else {}` | eine Entscheidung |
| `for i in 0..n {}` | eine Zählschleife |
| `while c {}` | eine Schleife mit Bedingung |
| `match v { p => e, }` | einen Fall wählen |
| `struct S { a: Int }` | dein eigener Verbund |
| `enum E { A, B(Int) }` | eine von mehreren Formen |
| `mod name;` | eine Datei oder ein Modul laden |
| `defer { }` | beim Verlassen des Blocks ausführen |
| `&x  *r` | verleihen und über die Leihe lesen |

Wie weiter: die Beispielgalerie, der Sprachleitfaden und die Referenz der Standardbibliothek. Ist etwas kaputt oder
unklar, eröffne über die Meldeseite ein Issue.
