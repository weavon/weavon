# The study plugin

The `study` plugin reads Anki packages (`.apkg`) and quiz files (`.omr`). It writes Pandoc JSON through the plugin interface `weavon-plugin-1`. The module is `study.wasm`, and a signed pack (ADR 0013) holds it with `plugin.json`. The `weavon` program does not contain the plugin.

## Build and test

Run these commands from the repository root.

```sh
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-study
cargo test --manifest-path plugins/packs/Cargo.toml -p weavon-plugin-study
```

The module is `plugins/packs/target/wasm32-unknown-unknown/release/study.wasm`. The tests in `tests/wasm.rs` build the release module and run it in `weavon_wasm_filter` with `PluginLimits::restricted()`. The damaged files also run with `PluginLimits::default()`. The tests in `src/tests.rs` run the plugin on the host. `tests/fixtures/make_packages.py` writes the test packages with the `sqlite3` module of Python and the `zstd` program.

The fuzz target `study_read` runs with `scripts/fuzz.sh plugins/packs/study study_read`. This command writes its seeds.

```sh
cargo run --manifest-path plugins/packs/study/fuzz/Cargo.toml --bin make_seeds
```

## Formats

The interface gives no format name to the module, so the module finds the format from the content of the file.

| Format | Extensions | Recognised by |
| --- | --- | --- |
| `apkg` | `apkg`, `colpkg` | the entry `collection.anki21b`, `collection.anki21`, or `collection.anki2` of a ZIP archive |
| `omr` | `omr` | a YAML mapping with the key `questions` or `sections` |

`weavon` uses the last part of a file name to select a format, and `yaml` belongs to other formats. So select the format of a file such as `exam.omr.yaml` by name.

```sh
weavon -f omr exam.omr.yaml -o exam.html
```

## Anki packages

The plugin has its own readers of SQLite 3 databases and of Zstandard compression (RFC 8878). It reads the collection format 11, which Anki packages have had since Anki 2.0, and the compressed format 18 of new packages.

Each deck gives a heading, and a deck in a different deck gives a heading one level deeper. A note is in the deck of its first card. The notes of one note type are the rows of one table. The table has a column for each field that has text, and a column for the tags. The caption is the name of the note type.

| Field content | Output |
| --- | --- |
| HTML | paragraphs, lists, tables, links, and text styles |
| An image | an image with the file name as its address |
| `[sound:name.mp3]` | a link to the file name |
| `{{c1::Paris::city}}` | bold text in a span with the class `cloze` and the attributes `cloze="1"` and `hint="city"` |
| `{{c1,2::Paris}}` | the same, with the attribute `cloze="1,2"` |
| `\(x\)`, `[$]x[/$]` | a formula in the line |
| `\[x\]`, `[$$]x[/$$]`, `[latex]x[/latex]` | a display formula |
| A ruby text with a reading | the text with the reading in parentheses |

The interface has no place for files, so the output names the media files and does not contain them.

### Write a package

`study::package::write` makes an Anki package from decks of flashcards and their media files. The plugin interface has only readers, so `weavon` cannot call this function. The function is ready for a writer interface. The same flashcard gets the same identifier in each package, and Anki uses the identifier to update the card.

## Quiz files

A quiz is a YAML file with questions that have choices.

```yaml
title: Cell biology quiz
instructions: Fill one bubble for each question.
student: [Name, Class, Date]
sections:
  - title: Cells
    questions:
      - question: Which part of a cell makes energy?
        choices: [Nucleus, Mitochondrion, Ribosome]
        answer: B
        points: 2
        explanation: Mitochondria make ATP.
  - title: Statements
    choices: ["True", "False"]
    questions:
      - question: Plants have cell walls.
        answer: "True"
```

The document has the fields of the student, the instructions, the questions, an answer sheet, and the answer key. The answer sheet is a table with one row for each question and one bubble for each choice, for example Ⓐ. The answer sheet and the answer key are divisions with the identifiers `answer-sheet` and `answer-key`. In a printed HTML file, each of them starts a new page.

| Key | Place | Content |
| --- | --- | --- |
| `title` | quiz, section | the title |
| `instructions` | quiz | the text before the questions |
| `student` | quiz | the names of the empty fields. The default is `Name` and `Date`. |
| `answer_key` | quiz | `false` gives a document with no answer key, for the students |
| `sections` | quiz | the sections. A quiz can also have `questions` before them. |
| `questions` | quiz, section | the questions. Their numbers continue through all sections. |
| `question` | question | the text. A file with no texts gives only an answer sheet, for a printed exam. |
| `choices` | quiz, section, question | the texts of the choices, or the number of choices that have only a letter |
| `answer` | question | a letter, the text of a choice, or a list of these. The letter comes first when a text is also a letter. A question with no answer has no score. |
| `points` | quiz, section, question | the points, with two decimal places or less. The default is 1. |
| `explanation` | question | the reason for the answer, which the answer key shows |

The values of `choices` and `points` in a quiz or a section apply to each question in it that has no value of its own. The texts are Markdown with formulas between `$` signs. A key that is not in the table ends with the failure `Malformed`, so a typing error in `answer` does not make a question with no score.

### Score an answer sheet

`study::quiz::Quiz::score` compares the marks of a student with the answers. `Thresholds::read` gives the marks of one question from the dark part of each bubble, a number from 0 to 1 that a scan program measures.

| `Outcome` | Meaning |
| --- | --- |
| `Correct`, `Wrong`, `Blank` | the marks are the answer, are not the answer, or do not exist |
| `MultipleMarks` | a question with one correct choice has more than one mark |
| `Uncertain` | a bubble is not clearly empty and not clearly filled |
| `NotScored` | the question has no answer in the quiz |

`Score::to_review` gives the numbers of the questions with the outcome `MultipleMarks` or `Uncertain`, which a person must look at. The function does not read images, and `weavon` has no command that calls it.

## Statuses

The status of `weavon_plugin_run` is 0 for success, or the status of the `Failure`.

| `Failure` | Status | Meaning |
| --- | --- | --- |
| `UnknownFormat` | 1 | The input is in no format of the plugin. |
| `Malformed` | 2 | The input breaks a rule of its format. |
| `Limit` | 3 | The input passes a cap of the plugin. |
| `Input` | 4 | The host refused a read. |
| `Output` | 5 | The host refused a write. |
| `Encrypted` | 6 | The collection of the package is encrypted. |

## Caps

An input that passes a cap ends with the failure `Limit`.

| Cap | Constant |
| --- | --- |
| Entries of a package | `MAX_ENTRIES` in `src/lib.rs` |
| The collection, before and after decompression | `MAX_COLLECTION_BYTES` in `src/lib.rs` |
| Compression ratio of the collection | `ratio` of `LIMITS` in `src/anki/mod.rs` |
| Tables and other objects of a collection, and the size of their descriptions | `MAX_OBJECTS` and `MAX_SCHEMA_BYTES` in `src/sqlite/read.rs` |
| SQL statement of one table | `MAX_STATEMENT_BYTES` in `src/sqlite/read.rs` |
| Columns of one table, and values in one row | `MAX_COLUMNS` in `src/sqlite/read.rs` |
| Rows, cards, and names of a collection, and other steps that can give no text | `Work` in `weavon-plugin-kit/src/work.rs` |
| Fuel to write the notes of a collection | `src/anki/fuel.rs` |
| Fuel to read and to write a quiz | `src/quiz/fuel.rs` |
| Inlines and blocks of one field | `MAX_NODES` in `weavon-plugin-kit/src/markup.rs` |
| Size of a quiz file | `MAX_QUIZ_BYTES` in `src/quiz/mod.rs` |
| Questions of a quiz | `MAX_QUESTIONS` in `src/quiz/mod.rs` |
| Choices of a question, and letters or texts in its answer | `MAX_CHOICES` in `src/quiz/mod.rs` |
| Choices that questions take from the quiz or from their section. They count for each question. | `MAX_COPIED_BYTES` in `src/quiz/mod.rs`, and `MAX_COPIED_CHOICES` in `src/quiz/parse.rs` |
| Values and characters that the YAML aliases of a quiz add | `alias_budget` in `src/quiz/fuel.rs` |

The content of an HTML element in more elements than `MAX_DEPTH` in `src/anki/field.rs` belongs to the element around it.

## Fuel

The host stops a plugin that uses more fuel than its limit, and the result is `PluginError::OutOfFuel`. `weavon` sets a limit of 500 million, and `weavon --sandbox` sets the restricted limit of 25 million. The default limit of the Rust library `weavon_wasm_filter` is 50 million. A collection that needs more memory than the limit of the host ends with `Limit` when the plugin decompresses it.

The plugin cannot read the fuel limit of the host. So the steps that can give no text have a fixed budget (`UNITS` in `src/anki/mod.rs`), which fits the restricted limit. Examples of these steps are a row, a card, and each code of the compressed data. Each step takes its measured fuel from the budget, and a collection that needs more ends with `Limit`.

The plugin reads all notes before it writes the first text, and it adds the measured fuel to write each note (`src/anki/fuel.rs`). A collection of usual notes can use more fuel than the budget, but not more than the default limit gives. A usual note has two cards or less, and its text, marks, and fields need little fuel. When too much of the fuel is not for usual notes, the full collection must fit the budget. The other result is `Limit`. The plugin does these checks with each limit of the host, so a limit of 500 million does not permit a larger collection.

- With the default limit, a collection ends with success or with a `Failure`.
- With the restricted limit, a collection of too many usual notes ends with `OutOfFuel`, also when it has an error after its notes.

A quiz has a budget to read it and a check before its first text (`src/quiz/fuel.rs`). The budget has a price for each byte and for each mark, for example a comma or a line end. The check adds the measured fuel to read the quiz and to write its texts, marks, bubbles, and tables. A usual quiz must fit the default limit, and a different quiz must fit the restricted limit. The other result is `Limit`. A limit of 500 million does not permit a longer quiz. With the restricted limit, a quiz with too many usual questions ends with `OutOfFuel`, also when it has an error. The plugin takes the fuel to add the values of YAML aliases, and the fuel of the `%TAG` lines, from the budget to read. So a quiz with too many aliases or too long tags ends with `Limit`, also when it has an error.

| Content | Fuel | Restricted limit, 25 million | Library default, 50 million |
| --- | --- | --- | --- |
| One note with two short fields and no HTML | approximately 17,000 to 18,000 | 1,300 notes | 2,000 notes |
| One note with two fields of 8 words and no HTML | approximately 32,000 to 33,000 | 700 notes | 1,100 notes |
| One note with two short fields and one bold word | approximately 28,000 | 800 notes | 1,500 notes |
| One byte of a collection with no compression | approximately 12 | 1,800,000 | the same |
| One question of 13 words with four choices | approximately 165,000 | 150 questions | 300 questions |

A media file uses approximately 200 fuel, because the plugin reads only its name in the package.

The first name of a character such as `&eacute;` uses approximately 12 million fuel, because the plugin makes the table of all names. The names `&amp;`, `&apos;`, `&gt;`, `&lt;`, `&nbsp;`, and `&quot;` do not use the table.

The release profile builds this module for speed (`opt-level = 3`).

## Not read

- Media files, card templates, style sheets, and the review history.
- Text styles from a `style` attribute.
- The write-ahead log of SQLite. A package does not contain it.
- Zstandard data that needs a dictionary. The plugin does not compare the checksum of the Zstandard content, because the ZIP archive has a checksum of the same data.
- The language of a quiz. The headings `Answer sheet` and `Answer key` and the words of the tables are in English.
