# Press companion

The binary reads companion-ipc-v1 frames on stdin and writes frames on stdout.
The library exposes `serve`, `transcript`, invoice validation and replay, and `verify_calculation`.
Jobs read their input from the request. Only the living document operations
open a project on disk. The launcher selects that directory.

## Protocol

The host verifies the installation, including the signature, version,
generation, executable digest and revocation status, before it sends data.
It enforces the wall clock deadline and the total document grant. Press
checks each job before returning its result.

Send a 4-byte header length and an 8-byte body length in little endian order.
The header contains 1 to 4096 bytes of UTF-8 JSON. The body follows it.
Send a hello with an empty body.

```json
{"t":"hello","core":"0.4.0","protocol":"companion-ipc-v1"}
```

Wait for `ready`. Job IDs start at 1 and increase by one. A job has exactly
these header fields. The sample body is one coded stage.

```json
{"t":"job","id":1,"op":"pdf.brotli","max_out":4096,"bytes":1048576,"steps":1000000,"depth":16,"ms":1000,"meta":{}}
```

For host sessions, add an `ops` object to the hello, for example
`"ops":{"pdf.brotli":1}`. Press returns exactly those operations and schema
versions in `ready` or rejects the hello. Add `"schema":1` to each job.
The [shared protocol](../README.md#service-contract) describes the reply.

Press checks the header before it reads the body. The answer depends on what
is wrong.

| Problem | Answer |
| --- | --- |
| A malformed frame or job header, a wrong ID, a zero grant or a body that ends early | Press closes the pipe with exit status 2 and sends no reply. |
| An operation that is not in the ready list | `fail` with `unsupported` |
| Wrong metadata | `fail` with `invalid`. An invoice job with the right `version` gets an incomplete report instead. |
| A body above `bytes` or above the cap of the operation, an exhausted grant, or an invoice job with `max_out` above 8 MiB | `fail` with `limit` |

A `fail` frame ends the session. Press can send it while the rest of the body
is still in the pipe. If a write fails, stop writing and read the reply.

`bytes` pays for the body, the working memory and the result. `bytes_used`
reports the sum. `ms` starts when the header arrives and includes the time to
read the body. The body cap is 256 MiB for `pdf.brotli.decode` and for
invoices. It is 16 MiB for `pdf.brotli`, `xlsx.calculate` and charts, and
1 MiB for the other operations.

Press advertises `pdf.brotli` by default. An authenticated invoice descriptor
enables `invoice.xml`. The launcher can
enable the extra names by setting `WEAVON_PRESS_CONFIG` to a JSON object with
`"extended":true`. Supply the same object to the library as the third argument
of `serve`. Standalone extensions use `"version":1` in `meta`, except for
living document jobs. Negotiated jobs use the top-level schema instead.

## PDF stages

`pdf.brotli` takes one coded stream with empty metadata. Set `max_out` to the
remaining use-site allowance, including the original stream expansion limit.
The reply body is the decoded stream. The service caps the window at 24 bits.

`pdf.brotli.decode` takes `transcript_bytes`, `window_bits` and `remaining`.
The primary body is an array of uses with `key`, `original_len` and `decoded_cap`.
A suffix of exactly `transcript_bytes` contains each distinct coded stage once.
Each record has the raw 32-byte SHA-256 of the coded stage, a 4-byte little
endian length, and the stage bytes. Keys strictly increase. Each key in the
plan uses lowercase hex. The reply contains records with the same keys and
decoded bytes. Charge the entire output of every use against `remaining`.
The suffix overhead counts against `max_out`. No entry survives a job.
The output of a stage can take half of the `bytes` that remain when its
decoding starts. The decoder gets the rest.

## Invoices

The launcher supplies the authenticated descriptor in `WEAVON_PRESS_CONFIG.invoice`.
The descriptor has `scenario`, `edition`, `profile`, `syntax`, `published`,
`applies_from`, `policy_date`, `engine_build`, `closure_sha256`, `closure_bytes`
and `stages`. Use the exact edition metadata from `weavon-einvoice-eval`.
The first stage specifies an XSD `member`. Each later stage specifies a
Schematron `member` and `phase`. Only the host can authenticate the descriptor.
A job cannot select its own trust anchor.

`invoice.xml` takes `scenario`, `closure_sha256` and `closure_bytes` in metadata.
The body contains up to 16 MiB of XML and the signed closure. The closure
contains digest records in the PDF record format. Each key hashes the
unchanged member. The manifest record hashes to `closure_sha256` and maps
relative names to lowercase digests. Count all record headers in
`closure_bytes`. The job must match the authenticated descriptor.

`invoice.validate` also requires `outer_bytes`, `xmp_bytes` and
`binding_sha256`. Prepend the original container and XMP packet to the
standard body, in that order. Use two zero lengths for a standalone
invoice. The host computes `invoice_binding_sha256` before transmission.
Hash these fields together in order.

1. The ASCII string `weavon-invoice-v1` and one zero byte.
2. The raw SHA-256 of the exact UTF-8 configuration string.
3. The outer and XMP lengths as two little-endian unsigned 64-bit integers.
4. The complete body, including the closure and its record headers.

Send the lowercase hex digest. Use the authenticated engine digest in
the configuration. The binding detects stale inputs. It does not authenticate
an untrusted launcher. Call `verify_invoice_response` with the host's original
inputs before relying on a completed report. It replays the evaluation and
compares the exact wire bytes, including all outcomes and finding groups.

The service uses CEN 1.3.17 with UBL 2.1 Invoice, CreditNote or CII D16B.
XRechnung 3.0.2 uses the KoSIT configuration of 2026-08-31, CEN 1.3.16,
Schematron 2.6.0 and validator reference 1.6.3. CII-SR-465 and 466 are
errors. CII-SR-475 and 476 are information. Factur-X 1.10 and ZUGFeRD
2.6 use CII D25A-1 for MINIMUM, BASIC WL, BASIC, EN 16931 and EXTENDED.
The policy field changes from `unpublished` to `published` on 2026-12-08
and to `applicable` on 2027-01-04 for these two editions.

Reports separate errors, warnings and information. Wire reports give rule
IDs and locations. The typed API also retains messages. An XMP discrepancy
rejects the invoice with `FX-PROFILE-MISMATCH`. Unsafe XML or an XML
length over 16 MiB returns incomplete `E_XML_UNSAFE`. A stale binding, changed
closure or premature policy date returns incomplete `E_FOR_UPSTREAM_MISMATCH`.
Press checks the metadata, the binding and the policy date before the XML
length. It discards an oversized body, or a body with wrong metadata, in
blocks of 16 KiB. The session then accepts the next job. Both invoice
operations follow these rules.

The tests use generated XML, schemas and rules.

## Workbook calculation

Standalone `xlsx.calculate` uses `request_sha256` in metadata. A negotiated
job uses `changes_sha256` and the matching `date_system`. The digest binds the
exact JSON body, including the revision, date system, limits and changed
cells. Sheet indices start at zero. Use canonical A1 coordinates. A cell
has exactly one of `formula` or `value`. Values can be numbers, text, booleans,
null or an object with an Excel `error` code.

```json
{
  "revision": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "date_system": 1900,
  "sheets": ["Data"],
  "cells": [{"sheet":0,"cell":"A1","value":2},{"sheet":0,"cell":"B1","formula":"A1*3"}],
  "changed": [{"sheet":0,"cell":"B1"}],
  "limits": {"formula_steps":10000,"total_steps":50000,"depth":32,"array_cells":1000,"text_bytes":65536}
}
```

The reply lists typed results or refusals in request order. A budget refusal
names the exhausted limit. `text_bytes` limits the total text that all
formulas produce, including the changed cells. `verify_calculation` repeats
calculation on the bound body and compares every byte of the reply.

## Additional operations

* `current.consolidate` accepts a single quoted replacement. Supply `text`,
  `clause`, `section`, `find`, `replace`, `effective` and `as_of`. For a
  sequence, supply `text`, `as_of` and an `amendments` array with 1 to 32
  entries. Each entry needs `number`, `clause`, `section`, `find`, `replace`
  and `effective`. Press checks the given order and the date of each change.
  A blocked chain returns no consolidated text. Negotiated jobs also supply
  the same `as_of` date in metadata.
* `chart.extract` and `extract.chart` accept a single-page PDF. Include the
  page `width` and `height` in points in standalone metadata. Negotiated
  `chart.extract` uses a zero-based `panel` index and reads the page size
  from the PDF.
* `report.rollover` and `update.rollover` accept one dimensionless series.
  Supply a `label`, a chronological `history` of rows with `period`, `value`
  and `reported`, and a `current` row with `period` and `value`. Numbers are
  strings. Negotiated `report.rollover` also requires the current `period`
  and the SHA-256 digest of the body in `workbook_sha256`. Only the host
  can commit a proposed edit.

## Living documents

Use `living::initialize_with_nonce` to create a managed project in an empty
directory. Supply the initial files and a project nonce of 32 hex digits.
Set `extended` to true and add a `living` object to the launcher configuration.
It contains the absolute `root`, a `reviewer` and, for an approved change, the
`approval` token returned by the review. Press rejects unknown fields in this
object during the handshake. The reviewer must start with an ASCII letter or
digit. Use up to 128 ASCII letters, digits or characters from `_.:/-`.
A request cannot select another root.

For negotiated jobs, set `project_dir` in metadata to the configured root.
Include the same `reviewer` for every operation except `living.list`.

* `living.link` takes the project nonce in `project_nonce` and a JSON object
  of named bindings in the body.
* `living.list` returns bindings, file digests, the generation history and
  `workspace_tree_sha256`. The digest covers the compact JSON object mapping
  sorted document names to their SHA-256 digests.
* `living.update` takes `workspace_tree_sha256` and any configured `approval`.
  The body specifies a `cell`, its new `value` and optional `claims`.
  A stale workbook cache blocks publication with `E_STALE_WORKBOOK`.
* `living.remove` clears the bindings and preserves the documents. The host
  receives `{"removed":true,"links":{}}` in the result array.
* `living.undo` restores a prior generation as a new generation. Omit
  `target_generation` to undo the last remaining update in the journal.
  Each undo follows the history of the restored generation. Press returns
  `invalid` when no update remains. To select an earlier generation directly,
  set `target_generation`. Both generations must contain the same file names.
  A project without a journal requires an explicit target that changes a file.

Leave the body empty for list, remove and negotiated undo. Standalone jobs
use empty metadata, return the bindings alone for list, and take an optional
`generation` in the undo body.

## Verification

Run `cargo test --locked` in this directory. Set `SERVICE_FIXTURES` to an
empty directory to capture the synthetic requests, configurations and
expected replies. Follow the [installed tests](../README.md#installed-tests-on-macos)
to compare the binaries with those replies.
