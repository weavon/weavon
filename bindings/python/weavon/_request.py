from __future__ import annotations

import difflib
import json
from typing import Any, Callable, Dict, Iterable, List, Mapping, Optional, Sequence, Tuple, TypedDict, Union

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
    """The keyword options of ``convert``, ``convert_bytes``, ``convert_with_diagnostics`` and ``convert_with_log``.

    The ctypes backend has the first group and ``reference_doc``. The other
    options need the native extension. An option that is ``None`` has its
    default value. ``main_content``, ``clean`` and ``base_url`` have an effect
    only in native mode.
    """

    mode: CompatMode
    compat: Union[str, int]
    compat_mode: Union[str, int]
    standalone: bool
    math: str
    html_math_method: str
    toc: bool
    table_of_contents: bool
    main_content: bool
    clean: bool
    base_url: str
    timeout_ms: int
    cancel_token: Any
    progress: Callable[[Dict[str, Any]], None]

    max_input_bytes: int
    max_output_bytes: int
    read_file: Callable[[str], Union[bytes, str, None]]
    fetch: Callable[[str], Union[bytes, str, Tuple[bytes, str], Mapping[str, Any]]]
    files: Mapping[str, Union[bytes, str]]
    media: Mapping[str, bytes]
    enable_include: bool
    reference_doc: bytes
    template: str
    template_name: str

    filters: Sequence[Filter]
    citeproc: bool
    bibliography: Union[str, Sequence[str]]
    csl: str
    citation_abbreviations: str
    cite_method: str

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
    identifier_prefix: str
    source_date_epoch: int

    tab_stop: int
    preserve_tabs: bool
    strip_comments: bool
    track_changes: str
    default_image_extension: str
    indented_code_classes: Sequence[str]

    wrap: str
    columns: int
    ascii: bool
    dpi: int
    highlight_style: str
    syntax_highlighting: str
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


def check_not_cancelled(cancel_token: Any) -> None:
    if cancel_token is not None and cancel_token.is_cancelled():
        raise WeavonCancelledError("The conversion was cancelled.", 5)


def given_options(function: str, options: Mapping[str, Any]) -> Dict[str, Any]:
    for name in options:
        if name not in _OPTION_NAMES:
            matches = difflib.get_close_matches(name, sorted(_OPTION_NAMES), n=3, cutoff=0.6)
            hint = f". Did you mean {', '.join(repr(match) for match in matches)}?" if matches else ""
            raise TypeError(f"{function}() got an unexpected keyword argument {name!r}{hint}")
    return {name: value for name, value in options.items() if value is not None}


def _checked(name: str, value: Any) -> Any:
    if isinstance(value, str):
        encode = _source_bytes if name in _TEXT_FIELDS else _c_string
        encode(value, name)
    return value


def _files(name: str, files: Any) -> List[Tuple[str, Source, str]]:
    if not isinstance(files, Mapping):
        raise WeavonInvalidArgError(
            f"{name} must be a mapping from paths to contents, not {type(files).__name__}.", 1
        )
    return [(f"{name}/{path}", content, str(path)) for path, content in files.items()]


def _filters(filters: Any) -> List[Filter]:
    if isinstance(filters, (str, Mapping)) or not isinstance(filters, Iterable):
        raise WeavonInvalidArgError(f"filters must be a list of filters, not {type(filters).__name__}.", 1)
    return list(filters)


def _encode_parts(given: List[Tuple[str, Source, str]]) -> List[Tuple[str, bytes]]:
    """Encodes the parts after a check of their sizes."""
    limit = _native_mod.MAX_BYTES
    sizes = (
        content.nbytes if isinstance(content, memoryview) else len(content)
        for _, content, _ in given
        if isinstance(content, (str, bytes, bytearray, memoryview))
    )
    if sum(sizes) > limit:
        raise WeavonInvalidArgError(f"the request is larger than the limit of {limit} bytes.", 1)
    return [(name, _source_bytes(content, label)) for name, content, label in given]


def _filter_step(index: int, step: Filter, given: List[Tuple[str, Source, str]], host: HostCalls) -> Dict[str, Any]:
    if callable(step):
        host.filters[index] = step
        return {"type": "host", "name": getattr(step, "__name__", type(step).__name__)}
    if step == "citeproc":
        return {"type": "citeproc"}
    name = {"name": step["name"]} if isinstance(step, Mapping) and "name" in step else {}
    if isinstance(step, Mapping) and "wasm" in step:
        given.append((f"filters/{index}", step["wasm"], "wasm"))
        return {"type": "wasm", **name}
    if isinstance(step, Mapping) and "lua" in step:
        return {"type": "lua", "source": step["lua"], **name}
    raise WeavonInvalidArgError(
        'each filter must be a function, "citeproc", {"wasm": bytes} or {"lua": source}.', 1
    )


def run_native(operation: str, sources: Mapping[str, Source], options: Mapping[str, Any]) -> bytes:
    options = {name: _checked(name, value) for name, value in options.items() if value is not None}
    host = HostCalls(
        timeout_ms=_timeout_ms(options.pop("timeout_ms", 0)),
        **{name: options.pop(name, None) for name in _HOST_OPTIONS},
    )
    given = [(name, source, "source" if name == "input" else name) for name, source in sources.items()]
    if "reference_doc" in options:
        given.append(("reference_doc", options.pop("reference_doc"), "reference_doc"))
    for name in ("files", "media"):
        if name in options:
            given += _files(name, options.pop(name))
    if "filters" in options:
        options["filters"] = [
            _filter_step(index, step, given, host) for index, step in enumerate(_filters(options["filters"]))
        ]
    parts = _encode_parts(given)
    if isinstance(options.get("bibliography"), str):
        options["bibliography"] = [options["bibliography"]]
    try:
        body = json.dumps(options).encode("ascii")
    except (TypeError, ValueError) as error:
        raise WeavonInvalidArgError(f"an option is not valid. {error}", 1) from error
    with host.errors():
        return _native_mod.request(operation, body, parts, host)
