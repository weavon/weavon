"""Weavon for Python. It converts documents in the process, with no subprocess.

A call runs in the native extension (``weavon._native``) when the package has
it, and otherwise in the C library ``libweavon_c`` through ``ctypes``. Both
release the GIL. ``backend()`` gives the name of the active backend.

    import weavon

    html = weavon.convert("# Hello", "html", "markdown")
    doc = weavon.Document.parse("# Hello\\n\\nVisit *world*.", "markdown")
    doc.walk({"Str": lambda n: {"t": "Str", "c": n["c"].upper()}})
    out = doc.to_format("html")
"""

from __future__ import annotations

import base64 as _base64
import json as _json
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import sys
    from ctypes import CDLL
    from typing import Any, Callable, Dict, List, Literal, Mapping, Optional, Union, overload

    if sys.version_info >= (3, 11):
        from typing import Unpack
    else:
        from typing_extensions import Unpack

from . import ast, compat
from ._document import _CtypesDocument, _NativeDocument, _output_value, emit_progress
from ._errors import CtypesUnsupportedOptionError, native_only
from ._ffi import (
    _BINARY_DIFF_FORMATS,
    CompatMode,
    Source,
    WeavonCancelledError,
    WeavonClient,
    WeavonConvertError,
    WeavonError,
    WeavonInvalidArgError,
    WeavonLibraryNotFoundError,
    WeavonPanicError,
    WeavonTimeoutError,
    WeavonUtf8Error,
    _CtypesCancelToken,
    _base_format,
    _c_string,
    _decode_text,
    _size,
    default_client,
    mode_name,
    resolve_mode,
)
from ._request import ConvertOptions, _native_mod, check_not_cancelled, given_options, run_native
from ._types import (
    CheckFinding,
    CheckResult,
    Chunk,
    ConvertDiagnosticsResult,
    ConvertLogResult,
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
)
from .ast import Attr, Block, Document, Inline, MetaValue, Node, Target, stringify, walk

__version__ = "0.3.3"

__all__ = [
    "__version__",
    "Attr",
    "Block",
    "CancelToken",
    "CheckFinding",
    "CheckResult",
    "Chunk",
    "CompatMode",
    "ConvertDiagnosticsResult",
    "ConvertLogResult",
    "ConvertOptions",
    "CtypesUnsupportedOptionError",
    "Diagnostic",
    "DiagnosticLocation",
    "DiagnosticSecondary",
    "Document",
    "EditChange",
    "EditReceipt",
    "EditResult",
    "ExtractResult",
    "ExtractWarning",
    "FormatsResult",
    "Inline",
    "InspectPart",
    "InspectResult",
    "LintFinding",
    "LogEntry",
    "MetaValue",
    "Node",
    "OutlineEntry",
    "Revision",
    "Target",
    "WeavonCancelledError",
    "WeavonClient",
    "WeavonConvertError",
    "WeavonError",
    "WeavonInvalidArgError",
    "WeavonLibraryNotFoundError",
    "WeavonPanicError",
    "WeavonTimeoutError",
    "WeavonUtf8Error",
    "ast",
    "backend",
    "check",
    "chunk",
    "compat",
    "convert",
    "convert_bytes",
    "convert_with_diagnostics",
    "convert_with_log",
    "default_client",
    "diff",
    "edit",
    "extract",
    "formats",
    "inspect",
    "lint",
    "parse",
    "read",
    "render",
    "render_bytes",
    "stringify",
    "version",
    "walk",
]

_C_LIBRARY_OPTIONS = frozenset({
    "mode", "compat", "compat_mode", "standalone", "math", "html_math_method", "toc",
    "table_of_contents", "main_content", "clean", "base_url", "timeout_ms", "cancel_token",
    "progress", "reference_doc",
})


def _refuse_native_options(**options: Any) -> None:
    for name, value in options.items():
        if value is not None:
            raise native_only(name)


def backend() -> str:
    """Returns ``"native"`` when the PyO3 extension is active, else ``"ctypes"``."""
    return "native" if _native_mod is not None else "ctypes"


if TYPE_CHECKING or _native_mod is None:
    CancelToken = _CtypesCancelToken
else:
    class CancelToken(_native_mod.CancelToken):
        def __init__(self) -> None:
            self._ctypes = _CtypesCancelToken()

        def cancel(self) -> None:
            super().cancel()
            self._ctypes.cancel()

        def _c_handle(self, lib: CDLL) -> Optional[int]:
            return self._ctypes._c_handle(lib)


def version() -> str:
    """Returns the Weavon version, for example ``"0.3.3"``."""
    if _native_mod is not None:
        return _native_mod.version()
    return default_client().version()


def formats(compat: Union[str, int] = "native") -> FormatsResult:
    """Returns the format names that a conversion accepts, as ``{"input": [...], "output": [...]}``."""
    mode = resolve_mode(CompatMode.NATIVE, compat)
    if _native_mod is not None:
        return _json.loads(run_native("formats", {}, {"compat": mode_name(mode)}))
    client = default_client()
    return {"input": client.input_formats(mode), "output": client.output_formats(mode)}


def _exclusive_alias(fields: Dict[str, Any], primary: str, alias: str) -> Any:
    first = fields.pop(primary, None)
    second = fields.pop(alias, None)
    if first is not None and second is not None:
        raise WeavonInvalidArgError(f"give {primary} or {alias}, not both.", 1)
    return first if first is not None else second


def _resolve_compat(fields: Dict[str, Any]) -> CompatMode:
    compat = _exclusive_alias(fields, "compat", "compat_mode")
    return resolve_mode(fields.pop("mode", CompatMode.NATIVE), compat)


def _convert_fields(
    function: str, to_format: str, from_format: Optional[str], options: Mapping[str, Any]
) -> Dict[str, Any]:
    fields = given_options(function, options)
    if to_format is None:
        raise WeavonInvalidArgError("to_format must not be None.", 1)
    _c_string(to_format, "to_format")
    _c_string(from_format, "from_format")
    mode = _resolve_compat(fields)
    if mode != CompatMode.NATIVE:
        if _base_format(to_format) == "pdf":
            raise WeavonConvertError(f"Unknown output format '{to_format}'", 2)
        for name in ("main_content", "clean", "base_url"):
            fields.pop(name, None)
    fields.setdefault("enable_include", "read_file" in fields)
    return {**fields, "to": to_format, "from": from_format, "compat": mode_name(mode)}


def _c_library_options(function: str, options: Mapping[str, Any]) -> Dict[str, Any]:
    given = given_options(function, options)
    for name in given:
        if name not in _C_LIBRARY_OPTIONS:
            raise native_only(name)
    given["mode"] = _resolve_compat(given)
    math = _exclusive_alias(given, "math", "html_math_method")
    if math is not None:
        given["math"] = math
    toc = _exclusive_alias(given, "toc", "table_of_contents")
    if toc is not None:
        given["toc"] = toc
    return given


def convert_bytes(
    source: Source,
    to_format: str,
    from_format: Optional[str] = None,
    **options: Unpack[ConvertOptions],
) -> bytes:
    """Converts a document and returns the output bytes. ``ConvertOptions`` has the options.

    With no ``from_format``, native mode finds the format from the input and
    compat mode uses ``markdown``.
    """
    if _native_mod is not None:
        return run_native("convert", {"input": source}, _convert_fields("convert_bytes", to_format, from_format, options))

    given = _c_library_options("convert_bytes", options)
    result = default_client().convert_bytes(source, to_format, from_format, **given)
    check_not_cancelled(given.get("cancel_token"))
    return result


def convert(
    source: Source,
    to_format: str,
    from_format: Optional[str] = None,
    **options: Unpack[ConvertOptions],
) -> str:
    """Converts a document and returns the output text. ``ConvertOptions`` has the options."""
    return _decode_text(convert_bytes(source, to_format, from_format, **options), to_format)


def _with_output(raw: bytes) -> Dict[str, Any]:
    result = _json.loads(raw)
    encoded = result.pop("output_base64", None)
    return result if encoded is None else {"output": _base64.b64decode(encoded), **result}


def convert_with_diagnostics(
    source: Source,
    to_format: str,
    from_format: Optional[str] = None,
    **options: Unpack[ConvertOptions],
) -> ConvertDiagnosticsResult:
    """Converts a document and returns ``output`` and the ``diagnostics``.

    ``output`` is ``str`` for a text format and ``bytes`` for a binary format.
    Each diagnostic has the keys of a finding of ``lint``. A conversion with
    warnings succeeds, and its ``diagnostics`` hold the warnings.
    """
    if _native_mod is not None:
        result = convert_with_log(source, to_format, from_format, **options)
        return {"output": result["output"], "diagnostics": result["diagnostics"]}
    given = _c_library_options("convert_with_diagnostics", options)
    result = default_client().convert_with_diagnostics(source, to_format, from_format, **given)
    return {**result, "output": _output_value(result["output"], to_format)}


def convert_with_log(
    source: Source,
    to_format: str,
    from_format: Optional[str] = None,
    **options: Unpack[ConvertOptions],
) -> ConvertLogResult:
    """Converts a document and returns ``output``, the Pandoc ``log`` and the ``diagnostics``.

    ``output`` is ``str`` for a text format and ``bytes`` for a binary format.
    """
    if _native_mod is None:
        raise native_only("convert_with_log")
    fields = _convert_fields("convert_with_log", to_format, from_format, options)
    return _with_output(run_native("convert_with_log", {"input": source}, fields))


def diff(
    old: Source,
    new: Source,
    to_format: str = "criticmarkup",
    *,
    old_format: Optional[str] = None,
    new_format: Optional[str] = None,
    author: Optional[str] = None,
    date: Optional[str] = None,
    timeout_ms: int = 0,
    cancel_token: Any = None,
    progress: Any = None,
) -> Union[str, bytes]:
    """Compares two documents. See ``WeavonClient.diff``. ``date`` is the date of each tracked change."""
    if _native_mod is not None:
        raw = run_native(
            "diff",
            {"old": old, "new": new},
            {
                "to": to_format,
                "old_format": old_format,
                "new_format": new_format,
                "author": author,
                "date": date,
                "timeout_ms": timeout_ms,
                "cancel_token": cancel_token,
                "progress": progress,
            },
        )
        return raw if to_format.lower() in _BINARY_DIFF_FORMATS else raw.decode("utf-8")

    _refuse_native_options(date=date)
    check_not_cancelled(cancel_token)
    emit_progress(progress, "diff")
    return default_client().diff(
        old,
        new,
        to_format,
        old_format=old_format,
        new_format=new_format,
        author=author,
        timeout_ms=timeout_ms,
        cancel_token=cancel_token,
    )


def chunk(
    source: Source,
    from_format: Optional[str] = None,
    *,
    max_tokens: int = 512,
    overlap_tokens: int = 64,
    overlap: Optional[int] = None,
    source_name: Optional[str] = None,
    main_content: bool = False,
    clean: bool = False,
    timeout_ms: int = 0,
    cancel_token: Any = None,
    progress: Any = None,
) -> List[Chunk]:
    """Splits a document into chunks for retrieval. See ``WeavonClient.chunk``."""
    overlap_tokens = overlap_tokens if overlap is None else overlap
    if _native_mod is not None:
        raw = run_native(
            "chunk",
            {"input": source},
            {
                "from": from_format,
                "source": source_name,
                "max_tokens": _size(max_tokens, "max_tokens"),
                "overlap_tokens": _size(overlap_tokens, "overlap_tokens"),
                "main_content": main_content,
                "clean": clean,
                "timeout_ms": timeout_ms,
                "cancel_token": cancel_token,
                "progress": progress,
            },
        )
        return [_json.loads(line) for line in raw.split(b"\n") if line]

    check_not_cancelled(cancel_token)
    emit_progress(progress, "chunk")
    return default_client().chunk(
        source,
        from_format,
        max_tokens=max_tokens,
        overlap_tokens=overlap_tokens,
        source_name=source_name,
        main_content=main_content,
        clean=clean,
        timeout_ms=timeout_ms,
        cancel_token=cancel_token,
    )


def inspect(
    source: Source,
    from_format: Optional[str] = None,
    *,
    source_name: Optional[str] = None,
    main_content: bool = False,
    clean: bool = False,
    timeout_ms: int = 0,
    cancel_token: Any = None,
) -> InspectResult:
    """Returns the outline and the address of each top-level block. See ``WeavonClient.inspect``."""
    options = {
        "main_content": main_content, "clean": clean, "timeout_ms": timeout_ms, "cancel_token": cancel_token,
    }
    if _native_mod is not None:
        fields = {"from": from_format, "source": source_name, **options}
        return _json.loads(run_native("inspect", {"input": source}, fields))
    return default_client().inspect(source, from_format, source_name=source_name, **options)


def extract(
    source: Source,
    from_format: Optional[str] = None,
    *,
    address: Optional[str] = None,
    tokens: int = 4000,
    envelope: bool = False,
    source_name: Optional[str] = None,
    main_content: bool = False,
    clean: bool = False,
    timeout_ms: int = 0,
    cancel_token: Any = None,
) -> ExtractResult:
    """Returns the text of the document or of one block. See ``WeavonClient.extract``."""
    options = {
        "address": address, "tokens": _size(tokens, "tokens"), "envelope": envelope,
        "main_content": main_content, "clean": clean, "timeout_ms": timeout_ms, "cancel_token": cancel_token,
    }
    if _native_mod is not None:
        fields = {"from": from_format, "source": source_name, **options}
        return _json.loads(run_native("extract", {"input": source}, fields))
    return default_client().extract(source, from_format, source_name=source_name, **options)


read = extract
"""The same function as ``extract``. The program and the MCP server use this name."""


def check(
    source: Source,
    from_format: Optional[str] = None,
    *,
    source_name: Optional[str] = None,
    main_content: bool = False,
    clean: bool = False,
    timeout_ms: int = 0,
    cancel_token: Any = None,
) -> CheckResult:
    """Checks a document and gives each finding its address. See ``WeavonClient.check``."""
    options = {
        "main_content": main_content, "clean": clean, "timeout_ms": timeout_ms, "cancel_token": cancel_token,
    }
    if _native_mod is not None:
        fields = {"from": from_format, "source": source_name, **options}
        return _json.loads(run_native("check", {"input": source}, fields))
    return default_client().check(source, from_format, source_name=source_name, **options)


def edit(
    source: Source,
    old: str,
    new: str,
    *,
    from_format: Optional[str] = None,
    source_name: Optional[str] = None,
    replace_all: bool = False,
    address: Optional[str] = None,
    expect_sha256: Optional[str] = None,
    track_changes: Optional[Mapping[str, str]] = None,
    timeout_ms: int = 0,
    cancel_token: Any = None,
) -> EditResult:
    """Replaces the text ``old`` with ``new`` and returns ``output`` and ``receipt``.

    ``old`` must occur one time, or ``replace_all`` must be true. ``address``
    limits the edit of a text document to one block. ``expect_sha256`` refuses
    an input with other bytes. ``track_changes`` is a mapping with ``author``
    and ``date``, and it makes the edit of a DOCX document a tracked change.
    ``output`` is ``str`` for a text document and ``bytes`` for a DOCX document.
    """
    if _native_mod is None:
        raise native_only("edit")
    raw = run_native(
        "edit",
        {"input": source},
        {
            "old": old,
            "new": new,
            "from": from_format,
            "source": source_name,
            "replace_all": replace_all,
            "address": address,
            "expect_sha256": expect_sha256,
            "track_changes": None if track_changes is None else dict(track_changes),
            "timeout_ms": timeout_ms,
            "cancel_token": cancel_token,
        },
    )
    return _with_output(raw)


if TYPE_CHECKING:
    @overload
    def lint(
        source: Source,
        from_format: Optional[str] = None,
        *,
        format: Literal["json"] = "json",
        timeout_ms: int = 0,
        cancel_token: Any = None,
        progress: Any = None,
    ) -> List[LintFinding]: ...

    @overload
    def lint(
        source: Source,
        from_format: Optional[str] = None,
        *,
        format: Literal["sarif"],
        timeout_ms: int = 0,
        cancel_token: Any = None,
        progress: Any = None,
    ) -> Dict[str, Any]: ...

    @overload
    def lint(
        source: Source,
        from_format: Optional[str] = None,
        *,
        format: Literal["human"],
        timeout_ms: int = 0,
        cancel_token: Any = None,
        progress: Any = None,
    ) -> str: ...

    @overload
    def lint(
        source: Source,
        from_format: Optional[str] = None,
        *,
        format: str = "json",
        timeout_ms: int = 0,
        cancel_token: Any = None,
        progress: Any = None,
    ) -> Union[List[LintFinding], Dict[str, Any], str]: ...


def lint(
    source: Source,
    from_format: Optional[str] = None,
    *,
    format: str = "json",
    timeout_ms: int = 0,
    cancel_token: Any = None,
    progress: Any = None,
) -> Union[List[LintFinding], Dict[str, Any], str]:
    """Checks a document. See ``WeavonClient.lint``."""
    if _native_mod is not None:
        raw = run_native(
            "lint",
            {"input": source},
            {
                "from": from_format,
                "format": format,
                "timeout_ms": timeout_ms,
                "cancel_token": cancel_token,
                "progress": progress,
            },
        )
        return raw.decode("utf-8") if format == "human" else _json.loads(raw)

    _refuse_native_options(timeout_ms=timeout_ms or None)
    check_not_cancelled(cancel_token)
    emit_progress(progress, "lint")
    check_not_cancelled(cancel_token)
    return default_client().lint(source, from_format, format=format)


def parse(source: Source, from_format: Optional[str] = None, **options: Unpack[ConvertOptions]) -> Document:
    """Reads a document into a plain Pandoc AST ``Document`` with ``.blocks`` and ``.meta``.

    Use ``Document.parse(...)`` instead to keep the document in memory and call
    ``.to_format()``, ``.to_pdf()``, ``.blocks_len()``, ``.meta()``, or
    selective ``.walk({...})``. ``ConvertOptions`` lists the keyword options.
    """
    return Document.from_json(convert_bytes(source, "json", from_format, **options))


def render_bytes(doc: Document, to_format: str, **options: Unpack[ConvertOptions]) -> bytes:
    """Writes a ``Document`` and returns the output bytes. ``ConvertOptions`` has the options."""
    if not isinstance(doc, Document):
        raise WeavonInvalidArgError(f"doc must be a Document, not {type(doc).__name__}.", 1)
    if isinstance(doc, _NativeDocument) and options.keys() <= {"mode"}:
        output = doc.to_format(to_format, compat=options.get("mode", CompatMode.NATIVE))
        return output if isinstance(output, bytes) else output.encode("utf-8")
    return convert_bytes(doc.to_json(), to_format, "json", **options)


def render(doc: Document, to_format: str, **options: Unpack[ConvertOptions]) -> str:
    """Writes a ``Document`` and returns the output text. ``ConvertOptions`` has the options."""
    return _decode_text(render_bytes(doc, to_format, **options), to_format, "render_bytes")


del annotations, TYPE_CHECKING
