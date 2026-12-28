# The provenance plugin

The `provenance` plugin reads files that show where documents come from, and files that show if documents changed. It checks each file, and the output has the results. It writes Pandoc JSON through the plugin interface `weavon-plugin-1`. The module is `provenance.wasm`, and a signed pack (ADR 0013) holds it with `plugin.json`. The `weavon` program does not contain the plugin.

## Build and test

Run these commands from the repository root.

```sh
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-provenance
cargo test --manifest-path plugins/packs/Cargo.toml -p weavon-plugin-provenance
```

The module is `plugins/packs/target/wasm32-unknown-unknown/release/provenance.wasm`. The tests in `tests/wasm.rs` build the release module and run it in `weavon_wasm_filter` with `PluginLimits::restricted()`. The damaged files also run with `PluginLimits::default()`. The tests in `src/tests/` run the plugin on the host. `tests/fixtures/make_bag.py` writes the test bags with `bagit.py`, the reference program of BagIt.

The fuzz target `provenance_read` runs with `scripts/fuzz.sh plugins/packs/provenance provenance_read`. This command writes its seeds.

```sh
cargo run --manifest-path plugins/packs/provenance/fuzz/Cargo.toml --bin make_seeds
```

## Formats

The interface gives no format name to the module, so the module finds the format from the content of the file.

| Format | Extensions | Recognised by |
| --- | --- | --- |
| `concordance` | `dat` | a first line with field names between `þ` or `^` characters |
| `opticon` | `opt` | a first line with a page image: a key, a volume, a file, and up to four more values |
| `edrm` | none | the root element `Root` or `EDRM` with a batch |
| `bagit` | none | a ZIP archive or a tar archive with `bagit.txt`, or the text of one manifest |
| `premis` | `premis` | the root element `premis` |
| `mets` | `mets` | the root element `mets` |
| `c2pa` | `c2pa`, `jumbf` | JUMBF boxes, or a JPEG, PNG, PDF, RIFF, TIFF, MP4, HEIC, or AVIF file |
| `audit-trail` | `ndjson` | JSON or NDJSON with events or with entries of a privilege log |

Extensions such as `xml`, `zip`, `json`, and `jpg` belong to other formats of `weavon`. Select the format of such a file by name.

```sh
weavon -f edrm loadfile.xml -o loadfile.html
weavon -f bagit transfer.zip -o transfer.docx
weavon -f c2pa photo.jpg -o photo.md
```

## Findings

The section `Findings` starts with the number of errors, warnings, checks that the plugin did not do, and checks that passed. A table then gives each result that is not a passed check.

| Result | Meaning |
| --- | --- |
| Error | The file breaks a rule of its format, or a digest does not match. |
| Warning | The file is usable, but a person must look at the item. |
| Not checked | The plugin did not do the check, and the text gives the reason. |

A file with an error still gives a document. The table has a cap for the number of results and a cap for the size of their texts (`MAX_FINDINGS` and `MAX_FINDING_BYTES` in `src/finding.rs`), and a sentence below it gives the number of results that it does not show.

## Load files

A production is a set of documents that one party of a legal case gives to the other party. A Bates number, such as `ABC0000123`, identifies each page. A load file has the list of the documents.

- A Concordance file gives a table of the documents, and the totals for each custodian and for each privilege claim. A file with more than 8 used fields gives a list of the fields for each document. The plugin finds the delimiters from the first line, and reads UTF-8, UTF-16, and Windows-1252.
- An Opticon file gives a table of the documents and a table of the page images with the document, folder, and box breaks.
- An EDRM XML file gives each document with its tags, custodians, locations, files, and digests, and gives the folders and a privilege log.

The checks find Bates numbers that a file does not have or has two times, wrong families, wrong page counts, digests that are not valid, and names of documents that do not exist. The names of the Concordance fields are not a part of the format. The plugin knows the names that review programs write, which `src/discovery/concordance.rs` lists.

## BagIt

The plugin reads bags of RFC 8493 and of the earlier versions, in a ZIP archive, a tar archive, or a tar archive with gzip compression. It compares the MD5, SHA-1, SHA-256, SHA-384, and SHA-512 digests of the payload files and of the tag files with the bytes of the files. It also checks `Payload-Oxum`, and files that no manifest names. When `fetch.txt` names a payload file that the bag does not have, `Payload-Oxum` gets the result `not checked`.

A program that writes the archive to a disk must get the same files that the plugin checked. So each of these entries is an error.

- A path that goes out of the bag, or that has a backslash or a zero byte.
- A path with an empty part or a dot, for example `data//a` or `data/./a`. One `./` at the start of a path is correct, because `tar` writes it.
- A file with an empty path. The path `./` is correct only for a folder.
- A link, a device, a pipe, a sparse file, or a folder with data.
- An entry of a ZIP archive with the attributes of a folder and no slash at the end of its name, or with the mode of a file and a slash.
- A path that the archive has more than one time. The paths `data/a` and `data//a` are the same path.
- A file with the path of a folder. For example, the archive has the files `data/a` and `data/a/b`.
- An entry of a ZIP archive with a second name. A different program can read the stored name, or the name in a Unicode Path field (`0x7075`) of one of the two headers.
- An entry of a ZIP archive with a name that is the path of a different entry in a different encoding. The two encodings are UTF-8 and code page 437.
- An entry with a path that is not UTF-8. In a ZIP archive, this applies to a name that has the bit for UTF-8.
- An entry of a tar archive whose header has a path that a bag cannot have, when a pax record or a GNU record has the full path. This includes the path of a different file, and the path of a file that a different header uses as a folder.
- An entry of a tar archive with a sign in a number of a pax record, for example `+12`.
- A folder of the bag with a name that starts with `~`, because a program can read the name as the folder of a user.
- An entry of a tar archive with a prefix field and no POSIX mark. A different program can read the prefix as a part of the path. GNU tar writes its times in this field with the option `--incremental`, so such an archive cannot be a bag.

The two headers of an entry of a ZIP archive must have the same method, the same flags for encryption and for a data descriptor, and the same digest and sizes. When the entry has a data descriptor, the local header can have zeros for the digest and the sizes. A pax record can give only the size that the tar header has, or a size that is too large for the header. An archive that breaks one of these rules ends with the failure `Malformed` or gives an error.

A tar program shortens a long path in the header when a record has the full path, and it can write the same short path for two entries. This is correct when the full path is too long for the header, or has letters that are not ASCII. But a file cannot have the header path of a folder that a different header uses. For example, the headers `data/a` and `data/a/b` are an error, also when the full paths are `data/aé` and `data/aè/b`. A path that is too long can have its own folder as its header path, also when other files of the folder have a full header path. A path that is too long cannot have the full path of a different file as its header path. For example, a header with `data/b` for the file `data/bb.txt` is an error in a bag that has the file `data/b`. The header path of a file can end with a slash only when the next letter of the full path does not fit in the name field of the header. When the path of the header is not a short form of the full path, the plugin gives a warning.

A name in code page 437 that has a Unicode Path field with the same name in UTF-8 gives a warning, because a program that reads only UTF-8 gets a different name. A name with no bit for UTF-8 gives the same warning when its bytes are correct UTF-8. The plugin does not know other code pages, so an entry with a stored name in a different code page and a Unicode Path field is an error.

A bag can have only one payload manifest and one tag manifest for each algorithm. A second one is an error, also when its name has a different form, for example `manifest-sha-256.txt` next to `manifest-sha256.txt`.

Files that are not in the folder of the bag give a warning. The plugin compares paths with regard to case, so `data/a` and `data/A` are two files. The plugin reads the central directory of a ZIP archive, and it does not find an entry that only a local header names.

The digests of a large bag can need more fuel than one run has. The plugin then checks the strongest algorithm first, gives the result `not checked` for the other digests, and does not call the bag valid. A Rust program can call `provenance::bagit::verify` with `Budget::unlimited()`.

## PREMIS and METS

PREMIS gives tables of the objects, events, and agents. METS gives its agents, its Dublin Core description, its files with their checksums, its structural map, and the PREMIS metadata in it. The checks find links to items that do not exist, digests that are not valid, and events that did not succeed. A digest with an algorithm that the plugin does not know gets the result `not checked`.

## C2PA

C2PA Content Credentials are statements about the origin of a file, with a signature. The plugin gives each manifest with its claim generator, actions, ingredients, assertions, signature algorithm, certificate names, and time stamp. It checks the digest of each assertion, of each ingredient manifest, and of the file (`c2pa.hash.data`). When the plugin did not do one of these checks, the first paragraph of the output says so.

- The claim must name each assertion one time, and two assertions of a manifest cannot have the same label. The output does not show the content of an assertion that fails.
- The digest of the file must cover each byte that is not a part of the manifest store or of the headers around the store.
- The manifest store must be in its place in the file, for example in a tag of a TIFF file or in a box of an MP4 file. It cannot continue after its place. The plugin does not find a store in a different place.
- Data in the manifest store that is not a part of C2PA is an error. This includes data in the description of a box that its flags do not name, and a box next to the store in a `.c2pa` file. A box with a type that the plugin does not know gets the result `not checked`.
- The signature does not cover one header of its message. This header can have only padding, time stamps, results of certificate checks, and one list of certificates. Each value must have the exact structure of its standard, with no other data. The plugin reads the time stamps of RFC 3161, the certificate checks of RFC 6960, the certificates of RFC 5280, and the times of RFC 3339. A time can have the second 60 only at the end of a month in UTC, and a text must be correct in its encoding, with no control character of Unicode (`U+0000` to `U+001F`, and `U+007F` to `U+009F`). The common name and the organization in each name must have a type of text, also in a name that the output does not show. Other data is an error. A value longer than `MAX_VALUE` (`src/c2pa/asn1.rs`), or a list of extensions or attributes longer than `MAX_LIST` (`src/c2pa/der.rs`), is also an error. The plugin does not check the meaning of the numbers, texts, and bytes that a standard permits in a value.
- The plugin does not verify a time stamp, and the output says so. A signature with more than one time stamp is an error, and the output then gives no time.
- The message of the signature must have no copy of the claim.
- The description of an assertion can have a salt, because the claim has its digest. A salt in the description of a different box is an error.
- A map with two equal keys is not valid, because two programs can read different values from it.
- Only a later manifest can remove an assertion. It cannot remove the actions or a digest of the file.
- When a file has more than one manifest store, for example a PDF file with two revisions, the plugin reads the last one and gives a warning. Two stores in one place are an error.

The plugin does not verify the value of the signature, and does not decide if the signer is trusted. The output says so in each document.

## Audit trails and privilege logs

This format is a format of Weavon. A file is one JSON object with the lists `events` and `privilege_log`, or NDJSON, which has one JSON object on each line.

```json
{"time":"2026-12-22T08:30:00Z","actor":"weavon","action":"redact","object":"memo.docx","before":"v1","after":"v2"}
{"control_number":"ABC0000004","date":"2026-03-02","author":"A. Byron","basis":"Attorney-client","description":"Email that asks for legal advice","prev":"5f0c…"}
```

| Object | Keys |
| --- | --- |
| An event has the key `action`. | `time`, `actor`, `action`, `object`, `detail`, `before`, `after` |
| An entry of a privilege log has the key `basis`. | `control_number`, `date`, `type`, `author`, `recipients`, `basis`, `treatment`, `description` |

In NDJSON, `prev` is the SHA-256 digest of the line before, without its line end. The digests make a chain, so a change of a line, or a line that a person removed, gives an error. The chain does not show a line that a person removed from the end. The plugin also checks the order of the times, and compares `before` with the last `after` of the same object.

## Builders

The interface has only readers, so `weavon` cannot call these functions. They are ready for a writer interface and for other Rust programs.

| Function | Output |
| --- | --- |
| `discovery::production::Production::build` | the Bates numbers of the pages, a Concordance file, and an Opticon file |
| `discovery::edrm::Package::to_xml` | an EDRM XML file |
| `bagit::BagBuilder::zip` | a bag of BagIt 1.0 in a ZIP archive |
| `preservation::premis::Premis::to_xml`, `preservation::mets::Mets::to_xml` | PREMIS 3.0 and METS files |
| `c2pa::ManifestBuilder::build` | a manifest store. The caller gives the certificates and a function that signs. |
| `audit::to_ndjson` | an audit trail with a chain |
| `spacing::Fingerprint::steps` | small changes of the word spaces that identify the recipient of a copy |

The same input gives the same bytes, because the functions use no clock and no random numbers.

`spacing::trace` finds the recipient of a copy from its measured word spaces. In each pair of spaces, one becomes wider and the other one becomes narrower, so the line keeps its width. The text does not change, and the fingerprint adds no character.

## Statuses

The status of `weavon_plugin_run` is 0 for success, or the status of the `Failure`.

| `Failure` | Status | Meaning |
| --- | --- | --- |
| `UnknownFormat` | 1 | The input is in no format of the plugin. |
| `Malformed` | 2 | The input breaks a rule of its format, and the plugin cannot read it. |
| `Limit` | 3 | The input passes a cap of the plugin. |
| `Input` | 4 | The host refused a read. |
| `Output` | 5 | The host refused a write. |
| `Encrypted` | 6 | An entry of the ZIP archive is encrypted. |

## Caps

An input that passes a cap ends with the failure `Limit`.

| Cap | Constant |
| --- | --- |
| Rows of all tables, and documents, images, events, and lines of a manifest | `MAX_ROWS` in `src/lib.rs` |
| Size of a text file | `MAX_TEXT_BYTES` in `src/lib.rs` |
| Size and depth of an XML file | `MAX_XML_BYTES` and `MAX_DEPTH` in `weavon-plugin-kit/src/xml.rs` |
| Fields of a Concordance file | `MAX_FIELDS` in `src/discovery/concordance.rs` |
| Files of a bag, and size of a manifest and of a compressed tar archive | the constants in `src/bagit/source.rs` |
| Steps of a bag that give no output | `Budget::plugin` in `src/digest.rs` |
| Size of a manifest store, and segments, chunks, tags, and boxes of an image or a video | the constants in `src/c2pa/container.rs` |
| Places in a PDF file with the type of a manifest store | `MAX_MATCHES` in `src/c2pa/scan.rs` |
| Boxes and values of a manifest store | `MAX_PARSE_UNITS` in `src/c2pa/page.rs` |
| Depth of JUMBF boxes and of CBOR values | `MAX_DEPTH` in `src/c2pa/jumbf.rs` and in `src/c2pa/cbor.rs` |
| JSON values of a C2PA assertion | `MAX_JSON_VALUES` in `src/c2pa/store.rs` |
| Steps to read and to write Content Credentials | `Budget::credentials` in `src/digest.rs` |
| JSON values of an audit trail, or of one line of a trail with an event on each line | `MAX_VALUES` in `src/audit/mod.rs` |

## Fuel

The plugin asks the host for its fuel before each step, and a file that needs more fuel than the limit of the host ends with `Limit`. `weavon` sets a limit of 500 million, and `weavon --sandbox` sets the restricted limit of 25 million. The default limit of the Rust library `weavon_wasm_filter` is 50 million. The fuel usually sets the largest file before the other caps.

| Content | Fuel | `weavon --sandbox`, 25 million | `weavon`, 500 million |
| --- | --- | --- | --- |
| Concordance document with 8 fields | approximately 46,000 | 515 | 10,400 |
| Concordance document with 20 fields | approximately 130,000 | 175 | 3,700 |
| Opticon page image | approximately 19,600 | 1,170 | 24,300 |
| EDRM document with 3 tags and 2 files | approximately 200,000 | 118 | 2,400 |
| PREMIS event with an outcome and no detail | approximately 53,000 | 440 | 8,300 |
| METS file with a page | approximately 64,000 | 370 | 7,400 |
| Audit trail event | approximately 42,000 | 560 | 11,500 |
| File of a bag with one manifest, without the digest | approximately 37,000 | 650 | 12,800 |
| File of a bag with approximately 2,000 letters and a SHA-256 digest | approximately 305,000 | 65 | 1,300 |
| C2PA manifest with its signature and no assertion | approximately 110,000 to 120,000 | 190 | 1,100 |
| C2PA assertion that the claim does not name | approximately 13,000 to 20,000 | 650 | 11,000 |
| One byte of a SHA-512 or SHA-384 digest | approximately 85 | 218,000 | 4,100,000 |
| One byte of a SHA-256 digest | approximately 130 | 150,000 | 3,000,000 |
| One byte of text in a tar archive with gzip compression, before the compression | approximately 16 | 1,300,000 | 4,100,000 |
| One byte of a PDF file, to find the manifest store | approximately 2 | 9,500,000 | 180,000,000 |

Each number is the largest input that converts, and all its parts have the same simple content. The number for a digest is the length of one file of a bag whose digests have all their checks. A tar archive with gzip compression also has the cap `MAX_TAR_IN_MEMORY_BYTES`.

The plugin reads the fuel limit of the host at the start of the run, and the budget of the run (`Budget::plugin` in `src/digest.rs`) scales with this limit. A digest that does not fit in the budget, or in the fuel that is left, gets the result `not checked`.

The steps of a bag that give no output also use the budget. Examples are a folder, a line that a manifest repeats, and the decompression of a tar archive. The run ends with `Limit` when a step does not fit. The plugin also asks the host for the fuel that is left before it reads a file, a record, or an XML document, and before it writes a row. So a file that is too large ends with `Limit`.

The plugin counts the fuel of an XML document before the parse, from its tags, attributes, namespace declarations, and entities. After the parse, each step that reads or checks a part of the document asks the host for its own fuel. The parser compares a prefix with all prefixes of the document, so a file with thousands of different prefixes can end with `Limit`.

A file with Content Credentials has a different budget (`Budget::credentials`). It has the measured fuel of each box, value, key, certificate, manifest, assertion, and result. The run ends with `Limit` when these steps do not fit. The digest of a short assertion has priority over the digest of a picture.

The release profile builds this module for speed (`opt-level = 3`).

## Not read

- The text files and the images that a load file names.
- C2PA manifests with compression, and a manifest store in a compressed PDF stream.
- The update manifests of an MP4, HEIC, or AVIF file, which are in a second manifest store.
- File digests of the types `c2pa.hash.bmff`, `c2pa.hash.boxes`, and `c2pa.hash.collection.data`.
- METS parts in other files (`mdRef`), and descriptions that are not Dublin Core.
- Bags with SHA-3 or BLAKE digests. The output names each manifest that the plugin does not check.
