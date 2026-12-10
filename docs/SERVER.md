# HTTP and CGI server

Weavon includes a zero-dependency HTTP/1.1 and CGI conversion server in the `weavon-server` crate. You can run it as a drop-in replacement for `pandoc-server` and `pandoc-server.cgi`, or run `weavon server` to enable raw-byte REST routes, health checks, and Prometheus metrics on the same port.

## Modes and startup

Start the server in one of three ways depending on the compatibility behaviour you need.

```sh
# Native mode, serving pandoc-server routes plus /v1/*, /healthz, and /metrics
weavon server --port 3030 --timeout 10

# Strict Pandoc 3.14 compat mode over HTTP
pandoc-server --port 3030 --timeout 2

# Strict Pandoc 3.14 compat mode over CGI
pandoc-server.cgi
```

You can also pass `--compat=pandoc` to `weavon server` to disable the native routes while keeping the `weavon` binary name.

Native mode listens on `127.0.0.1`, so only the local computer can connect. Compat mode keeps the <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> behaviour and listens on all network interfaces (`0.0.0.0`).

| Option | Default | Meaning |
| --- | --- | --- |
| `-p NUMBER`, `--port=NUMBER` | `3030` | TCP port. Passing `0` picks an ephemeral port. |
| `-t NUMBER`, `--timeout=NUMBER` | `2` | Per-request conversion deadline in seconds. |
| `--host=ADDR`, `--bind=ADDR` | `127.0.0.1` | Native mode only. Local address to listen on. Use `--host 0.0.0.0` in a container or to accept connections from the network. |
| `-h`, `--help` | | Print usage text and exit. |
| `-v`, `--version` | | Print version text and exit. |

## Endpoints

Compat mode serves the <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> HTTP and CGI interface. In the full server matrix recorded for <!-- facts:history-start -->v0.2.0<!-- facts:history-end -->, <!-- fact:server_matrix_of -->67,813 of 67,828<!-- /fact --> units match <!-- facts:history-start -->Pandoc 3.13<!-- facts:history-end --> (<!-- fact:server_matrix_pct -->99.98%<!-- /fact -->), and the other <!-- fact:server_deliberate -->15<!-- /fact --> units are deliberate differences documented in [ISSUES.md](ISSUES.md) (`I-JSON-01`, `I-SERVER-04`, and `I-CLI-09`), with <!-- fact:server_groups_of -->25 of 25<!-- /fact --> parity groups equal over both HTTP and CGI and <!-- fact:server_contracts_of -->120 of 120<!-- /fact --> contract cases passing.

| Route | Mode | Behaviour |
| --- | --- | --- |
| `POST /` | Compat and native | Single conversion using the `pandoc-server` JSON request and response schema. |
| `POST /batch` | Compat and native | Batch conversion using the `pandoc-server` JSON array schema. |
| `GET /version` | Compat and native | Version string matching the active mode. |
| `POST /v1/convert` | Native only | Accepts raw input bytes and returns raw output bytes with no JSON or Base64 wrapper. Supports `to=pdf` via the embedded PDF engine. |
| `POST /v1/diff` | Native only | Accepts a JSON request body (`{"old": "...", "new": "...", "to": "html"}`, plus optional `old_from`, `new_from`, `author`, and `date`) and returns DOCX tracked changes, PDF redlines, HTML, CriticMarkup, Markdown, or JSON directly. |
| `POST /v1/chunk` | Native only | Splits an uploaded document into JSON Lines chunks for retrieval pipelines. |
| `POST /v1/lint` | Native only | Checks accessibility and DocOps rules and returns human text, JSON, or SARIF 2.1.0. |
| `GET /healthz` | Native only | Lightweight readiness probe returning HTTP 200. |
| `GET /metrics` | Native only | Prometheus counters (`weavon_requests_total`, `weavon_conversions_total`, `weavon_errors_total`, `weavon_timeouts_total`, and `weavon_in_flight`). |

```sh
curl --data-binary @paper.md "http://localhost:3030/v1/convert?to=pdf" -o paper.pdf
curl -X POST http://localhost:3030/v1/diff \
  -H "Content-Type: application/json" \
  -d '{"old": "Hello world.", "new": "Hello Weavon.", "to": "html"}'
curl -s http://localhost:3030/healthz
curl -s http://localhost:3030/metrics
```

## Limits and cancellation

Each request runs with a cooperative `CancelToken` tied to the `--timeout` deadline and server shutdown. Default byte limits cap incoming request bodies at 16 MiB and outgoing response bodies at 32 MiB. Readers enforce nesting depth, input size, table size, and archive expansion limits so hostile uploads return an error instead of exhausting memory. The XML trees of one document can use 16 MiB of memory, summed over all parts of a package.

`weavon mcp` serves the files of one user on the same computer, so it uses a different limit profile. The largest input document is 64 MiB, for a file path and for inline input, and `--max-input MIB` changes it. A message can be 6 times the input limit and 1 MiB, so it holds an inline document of the largest size. A larger message gets an error reply, and the session goes on. A response can be 12 times the input limit and 1 MiB, so it holds an output of the largest size. The output can be 2 times as large as the input limit, and a package such as a DOCX file can unpack to 4 times as large. Its XML trees can also use 4 times the input limit in memory. A package that unpacks past its limit is refused before Weavon inflates it.

## Production deployment and panic profiles

Choose the build profile that fits how you operate `weavon server` in production.

- **Supervisor fail-fast (`--profile dist`).** The prebuilt `dist` CLI binary and the published `ghcr.io/weavon/weavon` container image are compiled with `panic = "abort"` (giving an <!-- fact:binary_size_mb -->8.98 MB<!-- /fact --> shipped macOS ARM64 binary at <!-- fact:binary_size_bytes -->8,979,200 bytes<!-- /fact -->). On an unexpected internal error, the panic hook prints a diagnostic and exits with code 62. Run the `dist` binary or `ghcr.io/weavon/weavon` with `--restart` or behind a process supervisor such as `systemd` or Kubernetes so any fatal internal error restarts a fresh worker immediately.
- **In-process HTTP 500 recovery (`--profile dist-lib` or `--release`).** If you want worker threads to catch an unexpected panic in process with `catch_unwind` and return HTTP 500 without restarting the server process, build `weavon-cli` with `--profile dist-lib` or `--release`, or build the Docker image from source with `docker build --build-arg WEAVON_SOURCE=source .`, which keeps `panic = "unwind"`.

```sh
# Size-optimized server binary with panic = "unwind" for in-process HTTP 500 recovery
cargo build --profile dist-lib -p weavon-cli --bin weavon
```

The same distinction applies to library embedding. The C ABI (`weavon-c`), Python bindings (`bindings/python`), and source-built Docker images (`docker build --build-arg WEAVON_SOURCE=source .`) use `dist-lib` (or `release`) with `panic = "unwind"` so an unexpected panic never aborts the host process. The Node bindings (`bindings/node`) and Vite plugin run the `dist` WebAssembly module, where a panic traps inside the WebAssembly instance while the Node process continues, and the Vite plugin resets automatically.
