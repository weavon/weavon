"""Tests of the zero-copy PyO3 native extension and ctypes fallback integration.

Run against native extension:
    WEAVON_EXPECT_BACKEND=native python3 -m unittest bindings/python/tests/test_native.py -v

Run against ctypes fallback:
    WEAVON_EXPECT_BACKEND=ctypes WEAVON_LIB_PATH=.../libweavon_c.dylib python3 -m unittest bindings/python/tests/test_native.py -v
"""

from __future__ import annotations

import base64
import concurrent.futures
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import zipfile
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import weavon  # noqa: E402
from weavon import (  # noqa: E402
    CancelToken,
    Document,
    WeavonConvertError,
    WeavonError,
    WeavonInvalidArgError,
    ast as A,
)

SAMPLE_DOC = """---
title: Hello *Weavon*
author: Ada
draft: false
tags: [rust, python]
---

# Intro

Visit *world* via [docs](https://old.example/guide "Old") and `code`.

```python
print("hi")
```

> Quoted text.

- item one
- item two
"""


class PdfGlyphTest(unittest.TestCase):
    def test_document_rejects_missing_pdf_glyphs(self) -> None:
        doc = Document.parse("漢")
        with self.subTest(method="to_pdf"):
            with self.assertRaisesRegex(WeavonConvertError, r"U\+6F22"):
                doc.to_pdf()
        for to in ("pdf", "PDF", "pdf+smart", "pdf-smart"):
            with self.subTest(to=to, method="convert_bytes"):
                with self.assertRaisesRegex(WeavonConvertError, r"U\+6F22"):
                    weavon.convert_bytes("漢", to, "markdown")
            with self.subTest(to=to, method="to_format"):
                with self.assertRaisesRegex(WeavonConvertError, r"U\+6F22"):
                    doc.to_format(to)
            with self.subTest(to=to, method="render_bytes"):
                with self.assertRaisesRegex(WeavonConvertError, r"U\+6F22"):
                    weavon.render_bytes(doc, to)

    def test_missing_glyph_requires_diagnostics(self) -> None:
        for convert in (weavon.convert_bytes, weavon.convert):
            with self.subTest(convert=convert.__name__):
                with self.assertRaises(WeavonConvertError) as error:
                    convert("漢 あ م", "pdf", "markdown")
                for code in ("U+6F22", "U+3042", "U+0645"):
                    self.assertIn(code, str(error.exception))
                self.assertIn("font", str(error.exception).lower())
        preview = weavon.convert_with_diagnostics("漢 あ م", "pdf", "markdown")
        self.assertTrue(preview["output"].startswith(b"%PDF"))
        self.assertIn("W_PDF_GLYPH_MISSING", [item["code"] for item in preview["diagnostics"]])


class BackendDetectionTest(unittest.TestCase):
    def test_backend_name(self) -> None:
        name = weavon.backend()
        self.assertIn(name, ("native", "ctypes"))
        expected = os.environ.get("WEAVON_EXPECT_BACKEND")
        if expected:
            self.assertEqual(name, expected)

    def test_version_matches(self) -> None:
        self.assertRegex(weavon.version(), r"^\d+\.\d+\.\d+")


class ManagedDocumentTest(unittest.TestCase):
    def test_managed_documents_can_be_displayed_and_compared(self) -> None:
        first = Document.parse("one")
        self.assertIn("Document", repr(first))
        self.assertEqual(first, first)
        self.assertNotEqual(first, Document.parse("two"))

    def test_parse_meta_blocks_json_and_render(self) -> None:
        doc = Document.parse(SAMPLE_DOC, "markdown")
        self.assertIsInstance(doc, Document)
        self.assertGreaterEqual(doc.blocks_len(), 5)

        meta = doc.meta()
        self.assertEqual(meta["title"], "Hello Weavon")
        self.assertEqual(meta["author"], "Ada")
        self.assertIs(meta["draft"], False)
        self.assertEqual(meta["tags"], ["rust", "python"])

        raw_json = doc.to_json()
        parsed = json.loads(raw_json)
        self.assertIn("pandoc-api-version", parsed)
        self.assertEqual(len(parsed["blocks"]), doc.blocks_len())
        self.assertEqual(doc.to_dict(), parsed)

        html = doc.to_format("html")
        self.assertIsInstance(html, str)
        self.assertIn('<h1 id="intro">Intro</h1>', html)
        self.assertIn("https://old.example/guide", html)

        docx = doc.to_format("docx")
        self.assertIsInstance(docx, bytes)
        self.assertTrue(docx.startswith(b"PK\x03\x04"))

    def test_parse_bytes_and_compat_mode(self) -> None:
        doc = Document.parse(b"# Title\n\n*ok*", "markdown", compat="pandoc-3.14")
        html = doc.to_format("html", compat="pandoc-3.14")
        self.assertIn("<em>ok</em>", html)

    def test_to_format_standalone_and_svg_math(self) -> None:
        doc = Document.parse("# Math\n\n$x^2 + y^2 = z^2$", "markdown")
        standalone = doc.to_format("html", standalone=True)
        self.assertIn("<!DOCTYPE html>", standalone)
        svg_html = doc.to_format("html", math="svg")
        self.assertIn("<svg", svg_html)
        conv_standalone = weavon.convert("# Hi", "html", "markdown", standalone=True)
        self.assertIn("<!DOCTYPE html>", conv_standalone)
        conv_svg = weavon.convert("$x^2$", "html", "markdown", math="svg")
        self.assertIn("<svg", conv_svg)
        parsed_standalone = Document.parse(
            "<html><head><title>Doc Title</title></head><body><p>Body</p></body></html>",
            "html",
            standalone=True,
        )
        self.assertEqual(parsed_standalone.meta().get("title"), "Doc Title")
        if weavon.backend() != "native":
            for call in (
                lambda: doc.to_format("html", read_file=lambda _p: None),
                lambda: doc.to_format("html", fetch=lambda _u: b""),
                lambda: doc.to_pdf(read_file=lambda _p: None),
                lambda: doc.to_pdf(fetch=lambda _u: b""),
                lambda: Document.parse("# Hi", "markdown", read_file=lambda _p: None),
                lambda: Document.parse("# Hi", "markdown", fetch=lambda _u: b""),
                lambda: weavon.convert("# Hi", "html", "markdown", read_file=lambda _p: None),
                lambda: weavon.convert_bytes("# Hi", "html", "markdown", fetch=lambda _u: b""),
            ):
                with self.assertRaises(weavon.CtypesUnsupportedOptionError) as ctx:
                    call()
                self.assertIsInstance(ctx.exception, NotImplementedError)
                self.assertIsInstance(ctx.exception, WeavonError)
            with self.assertRaises(WeavonInvalidArgError):
                doc.to_pdf(preset="not-a-preset")

    def test_to_pdf_with_options(self) -> None:
        doc = Document.parse("# Report\n\nBody paragraph.", "markdown")
        pdf = doc.to_pdf(preset="report", standard="pdf/ua-1", css="body { font-size: 11pt; }")
        self.assertIsInstance(pdf, bytes)
        self.assertTrue(pdf.startswith(b"%PDF-1.7"))
        self.assertTrue(pdf.rstrip().endswith(b"%%EOF"))
        self.assertIn(b"/StructTreeRoot", pdf)

    def test_doc_chunks_and_lint(self) -> None:
        doc = Document.parse("# Section A\n\nFirst paragraph.\n\n## Section B\n\n[broken](#missing)", "markdown")
        chunks = doc.chunks(max_tokens=512, overlap=0, clean=True)
        self.assertEqual([c["heading_path"] for c in chunks], [["Section A"], ["Section A", "Section B"]])
        findings = doc.lint()
        self.assertIsInstance(findings, list)
        self.assertTrue(any(f["code"] == "W005" for f in findings))


class SelectiveWalkTest(unittest.TestCase):
    def test_selective_walk_str_header_link_mutation(self) -> None:
        doc = Document.parse(SAMPLE_DOC, "markdown")
        visited_headers = []
        visited_links = []

        def on_str(node: dict):
            if node["c"] == "world":
                return {"t": "Str", "c": "WORLD"}
            return None

        def on_header(node: dict):
            visited_headers.append(node["c"][0])
            level, attr, inlines = node["c"]
            return {"t": "Header", "c": [level + 1, attr, inlines]}

        def on_link(node: dict):
            attr, inlines, target = node["c"]
            visited_links.append(target[0])
            new_url = target[0].replace("https://old.example", "https://new.example")
            return {"t": "Link", "c": [attr, inlines, [new_url, "Updated"]]}

        returned = doc.walk({"Str": on_str, "Header": on_header, "Link": on_link})
        self.assertIs(returned, doc)
        self.assertEqual(visited_headers, [1])
        self.assertEqual(visited_links, ["https://old.example/guide"])

        html = doc.to_format("html")
        self.assertIn('<h2 id="intro">Intro</h2>', html)
        self.assertIn("<em>WORLD</em>", html)
        self.assertIn('href="https://new.example/guide"', html)
        self.assertIn('title="Updated"', html)
        # Untouched nodes remain intact.
        self.assertIn("Quoted text.", html)
        self.assertIn("item two", html)

    def test_selective_walk_delete_splice_and_ast_nodes(self) -> None:
        doc = Document.parse("keep *drop* target\n\n```python\nremove_me()\n```\n\nend", "markdown")

        def on_emph(_node: dict):
            return []

        def on_str(node: dict):
            if node["c"] == "target":
                return [A.Str("target"), A.Space(), A.Code("spliced")]
            return None

        def on_codeblock(_node: dict):
            return []

        doc.walk({"Emph": on_emph, "Str": on_str, "CodeBlock": on_codeblock})
        html = doc.to_format("html")
        self.assertNotIn("drop", html)
        self.assertNotIn("remove_me", html)
        self.assertIn("target <code>spliced</code>", html)
        self.assertIn("<p>end</p>", html)

    def test_selective_walk_validation(self) -> None:
        doc = Document.parse("hello", "markdown")
        with self.assertRaises(ValueError):
            doc.walk({"NotARealNode": lambda n: None})
        with self.assertRaises(TypeError):
            doc.walk({"Str": "not_callable"})  # type: ignore[dict-item]
        with self.assertRaises(TypeError):
            doc.walk({"Str": lambda _n: 12345})

    def test_walk_reentrant_callback_fails_with_busy_no_deadlock(self) -> None:
        doc = Document.parse("# Title\n\nalpha beta", "markdown")
        before_json = doc.to_json()
        caught_errors: list[str] = []

        def reenter(_node: dict):
            for op in (
                lambda: doc.blocks_len(),
                lambda: doc.meta(),
                lambda: doc.to_json(),
                lambda: doc.to_format("html"),
                lambda: doc.walk({}),
            ):
                with self.assertRaises(WeavonConvertError) as ctx:
                    op()
                self.assertIn("busy", str(ctx.exception).lower())
                caught_errors.append(str(ctx.exception))
            return None

        doc.walk({"Str": reenter})
        self.assertGreaterEqual(len(caught_errors), 5)
        # Document remains healthy and unchanged after the walk.
        self.assertEqual(doc.blocks_len(), 2)
        self.assertEqual(doc.to_json(), before_json)

        # Uncaught re-entrant error propagates cleanly and restores the document.
        with self.assertRaises(WeavonConvertError) as ctx:
            doc.walk({"Str": lambda _n: doc.to_json()})
        self.assertIn("busy", str(ctx.exception).lower())
        self.assertEqual(doc.to_json(), before_json)

    def test_walk_atomic_rollback_on_callback_error(self) -> None:
        doc = Document.parse("alpha beta gamma delta\n\nsecond paragraph", "markdown")
        before_json = doc.to_json()
        before_html = doc.to_format("html")

        def fail_halfway(node: dict):
            if node["c"] == "alpha":
                return {"t": "Str", "c": "ALPHA"}
            if node["c"] == "beta":
                return []
            if node["c"] == "gamma":
                raise RuntimeError("boom mid-walk")
            return None

        with self.assertRaisesRegex(RuntimeError, "boom mid-walk"):
            doc.walk({"Str": fail_halfway})
        self.assertEqual(doc.to_json(), before_json)
        self.assertEqual(doc.to_format("html"), before_html)

        # Invalid return payload halfway through also rolls back atomically.
        def invalid_halfway(node: dict):
            if node["c"] == "alpha":
                return {"t": "Str", "c": "MUTATED"}
            if node["c"] == "gamma":
                return {"t": "HorizontalRule"}  # Block returned from an Inline callback.
            return None

        with self.assertRaises(TypeError):
            doc.walk({"Str": invalid_halfway})
        self.assertEqual(doc.to_json(), before_json)
        self.assertEqual(doc.to_format("html"), before_html)

        if weavon.backend() == "native":
            def malformed_str_halfway(node: dict):
                if node["c"] == "alpha":
                    return {"t": "Str", "c": "MUTATED"}
                if node["c"] == "gamma":
                    return {"t": "Str", "c": 999}
                return None

            with self.assertRaises(TypeError):
                doc.walk({"Str": malformed_str_halfway})
            self.assertEqual(doc.to_json(), before_json)
            self.assertEqual(doc.to_format("html"), before_html)

    def test_walk_bridge_budget_rejects_excessive_nodes_and_bytes(self) -> None:
        if weavon.backend() != "native":
            self.skipTest("AST bridge budget applies to the native PyO3 bridge")

        doc = Document.parse("alpha beta", "markdown")
        before_json = doc.to_json()

        # Single callback returning too many nodes (> 250_000).
        with self.assertRaisesRegex(ValueError, "budget"):
            doc.walk({"Str": lambda _n: [{"t": "Space"}] * 260_000})
        self.assertEqual(doc.to_json(), before_json)

        # Single callback returning a string exceeding the 32 MiB byte budget.
        with self.assertRaisesRegex(ValueError, "budget"):
            doc.walk({"Str": lambda _n: {"t": "Str", "c": "x" * (33 * 1024 * 1024)}})
        self.assertEqual(doc.to_json(), before_json)

        # Shared node budget accumulated across multiple callbacks (> 250_000 total).
        many_words = " ".join(f"w{i}" for i in range(300))
        big_doc = Document.parse(many_words, "markdown")
        big_before = big_doc.to_json()
        chunk_spaces = [{"t": "Space"}] * 1000
        with self.assertRaisesRegex(ValueError, "budget"):
            big_doc.walk({"Str": lambda _n: chunk_spaces})
        self.assertEqual(big_doc.to_json(), big_before)


class CancelProgressAndVirtualHostTest(unittest.TestCase):
    def test_cancel_token_stops_parse_render_and_convert(self) -> None:
        token = CancelToken()
        self.assertFalse(token.is_cancelled())
        token.cancel()
        self.assertTrue(token.is_cancelled())

        with self.assertRaises(WeavonConvertError) as ctx:
            Document.parse("# Hi", "markdown", cancel_token=token)
        self.assertIn("cancel", str(ctx.exception).lower())

        doc = Document.parse("# Hi", "markdown")
        with self.assertRaises(WeavonConvertError):
            doc.to_format("html", cancel_token=token)
        with self.assertRaises(WeavonConvertError):
            doc.to_pdf(cancel_token=token)
        with self.assertRaises(WeavonConvertError):
            weavon.convert("# Hi", "html", "markdown", cancel_token=token)

    def test_progress_callback_receives_events_and_can_cancel(self) -> None:
        events: list[dict] = []
        html = weavon.convert(
            "# Hello\n\nBody.",
            "html",
            "markdown",
            progress=lambda ev: events.append(ev),
        )
        self.assertIn("Hello", html)
        stages = [e["stage"] for e in events]
        self.assertIn("read", stages)
        self.assertIn("write", stages)

        # Cancel mid-pipeline when the read stage starts.
        token = CancelToken()
        seen: list[str] = []

        def cancel_on_read(ev: dict) -> None:
            seen.append(ev["stage"])
            if ev["stage"] == "read":
                token.cancel()

        with self.assertRaises(WeavonConvertError):
            weavon.convert("# Hello", "html", "markdown", cancel_token=token, progress=cancel_on_read)
        self.assertIn("read", seen)
        if weavon.backend() == "native":
            self.assertNotIn("write", seen)

    def test_virtual_read_file_host_callback(self) -> None:
        if weavon.backend() != "native":
            self.skipTest("virtual host callbacks run on the native PyO3 backend")

        vfs = {
            "chapter.md": b"## Included Chapter\n\nFrom virtual filesystem.\n",
        }
        requested: list[str] = []

        def read_file(path: str):
            requested.append(path)
            return vfs.get(path)

        doc = Document.parse(
            "# Book\n\n!include chapter.md\n",
            "markdown+x_include",
            read_file=read_file,
        )
        html = doc.to_format("html")
        self.assertIn("chapter.md", requested)
        self.assertIn("Included Chapter", html)
        self.assertIn("From virtual filesystem.", html)

        # Missing file in virtual host produces a WeavonConvertError.
        with self.assertRaises(WeavonConvertError):
            Document.parse("!include missing.md\n", "markdown+x_include", read_file=read_file)

        # Bytearray return values are supported cleanly.
        ba_doc = Document.parse(
            "!include ba.md\n",
            "markdown+x_include",
            read_file=lambda p: bytearray(b"## From ByteArray\n") if p == "ba.md" else None,
        )
        self.assertIn("From ByteArray", ba_doc.to_format("html"))

        # Oversized read_file payload (> 64 MiB restricted limit) is rejected before copy.
        oversized = bytearray(65 * 1024 * 1024)
        with self.assertRaises(WeavonConvertError):
            Document.parse(
                "!include huge.md\n",
                "markdown+x_include",
                read_file=lambda _p: oversized,
            )

    def test_reentrant_progress_and_shared_doc_threads_no_deadlock(self) -> None:
        if weavon.backend() != "native":
            self.skipTest("cross-thread GIL/mutex deadlock regression targets native backend")

        doc = Document.parse("# Shared\n\n" + ("hello world " * 200), "markdown")
        saw_busy = False

        def reentrant_progress(_ev: dict) -> None:
            nonlocal saw_busy
            with self.assertRaises(WeavonConvertError) as ctx:
                doc.blocks_len()
            self.assertIn("busy", str(ctx.exception).lower())
            saw_busy = True

        html = doc.to_format("html", progress=reentrant_progress)
        self.assertTrue(saw_busy)
        self.assertIn("Shared", html)

        # Concurrent threads touching the SAME Document while progress callbacks re-acquire GIL
        # must never deadlock (each concurrent call either succeeds or fails cleanly with "busy").
        def contend(i: int) -> None:
            for _ in range(15):
                try:
                    if i % 2 == 0:
                        doc.to_format("html", progress=lambda _ev: None)
                    else:
                        doc.blocks_len()
                        doc.meta()
                except WeavonConvertError as err:
                    self.assertIn("busy", str(err).lower())

        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            list(pool.map(contend, range(4)))
        self.assertGreaterEqual(doc.blocks_len(), 2)

    def test_gil_released_parallel_threads(self) -> None:
        if weavon.backend() != "native":
            self.skipTest("GIL release stress test targets native backend")

        def worker(i: int) -> tuple[str, bytes]:
            doc = Document.parse(f"# Doc {i}\n\nParagraph *{i}*.", "markdown")
            doc.walk({"Str": lambda n: {"t": "Str", "c": n["c"].upper()} if n["c"] == "Doc" else None})
            return doc.to_format("html"), doc.to_pdf()

        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            results = list(pool.map(worker, range(12)))
        for i, (html, pdf) in enumerate(results):
            self.assertIn(f"DOC {i}", html)
            self.assertTrue(pdf.startswith(b"%PDF-1.7"))


PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
)
BIBLIOGRAPHY = b"@book{doe99, author={Doe, Jane}, title={A Book}, year={1999}, publisher={Pub}}"
TILDE_TO_STAR_FILTER = base64.b64decode(
    "AGFzbQEAAAABDAJgAX8Bf2ACf38BfgMDAgABBQMBAEAHNAMGbWVtb3J5AgATd2Vhdm9uX2ZpbHRlcl9hbGxvYwAAEXdlYXZvbl9m"
    "aWx0ZXJfcnVuAAEKRQIFAEGACAs9AQF/AkADQCACIAFPDQEgACACai0AAEH+AEYEQCAAIAJqQSo6AAALIAJBAWohAgwACwsgAK1C"
    "IIYgAa2ECw=="
)


def large_markdown(parts: int) -> str:
    return "".join(f"## Part {n}\n\nSome *text* with [a link](#p{n}).\n\n- one\n- two\n\n" for n in range(parts))


@unittest.skipUnless(weavon.backend() == "native", "requires native extension")
class NativeRequestTest(unittest.TestCase):
    def test_the_engine_thread_has_room_for_a_deep_document(self) -> None:
        for source, from_format in (("<div>" * 250 + "ok" + "</div>" * 250, "html"), ("> " * 250 + "ok\n", "markdown")):
            for to in ("html", "latex", "docx", "pdf"):
                with self.subTest(source=from_format, to=to):
                    output = weavon.convert_bytes(source, to, from_format, timeout_ms=60_000)
                    self.assertGreater(len(output), 0)

    def test_standalone_document_output_has_the_metadata_also_without_a_template(self) -> None:
        document = weavon.Document.parse("---\ntitle: Harbour\n---\n\na\n", "markdown")
        for to in ("native", "xml", "llm-markdown"):
            with self.subTest(to=to):
                self.assertIn("Harbour", document.to_format(to, standalone=True))

    def test_filters_run_in_order_with_citeproc(self) -> None:
        def add_block(doc: Document) -> None:
            doc.blocks.append(A.Block("Para", [A.Inline("Str", "added")]))

        def upper(doc: Document) -> Document:
            return A.walk(doc, inline=lambda node: A.Inline("Str", node.c.upper()) if node.t == "Str" else None)

        self.assertEqual(
            weavon.convert("one", "html", "markdown", filters=[add_block, upper, add_block]),
            "<p>ONE</p>\n<p>ADDED</p>\n<p>added</p>\n",
        )
        options = {"bibliography": "refs.bib", "files": {"refs.bib": BIBLIOGRAPHY}}
        cited = weavon.convert("[@doe99]", "html", "markdown", filters=["citeproc", upper], **options)
        self.assertIn("(DOE 1999)", cited)
        cited = weavon.convert("[@doe99]", "html", "markdown", filters=[upper], citeproc=True, **options)
        self.assertIn("(Doe 1999)", cited)

    def test_wasm_and_lua_filters(self) -> None:
        self.assertEqual(
            weavon.convert("a \\~ b", "html", "markdown", filters=[{"wasm": TILDE_TO_STAR_FILTER}]), "<p>a * b</p>\n"
        )
        strong = {"lua": "function Emph(e) return pandoc.Strong(e.content) end"}
        self.assertEqual(weavon.convert("*a*", "html", "markdown", filters=[strong]), "<p><strong>a</strong></p>\n")
        for source in ("os.execute('true')", "assert(io.open('/etc/hosts'))", "error('no')"):
            with self.subTest(source=source), self.assertRaisesRegex(WeavonConvertError, "bad.lua"):
                weavon.convert("a", "html", "markdown", filters=[{"lua": source, "name": "bad.lua"}])

    def test_an_error_of_a_filter_is_the_cause(self) -> None:
        def broken(doc: Document) -> None:
            raise KeyError("no blocks")

        with self.assertRaisesRegex(WeavonConvertError, "broken") as raised:
            weavon.convert("a", "html", "markdown", filters=[broken])
        self.assertIsInstance(raised.exception.__cause__, KeyError)
        with self.assertRaisesRegex(WeavonConvertError, "must return a Document"):
            weavon.convert("a", "html", "markdown", filters=[lambda doc: "text"])
        with self.assertRaises(WeavonInvalidArgError):
            weavon.convert("a", "html", "markdown", filters=["pandoc-crossref"])

    def test_a_template_reads_its_partials_and_variables(self) -> None:
        html = weavon.convert(
            "---\ntitle: T\n---\n\nbody",
            "html",
            "markdown",
            template="$title$|$for(tag)$$tag$;$endfor$|$end()$|$body$",
            template_name="page.html",
            files={"end.html": "partial $title$"},
            variables={"tag": ["a", "b"]},
        )
        self.assertEqual(html, "T|a;b;|partial T|<p>body</p>")

    def test_each_binary_argument_of_a_conversion(self) -> None:
        reference = weavon.convert_bytes("ref", "docx", "markdown")
        with zipfile.ZipFile(io.BytesIO(reference)) as old:
            names = {name: old.read(name) for name in old.namelist()}
        names["word/styles.xml"] = names["word/styles.xml"].replace(
            b"</w:styles>", b'<w:style w:type="paragraph" w:styleId="Mine"><w:name w:val="Mine"/></w:style></w:styles>'
        )
        changed = io.BytesIO()
        with zipfile.ZipFile(changed, "w") as new:
            for name, data in names.items():
                new.writestr(name, data)
        for source in (changed.getvalue(), bytearray(changed.getvalue()), memoryview(changed.getvalue())):
            output = weavon.convert_bytes(
                "![](a.png)", "docx", "markdown", reference_doc=source, media={"a.png": PNG}
            )
            with zipfile.ZipFile(io.BytesIO(output)) as result:
                self.assertIn(b"Mine", result.read("word/styles.xml"))
                self.assertIn(PNG, [result.read(name) for name in result.namelist() if name.endswith(".png")])

    def test_read_file_and_fetch_give_resources(self) -> None:
        asked = []

        def read_file(path: str) -> Optional[bytes]:
            asked.append(path)
            return PNG if path == "local.png" else None

        def fetch(url: str) -> Tuple[bytes, str]:
            asked.append(url)
            return PNG, "image/png"

        source = "![](local.png) ![](missing.png) ![](https://example.org/x)"
        output = weavon.convert_bytes(source, "docx", "markdown", read_file=read_file, fetch=fetch)
        with zipfile.ZipFile(io.BytesIO(output)) as result:
            self.assertEqual([result.read(n) for n in result.namelist() if "media/" in n], [PNG, PNG])
        self.assertEqual(asked, ["local.png", "missing.png", "https://example.org/x"])

    def test_no_callback_means_no_access(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            image = Path(folder) / "secret.png"
            image.write_bytes(PNG)
            output = weavon.convert_bytes(f"![]({image}) ![](file://{image})", "docx", "markdown")
        with zipfile.ZipFile(io.BytesIO(output)) as result:
            self.assertEqual([name for name in result.namelist() if name.endswith(".png")], [])

    def test_enable_include_needs_read_file_and_can_be_off(self) -> None:
        options = {"read_file": lambda path: b"included"}
        self.assertIn("<p>included</p>", weavon.convert("!include a.md", "html", "markdown", **options))
        self.assertIn("!include", weavon.convert("!include a.md", "html", "markdown", enable_include=False, **options))
        self.assertIn("!include", weavon.convert("!include a.md", "html", "markdown"))

    def test_a_callback_error_that_is_not_an_exception_stops_the_call(self) -> None:
        def interrupt(path: str) -> bytes:
            raise KeyboardInterrupt

        with self.assertRaises(KeyboardInterrupt):
            weavon.convert_bytes("![](a.png)", "docx", "markdown", read_file=interrupt)

    def test_a_failed_progress_callback_keeps_the_token_of_the_caller(self) -> None:
        def broken(event: Dict[str, Any]) -> None:
            raise ValueError("full")

        filtered: List[Document] = []
        token = CancelToken()
        document = Document.parse("a", "markdown")
        for call in (
            lambda **stop: weavon.convert("a", "html", "markdown", filters=[filtered.append], **stop),
            lambda **stop: Document.parse("a", "markdown", **stop),
            lambda **stop: document.to_format("html", **stop),
            lambda **stop: document.to_pdf(**stop),
        ):
            with self.assertRaisesRegex(WeavonConvertError, "progress callback failed: full"):
                call(progress=broken, cancel_token=token)
            self.assertFalse(token.is_cancelled())
        self.assertEqual(filtered, [])

    def test_a_timeout_keeps_the_token_of_the_caller(self) -> None:
        token = CancelToken()
        with self.assertRaises(weavon.WeavonTimeoutError):
            weavon.convert("Some *text*.\n\n" * 200_000, "html", "markdown", cancel_token=token, timeout_ms=5)
        self.assertFalse(token.is_cancelled())

    def test_fetch_does_not_give_the_files_to_an_include(self) -> None:
        asked: List[str] = []
        options = {"files": {"note.txt": "harbour"}, "read_file": asked.append}
        for source, reader in ((".. include:: note.txt\n", "rst"), ('#+INCLUDE: "note.txt"\n', "org")):
            with self.subTest(reader=reader):
                expected = weavon.convert(source, "html", reader, **options)
                self.assertNotIn("harbour", expected)
                self.assertEqual(weavon.convert(source, "html", reader, fetch=lambda url: None, **options), expected)
        self.assertEqual(asked, [])

    def test_the_files_must_be_a_mapping_with_safe_paths(self) -> None:
        for name in ("files", "media"):
            for value in (["a"], "a", 5, {"\0reference": b"a"}):
                with self.subTest(name=name, value=value), self.assertRaisesRegex(WeavonInvalidArgError, name + "|path"):
                    weavon.convert("a", "html", "markdown", **{name: value})
        with self.assertRaisesRegex(WeavonInvalidArgError, "filters"):
            weavon.convert("a", "html", "markdown", filters=5)

    @unittest.skipIf(sys.platform == "win32", "the resource module needs Unix, I-SETUP-04")
    def test_a_request_above_the_size_limit_is_an_error_before_a_copy_of_its_files(self) -> None:
        script = """
import resource, sys, weavon
size = lambda: resource.getrusage(resource.RUSAGE_SELF).ru_maxrss * (1 if sys.platform == "darwin" else 1024)
weavon.convert("a", "html", "markdown")
text = "a" * (30 << 20)
files = text, text.encode(), bytearray(text, "ascii")
before = size()
for file in files:
    try:
        weavon.convert("a", "html", "markdown", files={f"f{index}": file for index in range(6)})
        sys.exit("no error")
    except weavon.WeavonInvalidArgError:
        pass
print(size() - before)
"""
        environment = {**os.environ, "PYTHONPATH": str(Path(weavon.__file__).resolve().parent.parent)}
        growth = subprocess.run(
            [sys.executable, "-c", script], env=environment, stdout=subprocess.PIPE, check=True
        ).stdout
        self.assertLess(int(growth), 20 << 20)

    def test_convert_with_log(self) -> None:
        result = weavon.convert_with_log("a [@none]", "html", "markdown", citeproc=True)
        self.assertIn("none?", result["output"])
        self.assertEqual([entry["type"] for entry in result["log"]], ["CiteprocWarning"])
        self.assertEqual(result["diagnostics"], [])
        self.assertTrue(weavon.convert_with_log("a", "docx", "markdown")["output"].startswith(b"PK"))

    def test_edit_and_read_use_the_same_addresses(self) -> None:
        source = "# T\n\nold text\n\nmore old text\n"
        edited = weavon.edit(source, "old", "new", from_format="markdown", source_name="n.md", address="b2")
        self.assertEqual(edited["output"], "# T\n\nnew text\n\nmore old text\n")
        self.assertEqual([change["address"] for change in edited["receipt"]["changes"]], ["n.md#b2"])
        self.assertEqual(weavon.read(edited["output"], "markdown", address="b2")["text"].strip(), "new text")
        with self.assertRaisesRegex(WeavonInvalidArgError, "2 times"):
            weavon.edit(source, "old", "new", from_format="markdown")
        with self.assertRaises(WeavonConvertError):
            weavon.edit(source, "T", "U", from_format="markdown", expect_sha256="0" * 64)

    def test_edit_of_a_docx_is_a_tracked_change(self) -> None:
        source = weavon.convert_bytes("old text", "docx", "markdown")
        author = {"author": "Ada", "date": "2024-05-01T00:00:00Z"}
        edited = weavon.edit(source, "old", "new", from_format="docx", track_changes=author)
        with zipfile.ZipFile(io.BytesIO(edited["output"])) as result:
            document = result.read("word/document.xml")
        self.assertIn(b'w:author="Ada"', document)
        self.assertIn(b"<w:ins ", document)

    def test_errors_do_not_change_later_calls(self) -> None:
        bad: List[Dict[str, Any]] = [
            {"source": "a", "to_format": "nope"},
            {"source": b"PK\x03\x04\xff\xff", "to_format": "html", "from_format": "docx"},
            {"source": b"\xff\xfe\x00", "to_format": "html", "from_format": "markdown"},
            {"source": "{", "to_format": "html", "from_format": "json"},
            {"source": "a", "to_format": "html", "template": "$if("},
            {"source": "a", "to_format": "html", "filters": [{"wasm": b"\x00\x01"}]},
        ]
        expected = weavon.convert(SAMPLE_DOC, "html", "markdown", standalone=True)
        for call in bad:
            with self.subTest(call=call), self.assertRaises(WeavonError):
                weavon.convert(**call)
            self.assertEqual(weavon.convert(SAMPLE_DOC, "html", "markdown", standalone=True), expected)
        with self.assertRaisesRegex(TypeError, "not_an_option"):
            weavon.convert("a", "html", not_an_option=1)

    def test_a_token_or_a_timeout_stops_each_call(self) -> None:
        large = large_markdown(20_000)
        doc = Document.parse(large, "markdown")
        calls: Dict[str, Callable[..., Any]] = {
            "convert": lambda **stop: weavon.convert(large, "html", "markdown", **stop),
            "convert_with_log": lambda **stop: weavon.convert_with_log(large, "html", "markdown", **stop),
            "parse": lambda **stop: weavon.parse(large, "markdown", **stop),
            "chunk": lambda **stop: weavon.chunk(large, "markdown", **stop),
            "diff": lambda **stop: weavon.diff(large, large + "end", old_format="markdown", **stop),
            "lint": lambda **stop: weavon.lint(large, "markdown", **stop),
            "inspect": lambda **stop: weavon.inspect(large, "markdown", **stop),
            "extract": lambda **stop: weavon.extract(large, "markdown", **stop),
            "check": lambda **stop: weavon.check(large, "markdown", **stop),
            "edit": lambda **stop: weavon.edit(large, "Part 7\n", "x", from_format="markdown", **stop),
        }
        for name, call in calls.items():
            with self.subTest(timeout=name), self.assertRaises(weavon.WeavonTimeoutError):
                call(timeout_ms=1)
        calls["Document.parse"] = lambda **stop: Document.parse(large, "markdown", **stop)
        calls["Document.to_format"] = lambda **stop: doc.to_format("latex", **stop)
        calls["Document.to_pdf"] = doc.to_pdf
        calls["Document.chunks"] = doc.chunks
        for name, call in calls.items():
            with self.subTest(token=name):
                token = CancelToken()
                canceller = threading.Thread(target=token.cancel)
                with self.assertRaises(weavon.WeavonCancelledError):
                    canceller.start()
                    call(cancel_token=token)
                canceller.join()

    def test_a_stopped_call_does_not_keep_the_document_busy(self) -> None:
        doc = Document.parse(large_markdown(20_000), "markdown")
        token = CancelToken()
        threading.Timer(0.005, token.cancel).start()
        with self.assertRaises(weavon.WeavonCancelledError):
            doc.to_pdf(cancel_token=token)
        self.assertEqual(doc.meta(), {})
        doc.walk({"Header": lambda node: []})
        self.assertNotIn("<h2", doc.to_format("html"))

    def test_a_stop_does_not_wait_for_a_filter(self) -> None:
        with self.assertRaises(weavon.WeavonTimeoutError):
            weavon.convert("a", "html", "markdown", timeout_ms=10, filters=[lambda doc: time.sleep(0.05)])


if __name__ == "__main__":
    unittest.main()
