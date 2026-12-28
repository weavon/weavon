# Third-party notices for `weavon-citeproc`

This crate contains material from the projects below. Each one keeps its own
licence. The rest of the crate has the licence `MIT OR Apache-2.0`.

- The CSL types, the style parser, the locale parser, the primary dialect
  table and the locale merge: a port of `citeproc` 0.14.1.1
  (`src/Citeproc/Types.hs`, `Element.hs`, `Style.hs`, `Locale.hs`),
  BSD-2-Clause.
- The reference model (`Reference`, `Val`, `Name`, `Date`, `DateParts`,
  `Variable`, their JSON instances, the raw date and name particle rules,
  `superscriptChars`) and the CSL JSON markup (`pCslJson`, `renderCslJson`):
  a port of `citeproc` 0.14.1.1 (`src/Citeproc/Types.hs`,
  `src/Citeproc/CslJson.hs`), BSD-2-Clause.
- The evaluation of a citation, the output and the case transformation
  (`src/eval.rs`, `src/output.rs`, `src/output/punctuation.rs`,
  `src/output/quotes.rs`, `src/case_transform.rs`): a port of
  `citeproc` 0.14.1.1 (`src/Citeproc/Eval.hs`, `src/Citeproc/Types.hs`,
  `src/Citeproc/Pandoc.hs`, `src/Citeproc/CaseTransform.hs`), BSD-2-Clause.
- The evaluation of a whole document (`src/citeproc.rs`), the sort keys
  (`src/sort.rs`), disambiguation and the subsequent author substitute
  (`src/disambiguate.rs`), grouping and collapse (`src/collapse.rs`) and the
  abbreviations (`src/abbreviations.rs`): a port of `citeproc` 0.14.1.1
  (`src/Citeproc.hs`, `src/Citeproc/Eval.hs`, `src/Citeproc/Types.hs`),
  BSD-2-Clause.
- `src/collate/mod.rs`: the Unicode Collation Algorithm and the NFD
  normalization, a port of `unicode-collation` 0.1.3.7
  (`src/Text/Collate/Collation.hs`, `Collator.hs`, `Normalize.hs`,
  `Trie.hs`), BSD-2-Clause. No tailoring and no CJK data file of
  `unicode-collation` is copied.
- `src/collate/ducet.bin`: the collation table of `allkeys.txt` 13.0.0 and
  the canonical decompositions and combining classes of the Unicode
  Character Database 13.0.0 (Unicode License v3), written from the
  unicode.org files by `tools/collation_tables.py`.
- `tools/collation_rules.txt`, `src/collate/tailorings.tsv` and
  `src/collate/han/`: sort orders of single languages from the files of
  `common/collation` in CLDR 38.1 (Unicode License v3), written by
  `tools/collation_tailorings.py` and `tools/collation_han.py`. Where Pandoc
  3.14 sorts in a different order, the rule comes from black-box probes.
- `src/filter.rs` (the `--citeproc` filter) has no upstream code: its rules
  come from the Pandoc manual and from black-box probes.
- `src/unicode_class.rs`: ranges of general categories, derived from the
  Unicode Character Database 16.0.0 (Unicode License v3) by
  `tools/unicode_classes.py`.
- `src/case_fold.rs`: the full case folding table, derived from the Unicode
  Character Database 16.0.0 (Unicode License v3) by `tools/case_fold.py`.
- The BCP 47 language tag (`Lang`, `parseLang`, `renderLang`): a port of
  `unicode-collation` 0.1.3.7 (`src/Text/Collate/Lang.hs`), BSD-2-Clause.
  No data file of `unicode-collation` is copied.

No CSL locale, no CSL style and no file of the CSL test suite is in this
crate. The test styles and test locales are new.

## `citeproc` 0.14.1.1

```text
BSD 2-Clause License

Copyright (c) 2020, John MacFarlane
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## `unicode-collation` 0.1.3.7 (code only)

```text
BSD 2-Clause License

Copyright (c) 2021, John MacFarlane
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Unicode Character Database and CLDR (`src/unicode_class.rs`, `src/collate/`)

```text
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2026 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.
```
