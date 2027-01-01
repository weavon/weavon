# Office font metrics

Word breaks a line where the advance widths of the characters fill the line. An advance width is the distance that the pen moves after a character. When an open font has the same advance widths as the Office font of a document, Weavon can use the open font and get the line breaks of Word. `metric_widths.py` measures which open fonts have the same advance widths, and `font_census.py` counts which fonts a set of DOCX files use.

## Run the measurement

Run the tool on a machine that has the Office fonts. The tools need Python 3.11 or later and no other package.

```sh
python3 tools/fonts/metric_widths.py --all --json result.json
python3 tools/fonts/metric_widths.py --candidates --json candidates.json
python3 tools/fonts/metric_widths.py --pair Arial/Arimo
python3 tools/fonts/metric_widths.py --pair NAME --ref office.ttf --open open.ttf
python3 tools/fonts/metric_widths.py --all --ref-dir "/Applications/Microsoft Word.app/Contents/Resources/DFonts"
python3 tools/fonts/font_census.py DOCX... --results result.json --tsv census.tsv
python3 -m unittest discover tools/fonts/tests
```

- `--all` measures each pair in `pairs` of `open_fonts.json`. `--candidates` measures each pair in `candidates`. `--pair` measures one pair of either list.
- The tool searches the system font folders for the Office fonts. `--ref-dir DIR` replaces these folders. Give `--ref-dir` more than one time to search more folders. When two folders have the same face, the tool uses the face of the first folder.
- The tool downloads each open font into `--cache DIR` and stops when the SHA-256 is not the pinned value. An entry with `dir` uses the fonts of a local folder. The candidates use `dir` to compare the macOS version of an Office font with the Word version.
- The exit code is 0 when each selected pair and style is equal on all 1,000 strings. The exit code is 1 when a pair differs or when a font is missing, and 2 for a tool error.

`pairs` holds each open font whose project states the widths of Calibri, Cambria, Arial, Times New Roman, Courier New, Georgia, Segoe UI, or Aptos. `candidates` holds older releases, lookalike fonts, open fonts for other Office fonts, and the version comparisons.

## What the tool compares

The tool compares one face of the Office font with the same face of the open font. The faces are Regular, Bold, Italic, and Bold Italic. The tool finds a font by its family name (name ID 1). It reads the face from the bold and italic bits of `head.macStyle` when the subfamily name (name ID 2) is Regular, Bold, Italic, Bold Italic, Oblique, or Bold Oblique. So an Oblique face counts as the Italic face. For each pair of faces the tool reports these numbers.

- **Characters.** Each code point that both `cmap` tables map. `sfnt.py` reads the advance width from `hmtx`, and the tool scales it to 1,000 units per em. On the 803 faces of this Mac that `sfnt.py` can read, it gives the same widths as fontTools 4.60.1. A width is equal when the difference is less than 0.5 units. `exact` counts the widths with no difference.
- **Strings.** 1,000 strings: the 50 words in `WORDS` that both fonts map, and random strings with the fixed seed 20261209. The characters of the random strings come from a set of 361 code points: ASCII, Latin-1, Latin Extended-A, and the WGL4 Latin and punctuation characters in `WGL4_LATIN_AND_PUNCTUATION`. A string is equal when the sums of the widths differ by less than 0.5 units. The string check finds small differences that add up along a line. When the two fonts share no character of the set, for example two symbol fonts that map U+F020 to U+F0FF, the random strings use the shared characters.
- **Line error.** `PROSE` is an English text of 1,899 characters. The tool cuts it into 23 lines of 80 characters. For each line that both fonts can show, the line error is the difference of the summed widths, in thousandths of an em. The row gives the mean and the maximum.
- **Missing.** The characters of the set of 361 that the Office font maps and the open font does not map.
- **Differing characters.** Each character whose widths differ, with both widths. The tool lists them only when at most one in five shared characters differs. For a font with other widths, the row gives the counts only, so that a result file holds no full width table of an Office font.

The numbers do not cover:

- kerning (`kern`, `GPOS`), ligatures, and other OpenType features,
- hinting, which can round widths to whole pixels on screen,
- Unicode ranges outside the 361 characters of the strings, other than in the character count,
- faces other than the four faces above, for example Selawik Semibold,
- versions of the Office fonts other than the measured versions. The result files give the version and the SHA-256 of each file.

## Results

Each result file comes from one run on macOS 27 with Microsoft Word 16.115.3.

| File | Office fonts | Command |
| --- | --- | --- |
| `metric_widths.macos.json` | The files in `/System/Library/Fonts/Supplemental/` | `--all` |
| `metric_widths.word.json` | The files in `/Applications/Microsoft Word.app/Contents/Resources/DFonts/` | `--all --ref-dir DFONTS` |
| `metric_widths.candidates.json` | The Word files first, then the macOS files | `--candidates --ref-dir DFONTS --ref-dir /System/Library/Fonts/Supplemental --ref-dir /System/Library/Fonts` |

The table gives the strings that are equal in Regular, Bold, Italic, and Bold Italic. A dash is a face that the Office font does not have.

| Office font | Version | Open font | Strings equal | Line error |
| --- | --- | --- | --- | --- |
| Calibri | 6.20 (Word) | Celeborn CF 6.27.1 | 1000, 1000, 1000, 1000 | 0 |
| Calibri | 6.20 (Word) | Carlito 1.104 | 961, 961, 961, 961 | 0 |
| Calibri Light | 6.20 (Word) | Vernier Light 1.200 | 1000, -, 1000, - | 0 |
| Cambria | 6.90i (Word) | Caladea CF 6.99.1 | 1000, 1000, 1000, 1000 | 0 |
| Cambria | 6.90i (Word) | Caladea 1.002 | 411, 333, 305, 230 | 1.7 to 7.5 |
| Cambria | 6.90i (Word) | Caladea 1.001 | 12, 14, 13, 18 | 443 to 1,592 |
| Arial | 6.80i (Word), 5.01 (macOS) | Liberation Sans 2.1.5 | 1000, 1000, 1000, 1000 | 0 |
| Arial | 6.80i (Word), 5.01 (macOS) | Arimo 1.33 | 972, 942, 972, 972 | 0 |
| Times New Roman | 7.00 (Word), 5.01 (macOS) | Liberation Serif 2.1.5 | 1000, 1000, 1000, 1000 | 0 |
| Times New Roman | 7.00 (Word), 5.01 (macOS) | Tinos 1.340 | 1000, 1000, 1000, 1000 | 0 |
| Courier New | 5.00 (macOS) | Liberation Mono 2.1.5, Cousine 1.241 | 1000, 1000, 1000, 1000 | 0 |
| Georgia | 5.00 (macOS) | Gelasio CF 5.59.1 | 937, 1000, 929, 971 | 0 |
| Georgia | 5.00 (macOS) | Gelasio 1.006 | 813, 795, 721, 678 | 0 |
| Georgia | 5.00 (macOS) | Gelasio 1.008 | 783, 777, 701, 681 | 0 |
| Aptos | 2.01 (Word) | Intos 1.000, Intos CF 2.01.1, Morrow Sans 1.200 | 1000, 1000, 1000, 1000 | 0 |
| Aptos | 2.01 (Word) | Inter 4.001, Open Sans 3.003 | 0 to 4 | 1,231 to 4,180 |
| Tahoma | 6.98 (Word) | Tamarack 1.200, Tulkas CF 7.05.1 | 1000, 1000, -, - | 0 |
| Verdana | 5.02 (Word) | Glade 1.200, Varda CF 5.33.1 | 977, 1000, 977, 1000 | 0 |
| Century Gothic | 2.35 (Word) | Compass 1.200 | 1000, 1000, 1000, 1000 | 0 |
| Consolas | 5.32i (Word) | Balm Mono 1.200 | 1000, 1000, 1000, 1000 | 0 |
| Book Antiqua | 2.35 (Word) | Vellum 1.200 | 1000, 1000, 1000, 1000 | 0 |
| Arial Narrow | 2.38 (macOS), 2.35 (Word) | Arimo Narrow CF 2.40.1 | 1000, 1000, 1000, 1000 | 0 |
| Symbol | 5.00i (Word) | Countersign 1.200 | 1000, -, -, - | none |
| Wingdings, Wingdings 2 | 5.03 (Word) | Shearwater 1.200, Shearwater 2 1.200 | 1000, -, -, - | none |
| Courier | macOS 27 | Liberation Mono 2.1.5, Cousine 1.241 | 884, 884, 884, 884 | 0 |
| Times | macOS 27 | Liberation Serif 2.1.5, Tinos 1.340 | 674, 687, 578, 585 | 0 |
| Helvetica | macOS 27 | Liberation Sans 2.1.5 | 523, 513, 510, 513 | 0 |

The line error is the mean in thousandths of an em on a line of 80 characters, as a range over the faces. A line error of 0 means that the English text gives equal widths, and that the differences are in other characters.

- **Calibri and Carlito.** Carlito differs in two characters: U+0192 `ƒ` (305 units in Calibri 6.20, 498 in Carlito) and U+026A `ɪ`.
- **Cambria and Caladea.** Caladea 1.002 (2013) has the widths of Cambria rounded to whole units of a 1,000-unit em. `C`, `Ç`, and `&` differ by 0.5 units, so a string with one of them counts as not equal. U+0192 `ƒ`, the primes, the fractions, the arrows, and some math signs differ by more. Caladea 1.001 (2020, OFL) has other widths, for example `e` with 441 units against 488 in Cambria.
- **Georgia.** Gelasio differs from Georgia 5.00 in 52 to 69 characters, none of them a printable ASCII character, for example U+00AF `¯` (500 against 643 units) and U+00B8 `¸`. Gelasio CF follows Georgia 5.59 of Windows. Against Georgia 5.00 it differs in 4 to 6 characters, for example U+00B5 `µ` and U+00AF `¯`. No measured open font is equal to Georgia 5.00 in each face.
- **Verdana.** Glade and Varda CF differ from Verdana 5.02 in U+016D `ŭ`, U+0441 `с` (Italic), and two Armenian letters.
- **Symbol fonts.** Countersign and Shearwater map U+F020 to U+F0FF only. The Word Symbol font also maps ASCII, and a program must move a Symbol run to U+F020 to U+F0FF to use Countersign.

Word and macOS have different versions of Arial and Times New Roman. The two versions have equal widths in ASCII, Latin-1, and Latin Extended-A, and differ in these characters:

| Font | Characters with other widths |
| --- | --- |
| Arial 6.80i (Word) and 5.01 (macOS) | U+026A, U+0478, U+0479, U+0600, U+0602, U+0603. In Bold also U+03AD, U+0401, U+0403, U+0407, U+0457. In Italic U+0463, U+04B5, U+04F7 instead of the Arabic signs |
| Times New Roman 7.00 (Word) and 5.01 (macOS) | U+0478, U+0479, U+0600, U+0602, U+0603. In Italic and Bold Italic U+0463 and U+FB48 instead of the Arabic signs, and in Italic also U+04B5 |

This Mac has no Segoe UI and no Aptos Display, so the pairs for these fonts are not measured here.

## The office font pack

`weavon setup --fonts office` installs one open font for each of seven Office fonts. `crates/weavon-data/data/office_fonts.tsv` pins the URL and the SHA-256 of each file. The strings equal are for Regular, Bold, Italic, and Bold Italic, measured on the installed files against the Word files, and against the macOS files for Courier New and Georgia.

| Office font | Open font | Licence | Strings equal |
| --- | --- | --- | --- |
| Calibri | Carlito 1.104 | OFL-1.1 | 961, 961, 961, 961 |
| Cambria | Caladea 1.002 | Apache-2.0 | 411, 333, 305, 230 |
| Arial | Liberation Sans 2.1.5 | OFL-1.1 | 1000, 1000, 1000, 1000 |
| Times New Roman | Liberation Serif 2.1.5 | OFL-1.1 | 1000, 1000, 1000, 1000 |
| Courier New | Liberation Mono 2.1.5 | OFL-1.1 | 1000, 1000, 1000, 1000 |
| Georgia | Gelasio 1.008 | OFL-1.1 | 783, 777, 701, 681 |
| Segoe UI | Selawik 1.01 (Regular and Bold) | OFL-1.1 | not measured |

In a Word to PDF conversion, each paragraph takes the font that the file names when it is installed, and then the open font. Aptos has no open font in the pack. Without Aptos, its text gets the core font of the PDF engine at the size that gives the width of Aptos, and `W_FONT_SUBSTITUTED` names Aptos.

## The workflow on Windows

The workflow `.github/workflows/font-metrics.yml` runs on a pull request that changes `tools/fonts/` or the workflow file, and on a manual start. It runs `scripts/gate.py --profile font-metrics` on `windows-latest`, which is Windows Server 2025. The image software list of `actions/runner-images` does not list fonts, so only a run of the workflow shows which Office fonts the image has. The workflow uploads the result as the artifact `font-metrics`. The profile passes when the tests pass and at least one pair is measured. On a machine with no Segoe UI, the Segoe UI rows are `no reference font` and the profile still passes.

## Licences of the open fonts

Each open font is licensed under the SIL Open Font License 1.1 (OFL-1.1), except Caladea 1.002, which is licensed under the Apache License 2.0. The OFL permits bundling with a program under a different licence and embedding in documents. The OFL is not copyleft for a linked program. A modified font must not use a Reserved Font Name, for example "Liberation". `open_fonts.json` gives the version, the home page, and the pinned files with SHA-256 for each font. Arimo, Tinos, and Cousine were Apache-2.0 in earlier versions. The pinned versions state OFL-1.1 in `OFL.txt` and in name ID 13.

The projects of the fonts made in 2026 take the widths from the Microsoft fonts. compatifont (Celeborn CF, Caladea CF, Gelasio CF, Intos CF, Sindar CF, and the other CF fonts) builds each font from the Microsoft font files and copies each layout value, the `kern` pairs too. The README of Celeborn CF marks the font as a draft. Intos copies the kerning of Aptos. open-metric-fonts (Morrow Sans, Casement, and the other fonts of `candidates`) states that it contains no Microsoft font file and no glyph outline.

Weavon measures the fonts of compatifont, Intos, and open-metric-fonts only, and does not ship or download them, because two of these projects state that they copy layout values from the Microsoft font files. So `open_fonts.json` sets `usable` to false for each of these fonts and gives the reason in `not_usable`.
