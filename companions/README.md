# Weavon companions

Press and Proof are private executables with their own workspace and lockfile.
Only the host starts them. Both services use the root copies of the libraries
they need. The main workspace excludes this directory.
[`web-reflow`](web-reflow/README.md) is the WebAssembly engine of the PDF
editor on weavon.org.

## Build and test

From the repository root with a populated Cargo cache, run

```sh
cargo fmt --manifest-path companions/Cargo.toml --all -- --check
cargo check --manifest-path companions/Cargo.toml --locked --offline --workspace --all-targets
cargo clippy --manifest-path companions/Cargo.toml --locked --offline --workspace --all-targets -- -D warnings
cargo test --manifest-path companions/Cargo.toml --locked --offline --workspace
cargo build --manifest-path companions/Cargo.toml --locked --offline --profile dist \
  -p weavon-press-service -p weavon-proof-service --bins
python3 -I companions/tests/isolation.py
```

The isolation check resolves both workspaces and checks the CLI trees for
default and `next`. On Apple silicon, pass `--default PROGRAM MAP` and
`--next PROGRAM MAP` to inspect signed executables and their linker maps.

## Service contract

The host verifies each installed executable and its configuration before use.
It starts the verified absolute path, sets `WEAVON_PRESS_CONFIG` or
`WEAVON_PROOF_CONFIG` to the authenticated JSON, and owns cancellation and
the wall clock deadline. Send a `companion-ipc-v1` hello on stdin and read
the advertised operations from stdout. Both services accept cores `0.3.3` and
`0.4.0` and report service version `0.4.0`.

A standalone hello has three fields. The reply lists operation names
in an array. Hosts add an `ops` object that maps each requested operation
to its schema version. In this mode the service echoes the negotiated
map and requires a `schema` field on each job. The reply to `pdf.brotli`
contains the decoded bytes. Other host replies bind the result to the
operation name, schema and SHA-256 digest of the request body.

Each frame starts with a little-endian 32-bit JSON header length and
64-bit body length. The header occupies 1 to 4,096 bytes. Job IDs start
at 1 and increase by one. Each job has byte, step, depth, output and
time grants. A failed host job ends the session. Discard partial frames
and the results of a cancelled process.

* Press decodes a coded stream with `pdf.brotli`. For `invoice.xml`, supply
  an invoice descriptor and send the bound closure records with the XML.
  The host supplies the publisher data separately.
* Set `extended` to `true` to enable `pdf.brotli.decode`, `xlsx.calculate`,
  `current.consolidate`, `chart.extract`, `extract.chart`, `report.rollover`
  and `update.rollover`. The descriptor also enables `invoice.validate` in
  this mode. To edit a managed project, configure
  [living documents](press/README.md#living-documents) separately.
* Proof requires pinned policy and reference data for `pdf.glyphs`. The host
  supplies any required Press transcript and regenerates it for replay.

See the [Press protocol](press/README.md#protocol) and
[Proof request format](proof/README.md#request). Include the
[Press](press/NOTICE.md) and [Proof](proof/NOTICE.md) notices when packaging
the binaries.

## Installed tests on macOS

Use a fresh directory for the synthetic request and response pairs. Supply
the absolute installed paths and the SHA-256 digests of the approved builds.

```sh
SERVICE_FIXTURES="$fixtures" cargo test --manifest-path companions/Cargo.toml \
  --locked --offline -p weavon-press-service -p weavon-proof-service \
  --test service -- --test-threads=1
python3 -I companions/tests/installed/check.py "$fixtures" \
  --press "$press" "$press_sha256" --proof "$proof" "$proof_sha256"
```

The check compares every response byte, rejects an invalid handshake and
an unknown operation, and reports peak resident bytes for each process.
