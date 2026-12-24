# HTTP server and live preview

Weavon serves a local HTTP conversion API (`weavon server`) for raw-byte conversion, diff, chunking, linting, and Pandoc server compatibility, and serves a live-reloading document preview (`weavon preview`) with bidirectional scroll synchronization and PDF viewing.

## Sub-features

- `server-health-and-metrics` serves `GET /healthz` JSON status and `GET /metrics` Prometheus counters.
- `server-v1-routes` serves `POST /v1/convert` (HTML and embedded PDF), `POST /v1/diff`, `POST /v1/chunk`, and `POST /v1/lint`, plus JSON 404 errors for unknown `/v1/` paths.
- `server-pandoc-compat` serves Pandoc-compatible JSON conversion on `POST /`.
- `preview-html-sync` renders `/content` with a strict `script-src 'none'` CSP, exposes `/sourcemap`, accepts `POST /sync` and `POST /cursor`, and reflects cursor state on `GET /cursor`.
- `preview-live-reload` watches the source Markdown file and updates `/content` automatically after an edit.
- `preview-pdf` serves an embedded PDF at `/document.pdf` when launched with `--format pdf`.

## How to get to it (user POV)

- Start `weavon server --host 127.0.0.1 --port <port>` and send HTTP requests with `curl` or any HTTP client.
- Start `weavon preview FILE --port 0` (or `--format pdf`) and open the printed `http://127.0.0.1:<port>/` URL in a browser or query its HTTP endpoints.

## Driving it with verify-weavon

Preconditions:

- `.claude/skills/verify/scripts/verify-weavon doctor` reports the path and version of the `weavon` program that you built.
- `doctor` reports `"server": true`.
- No prior `drive-server` or `drive-preview-*` process is active in `--work-dir`.

- **Run HTTP server suite.** Execute `.claude/skills/verify/scripts/verify-weavon drive server`. The driver launches `weavon server` on a free loopback port, verifies `/healthz`, `/metrics`, `/v1/convert` (HTML and PDF), `/v1/diff`, `/v1/chunk`, `/v1/lint`, `POST /`, and `POST /v1/nonexistent` (404), then terminates the PID it started. All 10 checks report `PASS`.
- **Run live preview suite.** Execute `.claude/skills/verify/scripts/verify-weavon drive preview`. The driver launches `weavon preview` in HTML mode, checks `/content` and CSP headers, checks `/sourcemap`, exercises `POST /sync`, `POST /cursor`, and `GET /cursor`, edits `live.md` and waits for `/content` to contain `Live Two`, then launches PDF preview mode and checks `GET /document.pdf` for `%PDF-1.7`. All 7 checks report `PASS`.
- **Manual interactive launch and teardown.** To inspect endpoints directly, run `.claude/skills/verify/scripts/verify-weavon launch --service server` or `launch --service preview --doc <file>`, send requests to the printed `url`, and stop it with `.claude/skills/verify/scripts/verify-weavon cleanup`.

## Gotchas

- In `--format pdf` mode, `weavon preview` serves the PDF at `GET /document.pdf`. `GET /content` returns HTTP 200 with an empty `text/html` body in PDF mode, so checking `/content` gives a false blank result.
- `weavon preview` checks file modification times at a short interval. Wait briefly after writing the seed file before modifying it so mtime and size changes register reliably on filesystems with coarse timestamps.
- Always stop server and preview instances using the recorded PID via `cleanup`. Never run `pkill weavon`, which can kill another session's server.
