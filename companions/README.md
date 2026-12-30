# Weavon companions

Press and Proof are private executables with their own workspace and lockfile.
Only the host starts them. Both services use the root copies of the libraries
they need. The main workspace excludes this directory.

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
the advertised operations from stdout. The protocol version and the
`0.4.0` service handshake are independent of the root package version.

Each frame starts with a little-endian 32-bit JSON header length and
64-bit body length. The header occupies 1 to 4,096 bytes. Job IDs start
at 1 and increase by one. Each job has byte, step, depth, output and
time grants. An operation failure ends the session. Discard any partial
frame and the results of a cancelled process.

* Press decodes a coded stream with `pdf.brotli`. For `invoice.xml`, supply
  an invoice descriptor and send the bound closure records with the XML.
  The host supplies the publisher data separately.
* Set `extended` to `true` to enable `pdf.brotli.decode`, `xlsx.calculate`,
  `current.consolidate`, `chart.extract`, `extract.chart`, `report.rollover`
  and `update.rollover`. The descriptor also enables `invoice.validate` in
  this mode.
* Proof requires pinned policy and reference data for `pdf.glyphs`. The host
  supplies any required Press transcript and regenerates it for replay.

The host can pass a decoder to `CosDoc::decode_stream_with_brotli`.
Reuse one remaining byte grant for the document. Send only the coded stage
and enforce the supplied cap on each response, including cached responses.
COS resolves the object and filter chain, applies the predictor and decodes
the remaining filters. See the [Press](press/NOTICE.md) and
[Proof](proof/NOTICE.md) notices when packaging the binaries.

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
