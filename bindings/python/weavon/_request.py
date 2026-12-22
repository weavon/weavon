"""The requests of the native extension and the options of a conversion."""

from __future__ import annotations

import json
from typing import TYPE_CHECKING, Any, Callable, Dict, List, Mapping, Optional, Sequence, Tuple, TypedDict, Union

from ._errors import WeavonCancelledError, WeavonInvalidArgError
from ._ffi import CompatMode, Source, _c_string, _source_bytes, _timeout_ms
from ._host import HostCalls
from .ast import Document

try:
    from . import _native as _native_mod  # type: ignore[attr-defined]
except ImportError:
    _native_mod = None

Filter = Union[Callable[[Document], Optional[Document]], str, Mapping[str, Any]]
"""A function, ``"citeproc"``, ``{"wasm": bytes, "name": str}`` or ``{"lua": source, "name": str}``."""


class ConvertOptions(TypedDict, total=False):
    """The keyword options of ``convert``, ``convert_bytes`` and ``convert_with_log``.

    The ctypes backend has the first group and ``reference_doc``. The other
    options need the native extension. An option that is ``None`` has its
    default value. ``main_content``, ``clean`` and ``base_url`` have an effect
    only in native mode.
    """

    mode: CompatMode
    compat: Union[str, int]
    standalone: bool
    math: str
    toc: bool
    main_content: bool
    clean: bool
    base_url: str
    timeout_ms: int
    cancel_token: Any
    progress: Callable[[Dict[str, Any]], None]

    # Files. A mapping has the content of each file by path.
    read_file: Callable[[str], Union[bytes, str, None]]
    fetch: Callable[[str], Union[bytes, str, Tuple[bytes, str], Mapping[str, Any]]]
    files: Mapping[str, Union[bytes, str]]
    media: Mapping[str, bytes]
    enable_include: bool
    reference_doc: bytes
    template: str
    template_name: str

    # Filters and citations. They run in the order of ``filters``, and ``citeproc`` runs last.
    filters: Sequence[Filter]
    citeproc: bool
    bibliography: Union[str, Sequence[str]]
    csl: str
    citation_abbreviations: str
    cite_method: str

    # The document.
    metadata: Mapping[str, Any]
    variables: Mapping[str, Any]
    title_prefix: str
    shift_heading_level_by: int
    number_sections: bool
    number_offset: Sequence[int]
    toc_depth: int
    list_of_figures: bool
    list_of_tables: bool
    top_level_division: str
    section_divs: bool
    id_prefix: str
    source_date_epoch: int

    # The input text.
    tab_stop: int
    preserve_tabs: bool
    strip_comments: bool
    track_changes: str
    default_image_extension: str
    indented_code_classes: Sequence[str]

    # The output text.
    wrap: str
    columns: int
    ascii: bool
    dpi: int
    highlight_style: str
    listings: bool
    email_obfuscation: str
    reference_links: bool
    reference_location: str
    setext_headers: bool
    list_tables: bool
    html_q_tags: bool
    figure_caption_position: str
    table_caption_position: str
    pdf_engine: str
    incremental: bool
    slide_level: int


_OPTION_NAMES = frozenset(ConvertOptions.__annotations__)
_HOST_OPTIONS = ("read_file", "fetch", "progress", "cancel_token")
_TEXT_FIELDS = frozenset({"template", "old", "new"})


def resolve_mode(mode: CompatMode, compat: Optional[Union[str, int]]) -> CompatMode:
    if compat is None:
        return CompatMode(mode)
    if isinstance(compat, int) and not isinstance(compat, bool):
        if compat in (0, 1):
            return CompatMode(compat)
        raise WeavonInvalidArgError(f"unknown mode {compat}. The modes are 0 (native) and 1 (Pandoc 3.14).", 1)
    if compat == "native":
        return CompatMode.NATIVE
    # "pandoc-3.13" is an alias of "pandoc-3.14".
    if compat in ("pandoc", "pandoc-3.14", "pandoc-3.13"):
        return CompatMode.PANDOC_3_14
    raise WeavonInvalidArgError('compat must be "native", "pandoc", or "pandoc-3.14".', 1)


def mode_name(mode: CompatMode) -> str:
    return "native" if mode == CompatMode.NATIVE else "pandoc-3.14"


def check_not_cancelled(cancel_token: Any) -> None:
    if cancel_token is not None and cancel_token.is_cancelled():
        raise WeavonCancelledError("The conversion was cancelled.", 5)


def given_options(function: str, options: Mapping[str, Any]) -> Dict[str, Any]:
    """Returns the options that are not ``None``."""
    for name in options:
        if name not in _OPTION_NAMES:
            raise TypeError(f"{function}() got an unexpected keyword argument {name!r}")
    return {name: value for name, value in options.items() if value is not None}


def _checked(name: str, value: Any) -> Any:
    if isinstance(value, str):
        encode = _source_bytes if name in _TEXT_FIELDS else _c_string
        encode(value, name)
    return value


def _filter_step(index: int, step: Filter, parts: List[Tuple[str, bytes]], host: HostCalls) -> Dict[str, Any]:
    if callable(step):
        host.filters[index] = step
        return {"type": "host", "name": getattr(step, "__name__", type(step).__name__)}
    if step == "citeproc":
        return {"type": "citeproc"}
    name = {"name": step["name"]} if isinstance(step, Mapping) and "name" in step else {}
    if isinstance(step, Mapping) and "wasm" in step:
        parts.append((f"filters/{index}", _source_bytes(step["wasm"], "wasm")))
        return {"type": "wasm", **name}
    if isinstance(step, Mapping) and "lua" in step:
        return {"type": "lua", "source": step["lua"], **name}
    raise WeavonInvalidArgError(
        'each filter must be a function, "citeproc", {"wasm": bytes} or {"lua": source}.', 1
    )


def run_native(operation: str, sources: Mapping[str, Source], options: Mapping[str, Any]) -> bytes:
    """Runs an operation of the engine. ``sources`` has the documents by field name."""
    options = {name: _checked(name, value) for name, value in options.items() if value is not None}
    host = HostCalls(
        timeout_ms=_timeout_ms(options.pop("timeout_ms", 0)),
        **{name: options.pop(name, None) for name in _HOST_OPTIONS},
    )
    parts = [
        (name, _source_bytes(source, "source" if name == "input" else name)) for name, source in sources.items()
    ]
    if "reference_doc" in options:
        parts.append(("reference_doc", _source_bytes(options.pop("reference_doc"), "reference_doc")))
    for folder in ("files", "media"):
        for path, content in options.pop(folder, {}).items():
            parts.append((f"{folder}/{path}", _source_bytes(content, path)))
    if "filters" in options:
        options["filters"] = [
            _filter_step(index, step, parts, host) for index, step in enumerate(options["filters"])
        ]
    if isinstance(options.get("bibliography"), str):
        options["bibliography"] = [options["bibliography"]]
    try:
        body = json.dumps(options).encode("ascii")
    except (TypeError, ValueError) as error:
        raise WeavonInvalidArgError(f"an option is not valid. {error}", 1) from error
    with host.errors():
        return _native_mod.request(operation, body, parts, host)
