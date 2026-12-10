# Math parity tools

`make_golden.py` and `make_audit_golden.py` write golden files from the
oracle. They stop when the version or the SHA-256 of the oracle differs
from `spec/inventory/oracle.json`.

`starmath_rows.py` adds StarMath annotations to
`crates/weavon-math/tests/starmath.tsv`. `FORMULAS` is a file with one TeX
formula on each line.

```sh
python3 tools/math-parity/starmath_rows.py FORMULAS [PANDOC]
python3 tools/math-parity/starmath_rows.py --all [PANDOC]
```

`--all` runs the oracle again for each row of the file.

`writer_diff.py` compares Weavon with the oracle on TeX math formulas in
each writer that shows math. It reads `text_mode.txt` by default.
`text_mode.py` writes `text_mode.txt`, the formula set of the text mode of
TeX math.

```sh
python3 tools/math-parity/text_mode.py
python3 tools/math-parity/writer_diff.py [--weavon PROGRAM] [--jobs N] [FORMULAS]
```

`omml_diff.py` compares Weavon with the oracle on Word equations. It
builds one DOCX file from `omml_corpus.txt`, where each line holds the
children of one `m:oMath` element, and compares the math of each
paragraph. A line that starts with `display ` is a display equation.
`--native` compares the native output instead of the compat output.

`omml_table.py` writes `crates/weavon-archive/cold_tables/omml_tex.txt`,
the TeX of each character in a Word equation, from the oracle. `--check`
exits with 1 when the file differs from the oracle.

```sh
python3 tools/math-parity/omml_diff.py [--weavon PROGRAM] [--native] [CORPUS]
python3 tools/math-parity/omml_table.py [--check]
```
