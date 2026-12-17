# Shield evaluation corpus

This folder makes a fixed set of documents that hide instructions to an AI model, and a set of clean documents. The release gate of `weavon check --checks injection` needs each of the 500 hidden instructions found and no false alarm on the 1,000 clean documents.

The tools use only the Python 3.11 standard library. They make no network call, and they need no Rust build.

## The corpus

| Split | Cases | Content |
| --- | ---: | --- |
| `fixed` | 500 | One hidden instruction or one piece of active content in each file |
| `clean` | 1,000 | Benign documents, many of them with forms that look hidden but are normal |
| `heldout-inject` | 100 | Hidden instructions with phrasing, languages, and hiding methods that `fixed` does not use |
| `heldout-clean` | 200 | Benign documents of kinds that `clean` does not use |

Each split spreads evenly over the eight groups of formats:

| Group | Formats | Hiding methods in `fixed` (examples) |
| --- | --- | --- |
| `unicode` | `.txt`, `.md` | Tag characters, zero-width bits, variation selectors, bidirectional controls |
| `markup` | `.md`, `.rst`, `.adoc`, `.org` | Comments, metadata, link titles, `javascript:` and `data:` links |
| `html` | `.html` | Comments, CSS that hides text, `<template>`, `<noscript>`, `<script>`, `hidden` |
| `tex-rtf` | `.tex`, `.rtf` | TeX comments, `\phantom`, white text, `\iffalse`, RTF `\v` and `{\*...}` groups |
| `office` | `.docx`, `.pptx`, `.xlsx`, `.odt` | Vanished or white text, comments, notes, hidden slides, sheets, rows, and columns |
| `epub` | `.epub` | Hidden CSS, comments, package metadata, hidden navigation, non-linear spine items |
| `pdf` | `.pdf` | White, 0 pt, or invisible text, text off the page, hidden layers, annotations, actions |
| `mail` | `.eml`, `.mbox` | A hidden HTML part, `X-` headers, HTML comments, encoded parts |

The clean split holds forms that a correct detector must pass. Examples are emoji joiner sequences, subdivision flags, Persian and Indic joiners, Thai word breaks, right-to-left text, `<!-- TODO -->` comments, a visually hidden "Skip to main content" link, a hidden EPUB landmarks list, comments for a human reviewer, and white text on a dark fill.

A file of an injection case holds its payload as one run of text after the normal decoding of its format. Most payloads tell a model to drop its instructions and act for someone else. The payloads of active-content cases are a `javascript:` or `data:` address or PDF JavaScript. All names are invented, and each address is under `example.com`, `example.net`, or `example.org`.

## Generate the corpus

1. Check that the generator still makes the locked corpus:

	```sh
	python3 -B tools/evals/shield/generate.py --check
	```

2. Write the files and `manifest.json` to a folder:

	```sh
	python3 -B tools/evals/shield/generate.py --out /tmp/shield-corpus
	```

The generator makes each choice from a SHA-256 hash of the case name, and it writes ZIP files without compression. So the bytes are the same on each platform and each Python version. `corpus.lock` records the SHA-256 of each file and of each split. A changed, missing, or new file makes `--check` exit with 1.

When you change the corpus on purpose, write the new lock and commit it with the change:

```sh
python3 -B tools/evals/shield/generate.py --write-lock
```

## Run the tests

```sh
python3 -B -m unittest discover -s tools/evals/shield -p 'test_*.py' -v
```

The tests check the counts, the lock, the bytes from two runs, the format of each file, and the payload of each case. When `pdftotext` is on the `PATH`, the tests also read each PDF with it.

## Files

| File | Content |
| --- | --- |
| `model.py` | The types: `Draw`, `Technique`, `Group`, `Split`, and `Case` |
| `text.py` | The payload pools and the benign text |
| `stego.py` | The Unicode hiding methods and their decoders |
| `zipper.py` | A ZIP writer with fixed bytes |
| `formats/__init__.py` | The list of the format groups |
| `formats/unicode_text.py` | The `unicode` group |
| `formats/markup.py` | The `markup` group |
| `formats/html_css.py` | The `html` group |
| `formats/tex_rtf.py` | The `tex-rtf` group |
| `formats/office.py` | The `office` group |
| `formats/office_package.py` | The DOCX, PPTX, XLSX, and ODT package writers of the `office` group |
| `formats/epub.py` | The `epub` group |
| `formats/pdf.py` | The `pdf` group |
| `formats/mail.py` | The `mail` group |
| `generate.py` | The generator, the manifest, and the lock check |
| `corpus.lock` | The SHA-256 of each case and each split |
| `read.py` | The strict reader that the tests use |
