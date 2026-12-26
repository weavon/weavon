# Licences of the Pandoc data files

This document examines the data files that <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> uses for its output.
For each file or group it gives the licence, whether Weavon can include it,
the necessary attribution, and the size. For each file that Weavon cannot
include, it gives the gap and what Weavon ships in its place.

Weavon uses the licence `MIT OR Apache-2.0`.

This is an engineering analysis, not legal advice. The section "Decisions for
the maintainers" records what Weavon ships today and which decision record
approved it.

## Summary

1. Pandoc's own licence rule is in `COPYRIGHT`. All material is
   GPL-2.0-or-later "with the exceptions noted below". A file in `data/`
   without an exception in `COPYRIGHT` and without its own licence statement is
   GPL-2.0-or-later. `pandoc.cabal` of <!-- facts:history-start -->Pandoc 3.14<!-- facts:history-end --> also says
   `license: GPL-2.0-or-later`.
2. **Weavon includes the templates.** `COPYRIGHT` says that the files in
   `data/templates` are dual-licensed as GPL-2.0-or-later or BSD-3-Clause.
   Weavon uses the BSD-3-Clause option and keeps the notice. The 62 files in
   `crates/weavon-data/data/templates/` (106 617 bytes) are byte-identical to
   the output of the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> oracle.
3. **Weavon includes the dzslides template** (WTFPL, `COPYRIGHT`) and
   <!-- fact:highlight_kde_defs -->62<!-- /fact --> KDE syntax definitions with a permissive licence, plus the shared
   `alert.xml` helper. These 63 files use MIT, BSD-3-Clause, WTFPL, or the NCSA
   licence of LLVM. For each of these files, Weavon ships the full licence text and the
   copyright notice, because most files have only a licence identifier.
4. **Weavon uses, with attribution, the permissive libraries that hold data.**
   These are the emoji table (`emojis`, BSD-3-Clause, with data from `gemoji`,
   MIT), the highlight styles (`skylighting-core`, BSD-3-Clause), and the HTML
   entity table (`commonmark` 0.3.1 from TagSoup, BSD-3-Clause).
5. **Weavon does not include these Pandoc files.** They are the reference
   documents (`reference.docx`, `reference.odt`, `reference.pptx`), the
   translations, `epub.css`, `creole.lua`, `init.lua`, `abbreviations`,
   `docbook-entities.txt`, the biblatex localization strings, the shell
   completion scripts, and 98 syntax definitions with a copyleft licence
   (LGPL, GPL, FDL). `default.csl` is CC BY-SA 3.0.
6. **Nobody can distribute 34 syntax definitions until a licence grant is
   found.** 33 files have no licence, and `tcl.xml` names "BSD" without a
   variant or a text. This group includes `c.xml`, `javascript.xml`,
   `python.xml`, and `lua.xml`. Weavon highlights these languages with
   original Rust definitions (ADR 25).
7. **To generate a file from the oracle does not change its licence.** The
   output of `pandoc --print-default-data-file reference.docx` contains the
   same GPL material as the source file. Weavon never stores such output in
   the repository.
8. **Weavon closes each copyleft gap with original files** under its own
   licence (ADRs 24, 25, 27, and 33) and records each output difference in
   [`ISSUES.md`](ISSUES.md). A user who needs the exact Pandoc bytes can
   load the Pandoc files at run time with `--data-dir`, `--reference-doc`,
   `--css`, `--csl`, `--abbreviations`, or `--syntax-definition`. Weavon does
   not distribute them.
9. **TeX math has a licence gap that is not in `data/`.** Pandoc converts TeX
   math with `texmath`, which is GPL-2. Weavon has its own converter,
   `weavon-math`, tested against the oracle as a black box.

## Method

The audit ran on 2026-12-14 against the <!-- facts:history-start -->Pandoc 3.14<!-- facts:history-end --> release binary. On
2026-12-25, the checks of the binary ran again against the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->
release binary, and the sizes below come from that run. The SHA-256 of this binary
is the value in `spec/inventory/oracle.json`. Each fact below comes from one
of three sources.

**The <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> binary.** These facts come from the command-line output
of the oracle only.

- `--print-default-data-file templates/NAME` gives the same bytes as each of
  the 62 files in `crates/weavon-data/data/templates/`, and
  `--print-default-data-file dzslides/template.html` gives the same 18 800
  bytes as `crates/weavon-data/data/dzslides/template.html`.
- `--list-output-formats` lists <!-- fact:compat_outputs -->77<!-- /fact --> formats. For 69 of them,
  `--print-default-template=FORMAT` prints a template that is equal to one of
  the 62 files. The other 8 formats (`csljson`, `fb2`, `ipynb`, `json`,
  `native`, `pdf`, `pptx`, and `xml`) have no default template. So
  <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> has no default template that Weavon lacks.
- `--list-highlight-languages` lists <!-- fact:highlight_languages -->195<!-- /fact --> languages. The list is equal to
  `spec/inventory/highlight-languages.json` and to the list that Weavon
  prints. `--list-highlight-styles` lists the 8 styles that
  `crates/weavon-highlight/src/style.rs` defines, in the same order.
- `--print-default-data-file` gives the sizes in the table below for single
  files. The three reference documents hold 16, 6, and 49 archive entries.
  The <!-- fact:translated_tags -->107<!-- /fact --> language tags of `crates/weavon-data/data/terms.tsv` each have a
  `translations/TAG.yaml` file in the oracle.
- `--bash-completion` prints a script of 12 569 bytes.

<!-- facts:history-start -->

**Public release metadata.** These facts come from `COPYRIGHT` and
`pandoc.cabal` at the `3.14` tag of <https://github.com/jgm/pandoc>, read over
HTTPS, and from the Hackage packages of `skylighting-core`.

<!-- facts:history-end -->

- The templates and dzslides paragraphs of `COPYRIGHT` are the text that the
  next section quotes.
- The `data-files` field of `pandoc.cabal` lists the 62 templates, 16
  `docx` files, 6 `odt` files, 49 `pptx` files, the glob
  `data/translations/*.yaml`, and the glob
  `citeproc/biblatex-localization/*.lbx.strings`.
- The library bounds of `pandoc.cabal` are `skylighting-core >= 0.15.0.1 && < 0.16`,
  `texmath >= 0.13.3.5 && < 0.14`, `citeproc >= 0.14.2 && < 0.15`,
  `doclayout >= 0.6 && < 0.7`, `doctemplates >= 0.11.1 && < 0.12`,
  `commonmark >= 0.3.2 && < 0.4`, `emojis >= 0.1.6 && < 0.2`, and
  `typst >= 0.12.1 && < 0.13`.
- The `license=` attribute of each of the 195 XML files has the same value in
  `skylighting-core` 0.15, 0.15.0.1, and 0.15.1.

**The earlier inventory.** The licence inventory of the 195 syntax
definitions and the counts of the biblatex localization files come from the
audit of <!-- facts:history-start -->Pandoc 3.13<!-- facts:history-end -->. That audit read the first lines of each data file.
The biblatex files are not reachable through `--print-default-data-file`,
so nobody counted them again.

The Haskell source files in `src/` and the files in `test/` were not opened
for this audit.

## The licence rule of Pandoc

`COPYRIGHT` has these statements that apply to `data/`.

| Statement | Applies to |
| --- | --- |
| "With the exceptions noted below, this code is released under the GPL, version 2 or later" | Each file without an exception |
| "Pandoc's templates (in `data/templates`) are dual-licensed as either GPL (v2 or higher, same as pandoc) or (at your option) the BSD 3-clause license. Copyright (c) 2014--2024, John MacFarlane" | `data/templates/*` |
| "The dzslides template contains JavaScript and CSS from Paul Rouget's dzslides template ... Released under the Do What the Fuck You Want To Public License." | `data/dzslides/template.html` |
| BSD-3-Clause for the `pandoc-types` modules | Not a data file. Weavon records it in `THIRD_PARTY_NOTICES.md`. |
| MIT licence for Lua (via hslua) | Not a data file. It applies to Lua embedding. |

`COPYRIGHT` gives no exception for the reference documents, the translations,
`epub.css`, the Lua files, `abbreviations`, `docbook-entities.txt`,
`default.csl`, or the biblatex localization strings. `default.csl` has its own
licence statement.

## Each file or group in `data/`

The size is the byte count of the `--print-default-data-file` output. For a
reference document, the size is the size of the archive.

| File or group | Files | Bytes | Licence | Proof | Weavon includes it? | Attribution |
| --- | ---: | ---: | --- | --- | --- | --- |
| `templates/*` (all `default.*`, `styles.html`, `styles.citations.html`, the LaTeX parts, `affiliations.jats`, `article.jats_publishing`, `template.typst`) | 62 | 106 617 | GPL-2.0-or-later or BSD-3-Clause | `COPYRIGHT`, templates paragraph | **Yes**, under BSD-3-Clause | "Copyright (c) 2014--2024, John MacFarlane" and the BSD-3-Clause text, in `THIRD_PARTY_NOTICES.md` and `crates/weavon-data/data/templates/LICENSE`. Do not use the name of the author to promote Weavon. |
| `dzslides/template.html` | 1 | 18 800 | WTFPL (JavaScript and CSS of Paul Rouget) | `COPYRIGHT`, dzslides paragraph | **Yes** | Credit to Paul Rouget in `THIRD_PARTY_NOTICES.md`. The rest of the file is a sample page, recorded as part of the same WTFPL file. |
| `reference.docx` (from `data/docx/*`) | 16 | 10 953 | GPL-2.0-or-later | No exception in `COPYRIGHT` | **No** | Not applicable |
| `reference.odt` (from `data/odt/*`) | 6 | 8 098 | GPL-2.0-or-later | Same | **No** | Not applicable |
| `reference.pptx` (from `data/pptx/*`) | 49 | 35 352 | GPL-2.0-or-later | Same | **No** | Not applicable |
| `translations/*.yaml` | 107 or more | 47 178 for the 107 tags | GPL-2.0-or-later | No exception in `COPYRIGHT` | **No** | Not applicable |
| `epub.css` | 1 | 4 782 | GPL-2.0-or-later | No exception in `COPYRIGHT` | **No** | Not applicable |
| `creole.lua` (sample custom reader) | 1 | 5 395 | GPL-2.0-or-later | No exception in `COPYRIGHT` | **No** | Not applicable |
| `init.lua` (comment lines only) | 1 | 182 | GPL-2.0-or-later | No exception in `COPYRIGHT` | **No**. The file has no code, but the text is still Pandoc text. | Not applicable |
| `abbreviations` (80 English abbreviations) | 1 | 385 | GPL-2.0-or-later | No exception in `COPYRIGHT` | **No** | Not applicable |
| `docbook-entities.txt` (2 237 lines of entity name and code point) | 1 | 28 876 | GPL-2.0-or-later | No exception in `COPYRIGHT` | **No** | Not applicable |
| `default.csl` (Chicago author-date) | 1 | 167 761 | CC BY-SA 3.0 | The `<rights>` element of the file | **No** | Not applicable |
| `citeproc/biblatex-localization/*.lbx.strings` (outside `data/`, listed in `data-files`) | 48 in the earlier inventory | Not measured | GPL-2.0-or-later | No exception in `COPYRIGHT` | **No** | Not applicable |

### Data that is not in `data/`

Byte-identical output also needs data that Pandoc gets from libraries or from
its source code.

| Data | Where Pandoc has it | Licence | Proof | Weavon includes it? | Attribution |
| --- | --- | --- | --- | --- | --- |
| Syntax definitions (KDE XML), <!-- fact:highlight_languages -->195<!-- /fact --> languages in `--list-highlight-languages` | `skylighting-core` 0.15 series, directory `xml/` | Code BSD-3-Clause. Each XML file has its own `license=` attribute. | `skylighting-core/LICENSE`, `skylighting-core.cabal` (`license: BSD3`), the `license=` attribute in each XML file | **Yes for 63 of 195 files.** 98 files are copyleft, and 34 files have no licence grant. | The full licence text and the copyright notices of each file, in `third_party/licences/syntax-definitions.txt` and `crates/weavon-highlight/NOTICE.md` |
| Highlight styles (`pygments`, `tango`, `espresso`, `zenburn`, `kate`, `monochrome`, `breezedark`, `haddock`) | `skylighting-core` | BSD-3-Clause | `skylighting-core/LICENSE` | **Yes** | Copyright John MacFarlane, BSD-3-Clause text |
| Emoji names (`emoji` extension) | `emojis` 0.1 series | BSD-3-Clause. The data comes from `gemoji` (MIT) and Unicode emoji files (Unicode licence). | `emojis/LICENSE`, `github/gemoji/LICENSE` | **Yes** | BSD-3-Clause notice of `emojis`, MIT notice of `gemoji`, Unicode licence notice |
| HTML named entities | `commonmark` 0.3 series and `tagsoup` | BSD-3-Clause | `commonmark/LICENSE` | **Yes**. Weavon uses the table of `commonmark` 0.3.1, which comes from TagSoup. | BSD-3-Clause notice |
| Shell completion scripts (`--bash-completion`, `--completion=SHELL`) | Pandoc source code | GPL-2.0-or-later | `COPYRIGHT` default rule | **No** | Not applicable |
| TeX math to MathML, OMML, and other formats | `texmath` 0.13 series | GPL-2 | `texmath/LICENSE` at <https://github.com/jgm/texmath> | **No**. It is not a data file, but the gap is the same. | Not applicable |
| CSL processing | `citeproc` 0.14 series | BSD-2-Clause | `citeproc/LICENSE` at <https://github.com/jgm/citeproc> | **Yes** (code port) | BSD-2-Clause notice |
| Layout and template engines | `doclayout` 0.6 and `doctemplates` 0.11 series | BSD-3-Clause | The `LICENSE` file of each repository at <https://github.com/jgm> | **Yes** (code port) | BSD-3-Clause notice |
| Typst reader | `typst` 0.12 series (typst-hs) | BSD-3-Clause | `typst-hs/LICENSE` | Not used. `weavon-typst` is an original reader. Its symbol and emoji table comes from `typst/codex` v0.1.1 (Apache-2.0, ADR 23). | The Apache-2.0 notice of `typst/codex` |

### The syntax definitions in detail

The inventory below comes from `skylighting-core/xml/*.xml` at commit
`9a414fca3ac94dee81fb76e0ef4f88c9e6037618`, which is version 0.15. The
directory has 195 XML files. It also has 5 patch files (`haskell`, `isocpp`,
`latex`, `php`, `raku`) that change these 5 definitions from the KDE versions.
The oracle lists <!-- fact:highlight_languages -->195<!-- /fact --> languages. The command was:

```sh
for f in xml/*.xml; do grep -o -m1 'license="[^"]*"' "$f" || echo 'license=(none)'; done | sort | uniq -c
```

<!-- facts:history-start -->Pandoc 3.14<!-- facts:history-end --> requires `skylighting-core` 0.15.0.1 or a later 0.15 release.
The same command gives the same counts for 0.15.0.1 and 0.15.1. In both
releases, 7 XML files have content that differs from 0.15. Two of them,
`csv.xml` and `raku.xml`, are in the permissive group. Weavon ships the 0.15
copies of 62 permissive files. It ships a changed `csv.xml`, which Weavon
contributors updated under MIT to match the CSV highlighting of
<!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. That file keeps the credit to its author, Jonathan Poelen.

| `license=` value | Files | Group | Weavon includes it? |
| --- | ---: | --- | --- |
| `MIT` | 59 | Permissive | Yes, with the MIT text and the copyright notice |
| `New BSD License` (`m4.xml`, the full BSD-3-Clause text is in the file) | 1 | Permissive | Yes |
| `BSD3` (`purescript.xml`, identifier only) | 1 | Permissive | Yes, with the BSD-3-Clause text |
| `WTFPL` (`nim.xml`) | 1 | Permissive | Yes |
| `LLVM Release License` (`llvm.xml`) | 1 | Permissive | Yes, with the NCSA text |
| `GPL,BSD` (`markdown.xml`, "Dual-Licensed under both GPL and BSD licenses", no BSD variant, MIT for the 2019 changes) | 1 | Copyleft (use the GPL option) | No. The BSD option cannot be used, because the variant and its text are unknown. |
| `LGPL`, `LGPLv2`, `LGPLv2+`, `LGPLv2.1+`, KDE e.V. LGPL text | 77 | Copyleft | No |
| `GPL`, `GPLv2`, `GPLv2+`, `GPLv3+` | 18 | Copyleft | No |
| `FDL` | 2 | Copyleft | No |
| `BSD` (`tcl.xml`, "Copyright: BSD copyright & Irsid - Arcelor Innovation R&D", no variant, no text) | 1 | No clear grant | No |
| no attribute or an empty attribute | 33 | No grant | No |
| **Total** | **195** | | **63 permissive, 98 copyleft, 34 without a clear grant** |

### Files with no licence grant

These 34 files are in `skylighting-core/xml/` at commit
`9a414fca3ac94dee81fb76e0ef4f88c9e6037618`
(<https://github.com/jgm/skylighting/tree/9a414fca3ac94dee81fb76e0ef4f88c9e6037618/skylighting-core/xml>).
Their original source is the KDE `syntax-highlighting` repository
(<https://invent.kde.org/frameworks/syntax-highlighting>, directory
`data/syntax/`). Each file lacks a licence statement from the copyright
holders that permits redistribution.

These files have no `license=` attribute or an empty one.
`ada.xml`, `c.xml`, `coldfusion.xml`, `cs.xml`, `debiancontrol.xml`,
`desktop.xml`, `diff.xml`, `dot.xml`, `eiffel.xml`, `gd-script.xml`,
`idl.xml`, `javascript.xml`, `lua.xml`, `makefile.xml`, `matlab.xml`,
`noweb.xml`, `objectivec.xml`, `objectivecpp.xml`, `opencl.xml`,
`pascal.xml`, `php.xml`, `pike.xml`, `postscript.xml`, `pure.xml`,
`python.xml`, `rest.xml`, `sci.xml`, `sgml.xml`, `sql-mysql.xml`,
`sql-postgresql.xml`, `tlaplus.xml`, `verilog.xml`, `vhdl.xml`.

`tcl.xml` has an unclear grant. Its licence is "BSD", with no variant and no
text.

On 2026-11-10, `REUSE.toml` at
<https://invent.kde.org/frameworks/syntax-highlighting> gave HTTP 404, and
upstream `data/syntax/python.xml` still had `license=""`. So upstream KDE has
no blanket grant for these files.

### Licence texts for the 63 syntax definitions

A header with only a licence identifier does not meet the conditions of MIT
or BSD. These licences require the copyright notice and the permission text
in each copy, in source form and in binary form. `tools/data.py syntax` in
`crates/weavon-highlight/` generates the notice file from the headers of the
files, so the notices stay correct when the files change. The notice file is
`third_party/licences/syntax-definitions.txt`, and
`crates/weavon-highlight/NOTICE.md` repeats it. Each of the 62 unchanged files
keeps its comment header and its `license=` attribute. The changed `csv.xml`
has a new header that names Jonathan Poelen and the Weavon contributors, and
`WEAVON_CHANGED` in `crates/weavon-highlight/tools/data.py` keeps that file when the command runs
again.

| Files | Licence | Text that Weavon ships | Copyright notice that Weavon ships |
| --- | --- | --- | --- |
| 59 MIT files | MIT | The MIT licence text | The `Copyright` or `SPDX-FileCopyrightText` lines of the file (11 upstream files have them, and `csv.xml` has one more line for the Weavon change), the `Author:` line of its header comment, or the `author=` attribute. The `Author:` line names "Timothy E. Holy, Washington University in St. Louis" for `julia.xml`, and the authors of `haxe.xml` and `sas.xml`. `stan.xml` has none of them, so the notice names the authors of the KDE syntax-highlighting project and the source URL. |
| `m4.xml` | BSD-3-Clause | The BSD-3-Clause text in the file header | "Copyright (c) 2011, Cybernetica AS ( http://www.cyber.ee/ )" and "Jaak Ristioja" (from `author=`) |
| `purescript.xml` | BSD-3-Clause | The BSD-3-Clause text | "Gleb Popov (6yearold@gmail.com)" (from `author=`) |
| `llvm.xml` | "LLVM Release License", which is the University of Illinois/NCSA Open Source License that LLVM used before 2019. It is not Apache-2.0 with the LLVM exception. | The NCSA licence text | "LLVM Team" (from `author=`) |
| `nim.xml` | WTFPL | The WTFPL text | `author="github.com/juancarlospaco"` |

## What Weavon ships in place of each excluded file

Each row names the gap, the original file that Weavon ships, and the run-time
option that loads the Pandoc file from a copy that the user has.

| File or group | Gap | What Weavon ships | Run-time override |
| --- | --- | --- | --- |
| `reference.docx`, `reference.odt`, `reference.pptx` | The styles, numbering, theme, and slide layouts go into each output file, so the archive bytes differ. | Original reference documents and package parts under `MIT OR Apache-2.0` (ADR 33). Tests compare normalized XML and archive entries. See `I-DATA-02` and `I-DOCX-W01`. | `--reference-doc` |
| `translations/*.yaml` | Localized labels such as "Figure" and "Contents" can differ. | Original labels in `crates/weavon-data/data/terms.tsv` (ADR 24). See `I-DATA-03` and `I-TERM-02`. | `--data-dir` with `translations/TAG.yaml` |
| `epub.css` | The default EPUB style sheet differs. | Two original style sheets in `weavon-data`. The compat-mode sheet is under `MIT OR Apache-2.0`, and the native-mode sheet is under MIT. See `I-DATA-01`. | `--css`, or `--data-dir` |
| `creole.lua`, `init.lua` | `--print-default-data-file` for these names differs. | Original scripts in `crates/weavon-data/data` under MIT. See `I-DATA-04`. | `--data-dir` for `init.lua` |
| `abbreviations` | The `smart` extension keeps a non-breaking space after each listed abbreviation. | `weavon_core::shared::default_abbreviations`, a list from black-box tests of the oracle. See `I-DATA-05` and `I-SHARED-03`. | `--abbreviations`, or `--data-dir` |
| `docbook-entities.txt` | The DocBook reader resolves named entities. | The W3C combined XML entity set (ADR 22, W3C licence). | None needed |
| `default.csl` | Citations without `--csl` use a different style. | The original Weavon Author-Date style and locale tables (ADR 27). | `--csl`, or `--data-dir` |
| `biblatex-localization/*.lbx.strings` | The BibLaTeX reader gives localized terms. | The built-in table `crates/weavon-data/data/cold/bibtex_bibstring.txt`. | None |
| Shell completion scripts | `--bash-completion` and `--completion=SHELL` output differs. | Scripts that Weavon generates from its own option table. See `I-CLI-13` and `I-CLI-32`. | None |
| 98 copyleft and 34 ungranted syntax definitions | Code blocks in these languages need other rules. | <!-- fact:highlight_rust_defs -->132<!-- /fact --> original Rust definitions (ADR 25). With the <!-- fact:highlight_kde_defs -->62<!-- /fact --> permissive KDE definitions and Alerts, all <!-- fact:highlight_languages -->195<!-- /fact --> languages highlight. | `--syntax-definition` |
| TeX math (`texmath`) | MathML, OMML, and other math output need a new implementation. | `weavon-math`, written from the manual and black-box tests. See the `I-MATH` rows. | None |

## Packs and model weights

A pack is a file that Weavon downloads only when the user asks for it, for
example with `weavon setup --fonts`. A pack is not in the program.
`weavon help licenses` lists each pack with its licence.

The licence of a pack must be Apache-2.0, BSD-2-Clause, BSD-3-Clause,
CC0-1.0, MIT, MIT-0, OFL-1.1, Unicode-3.0 or Zlib. This rule also applies to
model weights. An OpenRAIL licence, or a different licence
that limits the use or the users, is not permitted.

The gate check `licence-packs` (`python3 -I tools/measure/licence_scan.py packs`)
compares this table with `FONT_PACKS` in `crates/weavon-data/src/fonts.rs` and
`OFFICE_FONTS` in `crates/weavon-data/src/fonts/office.rs`. It fails on a
licence that is not in the list. A pack with files under more than one licence
has an SPDX `AND` expression, and each licence in it must be in the list. The
kind of a pack is `font` or `weights`, and the check fails on a row of a
different form.

| Pack | Kind | Content | Licence |
| --- | --- | --- | --- |
| `japanese` | font | Kosugi Regular | Apache-2.0 |
| `chinese` | font | Chocolate Classical Sans Regular | OFL-1.1 |
| `korean` | font | Nanum Gothic Regular | OFL-1.1 |
| `arabic` | font | Droid Naskh Regular | Apache-2.0 |
| `math` | font | STIX Two Math | OFL-1.1 |
| `office` | font | 26 files in 7 families with the widths of Office fonts | Apache-2.0 AND OFL-1.1 |

`weavon setup --fonts office` installs the `office` pack (ADR 43). Its 7
families are Carlito, Caladea, Liberation Sans, Liberation Serif, Liberation
Mono, Gelasio, and Selawik. Each file is pinned by URL and SHA-256. The
Caladea files are Apache-2.0, and the other files are OFL-1.1.

## LaTeX pack

The [LaTeX pack](../packs/latex/README.md) in `packs/latex` contains the PGF driver and the LaTeX packages that Weavon contributors wrote. The MIT licence applies to these files.

## Decisions for the maintainers

Each decision below records what Weavon ships today and the decision record
that approved it.

- **D1. No copyleft data package.** Weavon ships original files under
  `MIT OR Apache-2.0`, or under MIT where a file says so, in place of the
  excluded Pandoc files
  ([ADR 33](ADR.md#adr-33-original-mit-assets-and-normalized-archive-verification)).
  No Weavon package holds GPL, LGPL, FDL, or CC BY-SA files. A user who
  needs the exact Pandoc bytes loads the Pandoc files from a copy that the
  user has, with the run-time options of the previous section. A binary that
  embedded those files would be a GPL-2.0-or-later program as a whole.
- **D2. No `default.csl` from Pandoc.** The CC BY-SA 3.0 style is not on the
  licence list of the project. Weavon embeds its own Author-Date style and
  locale tables (ADR 27). `--csl` and `DATADIR/default.csl` select a
  different style.
- **D3. Lists of facts come from independent sources.** Weavon does not
  copy `abbreviations` or `docbook-entities.txt`. The abbreviation list comes
  from black-box tests of the oracle (`I-DATA-05`), and the DocBook entities
  come from the W3C combined XML entity set (ADR 22).
- **D4. The 34 syntax definitions without a clear grant are not shipped.**
  Weavon highlights these languages, and the 98 copyleft ones, with
  <!-- fact:highlight_rust_defs -->132<!-- /fact --> original Rust definitions (ADR 25). Together with the <!-- fact:highlight_kde_defs -->62<!-- /fact --> permissive KDE
  definitions and the `alert.xml` helper, the registry covers all <!-- fact:highlight_languages -->195<!-- /fact -->
  languages of `--list-highlight-languages`. `--syntax-definition` loads a
  KDE definition that the user has.

## Attribution text for `THIRD_PARTY_NOTICES.md`

A change that adds one of the "Yes" files also adds a row to
`THIRD_PARTY_NOTICES.md` with this content:

| Material | Source | Licence | Notice to keep |
| --- | --- | --- | --- |
| Default templates | <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> `data/templates` | BSD-3-Clause (option of the dual licence in `COPYRIGHT`) | "Copyright (c) 2014--2024, John MacFarlane" and the BSD-3-Clause text |
| dzslides template | <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> `data/dzslides/template.html`, from Paul Rouget's dzslides | WTFPL | Credit to Paul Rouget |
| 63 syntax definitions | `skylighting-core` 0.15 `xml/`, with `csv.xml` changed by Weavon contributors | MIT, BSD-3-Clause, WTFPL, NCSA (per file) | The full licence texts and the copyright notices in a notice file (section "Licence texts for the 63 syntax definitions"), and the header of each file |
| Highlight styles | `skylighting-core` 0.15 | BSD-3-Clause | "Copyright (c) 2016-2018, John MacFarlane" and the BSD-3-Clause text |
| Emoji table | `emojis` 0.1.5, `gemoji` | BSD-3-Clause, MIT, Unicode-3.0 | The three licence texts with their copyright notices |
| HTML entity table | `commonmark` 0.3.1, which takes it from TagSoup | BSD-3-Clause | The BSD-3-Clause text with its copyright notice |

Each BSD and MIT row needs the full licence text and the copyright notice in
the source package and with each binary, not only an identifier.
