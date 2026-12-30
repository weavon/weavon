# weavon-bst

Build a LaTeX bibliography from in-memory UTF-8 strings. The library uses
`no_std`, `alloc`, and `weavon-base`. It needs no TeX installation or host file access.

```rust
use weavon_bst::{Fuel, parse_aux};

let mut fuel = Fuel::new(4 << 20, 8 << 20, 96);
let aux = parse_aux(r"\citation{k}
\bibdata{refs}
\bibstyle{plain}", &mut fuel)?;
let bib = r"@misc{k,author={Donald E. Knuth},title={Notes},year=1984}";
let result = aux.render(&[("refs.bib", bib)], &mut fuel)?;
assert_eq!(result.bbl, "\\begin{thebibliography}{1}\n\n\\bibitem{k}\nDonald~E. Knuth.\n\\newblock Notes, 1984.\n\n\\end{thebibliography}\n");
# Ok::<(), weavon_bst::Error>(())
```

Start each auxiliary directive at the beginning of a line. The parser also
accepts consecutive directives with no text between them. It ignores empty
citation groups and commands inside unrelated LaTeX lines.
Use `parse_aux_with` for nested inputs. File names are case sensitive.

A wildcard adds the remaining entries in database order. Explicit citations
keep their first spelling even after a wildcard. Both `cite$` and `crossref`
use that spelling.

## Custom styles

`BstProgram::parse` borrows the style source. Each run starts with new globals
and entry variables. The program expands its macros when it reads a database.
A `MACRO` supplies database values and can share a name with a style function.
Within quoted database values, put embedded quotes inside braces.
The standalone `parse_bib` handles definitions from the database alone.
Use `BstProgram::parse_bib` with `BstVm::run_parsed` to reuse an expanded database.

```rust
use weavon_bst::{BstProgram, BstVm, Fuel, parse_aux};

let mut fuel = Fuel::new(1 << 20, 1 << 20, 64);
let aux = parse_aux(r"\citation{*}", &mut fuel)?;
let script = r#"ENTRY {title} {} {}
FUNCTION {row} { cite$ write$ " " write$ title write$ newline$ }
READ
REVERSE {row}"#;
let program = BstProgram::parse(script, &mut fuel)?;
let mut vm = BstVm::new(&program);
vm.min_crossrefs = 1;
let out = vm.run(&aux, "@misc{a,title={One}} @misc{b,title={Two}}", &mut fuel)?;
assert_eq!(out.bbl, "b Two\na One\n");
# Ok::<(), weavon_bst::Error>(())
```

Declare `ENTRY` before `READ`. Define entry-type functions before `READ` and
run `EXECUTE` after it. A standalone script with no `ENTRY` or `READ` can run
`EXECUTE` for string or arithmetic operations.

`min_crossrefs` defaults to two. A child inherits missing fields from its
direct parent even below that threshold. The VM exposes `crossref` to a style
when the parent has a bibliography entry.

The reader keeps the first value of a repeated field and the first entry
for a repeated key. A single database rejects keys that differ only in case.
When a render combines databases, the first spelling wins.
`Output::warnings` collects duplicate field and entry warnings, undefined
string macros, missing citations, extra name commas, out-of-range name
indices, and `warning$` messages. `Output::log` collects `top$` and `stack$` output.

## Limits

Share a `Fuel` across parsing and execution. Its byte counter charges capacity
growth, including temporary buffers. The step counter covers input scans,
instructions, loop tests, string work, and ordering. The depth limit bounds
includes, nested database values, cross references, style blocks, execution
frames, and stack values. A failed run releases its depth and keeps the
resource charges. Syntax errors identify zero-based byte offsets in the input
being parsed. Runtime errors return an `Error` without partial output.

The writer flushes a line on `newline$` and discards unflushed text at EOF.
It wraps at whitespace near 79 bytes and indents continuations by two spaces.
A long token can exceed 79 bytes. URLs and citation keys stay intact.
The alpha program marks four or more authors with a plus sign.

## Verification

`StandardStyle::source` assembles each program from the original source
fragments in `styles/`. The interpreter follows the language documented in
[Designing BibTeX Styles](https://tug.ctan.org/biblio/bibtex/base/btxhak.pdf).
The four golden files use the synthetic entries in `tests/rich.bib`.
BibTeX 0.99e ran these same programs with `max_print_line=79` to produce
the expected bytes. These fixtures check interpreter agreement on the new
programs. They do not compare against a TeX distribution's styles.

Run `cargo test --offline` for the fixtures, custom scripts, and budget checks.
Run the following command to measure bibliography generation.

```sh
cargo run --offline --release --example corpus_bst_run -- "$MANIFEST"
```

The example checks the manifest, licence, and SHA-256 of two CC BY 4.0
bibliographies from [INBO tutorials](https://github.com/inbo/tutorials/tree/ddd90537a27c).
It adds 500 generated records. Each of five timed passes parses and formats
every database with all four styles. An untimed pass supplies the reference
digest and resource counts. Timings exclude input loading and validation.
On macOS the example also reports process peak RSS, including manifest parsing.
Use `--profile` after the manifest path for a longer untimed sampling run.

The crate and its style programs use the MIT OR Apache-2.0 licence.
