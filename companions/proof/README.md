# Proof companion

The binary reads companion-ipc-v1 on stdin and writes framed replies on
stdout. The library exposes `serve`, `pins`, `produce`, `replay`, `Batch::check`
and `Batch::report`. The host verifies the installed executable before it shares document bytes.
It also enforces the wall clock deadline.

## Request

Send the 12-byte length prefix, hello and job headers described in the
[press protocol](../press/README.md#protocol).
Proof advertises `pdf.glyphs` when it has a configuration, and no operation
without one. The job metadata contains `policy_sha256`, `references_sha256`
and `transcript_bytes`. The job takes up to 256 MiB of PDF and transcript
bytes together and allows up to 32 MiB of output.

The service checks the header before it requests the body. The body length
counts toward the byte grant. An unadvertised operation returns `unsupported`
even when the length exceeds the grant or the 256 MiB limit. Buffered stdin
can read ahead while fetching the header.

| Job | Answer | What happens to the body |
| --- | --- | --- |
| Accepted | `done`, or `fail` with a reason | It is read into memory. |
| Rejected at the header, and the body fits both limits | `fail` | It passes through a 16 KiB block, and the next job starts. |
| The body exceeds the grant or 256 MiB | `fail` with `limit` for an advertised operation, otherwise `unsupported` | The service closes the connection without draining the body. |
| The header is malformed | None | It stays unread, and the service exits with code 2. |

The host appends strictly increasing records keyed by the SHA-256 of the
coded Brotli stage. Each record carries a 32-byte key, a 4-byte little
endian length and the decoded bytes. The host must obtain a fresh
transcript from verified press on replay. Proof independently decodes and
compares each used stage without calling another process. Missing,
substituted and unused records fail the job.

## Reference inputs

The launcher sets `WEAVON_PROOF_CONFIG` to a trusted JSON object. The library
accepts the same configuration. Use `pins` to derive both header digests.

* `normalization` is a string containing the exact JSON policy. The
  `support` object specifies `distance` and `margin`. The `discrepancy`
  object specifies `distance`, `rival`, `margin`, `next` and `family`.
  Distances are integer thousandths.
* `references` is an array sorted by unique `reference_id`. Each row gives
  a `reference_id`, `class`, `family`, `text` and `outline`. An outline string
  holds a JSON array of closed contours. Each contour starts with a point.
  Later entries contain two coordinates for a line, four for a quadratic
  curve or six for a cubic curve. The reference manifest replaces each
  outline with its SHA-256 digest.
* Optional `adapters` maps font program SHA-256 digests to tables of
  decimal glyph IDs and outline strings. Use an adapter only when the host can
  pin the program and extract the shapes independently of the text map.
  The reader handles bare CFF and simple TrueType directly.

## Evidence and replay

The reply contains an RFC 7 v1.1 `certificate`, its `weavon.glyph_evidence`
v1.0 artifact, the text show `inventory` and separate `findings`. Preserve
the bytes of each JSON value when verifying its digest. The profile is
`pdf.glyph-v1`. Findings do not form a verdict in the certificate.

### Reading the PDF

The reader follows classic cross-reference tables, cross-reference streams
with hybrid tables and previous revisions. It resolves compressed objects, indirect lengths,
inherited resources, inline font dictionaries and nested Form XObjects. Any value
of a dictionary can be a reference, and a missing object is null. PDF readers
disagree about a key with two values, so the reader refuses a document that needs one.
The reader takes unfiltered, Flate and Brotli streams. Both filters support PNG and TIFF
predictors. The reader follows PDF viewers in three cases. It ignores the checksum of a
Flate stream, it accepts an empty Flate stream, and it skips a graphics state or an object
that the resources do not define.

Text hidden by mode 3, clip-only mode 7 or zero paint opacity is excluded. So is
text on a layer that is off when the document opens. The reader evaluates the
groups, the membership policies and the visibility expressions of optional content.
It starts with the default configuration's `/BaseState`, `/ON` and `/OFF` entries.
For the interactive opening view, it then applies `/AS` rules with `/Event /View`
and exactly `/Category [/View]`. Each listed group's `/Usage /View /ViewState`
overrides its initial state with `/ON` or `/OFF`. An unknown or missing state leaves
the group unchanged. A missing or null `/OCGs` list selects no groups. The reader
skips missing groups, missing or other categories, print and export events, and
later user actions.

A Flate content stream passes through a buffer in pieces of 64 KiB, so a large
drawing can pass through without a full decoded copy. For inline images, the
reader counts padded rows of unfiltered samples when it knows their size.
The first filter in decoding order sets the boundary for ASCII85, ASCIIHex,
Flate, RunLength, LZW and JPEG. For JPEG (`/DCT` or `/DCTDecode`), the reader
follows marker segments and scans through the end-of-image marker.
A declared length in `/L` must match the measured length. For JPEG only,
`/L` can also count whitespace after the end marker. The reader expects
`EI` after the image and any whitespace.

Viewers can stop at the last block of a sequential JPEG with one scan.
The reader rejects any `EI` between that block and the end marker.
For progressive JPEGs and JPEGs with several scans, it checks the headers
and counts the restart markers of each scan through the end marker. If a
restart marker is missing or out of order, or if the reader cannot confirm
the image size, colour space, tables or scan layout, it rejects any `EI` in
the JPEG.

For RunLength or Flate alone, the reader counts the sample bytes when it
knows the row size, height and device colour space. For RunLength, it rejects
`EI` in the encoded bytes after the last required sample when the stream
produces extra samples. For Flate, it rejects `EI` in all compressed bytes
after the last required sample up to the checksum, including trailing blocks
that emit no output.

If the reader cannot measure the image, it rejects any `EI` within the bytes
that `/L` declares. Without `/L`, it stops at the first `EI`. Whitespace must
precede it, and the reader must recognize the next operator after any operands.
A missing end or an unmeasured image inside an open text object gives `invalid`,
as do duplicate dictionary keys and aliases. For ASCII85, ASCIIHex, LZW,
chained filters, Flate with a predictor outside 1, 2 and 10 through 15, and
streams with a resource colour space, the reader measures to the outer filter
end and does not check for `EI` inside surplus encoded bytes after the last
required sample.

The font path reads Type 1, TrueType simple and composite outlines, and
bare CFF through an in-memory font adapter. It supports Identity-H and
Identity-V with CIDFontType0 or CIDFontType2. The font encoding and CID
map select the outline independently of the Unicode claim. The reader
decodes UTF-16BE character and range mappings including surrogate pairs
and array destinations. A glyph can represent several characters.

A code of a simple font that the ToUnicode stream leaves out gets its text
from its glyph name, as section 9.10.2 of ISO 32000-1 describes. The names come
from `/Encoding`, from its `/Differences`, or from the built-in encoding of the
Type 1 or CFF program. A TrueType font without `/Encoding` names its glyphs itself. A
code with an empty text in the stream gets its text the same way. The Adobe Glyph List and
the ZapfDingbats list turn a name into text.

A composite font for Chinese, Japanese or Korean can use one of the five character
collections of Adobe. The collection then gives the text of a code that the stream leaves
out.

A glyph that the service cannot compare has the reason `unsupported_program` in the
evidence. Examples are the glyphs of a damaged font and hairlines, which are thinner than
half a pixel of a comparison. If every sample misses, the reader reports
`empty_outline` only for absent, collapsed or cancelling contours.

### Findings

| Rule | A finding means | No finding |
| --- | --- | --- |
| `unmapped_visible_glyph` | A drawn glyph has no text. | Repeated leaders, and glyphs whose text `/ActualText` gives. |
| `multi_char_expansion` | One glyph has four or more letters. | Unicode decompositions, emoji sequences, and Arabic words. A syllable of an Indic script is one letter. |
| `ink_text_polarity_mismatch` | A letter has no ink, or a space or a control character has ink. | Invisible characters without ink such as U+2060. A soft hyphen, a private code or an emoji may have ink or not. A blank text that `/ActualText` replaces. |
| `duplicate_outline_divergent_mapping` | One drawing has two different texts. | Characters that fonts draw alike, a letter and its capital, presentation forms, reordered glyphs of one syllable, mirrored pairs on pages with right-to-left text, and `\|` with a dash on pages with vertical or East Asian text. |
| `glyph_mapping_discrepancy` | The drawing matches a different character than the text. | Ambiguous matches, a capital drawn for its small letter, a mirrored pair as above, a slash like a slanted bar, and a dash like a bar on pages with vertical or East Asian text. |

`/ActualText` counts only for a glyph without a visible text of its own. The service
does not compare the replacement with the drawing.

`src/lookalikes.txt` lists the characters that fonts draw alike. A pair counts when at
least two font families give both characters the same outline. Italic `п` and `n` are
one example. The families that stand in for missing fonts, such as Noto and DejaVu,
count alone. ASCII pairs never count, so 0 and O stay different. Neither does a letter
that a font draws without its mark, such as `ạ` as `a`. A letter and its capital also
share a drawing, because small capitals draw `m` as `M`.

Five of the 2,780 surveyed fonts draw two different ASCII characters alike, for example
`l` and `|` in Marker Felt. A document that uses both characters of such a font gets a
finding.

A right-to-left letter on a page allows Unicode mirror pairs on that page.
The reader allows turned strokes on pages with Identity-V text or an East Asian
or Mongolian letter. The letter and the punctuation can be in separate text
operators. A symbol alone gives no direction.

A shaper reorders the glyphs of an Indic syllable. A glyph may therefore have
any text of its own syllable, which `src/clusters.tsv` delimits. For each outline,
the reader compares distinct readings in order of frequency, most common first.
The first use breaks a tie. A reading must agree with a remaining alternative
of each accepted reading. The reader reports the first occurrence of each
conflicting reading. Two letters can each resemble a third letter and still
conflict with each other.

### Measuring and checking

Each visible occurrence counts, including empty outlines, unsupported
programs and Type 3 text. The producer caches distinct outlines and
compares each with the reference set using fixed-point 64 by 64 rasters.
It rounds `(45J + 35C + 15T + 5A) / 100` half up. Ambiguous matches
abstain. The producer draws 128 source outlines at once, and at most 512 in a
document with many of them. A batch keeps a bounded cache of distance rows keyed by catalogue and outline.
Changing a Unicode claim always triggers a new decision.

The checker rereads the PDF and compares every occurrence in order.
Small cold jobs use the full certificate for independent pixel replay.
For larger or warm jobs it checks one representative per distinct
outline and text, separating decisive and abstaining decisions. The
independent checker redraws new rows in windows of 96 to 512 drawings with 48
references. A group of more than 1,200 drawings uses 512 with 125. The checker
recomputes the arithmetic for cached rows. It also
checks each reason for a glyph without an outline. The service counts every
occurrence in the reply. Public `replay` rebuilds the canonical bundle with a
fresh cache and compares all its bytes.

`Batch::report` takes the body and drops it before the measurement, unless the
document is small. The report writes its evidence and its inventory directly to
the output, so neither is in memory as a whole. `Batch::check` and `produce`
return a complete `Bundle`.

The host must handle documents outside this reader's scope. These are encrypted
files, nonzero in-use generations, custom composite encoding CMaps and documents
with more than 262,144 shown glyphs. A document with about 2,000 distinct
outlines can use up the largest grant.

RFC 7 v1.1 defines the digest binding and the order of records in a JSONL stream.

## Checks

Run `cargo +1.88.0 test --release` and `cargo test --release`. The fixtures
generate PDF objects, character maps and outlines in memory. The directed digit
test checks each ordered swap separately. The repeated-use test measures
coverage over all occurrences in one document. The tests also change a
distance and rebind its digest before checking that pixel replay fails.

Set `SERVICE_FIXTURES` to an existing scratch directory before running
`cargo test` to capture the framed reply alongside the
[Press fixtures](../press/README.md#verification).

## Data sources

| Source | Files under `src` |
| --- | --- |
| Unicode Character Database 17.0.0 | `decompositions.txt`, `forms.tsv`, `ink.tsv`, `clusters.tsv`, `mirrors.tsv` |
| Adobe Glyph List, `Symbol.afm` and `ZapfDingbats.afm` | `font/names.txt`, `font/glyphs.tsv`, `font/dingbats.tsv` |
| [Adobe mapping resources](https://github.com/adobe-type-tools/mapping-resources-pdf/tree/2dd5e53fb74a01718b9dfd448a0d1cce6fff2aa5) | `font/cids.tsv`, `font/expansions.txt` |
| Outline comparisons across 2,780 fonts | `lookalikes.txt` |

See the [Unicode data terms](UNICODE-LICENSE.txt) and the [notice](NOTICE.md).

## Qualification

[Service tests](tests/service.rs) cover inline images, hairlines and optional
content view rules under `/AS`. The suite also checks directed digit swaps,
changed character maps and [structural controls](tests/report110.rs).
