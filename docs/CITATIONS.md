# Citations

Weavon includes an author-date citation style and locale tables for 60
language tags, so `--citeproc` works with your document and bibliography right
away. A locale supplies terms such as page labels, and it can also supply date
formats and punctuation rules. The Weavon project wrote the built-in Citation
Style Language (CSL) data itself, under `MIT OR Apache-2.0`.

```sh
weavon paper.md --citeproc --bibliography=references.bib -o paper.html
```

## Style and locale selection

Weavon checks these sources in order and uses the first style that it finds.

1. The file from `--csl` or the document's `csl:` metadata. The command-line
   option takes precedence over the document metadata.
2. `default.csl` in the data directory.
3. The built-in [`weavon-author-date` style](../crates/weavon-data/data/csl/weavon-author-date.csl).

To select a locale, Weavon takes the document language first, then the
default locale of the style, and then `en-US`. It then reads the data of that
locale from these sources, in order of precedence.

1. Applicable `<locale>` elements in the style.
2. `csl/locales/locales-TAG.xml` in the data directory. Weavon tries the
   exact tag first, then the primary dialect. The file takes precedence
   over the built-in data for the fields it supplies.
3. The built-in data for the exact tag, then the primary dialect.
4. Built-in `en-US` for missing fields. If the selected locale is unavailable
   or its file is malformed, Weavon tries the `en-US` file before the
   built-in `en-US` locale.

## Use another style or install upstream files

For a journal style, get its CSL file and pass it to `--csl`.

```sh
weavon paper.md --citeproc --bibliography=references.bib --csl=journal.csl -o paper.html
```

To use byte-exact copies of the upstream `default.csl` and the 60 locale
XML files used with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->, run the
[CSL download script](../tools/fetch-csl-locales.sh) from the Weavon
repository. These files use Creative Commons Attribution-ShareAlike 3.0
(CC BY-SA 3.0), which is a copyleft licence. For that reason, choose a data
directory outside the repository, and pass the same directory to Weavon.

```sh
data_dir="$HOME/.local/share/weavon-csl"
sh tools/fetch-csl-locales.sh "$data_dir"
weavon paper.md --data-dir="$data_dir" --citeproc --bibliography=references.bib -o paper.html
```

## Built-in locales

Seven of the built-in locales are full locales. They supply general citation
terms, date formats, and punctuation rules.

| Tag | Language |
| --- | --- |
| `en-US` | English (United States) |
| `en-GB` | English (United Kingdom) |
| `de-DE` | German (Germany) |
| `fr-FR` | French (France) |
| `it-IT` | Italian (Italy) |
| `zh-CN` | Chinese (China) |
| `es-ES` | Spanish (Spain) |

All 60 tags in the [locale table](../crates/weavon-data/data/csl/locales.tsv)
supply page labels. With `--biblatex`, Weavon uses these labels to recognize
page references in citation suffixes, so that BibLaTeX can add its own label.
The full terms of the other locales are too large for the standard build. They
are in the Cargo feature `full-csl-locales` of `weavon-citeproc`. To use them
with a standard build, write the locale files into a data directory from a
clone of the Weavon repository.

```sh
cargo run -p weavon-data --features full-csl-locales --example csl_locales -- \
  "$HOME/.local/share/weavon/csl/locales"
```

These locales are original work. No native speaker has examined them yet.
Balochi (`bal-PK`) and Brahui (`brh-PK`) use many Urdu and English loan words.
Examine their terms before you publish a text that uses them.

A document with no language tag, or with an invalid one, uses `en-US`. For a
valid tag, Weavon tries the exact tag and then the primary dialect. If neither
is available, Weavon does not recognize a page label for that tag.

| Tag | Tag | Tag | Tag | Tag | Tag |
| --- | --- | --- | --- | --- | --- |
| `af-ZA` | `ar` | `bal-PK` | `bg-BG` | `brh-PK` | `ca-AD` |
| `cs-CZ` | `cy-GB` | `da-DK` | `de-AT` | `de-CH` | `de-DE` |
| `el-GR` | `en-GB` | `en-US` | `es-CL` | `es-ES` | `es-MX` |
| `et-EE` | `eu` | `fa-IR` | `fi-FI` | `fr-CA` | `fr-FR` |
| `gl-ES` | `he-IL` | `hi-IN` | `hr-HR` | `hu-HU` | `id-ID` |
| `is-IS` | `it-IT` | `ja-JP` | `km-KH` | `ko-KR` | `la` |
| `lij-IT` | `lt-LT` | `lv-LV` | `mn-MN` | `ms-MY` | `nb-NO` |
| `nl-NL` | `nn-NO` | `pa-PK` | `pl-PL` | `pt-BR` | `pt-PT` |
| `ro-RO` | `ru-RU` | `sk-SK` | `sl-SI` | `sr-RS` | `sv-SE` |
| `th-TH` | `tr-TR` | `uk-UA` | `vi-VN` | `zh-CN` | `zh-TW` |
