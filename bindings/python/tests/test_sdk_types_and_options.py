"""Pure-Python tests for Python SDK typing, ConvertOptions, typo hints, and FFI messages."""

from __future__ import annotations

import ast
import inspect
import sys
import typing
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import weavon  # noqa: E402
from weavon import (  # noqa: E402
    CheckFinding,
    CheckResult,
    Chunk,
    CompatMode,
    ConvertDiagnosticsResult,
    ConvertLogResult,
    ConvertOptions,
    Diagnostic,
    DiagnosticLocation,
    DiagnosticSecondary,
    EditChange,
    EditReceipt,
    EditResult,
    ExtractResult,
    ExtractWarning,
    FormatsResult,
    InspectPart,
    InspectResult,
    LintFinding,
    LogEntry,
    OutlineEntry,
    Revision,
    WeavonInvalidArgError,
    WeavonLibraryNotFoundError,
    _ffi,
    _request,
)


class PythonSdkTypingAndOptionsTest(unittest.TestCase):
    def test_unpack_import_uses_stdlib_on_python_311_plus(self) -> None:
        source = (Path(__file__).resolve().parent.parent / "weavon" / "__init__.py").read_text(encoding="utf-8")
        tree = ast.parse(source)
        found_stdlib = False
        found_fallback = False
        for node in ast.walk(tree):
            if isinstance(node, ast.ImportFrom) and any(alias.name == "Unpack" for alias in node.names):
                if node.module == "typing":
                    found_stdlib = True
                elif node.module == "typing_extensions":
                    found_fallback = True
        self.assertTrue(found_stdlib, "expected stdlib `from typing import Unpack` branch")
        self.assertTrue(found_fallback, "expected `typing_extensions` fallback branch for Python < 3.11")
        if sys.version_info >= (3, 11):
            self.assertTrue(hasattr(typing, "Unpack"))

    def test_package_exports_include_typed_dicts_without_leaking_typing_internals(self) -> None:
        expected = {
            "CheckFinding",
            "CheckResult",
            "Chunk",
            "ConvertDiagnosticsResult",
            "ConvertLogResult",
            "Diagnostic",
            "DiagnosticLocation",
            "DiagnosticSecondary",
            "EditChange",
            "EditReceipt",
            "EditResult",
            "ExtractResult",
            "ExtractWarning",
            "FormatsResult",
            "InspectPart",
            "InspectResult",
            "LintFinding",
            "LogEntry",
            "OutlineEntry",
            "Revision",
        }
        self.assertTrue(expected.issubset(set(weavon.__all__)))
        for leaked in (
            "Any", "Dict", "List", "Literal", "Optional", "Callable", "Sequence",
            "Union", "overload", "sys", "json", "threading", "copy", "annotations",
        ):
            self.assertNotIn(leaked, weavon.__all__)
            self.assertFalse(hasattr(weavon, leaked), f"leaked attribute {leaked!r} on weavon")

    def test_convert_options_includes_all_request_options(self) -> None:
        keys = set(ConvertOptions.__annotations__)
        for required in (
            "max_input_bytes",
            "max_output_bytes",
            "compat_mode",
            "html_math_method",
            "table_of_contents",
            "syntax_highlighting",
            "identifier_prefix",
        ):
            self.assertIn(required, keys)
        accepted = _request.given_options(
            "convert",
            {
                "max_input_bytes": 1024,
                "max_output_bytes": 2048,
                "compat_mode": "pandoc",
                "html_math_method": "mathml",
                "table_of_contents": True,
                "syntax_highlighting": "kate",
                "identifier_prefix": "doc-",
            },
        )
        self.assertEqual(accepted["max_input_bytes"], 1024)
        self.assertEqual(accepted["syntax_highlighting"], "kate")
        self.assertEqual(accepted["identifier_prefix"], "doc-")

    def test_convert_fields_and_ctypes_options_handle_aliases_and_reject_duplicates(self) -> None:
        native_fields = weavon._convert_fields("convert", "html", "markdown", {"compat_mode": "pandoc"})
        self.assertEqual(native_fields["compat"], _ffi.mode_name(CompatMode.PANDOC))
        self.assertNotIn("compat_mode", native_fields)

        with self.assertRaisesRegex(WeavonInvalidArgError, "compat or compat_mode"):
            weavon._convert_fields("convert", "html", "markdown", {"compat": "native", "compat_mode": "pandoc"})

        ctypes_opts = weavon._c_library_options(
            "convert_bytes",
            {"compat_mode": "pandoc", "html_math_method": "mathjax", "table_of_contents": True},
        )
        self.assertEqual(ctypes_opts["mode"], CompatMode.PANDOC)
        self.assertEqual(ctypes_opts["math"], "mathjax")
        self.assertIs(ctypes_opts["toc"], True)

        with self.assertRaisesRegex(WeavonInvalidArgError, "math or html_math_method"):
            weavon._c_library_options("convert_bytes", {"math": "mathml", "html_math_method": "katex"})
        with self.assertRaisesRegex(WeavonInvalidArgError, "toc or table_of_contents"):
            weavon._c_library_options("convert_bytes", {"toc": True, "table_of_contents": False})

    def test_given_options_suggests_close_matches_for_typos(self) -> None:
        with self.assertRaises(TypeError) as ctx:
            _request.given_options("convert", {"standalone_mode": True})
        self.assertIn("Did you mean", str(ctx.exception))
        self.assertIn("'standalone'", str(ctx.exception))

        with self.assertRaises(TypeError) as ctx:
            _request.given_options("convert", {"hightlight_style": "kate"})
        self.assertIn("'highlight_style'", str(ctx.exception))

        with self.assertRaises(TypeError) as ctx:
            _request.given_options("convert", {"toc_dpeth": 2})
        self.assertIn("'toc_depth'", str(ctx.exception))

        with self.assertRaises(TypeError) as ctx:
            _request.given_options("convert", {"zzz_completely_unknown": 1})
        self.assertNotIn("Did you mean", str(ctx.exception))

    def test_structured_return_annotations_use_typed_dicts(self) -> None:
        expected = {
            weavon.formats: "FormatsResult",
            weavon.convert_with_diagnostics: "ConvertDiagnosticsResult",
            weavon.convert_with_log: "ConvertLogResult",
            weavon.chunk: "List[Chunk]",
            weavon.inspect: "InspectResult",
            weavon.extract: "ExtractResult",
            weavon.check: "CheckResult",
            weavon.edit: "EditResult",
        }
        for func, return_type in expected.items():
            with self.subTest(func=func.__name__):
                self.assertEqual(inspect.signature(func).return_annotation, return_type)

        self.assertTrue({"output", "diagnostics"} <= set(ConvertDiagnosticsResult.__annotations__))
        self.assertTrue({"output", "log", "diagnostics"} <= set(ConvertLogResult.__annotations__))
        self.assertTrue({"code", "severity", "message", "location", "secondary", "help", "suggestion"} <= set(Diagnostic.__annotations__))
        self.assertEqual(
            Diagnostic.__required_keys__,
            frozenset({"code", "severity", "message", "location", "secondary", "help", "suggestion"}),
        )
        self.assertEqual(Diagnostic.__optional_keys__, frozenset({"schema_version", "address", "fix"}))
        diagnostic_hints = typing.get_type_hints(Diagnostic)
        self.assertIs(diagnostic_hints["schema_version"], int)
        self.assertEqual(diagnostic_hints["address"], typing.Optional[str])
        self.assertEqual(diagnostic_hints["fix"], typing.Optional[typing.Union[str, typing.Dict[str, typing.Any]]])
        self.assertEqual(LintFinding.__optional_keys__, frozenset({"schema_version", "address", "fix"}))
        self.assertTrue({"code", "severity", "message"} <= set(LintFinding.__annotations__))
        self.assertTrue({"index", "heading_path", "markdown", "token_estimate", "char_count", "block_start", "block_end", "metadata"} <= set(Chunk.__annotations__))
        self.assertTrue({"format", "blocks", "metadata", "outline", "revision", "parts"} <= set(InspectResult.__annotations__))
        self.assertTrue({"text", "revision", "tokens", "truncated", "address", "warnings"} <= set(ExtractResult.__annotations__))
        self.assertEqual(ExtractResult.__optional_keys__, frozenset({"address", "warnings"}))
        extract_hints = typing.get_type_hints(ExtractResult)
        self.assertEqual(extract_hints["warnings"], typing.List[ExtractWarning])
        self.assertEqual(typing.get_type_hints(ExtractWarning), {"code": str, "message": str})
        self.assertTrue({"findings", "revision"} <= set(CheckResult.__annotations__))
        self.assertTrue({"output", "receipt"} <= set(EditResult.__annotations__))
        self.assertTrue({"input", "output"} <= set(FormatsResult.__annotations__))
        self.assertTrue({"source", "source_sha256", "analysis_id"} <= set(Revision.__annotations__))
        self.assertTrue({"file", "start_line", "start_col", "end_line", "end_col"} <= set(DiagnosticLocation.__annotations__))
        self.assertTrue({"location", "label"} <= set(DiagnosticSecondary.__annotations__))
        self.assertTrue({"type", "verbosity", "pretty"} <= set(LogEntry.__annotations__))
        self.assertTrue({"level", "id", "text", "address", "section"} <= set(OutlineEntry.__annotations__))
        self.assertTrue({"kind", "address", "location"} <= set(InspectPart.__annotations__))
        self.assertTrue({"code", "severity", "message", "address", "location", "fix"} <= set(CheckFinding.__annotations__))
        self.assertTrue({"change", "address", "before", "after"} <= set(EditChange.__annotations__))
        self.assertTrue({"schema", "schema_version", "base", "result", "changes", "moves"} <= set(EditReceipt.__annotations__))

    def test_ffi_not_found_recommends_dist_lib_profile(self) -> None:
        err = _ffi._not_found("Could not find libweavon_c.")
        self.assertIsInstance(err, WeavonLibraryNotFoundError)
        self.assertIn("cargo build -p weavon-c --profile dist-lib", str(err))
        self.assertIn("target/dist-lib/", str(err))
        self.assertNotIn("--release", str(err))
        self.assertNotIn("target/release/", str(err))


if __name__ == "__main__":
    unittest.main()
