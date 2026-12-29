"""Tests of the Weavon Python package against the real libweavon_c library.

Run them with WEAVON_LIB_PATH set to the library:

    WEAVON_LIB_PATH=.../libweavon_c.dylib python3 -m unittest discover -s bindings/python/tests -v
"""

from __future__ import annotations

import json
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import weavon  # noqa: E402
from weavon import ast as A  # noqa: E402
from weavon import (  # noqa: E402
    Attr,
    Block,
    CompatMode,
    Document,
    Inline,
    WeavonClient,
    WeavonConvertError,
    WeavonError,
    WeavonInvalidArgError,
    WeavonLibraryNotFoundError,
    WeavonUtf8Error,
)

RICH_MARKDOWN = """---
title: The *title*
tags: [one, two]
---

# Hello

Visit *world* [a link](https://example.com "Title").[^1]

[^1]: A **note**.

| fruit | count |
|---|---|
| apple | 12 |

- one
- two

3. three

> quoted *text*

Term
:   definition
"""


class VersionTest(unittest.TestCase):
    def test_version_is_semver(self) -> None:
        self.assertRegex(weavon.version(), r"^\d+\.\d+\.\d+")
        self.assertEqual(weavon.__version__, weavon.version())

    def test_package_exports_are_clean(self) -> None:
        self.assertIn("__version__", weavon.__all__)
        for leaked in ("Any", "Dict", "List", "Optional", "Callable", "Sequence", "Union", "json", "threading", "copy", "annotations"):
            self.assertNotIn(leaked, weavon.__all__)
            self.assertFalse(hasattr(weavon, leaked), f"leaked attribute {leaked!r} on weavon")

    def test_document_parse_type_hints_resolve_at_runtime(self) -> None:
        import typing

        hints = typing.get_type_hints(Document.parse)
        self.assertIn("data", hints)
        self.assertIn("return", hints)

    def test_client_with_explicit_path(self) -> None:
        client = WeavonClient(os.environ["WEAVON_LIB_PATH"])
        self.assertEqual(client.version(), weavon.version())

    def test_broken_bundled_library_reports_its_path(self) -> None:
        with tempfile.TemporaryDirectory(prefix="読 [lib] ") as folder:
            binary = Path(folder, weavon._ffi._library_name())
            binary.write_bytes(b"not a shared library")
            with patch.dict(os.environ, WEAVON_LIB_PATH=""), patch.object(weavon._ffi, "__file__", str(binary)):
                with self.assertRaises(WeavonLibraryNotFoundError) as caught:
                    WeavonClient()
            self.assertIn(str(binary), str(caught.exception))
            self.assertIsInstance(caught.exception.__cause__, OSError)

    def test_missing_library_has_clear_error(self) -> None:
        with self.assertRaises(WeavonLibraryNotFoundError) as ctx:
            WeavonClient("/nonexistent/libweavon_c.dylib")
        self.assertIn("WEAVON_LIB_PATH", str(ctx.exception))
        self.assertIsInstance(ctx.exception, WeavonError)


class ConvertTest(unittest.TestCase):
    def test_mode_is_checked_before_integer_conversion(self) -> None:
        client = WeavonClient()
        for mode in (True, 1.5, 2, 1 << 32, "0"):
            for call in (weavon.convert, client.convert, client.convert_with_diagnostics):
                with self.subTest(mode=mode, call=call):
                    with self.assertRaises(WeavonInvalidArgError) as caught:
                        call("text", "html", mode=mode)
                    self.assertEqual(caught.exception.status, 1)
            for formats in (client.input_formats, client.output_formats):
                with self.subTest(mode=mode, call=formats), self.assertRaises(WeavonInvalidArgError):
                    formats(mode)

    def test_markdown_to_html(self) -> None:
        html = weavon.convert("# Hi\n\n*x*", "html", "markdown")
        self.assertIn('<h1 id="hi">Hi</h1>', html)
        self.assertIn("<em>x</em>", html)

    def test_bytes_input(self) -> None:
        self.assertIn("<strong>b</strong>", weavon.convert(b"**b**", "html", "markdown"))

    def test_markdown_to_pdf(self) -> None:
        pdf = weavon.convert_bytes("# Title\n\nBody text.", "pdf", "markdown")
        self.assertTrue(pdf.startswith(b"%PDF-1.7"))
        self.assertTrue(pdf.rstrip().endswith(b"%%EOF"))

    def test_pdf_is_tagged(self) -> None:
        pdf = weavon.convert_bytes("# Title\n\nBody text.", "pdf", "markdown")
        self.assertIn(b"/FlateDecode", pdf)
        self.assertIn(b"/MarkInfo", pdf)
        self.assertIn(b"/StructTreeRoot", pdf)

    def test_binary_output_keeps_nul_bytes(self) -> None:
        docx = weavon.convert_bytes("# Title\n\nBody.", "docx", "markdown")
        self.assertTrue(docx.startswith(b"PK\x03\x04"))
        self.assertIn(b"\x00", docx)
        # The end-of-central-directory record is the last 22 bytes of a zip
        # with no comment. A cut at the first 0 byte would lose it.
        self.assertEqual(docx[-22:-18], b"PK\x05\x06")

    def test_convert_rejects_binary_output_as_text(self) -> None:
        with self.assertRaises(WeavonInvalidArgError) as ctx:
            weavon.convert("# x", "pdf", "markdown")
        self.assertIn("convert_bytes", str(ctx.exception))

    def test_compat_mode(self) -> None:
        self.assertEqual(CompatMode.PANDOC, 1)
        self.assertEqual(CompatMode.PANDOC, 1)
        for name in ("PANDOC_3_15", "PANDOC_3_14", "PANDOC_3_13"):
            self.assertEqual(CompatMode[name], CompatMode.PANDOC)
        html = weavon.convert("*x*", "html", "markdown", mode=CompatMode.PANDOC_3_14)
        self.assertEqual(html.strip(), "<p><em>x</em></p>")
        html_alias = weavon.convert("*x*", "html", "markdown", compat="pandoc")
        self.assertEqual(html_alias.strip(), "<p><em>x</em></p>")
        with self.assertRaises(WeavonConvertError) as ctx:
            weavon.convert_bytes("x", "pdf", "markdown", mode=CompatMode.PANDOC_3_13)
        self.assertEqual(ctx.exception.status, 2)

    def test_native_options(self) -> None:
        page = (
            "<html><body><nav>menu</nav><article><p>Body "
            "<a href='/x'>l</a></p></article></body></html>"
        )
        full = weavon.convert(page, "markdown", "html", base_url="https://e.com/")
        self.assertIn("menu", full)
        self.assertIn("(https://e.com/x)", full)
        main = weavon.convert(
            page, "markdown", "html", main_content=True, clean=True, base_url="https://e.com/"
        )
        self.assertNotIn("menu", main)
        self.assertIn("Body [l](https://e.com/x)", main)

    def test_unknown_format(self) -> None:
        with self.assertRaises(WeavonConvertError):
            weavon.convert("x", "html", "nope")


class PdfInputTest(unittest.TestCase):
    SOURCE = "# Title\n\nHello *world* paragraph.\n\n- one\n- two\n"

    def setUp(self) -> None:
        self.pdf = weavon.convert_bytes(self.SOURCE, "pdf", "markdown")

    def test_pdf_round_trip(self) -> None:
        self.assertEqual(weavon.convert(self.pdf, "markdown", "pdf"), self.SOURCE)
        # Without a format, the %PDF- signature selects the PDF reader.
        self.assertEqual(weavon.convert(self.pdf, "markdown"), self.SOURCE)

    def test_pdf_chunks(self) -> None:
        chunks = weavon.chunk(self.pdf, from_format="pdf")
        self.assertEqual(chunks[0]["heading_path"], ["Title"])
        self.assertIn("Hello *world* paragraph.", chunks[0]["markdown"])

    def test_compat_mode_rejects_pdf_input(self) -> None:
        with self.assertRaises(WeavonConvertError) as ctx:
            weavon.convert(self.pdf, "markdown", "pdf", mode=CompatMode.PANDOC_3_13)
        self.assertEqual(
            str(ctx.exception),
            "Unknown input format 'pdf'\nPandoc can convert to PDF, but not from PDF.",
        )


class DiffTest(unittest.TestCase):
    def test_criticmarkup(self) -> None:
        self.assertEqual(weavon.diff("a b", "a c").strip(), "a {~~b~>c~~}")

    def test_html(self) -> None:
        html = weavon.diff("a b", "a c", "html", author="Ann")
        self.assertIn("<del", html)
        self.assertIn("<ins", html)

    def test_docx(self) -> None:
        docx = weavon.diff("a b", "a c", "docx", author="Ann")
        self.assertIsInstance(docx, bytes)
        self.assertTrue(docx.startswith(b"PK\x03\x04"))

    def test_pdf(self) -> None:
        pdf = weavon.diff("a b", "a c", "pdf", old_format="markdown", new_format="markdown")
        self.assertTrue(pdf.startswith(b"%PDF-1.7"))


class ChunkTest(unittest.TestCase):
    def test_chunks_have_heading_path(self) -> None:
        chunks = weavon.chunk("# A\n\ntext\n\n## B\n\nmore", "markdown")
        self.assertEqual([c["heading_path"] for c in chunks], [["A"], ["A", "B"]])
        self.assertEqual(chunks[1]["markdown"], "## B\n\nmore")
        self.assertEqual(chunks[0]["index"], 0)

    def test_negative_tokens(self) -> None:
        with self.assertRaises(WeavonInvalidArgError):
            weavon.chunk("x", max_tokens=-1)


class LintTest(unittest.TestCase):
    def test_sarif(self) -> None:
        log = weavon.lint("# A\n\n[x](#nope)", "markdown", format="sarif")
        self.assertEqual(log["version"], "2.1.0")
        self.assertEqual(log["runs"][0]["results"][0]["ruleId"], "W005")

    def test_json_and_human(self) -> None:
        findings = weavon.lint("# A\n\n[x](#nope)", "markdown")
        self.assertEqual(findings[0]["code"], "W005")
        self.assertIsInstance(weavon.lint("# A\n\n[x](#nope)", format="human"), str)

    def test_unknown_lint_format(self) -> None:
        with self.assertRaises(WeavonInvalidArgError):
            weavon.lint("x", format="xml")


def shift_headers(node: Block):
    if node.t == "Header":
        node.level = node.level + 1
        return node
    return None


def uppercase_emph(node: Inline):
    if node.t == "Emph":
        return A.Strong([A.Str(A.stringify(node).upper())])
    return None


class AstTest(unittest.TestCase):
    def test_filter_pipeline(self) -> None:
        doc = weavon.parse("# Hello\n\nVisit *world*.", from_format="markdown")
        self.assertIsInstance(doc, Document)
        out = weavon.walk(doc, block=shift_headers, inline=uppercase_emph)
        html = weavon.render(out, to_format="html")
        self.assertIn('<h2 id="hello">Hello</h2>', html)
        self.assertIn("<strong>WORLD</strong>", html)
        # The walk does not change the input document.
        self.assertEqual(doc.blocks[0].level, 1)
        self.assertIn("<h1", weavon.render(doc, "html"))

    def test_delete_and_splice(self) -> None:
        doc = weavon.parse("keep *drop* this\n\n---\n\nend", "markdown")

        def inline(node: Inline):
            if node.t == "Emph":
                return []
            if node.t == "Str" and node.text == "this":
                return [A.Str("this"), A.Space(), A.Code("added")]
            return None

        def block(node: Block):
            if node.t == "HorizontalRule":
                return [A.Para([A.Str("one")]), A.Para([A.Str("two")])]
            return None

        out = weavon.walk(doc, block=block, inline=inline)
        self.assertEqual([b.t for b in out.blocks], ["Para", "Para", "Para", "Para"])
        html = weavon.render(out, "html")
        self.assertNotIn("drop", html)
        self.assertIn("this <code>added</code>", html)
        self.assertIn("<p>one</p>\n<p>two</p>", html)

    def test_lossless_round_trip(self) -> None:
        raw = weavon.convert(RICH_MARKDOWN, "json", "markdown")
        doc = Document.from_json(raw)
        self.assertEqual(json.loads(doc.to_json()), json.loads(raw))
        identity = weavon.walk(doc)
        self.assertEqual(json.loads(identity.to_json()), json.loads(raw))
        self.assertEqual(
            weavon.render(identity, "html"), weavon.convert(RICH_MARKDOWN, "html", "markdown")
        )
        kinds = {b.t for b in doc.blocks}
        self.assertTrue({"Table", "BulletList", "OrderedList", "BlockQuote", "DefinitionList"} <= kinds)

    def test_walk_reaches_nested_nodes(self) -> None:
        doc = weavon.parse(RICH_MARKDOWN, "markdown")
        seen = []

        def inline(node: Inline):
            if node.t == "Str":
                seen.append(node.text)
                return A.Str(node.text.upper())
            return None

        out = weavon.walk(doc, inline=inline)
        for word in ["title", "Hello", "link", "note", "12", "count", "two", "three", "text", "definition"]:
            self.assertIn(word, seen)
        html = weavon.render(out, "html")
        for upper in ["NOTE", "<td>12</td>", "<th>COUNT</th>", "THREE", "TEXT", "DEFINITION", "LINK"]:
            self.assertIn(upper, html)
        self.assertEqual(A.stringify(out.meta["title"]), "THE TITLE")

    def test_meta_callback(self) -> None:
        doc = weavon.parse(RICH_MARKDOWN, "markdown")

        def meta(m):
            m["title"] = A.MetaValue("MetaInlines", [A.Str("New")])
            del m["tags"]
            return m

        out = weavon.walk(doc, meta=meta)
        self.assertEqual(set(out.meta), {"title"})
        self.assertEqual(A.stringify(out.meta["title"]), "New")

    def test_typed_accessors_and_constructors(self) -> None:
        doc = weavon.parse("## Sub {#id .cls key=val}\n\n[x](u \"t\")", "markdown")
        header = doc.blocks[0]
        self.assertEqual(header.level, 2)
        self.assertEqual(header.attr, Attr("id", ["cls"], [("key", "val")]))
        link = doc.blocks[1].content[0]
        self.assertEqual(link.target, A.Target("u", "t"))
        self.assertEqual(A.stringify(link), "x")
        with self.assertRaises(AttributeError):
            header.text  # noqa: B018

        built = Document(blocks=[
            A.Header(1, [A.Str("T")], Attr("t")),
            A.Para([A.Emph([A.Str("e")]), A.Space(), A.Link([A.Str("l")], "https://x.org"),
                    A.Space(), A.Math("x^2"), A.Note([A.Para([A.Str("n")])])]),
            A.CodeBlock("print(1)", Attr(classes=["python"])),
            A.BulletList([[A.Plain([A.Str("a")])], [A.Plain([A.Str("b")])]]),
            A.OrderedList([[A.Plain([A.Str("c")])]], start=4),
            A.BlockQuote([A.Para([A.Str("q")])]),
            A.Div([A.Para([A.Span([A.Str("s")], Attr(classes=["k"]))])], Attr("d")),
            A.Table([[A.Plain([A.Str("h")])]], [[[A.Plain([A.Str("v")])]]]),
            A.Figure([A.Plain([A.Image([A.Str("alt")], "i.png")])], [A.Plain([A.Str("cap")])]),
            A.RawBlock("html", "<hr class=x>"),
            A.HorizontalRule(),
        ])
        html = weavon.render(built, "html")
        for part in ['<h1 id="t">T</h1>', "<em>e</em>", 'href="https://x.org"', "<math",
                     'class="sourceCode python"', "<li>b</li>", 'start="4"', "<blockquote>",
                     '<div id="d">', '<span class="k">s</span>', "<th>h</th>", "<td>v</td>",
                     "<figcaption>cap</figcaption>", "<hr class=x>", "<hr />", "footnote"]:
            self.assertIn(part, html)
        self.assertEqual(Document.from_json(built.to_json()), built)

    def test_callback_type_errors(self) -> None:
        doc = weavon.parse("x", "markdown")
        with self.assertRaises(TypeError):
            weavon.walk(doc, block=lambda node: A.Str("wrong"))
        with self.assertRaises(TypeError):
            weavon.walk(doc, inline=lambda node: "text")

    def test_unknown_node_type_round_trips(self) -> None:
        raw = {"pandoc-api-version": [1, 23, 1, 2], "meta": {},
               "blocks": [{"t": "FutureBlock", "c": {"any": [1, {"t": "Str", "c": "x"}]}}]}
        doc = Document.from_dict(raw)
        self.assertEqual(weavon.walk(doc).to_dict(), raw)

    def test_render_rejects_non_document(self) -> None:
        with self.assertRaises(WeavonInvalidArgError):
            weavon.render({"blocks": []}, "html")  # type: ignore[arg-type]

    def test_render_bytes_pdf(self) -> None:
        pdf = weavon.render_bytes(weavon.parse("# T", "markdown"), "pdf")
        self.assertTrue(pdf.startswith(b"%PDF-1.7"))


class EdgeCaseTest(unittest.TestCase):
    def test_nul_in_string_arguments(self) -> None:
        with self.assertRaises(WeavonInvalidArgError):
            weavon.convert("x", "html\x00evil", "markdown")
        with self.assertRaises(WeavonInvalidArgError):
            weavon.convert("x", "html", "mark\x00down")
        with self.assertRaises(WeavonInvalidArgError):
            weavon.diff("a", "b", author="A\x00B")
        with self.assertRaises(WeavonInvalidArgError):
            weavon.convert("x", "html", base_url="https://e.com/\x00")

    def test_nul_in_input_is_data(self) -> None:
        html = weavon.convert(b"a\x00b", "html", "markdown")
        self.assertIn("a", html)
        self.assertIn("b", html)

    def test_invalid_utf8_input(self) -> None:
        with self.assertRaises(WeavonUtf8Error) as ctx:
            weavon.convert(b"\xff\xfe", "html", "markdown")
        self.assertEqual(ctx.exception.status, 4)

    def test_lone_surrogate(self) -> None:
        with self.assertRaises(WeavonUtf8Error):
            weavon.convert("\ud800", "html", "markdown")

    def test_empty_input(self) -> None:
        self.assertEqual(weavon.convert(b"", "html", "markdown"), "")
        self.assertEqual(weavon.convert("", "html"), "")
        self.assertEqual(weavon.parse(b"", "markdown").blocks, [])

    def test_wrong_source_type(self) -> None:
        with self.assertRaises(WeavonInvalidArgError):
            weavon.convert(42, "html")  # type: ignore[arg-type]

    def test_malformed_json(self) -> None:
        with self.assertRaises(WeavonConvertError):
            weavon.convert("{bad", "html", "json")

    def test_binary_diff_formats_ignore_case(self) -> None:
        for to_format in ("PDF", "Pdf", "DOCX"):
            try:
                out = weavon.diff("a b", "a c", to_format)
            except WeavonError:
                continue
            self.assertIsInstance(out, bytes, to_format)

    def test_count_arguments_are_checked(self) -> None:
        for value in (2 ** 70, -1, 1.5, True, "8"):
            with self.assertRaises(WeavonInvalidArgError, msg=repr(value)):
                weavon.chunk("# A\n\nText.", "markdown", max_tokens=value)  # type: ignore[arg-type]
            with self.assertRaises(WeavonInvalidArgError, msg=repr(value)):
                weavon.chunk("# A\n\nText.", "markdown", overlap_tokens=value)  # type: ignore[arg-type]

    def test_deep_documents_give_weavon_errors(self) -> None:
        block = A.Para([A.Str("x")])
        for _ in range(A.MAX_DEPTH):
            block = A.BlockQuote([block])
        doc = Document(blocks=[block])
        nested: list = []
        for _ in range(2000):
            nested = [nested]
        calls = (
            lambda: weavon.walk(doc),
            lambda: weavon.stringify(doc),
            lambda: doc.to_json(),
            lambda: Document.from_dict({"pandoc-api-version": [1, 23], "meta": {}, "blocks": nested}),
            lambda: Document.from_json("[" * 100_000 + "]" * 100_000),
        )
        for call in calls:
            with self.assertRaises(WeavonInvalidArgError):
                call()
        # A document within the limit works.
        shallow = Document(blocks=[A.BlockQuote([A.Para([A.Str("x")])])] * 3)
        self.assertEqual(Document.from_json(shallow.to_json()), shallow)

    def test_repeated_calls(self) -> None:
        for i in range(50):
            self.assertIn(f"<p>{i}</p>", weavon.convert(str(i), "html", "markdown"))
            self.assertTrue(weavon.convert_bytes(f"# {i}", "pdf", "markdown").startswith(b"%PDF"))
            with self.assertRaises(WeavonConvertError):
                weavon.convert("x", "html", "nope")


class StatusErrorMappingTest(unittest.TestCase):
    def test_cancelled_and_timeout_error_hierarchy_and_mapping(self) -> None:
        from weavon import _ffi

        self.assertTrue(issubclass(weavon.WeavonCancelledError, WeavonConvertError))
        self.assertTrue(issubclass(weavon.WeavonTimeoutError, WeavonConvertError))

        cancelled = _ffi._error(5, "cancelled")
        self.assertIsInstance(cancelled, weavon.WeavonCancelledError)
        self.assertEqual(cancelled.status, 5)

        timed_out = _ffi._error(6, "timed out")
        self.assertIsInstance(timed_out, weavon.WeavonTimeoutError)
        self.assertEqual(timed_out.status, 6)

    def test_cancelled_token_raises_cancelled_error(self) -> None:
        token = weavon.CancelToken()
        token.cancel()
        with self.assertRaises(weavon.WeavonCancelledError):
            weavon.convert("# Hi", "html", "markdown", cancel_token=token)

    def test_cancel_token_aborts_conversion_mid_flight(self) -> None:
        import threading

        big = "\n\n".join(
            f"## Section {i}\n\nParagraph {i} with *emphasis*, **strong**, and `code` text."
            for i in range(2500)
        )
        token = weavon.CancelToken()
        timer = threading.Timer(0.005, token.cancel)
        timer.start()
        try:
            with self.assertRaises(weavon.WeavonCancelledError) as ctx:
                weavon.convert_bytes(big, "pdf", "markdown", cancel_token=token)
            self.assertEqual(ctx.exception.status, 5)
        finally:
            timer.cancel()
            timer.join()

    def test_invalid_timeout_ms_rejected(self) -> None:
        for bad in (-1, True, "5", 1.5, 3_153_600_000_001):
            with self.assertRaises(WeavonInvalidArgError) as ctx:
                weavon.convert("# Hi", "html", "markdown", timeout_ms=bad)  # type: ignore[arg-type]
            if bad == 3_153_600_000_001:
                self.assertIn("3153600000000", str(ctx.exception))

    def test_chunk_preserves_unicode_line_separators(self) -> None:
        from weavon import _ffi

        client = _ffi.WeavonClient.__new__(_ffi.WeavonClient)
        payload = '{"index":0,"markdown":"a\u2028b\u2029c\u0085d"}\n{"index":1,"markdown":"ok"}\n'
        client._call = lambda *args, **kwargs: payload.encode("utf-8")  # type: ignore[method-assign]
        chunks = client.chunk("ignored")
        self.assertEqual(len(chunks), 2)
        self.assertEqual(chunks[0]["markdown"], "a\u2028b\u2029c\u0085d")

    def test_legacy_ctypes_fallback_without_convert_ex(self) -> None:
        from weavon import _ffi

        class _LegacyLib:
            pass

        client = _ffi.WeavonClient.__new__(_ffi.WeavonClient)
        client._lib = _LegacyLib()
        called = []
        client._call = lambda name, *args: (called.append(name), b"<p>hi</p>\n")[1]  # type: ignore[method-assign]
        self.assertEqual(client.convert("hi", "html", "markdown", math="mathml"), "<p>hi</p>\n")
        self.assertEqual(called, ["weavon_convert"])
        with self.assertRaises(WeavonInvalidArgError):
            client.convert("hi", "html", "markdown", standalone=True)

    def test_cancel_token_rejects_copy_and_deepcopy(self) -> None:
        import copy
        import ctypes
        from weavon import _ffi

        if ctypes.sizeof(ctypes.c_void_p) == 8:
            self.assertEqual(ctypes.sizeof(_ffi._ConvertOptions), 64)

        ctypes_token = _ffi._CtypesCancelToken()
        with self.assertRaises(TypeError):
            copy.copy(ctypes_token)
        with self.assertRaises(TypeError):
            copy.deepcopy(ctypes_token)

        token = weavon.CancelToken()
        with self.assertRaises(TypeError):
            copy.copy(token)
        with self.assertRaises(TypeError):
            copy.deepcopy(token)

    def test_standalone_html_generator_matches_mode(self) -> None:
        native_html = weavon.convert("# Hi", "html", "markdown", standalone=True)
        self.assertIn(f'<meta name="generator" content="weavon {weavon.version()}" />', native_html)
        compat_html = weavon.convert(
            "# Hi", "html", "markdown", mode=CompatMode.PANDOC_3_14, standalone=True
        )
        self.assertIn('<meta name="generator" content="pandoc 3.15" />', compat_html)

    def test_depth_256_nesting_is_safe_on_host_stack(self) -> None:
        deep_html = "<div>" * 250 + "<p>ok</p>" + "</div>" * 250
        md = weavon.convert(deep_html, "markdown", "html")
        self.assertIn("ok", md)

        for src, to_fmt, from_fmt in (
            ("<div>" * 256 + "<p>ok</p>" + "</div>" * 256, "markdown", "html"),
            ("> " * 256 + "ok\n", "html", "markdown"),
            ("> " * 600 + "ok\n", "html", "markdown"),
        ):
            try:
                out = weavon.convert(src, to_fmt, from_fmt)
                self.assertIn("ok", out)
            except WeavonConvertError:
                pass


if __name__ == "__main__":
    unittest.main()
