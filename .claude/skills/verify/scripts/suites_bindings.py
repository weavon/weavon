"""C ABI, Python, and Node.js WebAssembly verification suites for Weavon."""

from __future__ import annotations

import ctypes
import json
import shutil
import sys
from pathlib import Path
from typing import Any

from verify_lib import REPO_ROOT, SuiteRecorder, run_cmd


def suite_c_abi(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("c-abi", work_dir, evidence_dir)
    lib_path = paths["lib"]
    if not lib_path or not lib_path.is_file():
        rec.check("library-exists", False, f"libweavon_c missing at {lib_path}. Set --lib or WEAVON_LIB_PATH.")
        return rec.finalize()

    class WeavonResult(ctypes.Structure):
        _fields_ = [
            ("status", ctypes.c_int32),
            ("data", ctypes.c_void_p),
            ("len", ctypes.c_size_t),
            ("error", ctypes.c_char_p),
        ]

    class WeavonConvertOptions(ctypes.Structure):
        _fields_ = [
            ("struct_size", ctypes.c_size_t),
            ("mode", ctypes.c_int32),
            ("main_content", ctypes.c_int32),
            ("clean", ctypes.c_int32),
            ("base_url", ctypes.c_char_p),
            ("timeout_ms", ctypes.c_uint64),
            ("cancel_token", ctypes.c_void_p),
            ("standalone", ctypes.c_uint8),
            ("table_of_contents", ctypes.c_uint8),
            ("_reserved", ctypes.c_uint8 * 6),
            ("math_method", ctypes.c_char_p),
        ]

    lib = ctypes.CDLL(str(lib_path))
    lib.weavon_version.restype = ctypes.c_char_p
    lib.weavon_convert.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_int32]
    lib.weavon_convert.restype = WeavonResult
    lib.weavon_result_free.argtypes = [ctypes.POINTER(WeavonResult)]
    lib.weavon_result_free.restype = None
    lib.weavon_cancel_token_new.restype = ctypes.c_void_p
    lib.weavon_cancel_token_cancel.argtypes = [ctypes.c_void_p]
    lib.weavon_cancel_token_free.argtypes = [ctypes.c_void_p]
    lib.weavon_convert_options_default.argtypes = []
    lib.weavon_convert_options_default.restype = WeavonConvertOptions
    lib.weavon_convert_ex.argtypes = [
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.POINTER(WeavonConvertOptions),
    ]
    lib.weavon_convert_ex.restype = WeavonResult

    ver = lib.weavon_version().decode("utf-8")
    rec.check("c-abi-version", bool(ver), f"version={ver}", command="weavon_version()")

    md = b"# C ABI\n\n*ok*\n"
    r_html = lib.weavon_convert(md, len(md), b"markdown", b"html", 0)
    html_bytes = ctypes.string_at(r_html.data, r_html.len) if r_html.status == 0 and r_html.data else b""
    status_html = r_html.status
    lib.weavon_result_free(ctypes.byref(r_html))
    ev_h = rec.save_text("c-abi.html", html_bytes.decode("utf-8", errors="replace"))
    rec.check(
        "c-abi-convert-html",
        status_html == 0 and b"<em>ok</em>" in html_bytes,
        f"status={status_html}, bytes={len(html_bytes)}",
        command="weavon_convert(markdown -> html)",
        evidence=[ev_h],
    )

    r_pdf = lib.weavon_convert(md, len(md), b"markdown", b"pdf", 0)
    pdf_bytes = ctypes.string_at(r_pdf.data, r_pdf.len) if r_pdf.status == 0 and r_pdf.data else b""
    status_pdf = r_pdf.status
    lib.weavon_result_free(ctypes.byref(r_pdf))
    ev_p = rec.save_bytes("c-abi.pdf", pdf_bytes) if pdf_bytes else ""
    rec.check(
        "c-abi-convert-pdf",
        status_pdf == 0 and pdf_bytes.startswith(b"%PDF-1.7"),
        f"status={status_pdf}, bytes={len(pdf_bytes)}",
        command="weavon_convert(markdown -> pdf)",
        evidence=[ev_p] if ev_p else [],
    )

    tok = lib.weavon_cancel_token_new()
    lib.weavon_cancel_token_cancel(tok)
    opts = lib.weavon_convert_options_default()
    opts.cancel_token = tok
    r_cancel = lib.weavon_convert_ex(md, len(md), b"markdown", b"html", ctypes.byref(opts))
    cancel_status = r_cancel.status
    lib.weavon_result_free(ctypes.byref(r_cancel))
    lib.weavon_cancel_token_free(tok)
    rec.check(
        "c-abi-cancel-token",
        cancel_status == 5,
        f"status={cancel_status} (expected WEAVON_ERR_CANCELLED=5)",
        command="weavon_convert_ex(cancelled token)",
    )

    r_bad = lib.weavon_convert(md, len(md), b"markdown", b"nonexistent_fmt", 0)
    bad_status = r_bad.status
    lib.weavon_result_free(ctypes.byref(r_bad))
    rec.check(
        "c-abi-unknown-format-error",
        bad_status == 2,
        f"status={bad_status} (expected WEAVON_ERR_CONVERT=2)",
        command="weavon_convert(markdown -> nonexistent_fmt)",
    )

    cc_bin = shutil.which("cc")
    header_dir = REPO_ROOT / "crates" / "weavon-c" / "include"
    if cc_bin and (header_dir / "weavon.h").is_file():
        c_src = rec.work_dir / "header_probe.c"
        c_bin = rec.work_dir / "header_probe"
        c_src.write_text(
            """#include <stdio.h>
#include <string.h>
#include "weavon.h"

int main(void) {
    WeavonConvertOptions opts = weavon_convert_options_default();
    const char *md = "# Header\\n\\n*compiled*\\n";
    WeavonResult r = weavon_convert_ex((const uint8_t *)md, strlen(md), "markdown", "html", &opts);
    int ok = (r.status == WEAVON_OK && r.data && strstr((const char *)r.data, "<em>compiled</em>") != NULL);
    if (ok) printf("%s", (const char *)r.data);
    weavon_result_free(&r);
    return ok ? 0 : 1;
}
""",
            encoding="utf-8",
        )
        comp = run_cmd([cc_bin, f"-I{header_dir}", str(c_src), str(lib_path), "-o", str(c_bin)])
        run_env = {"DYLD_LIBRARY_PATH": str(lib_path.parent), "LD_LIBRARY_PATH": str(lib_path.parent)}
        exec_r = run_cmd([str(c_bin)], env=run_env) if comp.returncode == 0 else comp
        ev_c = rec.save_text("header-probe.txt", comp.stderr + "\n---\n" + exec_r.stdout + exec_r.stderr)
        rec.check(
            "c-header-compile-and-run",
            comp.returncode == 0 and exec_r.returncode == 0 and "<em>compiled</em>" in exec_r.stdout,
            f"cc_exit={comp.returncode}, run_exit={exec_r.returncode}",
            command="cc -Icrates/weavon-c/include header_probe.c libweavon_c && ./header_probe",
            evidence=[ev_c],
        )

    return rec.finalize()


def suite_python(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("python", work_dir, evidence_dir)
    lib_path = paths["lib"]
    if not lib_path or not lib_path.is_file():
        rec.check("library-exists", False, f"libweavon_c missing at {lib_path}. Set --lib or WEAVON_LIB_PATH.")
        return rec.finalize()

    py_pkg = REPO_ROOT / "bindings" / "python"
    script = """import json, weavon
from weavon import ast as A, compat as pypandoc

out = {}
out["html"] = weavon.convert("# Py\\n\\n*text*", "html", "markdown")
pdf = weavon.convert_bytes("# Py PDF", "pdf", "markdown")
out["pdf_ok"] = pdf.startswith(b"%PDF-1.7") and len(pdf) > 500
docx = weavon.convert_bytes("# Py DOCX", "docx", "markdown")
out["docx_ok"] = docx.startswith(b"PK") and len(docx) > 500
out["diff"] = weavon.diff("old text", "new text")
out["chunks"] = len(list(weavon.chunk("# A\\n\\nOne\\n\\n# B\\n\\nTwo", "markdown", max_tokens=64)))
out["lint_codes"] = [f["code"] for f in weavon.lint("# A\\n\\n### C\\n", "markdown")]

doc = weavon.parse("# Hi\\n\\nVisit *world*.", "markdown")
doc2 = weavon.walk(doc, inline=lambda n: A.Strong(n.content) if n.t == "Emph" else None)
out["walk_html"] = weavon.render(doc2, "html")

out["pypandoc_ver"] = pypandoc.get_pandoc_version()
out["pypandoc_html"] = pypandoc.convert_text("*dropin*", "html", format="md")

tok = weavon.CancelToken()
tok.cancel()
try:
    weavon.convert("# Hi", "html", "markdown", cancel_token=tok)
    out["cancel_status"] = 0
except weavon.WeavonCancelledError as err:
    out["cancel_status"] = err.status

try:
    weavon.convert("# Hi", "nonexistent_fmt", "markdown")
    out["bad_fmt_status"] = 0
except weavon.WeavonConvertError as err:
    out["bad_fmt_status"] = err.status

print(json.dumps(out))
"""
    r = run_cmd(
        [sys.executable, "-B", "-c", script],
        env={"WEAVON_LIB_PATH": str(lib_path), "PYTHONPATH": str(py_pkg)},
    )
    ev = rec.save_text("python-probe.json", r.stdout + ("\nSTDERR:\n" + r.stderr if r.stderr else ""))
    if r.returncode != 0:
        rec.check("python-binding-run", False, f"exit={r.returncode}, stderr={r.stderr.strip()[:300]}", evidence=[ev])
        return rec.finalize()

    data = json.loads(r.stdout)
    rec.check(
        "python-convert-and-binary",
        "<em>text</em>" in data["html"] and data["pdf_ok"] and data["docx_ok"],
        f"pdf_ok={data['pdf_ok']}, docx_ok={data['docx_ok']}",
        command="WEAVON_LIB_PATH=... python3 (convert, convert_bytes pdf/docx)",
        evidence=[ev],
    )
    rec.check(
        "python-diff-chunk-lint",
        "{~~old~>new~~}" in data["diff"] and data["chunks"] == 2 and "W001" in data["lint_codes"],
        f"chunks={data['chunks']}, lint_codes={data['lint_codes']}",
        command="weavon.diff / chunk / lint",
    )
    rec.check(
        "python-ast-walk-and-pypandoc",
        "<strong>world</strong>" in data["walk_html"]
        and data["pypandoc_ver"] == "3.15"
        and data["pypandoc_html"].strip() == "<p><em>dropin</em></p>",
        f"pypandoc_ver={data['pypandoc_ver']}, walk_ok={'<strong>world</strong>' in data['walk_html']}",
        command="weavon.parse/walk/render + weavon.compat",
    )
    rec.check(
        "python-cancel-and-error-codes",
        data["cancel_status"] == 5 and data["bad_fmt_status"] == 2,
        f"cancel_status={data['cancel_status']}, bad_fmt_status={data['bad_fmt_status']}",
        command="weavon.CancelToken + WeavonConvertError",
    )
    return rec.finalize()


def suite_node_wasm(paths: dict[str, Path | None], work_dir: Path, evidence_dir: Path) -> dict[str, Any]:
    rec = SuiteRecorder("node-wasm", work_dir, evidence_dir)
    wasm_path = paths["wasm"]
    if not wasm_path or not wasm_path.is_file():
        rec.check("wasm-exists", False, f"weavon WASM missing at {wasm_path}. Set --wasm or WEAVON_WASM_PATH.")
        return rec.finalize()
    node_bin = shutil.which("node")
    if not node_bin:
        rec.check("node-exists", False, "node not found on PATH (Node.js 22+ required)")
        return rec.finalize()

    node_entry = (REPO_ROOT / "bindings" / "node" / "index.mjs").resolve()
    js = f"""import {{ loadWeavon, convertAsync, walk, strong, stringify, CancelToken, ResultCode }} from {json.dumps(node_entry.as_uri())};

const w = await loadWeavon();
const ver = w.version();
const html = w.convert({{ input: "# Node\\n\\n*wasm*", from: "markdown", to: "html" }});
const pdf = w.convertBytes({{ input: "# Node PDF", from: "markdown", to: "pdf" }});
const pdfHeader = new TextDecoder().decode(pdf.slice(0, 8));
const sniff = w.sniffFormat("<h1>Hello</h1>");
const diff = w.diff({{ old: "old text", new: "new text" }});
const chunks = w.chunk({{ input: "# A\\n\\nOne\\n\\n# B\\n\\nTwo", maxTokens: 64 }});
const lint = w.lint({{ input: "# A\\n\\n### C\\n" }});

const doc = w.parse("# Hi\\n\\nVisit *world*.", {{ from: "markdown" }});
const filtered = walk(doc, {{ inline(node) {{ if (node.t === "Emph") return strong(node.c); }} }});
const walkHtml = w.render(filtered, {{ to: "html" }});
const plain = stringify(filtered);

const tok = new CancelToken();
tok.cancel();
let cancelCode = 0;
try {{
  await convertAsync("# Hi", {{ from: "markdown", to: "html", cancelToken: tok }});
}} catch (err) {{
  cancelCode = err.code ?? -1;
}}

let badFmtCode = 0;
try {{
  w.convert({{ input: "# Hi", from: "markdown", to: "nonexistent_fmt" }});
}} catch (err) {{
  badFmtCode = err.code ?? -1;
}}

console.log(JSON.stringify({{
  version: ver,
  html,
  pdf_ok: pdfHeader === "%PDF-1.7" && pdf.length > 500,
  pdf_len: pdf.length,
  sniff,
  diff,
  chunks: chunks.length,
  lint_codes: lint.map((x) => x.code),
  walk_html: walkHtml,
  plain,
  cancel_code: cancelCode,
  expected_cancel: ResultCode.CANCELLED,
  bad_fmt_code: badFmtCode,
  expected_convert: ResultCode.CONVERT
}}));
"""
    r = run_cmd([node_bin, "--input-type=module", "-e", js], env={"WEAVON_WASM_PATH": str(wasm_path)})
    ev = rec.save_text("node-wasm-probe.json", r.stdout + ("\nSTDERR:\n" + r.stderr if r.stderr else ""))
    if r.returncode != 0:
        rec.check("node-wasm-run", False, f"exit={r.returncode}, stderr={r.stderr.strip()[:300]}", evidence=[ev])
        return rec.finalize()

    data = json.loads(r.stdout)
    rec.check(
        "node-wasm-convert-and-pdf",
        "<em>wasm</em>" in data["html"] and data["pdf_ok"] and data["sniff"] == "html",
        f"version={data['version']}, pdf_len={data['pdf_len']}, sniff={data['sniff']}",
        command="WEAVON_WASM_PATH=... node (loadWeavon, convert, convertBytes pdf, sniffFormat)",
        evidence=[ev],
    )
    rec.check(
        "node-wasm-diff-chunk-lint",
        "{~~old~>new~~}" in data["diff"] and data["chunks"] == 2 and "W001" in data["lint_codes"],
        f"chunks={data['chunks']}, lint_codes={data['lint_codes']}",
        command="w.diff / w.chunk / w.lint",
    )
    rec.check(
        "node-wasm-ast-walk",
        "<strong>world</strong>" in data["walk_html"] and data["plain"] == "Hi\nVisit world.",
        f"plain={data['plain']!r}",
        command="w.parse / walk / w.render / stringify",
    )
    rec.check(
        "node-wasm-cancel-and-error-codes",
        data["cancel_code"] == data["expected_cancel"] and data["bad_fmt_code"] == data["expected_convert"],
        f"cancel_code={data['cancel_code']} (expected {data['expected_cancel']}), bad_fmt_code={data['bad_fmt_code']}",
        command="convertAsync(CancelToken) + unknown format error",
    )
    return rec.finalize()
