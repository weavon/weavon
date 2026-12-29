"""Tests of the stages and the diagnostics that the C library gives through ctypes.

Run them with WEAVON_LIB_PATH set to the library:

    WEAVON_LIB_PATH=.../libweavon_c.dylib python3 -m unittest bindings/python/tests/test_progress.py -v
"""

from __future__ import annotations

import sys
import threading
import unittest
from pathlib import Path
from typing import Any, Dict, List

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import weavon  # noqa: E402
from weavon import (  # noqa: E402
    CompatMode,
    Document,
    WeavonCancelledError,
    WeavonClient,
    WeavonConvertError,
    WeavonError,
    WeavonInvalidArgError,
    WeavonTimeoutError,
)

CROSSREF = "See @fig:none.\n"
CROSSREF_WARNING = {
    "code": "W_CROSSREF_UNRESOLVED",
    "severity": "warning",
    "message": "the cross-reference @fig:none has no target",
    "location": None,
    "secondary": [],
    "help": "add the label {#fig:none} to a figure, table, equation, listing or heading",
    "suggestion": None,
}
BAD_DIAGRAM = "# Title\n\n```mermaid\nnot a diagram\n```\n"


class DocumentProgressTest(unittest.TestCase):
    def test_cancel_from_lint_progress_stops_the_call(self) -> None:
        document = Document.parse("# Test")
        for lint in (document.lint, lambda **opts: weavon.lint("# Test", **opts)):
            token = weavon.CancelToken()
            with self.subTest(lint=lint.__name__), self.assertRaises(WeavonCancelledError):
                lint(progress=lambda _: token.cancel(), cancel_token=token)


class ClientTest(unittest.TestCase):
    """The ctypes client. It uses the C library also when the native extension is active."""

    client: WeavonClient

    @classmethod
    def setUpClass(cls) -> None:
        cls.client = WeavonClient()

    def setUp(self) -> None:
        self.events: List[Dict[str, Any]] = []

    def stages(self) -> List[str]:
        return [event["stage"] for event in self.events]

    def test_a_successful_conversion_gives_its_warnings(self) -> None:
        result = self.client.convert_with_diagnostics(CROSSREF, "html", "markdown+x_crossref")
        self.assertIn(b"<p>See", result["output"])
        self.assertEqual(result["diagnostics"], [CROSSREF_WARNING])

    def test_a_warning_has_the_place_of_its_cause(self) -> None:
        result = self.client.convert_with_diagnostics(BAD_DIAGRAM, "html", "markdown+x_diagrams")
        self.assertTrue(result["output"])
        (warning,) = result["diagnostics"]
        self.assertEqual(warning["severity"], "warning")
        location = warning["location"]
        self.assertEqual((location["file"], location["start_line"], location["start_col"]), ("", 4, 1))

    def test_a_document_without_problems_has_no_diagnostics(self) -> None:
        result = self.client.convert_with_diagnostics("*a*", "html", "markdown")
        self.assertEqual(result, {"output": b"<p><em>a</em></p>\n", "diagnostics": []})

    def test_the_stages_come_from_the_conversion_in_order(self) -> None:
        for from_format, to_format, stages in (
            ("markdown", "html", ["read", "write"]),
            ("markdown", "pdf", ["read", "write"]),
            ("markdown+x_include+x_crossref", "html", ["read", "include", "crossref", "write"]),
        ):
            with self.subTest(from_format=from_format, to_format=to_format):
                self.events.clear()
                output = self.client.convert_bytes(CROSSREF, to_format, from_format, progress=self.events.append)
                self.assertEqual(self.stages(), stages)
                self.assertEqual(output, self.client.convert_bytes(CROSSREF, to_format, from_format))
        self.assertEqual(
            self.events[0], {"stage": "read", "file_index": None, "file_total": None, "message": None}
        )

    def test_the_callback_runs_on_the_thread_of_the_caller(self) -> None:
        threads: List[int] = []
        self.client.convert("a", "html", "markdown", progress=lambda _: threads.append(threading.get_ident()))
        self.assertEqual(threads, [threading.get_ident()] * 2)

    def test_options_reach_the_conversion(self) -> None:
        options: Dict[str, Any] = {"standalone": True, "toc": True, "mode": CompatMode.PANDOC, "math": "plain"}
        plain = self.client.convert("# A\n\n$x$", "html", "markdown", **options)
        watched = self.client.convert("# A\n\n$x$", "html", "markdown", progress=self.events.append, **options)
        self.assertEqual(plain, watched)
        reference = self.client.convert_bytes("# Style", "docx", "markdown")
        for progress in (None, self.events.append):
            output = self.client.convert_bytes("a", "docx", "markdown", reference_doc=reference, progress=progress)
            self.assertTrue(output.startswith(b"PK"))

    def test_an_exception_in_the_callback_stops_the_conversion(self) -> None:
        token = weavon.CancelToken()

        def broken(event: Dict[str, Any]) -> None:
            self.events.append(event)
            raise ValueError("full")

        for cancel_token in (None, token):
            self.events.clear()
            with self.assertRaisesRegex(WeavonConvertError, "progress callback failed: full") as caught:
                self.client.convert("a", "html", "markdown", progress=broken, cancel_token=cancel_token)
            self.assertIsInstance(caught.exception.__cause__, ValueError)
            self.assertEqual(self.stages(), ["read"])
        self.assertFalse(token.is_cancelled())
        self.assertEqual(self.client.convert("a", "html", "markdown", cancel_token=token), "<p>a</p>\n")

    def test_a_keyboard_interrupt_in_the_callback_reaches_the_caller(self) -> None:
        def interrupt(_: Dict[str, Any]) -> None:
            raise KeyboardInterrupt

        with self.assertRaises(KeyboardInterrupt):
            self.client.convert("a", "html", "markdown", progress=interrupt)

    def test_the_callback_can_cancel_the_token_of_the_call(self) -> None:
        token = weavon.CancelToken()

        def cancel(event: Dict[str, Any]) -> None:
            self.events.append(event)
            token.cancel()

        with self.assertRaises(WeavonCancelledError):
            self.client.convert("a", "html", "markdown", progress=cancel, cancel_token=token)
        self.assertEqual(self.stages(), ["read"])

    def test_the_callback_can_convert_a_different_document(self) -> None:
        inner: List[Any] = []

        def nested(_: Dict[str, Any]) -> None:
            inner.append(self.client.convert_with_diagnostics(CROSSREF, "html", "markdown+x_crossref"))

        self.client.convert("a", "html", "markdown", progress=nested)
        self.assertEqual([result["diagnostics"] for result in inner], [[CROSSREF_WARNING]] * 2)

    def test_errors_keep_their_type(self) -> None:
        with self.assertRaises(WeavonConvertError):
            self.client.convert_with_diagnostics("a", "no-such-writer", "markdown")
        with self.assertRaises(WeavonInvalidArgError):
            self.client.convert_with_diagnostics("a", "html", "markdown", math="nope")
        with self.assertRaises(WeavonTimeoutError):
            self.client.convert_with_diagnostics("a\n\n" * 200_000, "html", "markdown", timeout_ms=1)
        with self.assertRaises(TypeError):
            self.client.convert("a", "html", "markdown", progress="no function")  # type: ignore[arg-type]

    def test_threads_with_one_token_keep_their_own_events(self) -> None:
        token = weavon.CancelToken()
        results: List[Any] = []

        def work() -> None:
            for _ in range(20):
                stages: List[str] = []
                result = self.client.convert_with_diagnostics(
                    CROSSREF, "html", "markdown+x_crossref", cancel_token=token,
                    progress=lambda event, stages=stages: stages.append(event["stage"]),
                )
                results.append((stages, result["diagnostics"]))

        threads = [threading.Thread(target=work) for _ in range(6)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join(60)
        self.assertEqual(results, [(["read", "crossref", "write"], [CROSSREF_WARNING])] * 120)

    def test_an_older_library_says_which_version_is_necessary(self) -> None:
        class OldLibrary:
            pass

        client = WeavonClient.__new__(WeavonClient)
        client._lib = OldLibrary()  # type: ignore[assignment]
        with self.assertRaisesRegex(WeavonInvalidArgError, "0.3.3 or newer"):
            client.convert("a", "html", "markdown", progress=print)


class PackageTest(unittest.TestCase):
    """The functions of the package. Both backends give the same result."""

    def test_convert_with_diagnostics(self) -> None:
        result = weavon.convert_with_diagnostics(CROSSREF, "html", "markdown+x_crossref")
        self.assertIsInstance(result["output"], str)
        self.assertEqual(result["diagnostics"], [CROSSREF_WARNING])
        self.assertTrue(weavon.convert_with_diagnostics("a", "docx", "markdown")["output"].startswith(b"PK"))

    def test_convert_reports_the_stages_of_the_conversion(self) -> None:
        stages: List[str] = []
        weavon.convert(CROSSREF, "html", "markdown+x_crossref", progress=lambda event: stages.append(event["stage"]))
        self.assertEqual(stages, ["read", "crossref", "write"])

    def test_a_document_reports_only_its_own_stages(self) -> None:
        stages: List[str] = []

        def progress(event: Dict[str, Any]) -> None:
            stages.append(event["stage"])

        document = Document.parse("# A", "markdown", progress=progress)
        self.assertEqual(stages, ["read"])
        document.to_format("html", progress=progress)
        self.assertEqual(stages, ["read", "write"])
        document.to_pdf(progress=progress)
        self.assertEqual(stages, ["read", "write", "layout", "write"])

    def test_an_exception_in_the_callback_is_an_error_of_the_call(self) -> None:
        def broken(_: Dict[str, Any]) -> None:
            raise ValueError("full")

        with self.assertRaisesRegex(WeavonError, "progress callback failed: full"):
            weavon.convert("a", "html", "markdown", progress=broken)


if __name__ == "__main__":
    unittest.main()
