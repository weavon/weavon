"""HTTP server, MCP, LSP, and live preview verification suites for Weavon."""

from __future__ import annotations

import json
import shutil
import subprocess
import time
from pathlib import Path
from typing import Any

from verify_lib import SuiteRecorder, http_request, launch_service, stop_service_record


class McpStdio:
    """A `weavon mcp` session. Results have no `structuredContent` before protocol 2025-06-18."""

    def __init__(self, cmd: list[str], protocol: str) -> None:
        self.cmd = cmd
        self.protocol = protocol
        self.transcript: list[dict[str, Any]] = []

    def __enter__(self) -> McpStdio:
        self.proc = subprocess.Popen(self.cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        client = {"name": "verify-weavon", "version": "1"}
        params = {"protocolVersion": self.protocol, "capabilities": {}, "clientInfo": client}
        self.initialized = self.rpc("initialize", params).get("result", {})
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        return self

    def __exit__(self, *_: object) -> None:
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()

    def _send(self, message: dict[str, Any]) -> None:
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()

    def rpc(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        request = {"jsonrpc": "2.0", "id": len(self.transcript) + 1, "method": method, "params": params}
        self._send(request)
        response = json.loads(self.proc.stdout.readline())
        self.transcript.append({"request": request, "response": response})
        return response

    def call(self, tool: str, arguments: dict[str, Any]) -> dict[str, Any]:
        response = self.rpc("tools/call", {"name": tool, "arguments": arguments})
        if "error" in response:
            return {"isError": True, "content": [{"type": "text", "text": response["error"]["message"]}]}
        return response["result"]

    def data(self, tool: str, arguments: dict[str, Any]) -> dict[str, Any]:
        return self.call(tool, arguments).get("structuredContent", {})


def refused_with(result: dict[str, Any], words: str) -> bool:
    return result["isError"] and words in result["content"][0]["text"]


def suite_server(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("server", work_dir, evidence_dir)
    bin_path = paths["bin"]
    if not bin_path or not bin_path.is_file():
        rec.check("binary-exists", False, f"Weavon binary missing at {bin_path}")
        return rec.finalize()

    svc_name = "drive-server"
    try:
        svc = launch_service("server", bin_path, work_dir, record_name=svc_name)
    except Exception as err:
        rec.check("launch-server", False, str(err))
        return rec.finalize()

    base = svc["url"]
    try:
        st, _, body = http_request(f"{base}/healthz")
        health = json.loads(body.decode("utf-8")) if st == 200 else {}
        ev_h = rec.save_text("healthz.json", body.decode("utf-8", errors="replace"))
        rec.check(
            "healthz",
            st == 200 and health.get("status") == "ok" and health.get("mode") == "native",
            f"status={st}, body={health}",
            command=f"GET {base}/healthz",
            evidence=[ev_h],
        )

        st, _, body = http_request(f"{base}/metrics")
        metrics_txt = body.decode("utf-8", errors="replace")
        ev_m = rec.save_text("metrics.prom", metrics_txt)
        rec.check(
            "metrics",
            st == 200 and "weavon_requests_total" in metrics_txt,
            f"status={st}, lines={len(metrics_txt.splitlines())}",
            command=f"GET {base}/metrics",
            evidence=[ev_m],
        )

        st, hdrs, body = http_request(
            f"{base}/v1/convert?from=markdown&to=html",
            method="POST",
            data=b"# Server\n\n*ok*\n",
        )
        html = body.decode("utf-8", errors="replace")
        ev_c = rec.save_text("convert.html", html)
        rec.check(
            "v1-convert-html",
            st == 200 and "<em>ok</em>" in html and "x-weavon-duration-ms" in hdrs,
            f"status={st}, duration_ms={hdrs.get('x-weavon-duration-ms')}",
            command=f"POST {base}/v1/convert?from=markdown&to=html",
            evidence=[ev_c],
        )

        st, hdrs, body = http_request(
            f"{base}/v1/convert?from=markdown&to=pdf",
            method="POST",
            data=b"# Server PDF\n\nEmbedded.\n",
        )
        ev_p = rec.save_bytes("convert.pdf", body) if body else ""
        rec.check(
            "v1-convert-pdf",
            st == 200 and hdrs.get("content-type", "").startswith("application/pdf") and body.startswith(b"%PDF-1.7"),
            f"status={st}, content_type={hdrs.get('content-type')}, bytes={len(body)}",
            command=f"POST {base}/v1/convert?from=markdown&to=pdf",
            evidence=[ev_p] if ev_p else [],
        )

        diff_req = json.dumps({
            "old": "old line",
            "new": "new line",
            "old_from": "markdown",
            "new_from": "markdown",
            "to": "criticmarkup",
        }).encode("utf-8")
        st, _, body = http_request(
            f"{base}/v1/diff",
            method="POST",
            data=diff_req,
            headers={"Content-Type": "application/json"},
        )
        diff_txt = body.decode("utf-8", errors="replace")
        rec.check(
            "v1-diff",
            st == 200 and "{~~old~>new~~}" in diff_txt,
            f"status={st}, body={diff_txt.strip()!r}",
            command=f"POST {base}/v1/diff",
        )

        st, _, body = http_request(
            f"{base}/v1/chunk?from=markdown&max_tokens=64",
            method="POST",
            data=b"# A\n\nFirst\n\n# B\n\nSecond\n",
        )
        lines = [line for line in body.decode("utf-8", errors="replace").splitlines() if line.strip()]
        rec.check(
            "v1-chunk",
            st == 200 and len(lines) == 2,
            f"status={st}, chunks={len(lines)}",
            command=f"POST {base}/v1/chunk?from=markdown&max_tokens=64",
        )

        st, _, body = http_request(
            f"{base}/v1/lint?from=markdown&format=json",
            method="POST",
            data=b"# A\n\n### C\n",
        )
        lint_list = json.loads(body.decode("utf-8")) if st == 200 else []
        rec.check(
            "v1-lint",
            st == 200 and any(item.get("code") == "W001" for item in lint_list),
            f"status={st}, findings={len(lint_list)}",
            command=f"POST {base}/v1/lint?from=markdown&format=json",
        )

        compat_req = json.dumps({"text": "*pandoc*", "from": "markdown", "to": "html"}).encode("utf-8")
        st, _, body = http_request(
            f"{base}/",
            method="POST",
            data=compat_req,
            headers={"Content-Type": "application/json"},
        )
        rec.check(
            "pandoc-compat-root",
            st == 200 and body.decode("utf-8", errors="replace").strip() == "<p><em>pandoc</em></p>",
            f"status={st}, body={body.decode('utf-8', errors='replace').strip()!r}",
            command=f"POST {base}/",
        )

        st, _, body = http_request(f"{base}/v1/nonexistent", method="POST", data=b"x")
        rec.check(
            "unknown-v1-route-404",
            st == 404 and b"error" in body,
            f"status={st}, body={body.decode('utf-8', errors='replace').strip()!r}",
            command=f"POST {base}/v1/nonexistent",
        )
    finally:
        outcome = stop_service_record(work_dir, svc_name)
        rec.check("server-teardown", outcome in ("terminated", "already-exited"), f"pid={svc['pid']}, outcome={outcome}")

    return rec.finalize()


def suite_mcp(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("mcp", work_dir, evidence_dir)
    bin_path = paths["bin"]
    if not bin_path or not bin_path.is_file():
        rec.check("binary-exists", False, f"Weavon binary missing at {bin_path}")
        return rec.finalize()

    with McpStdio([str(bin_path), "mcp", "--sandbox"], "2025-03-26") as mcp:
        r_list = mcp.rpc("tools/list", {})
        tool_names = [t["name"] for t in r_list.get("result", {}).get("tools", [])]
        conv_text = mcp.call("convert", {"input": "# Hi\n\n*mcp*", "from": "markdown", "to": "html"})["content"][0]["text"]
        lint_text = mcp.call("lint", {"input": "# A\n\n### C\n", "from": "markdown"})["content"][0]["text"]
        no_files = refused_with(mcp.call("read", {"path": "sample.md"}), "sandbox")
    ev_stdio = rec.save_text("stdio-transcript.json", json.dumps(mcp.transcript, indent=2))
    rec.check(
        "mcp-stdio-session",
        mcp.initialized.get("protocolVersion") == mcp.protocol
        and tool_names == ["find", "inspect", "read", "check", "diff", "convert", "edit", "help"]
        and "<em>mcp</em>" in conv_text
        and "W001" in lint_text
        and no_files,
        f"tools={tool_names}, convert_ok={'<em>mcp</em>' in conv_text}, lint_w001={'W001' in lint_text}, sandbox_refuses_path={no_files}",
        command="weavon mcp --sandbox",
        evidence=[ev_stdio],
    )

    root = rec.work_dir / "root"
    shutil.rmtree(root, ignore_errors=True)
    root.mkdir()
    note = root / "note.md"
    note.write_text("# Note\n\nPay within 30 days.\n\n### Skipped level\n", encoding="utf-8")
    edit_args = {"path": "note.md", "old": "30 days", "new": "45 days", "output": "edited.md"}
    with McpStdio([str(bin_path), "mcp", "--root", str(root)], "2025-06-18") as read_only:
        no_write = refused_with(read_only.call("edit", edit_args), "--allow-write") and not (root / "edited.md").exists()
    with McpStdio([str(bin_path), "mcp", "--root", str(root), "--allow-write"], "2025-06-18") as mcp:
        found = mcp.data("find", {"path": "note.md", "query": "30 days"}).get("matches", [])
        address = found[0]["address"] if found else ""
        parts = mcp.data("inspect", {"path": "note.md"}).get("parts", [])
        text = mcp.data("read", {"path": "note.md", "address": address.partition("#")[2]}).get("text")
        edited = mcp.call("edit", edit_args)
        findings = mcp.data("check", {"path": "note.md", "checks": "lint"}).get("findings", [])
        html = mcp.call("convert", {"path": "edited.md", "to": "html"})["content"][0]["text"]
        diff = mcp.data("diff", {"paths": ["note.md", "edited.md"]})
        help_read = mcp.data("help", {"op": "read"})
        absent = mcp.call("edit", {**edit_args, "old": "absent words", "output": "none.md"})
        no_match = refused_with(absent, "E_NO_MATCH") and not (root / "none.md").exists()
        outside = refused_with(mcp.call("read", {"path": "../sample.md"}), "outside the workspace root")
    ev_files = rec.save_text("file-tools-transcript.json", json.dumps(read_only.transcript + mcp.transcript, indent=2))
    rec.check(
        "mcp-file-tools",
        address == "note.md#b2"
        and [part["address"] for part in parts] == ["note.md#b1", "note.md#b2", "note.md#b3"]
        and text == "Pay within 30 days."
        and not edited["isError"]
        and "30 days" in note.read_text(encoding="utf-8")
        and [finding["code"] for finding in findings] == ["W001"]
        and "45" in diff["text"] and "text" in help_read["outputSchema"]["properties"]
        and "Pay within 45 days." in html,
        f"find={address}, parts={len(parts)}, read={text!r}, edit_error={edited['isError']}, findings={[f['code'] for f in findings]}",
        command="weavon mcp --root DIR --allow-write",
        evidence=[ev_files],
    )
    rec.check(
        "mcp-file-tools-refusals",
        no_write and no_match and outside,
        f"no_allow_write={no_write}, no_match={no_match}, outside_root={outside}",
        command="weavon mcp --root DIR",
        evidence=[ev_files],
    )

    svc_name = "drive-mcp-http"
    token = "verify-mcp-bearer-secret"
    try:
        svc = launch_service("mcp-http", bin_path, work_dir, token=token, record_name=svc_name)
    except Exception as err:
        rec.check("mcp-http-launch", False, str(err))
        return rec.finalize()

    try:
        url = svc["url"]
        init_body = json.dumps({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "verify-http", "version": "1"},
            },
        }).encode("utf-8")

        st_unauth, _, _ = http_request(
            url,
            method="POST",
            data=init_body,
            headers={"Content-Type": "application/json"},
        )
        rec.check(
            "mcp-http-rejects-unauthenticated",
            st_unauth == 401,
            f"unauthenticated_status={st_unauth}",
            command=f"POST {url} (no Authorization header)",
        )

        auth_headers = {
            "Content-Type": "application/json",
            "Authorization": f"Bearer {token}",
            "Accept": "application/json, text/event-stream",
        }
        st_init, hdrs_init, body_init = http_request(url, method="POST", data=init_body, headers=auth_headers)
        sid = hdrs_init.get("mcp-session-id")
        call_headers = dict(auth_headers)
        if sid:
            call_headers["Mcp-Session-Id"] = sid
        call_body = json.dumps({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "convert", "arguments": {"input": "*streamable*", "from": "markdown", "to": "html"}},
        }).encode("utf-8")
        st_call, _, body_call = http_request(url, method="POST", data=call_body, headers=call_headers)
        call_txt = body_call.decode("utf-8", errors="replace")
        ev_http = rec.save_text("http-response.json", body_init.decode("utf-8", errors="replace") + "\n---\n" + call_txt)
        rec.check(
            "mcp-http-authenticated-convert",
            st_init == 200 and bool(sid) and st_call == 200 and "<em>streamable</em>" in call_txt,
            f"init_status={st_init}, has_session={bool(sid)}, call_status={st_call}",
            command=f"POST {url} (Bearer auth)",
            evidence=[ev_http],
        )
    finally:
        outcome = stop_service_record(work_dir, svc_name)
        rec.check("mcp-http-teardown", outcome in ("terminated", "already-exited"), f"pid={svc['pid']}, outcome={outcome}")

    return rec.finalize()


def suite_lsp(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("lsp", work_dir, evidence_dir)
    bin_path = paths["bin"]
    if not bin_path or not bin_path.is_file():
        rec.check("binary-exists", False, f"Weavon binary missing at {bin_path}")
        return rec.finalize()

    proc = subprocess.Popen(
        [str(bin_path), "lsp"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    transcript: list[dict[str, Any]] = []
    try:
        assert proc.stdin is not None and proc.stdout is not None

        def send(obj: dict[str, Any]) -> None:
            raw = json.dumps(obj).encode("utf-8")
            proc.stdin.write(f"Content-Length: {len(raw)}\r\n\r\n".encode("ascii") + raw)
            proc.stdin.flush()

        def recv() -> dict[str, Any]:
            headers: dict[str, str] = {}
            while True:
                line = proc.stdout.readline()
                if not line:
                    raise RuntimeError("Unexpected EOF from weavon lsp")
                if line in (b"\r\n", b"\n"):
                    break
                k, v = line.decode("ascii").split(":", 1)
                headers[k.strip().lower()] = v.strip()
            length = int(headers["content-length"])
            msg = json.loads(proc.stdout.read(length).decode("utf-8"))
            transcript.append(msg)
            return msg

        send({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"processId": None, "rootUri": None, "capabilities": {}},
        })
        r_init = recv()
        caps = r_init.get("result", {}).get("capabilities", {})
        rec.check(
            "lsp-initialize",
            "documentSymbolProvider" in caps and "documentFormattingProvider" in caps and "hoverProvider" in caps,
            f"capabilities={sorted(caps.keys())}",
            command="weavon lsp (initialize)",
        )

        send({"jsonrpc": "2.0", "method": "initialized", "params": {}})
        uri = f"file://{(rec.work_dir / 'lsp-doc.md').resolve()}"
        send({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "markdown",
                    "version": 1,
                    "text": "# Top\n\n### Skipped\n\n![](missing.png)\n",
                }
            },
        })
        diag_msg = recv()
        diags = diag_msg.get("params", {}).get("diagnostics", [])
        codes = [d.get("code") for d in diags]
        rec.check(
            "lsp-diagnostics",
            diag_msg.get("method") == "textDocument/publishDiagnostics" and "W001" in codes and "W002" in codes,
            f"method={diag_msg.get('method')}, codes={codes}",
            command="weavon lsp (textDocument/didOpen)",
        )

        send({"jsonrpc": "2.0", "id": 2, "method": "textDocument/documentSymbol", "params": {"textDocument": {"uri": uri}}})
        r_sym = recv()
        sym_names = [s.get("name") for s in r_sym.get("result", [])]
        rec.check(
            "lsp-document-symbol",
            "Top" in sym_names,
            f"symbols={sym_names}",
            command="weavon lsp (textDocument/documentSymbol)",
        )

        send({"jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": None})
        r_shut = recv()
        send({"jsonrpc": "2.0", "method": "exit", "params": None})
        proc.stdin.close()
        exit_code = proc.wait(timeout=3)
        ev = rec.save_text("lsp-transcript.json", json.dumps(transcript, indent=2))
        rec.check(
            "lsp-clean-shutdown",
            r_shut.get("id") == 3 and exit_code == 0,
            f"shutdown_id={r_shut.get('id')}, exit_code={exit_code}",
            command="weavon lsp (shutdown + exit)",
            evidence=[ev],
        )
    except Exception as err:
        rec.check("lsp-error", False, str(err))
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()

    return rec.finalize()


def suite_preview(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("preview", work_dir, evidence_dir)
    bin_path = paths["bin"]
    if not bin_path or not bin_path.is_file():
        rec.check("binary-exists", False, f"Weavon binary missing at {bin_path}")
        return rec.finalize()

    doc_path = rec.work_dir / "live.md"
    doc_path.write_text("# Live One\n\nInitial text.\n", encoding="utf-8")

    svc_name = "drive-preview-html"
    try:
        svc = launch_service("preview", bin_path, work_dir, doc_path=doc_path, port=0, preview_format="html", record_name=svc_name)
    except Exception as err:
        rec.check("preview-html-launch", False, str(err))
        return rec.finalize()

    try:
        url = svc["url"]
        st_c, hdrs_c, body_c = http_request(f"{url}/content")
        html1 = body_c.decode("utf-8", errors="replace")
        csp = hdrs_c.get("content-security-policy", "")
        csp_blocks_scripts = "script-src 'none'" in csp
        ev_c1 = rec.save_text("content-initial.html", html1)
        rec.check(
            "preview-content-and-csp",
            st_c == 200 and "Live One" in html1 and csp_blocks_scripts,
            f"status={st_c}, has_live_one={'Live One' in html1}, csp_blocks_scripts={csp_blocks_scripts}",
            command=f"GET {url}/content",
            evidence=[ev_c1],
        )

        st_sm, _, body_sm = http_request(f"{url}/sourcemap")
        sm = json.loads(body_sm.decode("utf-8")) if st_sm == 200 else {}
        ev_sm = rec.save_text("sourcemap.json", body_sm.decode("utf-8", errors="replace"))
        rec.check(
            "preview-sourcemap",
            st_sm == 200 and len(sm.get("blocks", [])) >= 2,
            f"status={st_sm}, blocks={len(sm.get('blocks', []))}",
            command=f"GET {url}/sourcemap",
            evidence=[ev_sm],
        )

        st_sync, _, _ = http_request(
            f"{url}/sync",
            method="POST",
            data=json.dumps({"line": 3}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
        )
        st_pc, _, _ = http_request(
            f"{url}/cursor",
            method="POST",
            data=json.dumps({"line": 3, "endLine": 3, "source": "preview"}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
        )
        st_gc, _, body_gc = http_request(f"{url}/cursor")
        cursor = json.loads(body_gc.decode("utf-8")) if st_gc == 200 else {}
        rec.check(
            "preview-sync-and-cursor",
            st_sync == 200 and st_pc == 200 and st_gc == 200 and cursor.get("line") == 3,
            f"sync_status={st_sync}, cursor={cursor}",
            command=f"POST {url}/sync && POST/GET {url}/cursor",
        )

        time.sleep(0.15)
        doc_path.write_text("# Live Two\n\nReloaded text.\n", encoding="utf-8")
        reloaded = False
        html2 = ""
        for _ in range(30):
            _, _, body_next = http_request(f"{url}/content")
            html2 = body_next.decode("utf-8", errors="replace")
            if "Live Two" in html2:
                reloaded = True
                break
            time.sleep(0.1)
        ev_c2 = rec.save_text("content-reloaded.html", html2)
        rec.check(
            "preview-live-reload",
            reloaded,
            f"reloaded={reloaded}",
            command="edit live.md -> GET /content",
            evidence=[ev_c2],
        )
    finally:
        outcome = stop_service_record(work_dir, svc_name)
        rec.check("preview-html-teardown", outcome in ("terminated", "already-exited"), f"pid={svc['pid']}, outcome={outcome}")

    svc_pdf_name = "drive-preview-pdf"
    try:
        svc_pdf = launch_service("preview", bin_path, work_dir, doc_path=doc_path, port=0, preview_format="pdf", record_name=svc_pdf_name)
    except Exception as err:
        rec.check("preview-pdf-launch", False, str(err))
        return rec.finalize()

    try:
        st_pdf, hdrs_pdf, body_pdf = http_request(f"{svc_pdf['url']}/document.pdf")
        ev_pdf = rec.save_bytes("preview.pdf", body_pdf) if body_pdf else ""
        rec.check(
            "preview-pdf-document",
            st_pdf == 200 and hdrs_pdf.get("content-type", "").startswith("application/pdf") and body_pdf.startswith(b"%PDF-1.7"),
            f"status={st_pdf}, content_type={hdrs_pdf.get('content-type')}, bytes={len(body_pdf)}",
            command=f"GET {svc_pdf['url']}/document.pdf",
            evidence=[ev_pdf] if ev_pdf else [],
        )
    finally:
        outcome = stop_service_record(work_dir, svc_pdf_name)
        rec.check("preview-pdf-teardown", outcome in ("terminated", "already-exited"), f"pid={svc_pdf['pid']}, outcome={outcome}")

    return rec.finalize()
