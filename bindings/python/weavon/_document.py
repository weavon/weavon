"""The in-memory ``Document`` of each backend. ``Document.parse`` makes them."""

from __future__ import annotations

import copy
import json
from typing import Any, Callable, Dict, List, Optional, Sequence, Union

from ._errors import WeavonConvertError, WeavonInvalidArgError, native_only
from ._ffi import CompatMode, Source, _c_string, _size, _source_bytes, default_client
from ._host import HostCalls
from ._request import _native_mod, check_not_cancelled, mode_name, resolve_mode
from .ast import Block, Document, Inline, MetaValue, Node, stringify, walk

_BLOCK_TYPES = frozenset({
    "Plain", "Para", "LineBlock", "CodeBlock", "RawBlock", "BlockQuote",
    "OrderedList", "BulletList", "DefinitionList", "Header", "HorizontalRule",
    "Table", "Figure", "Div",
})
_INLINE_TYPES = frozenset({
    "Str", "Emph", "Underline", "Strong", "Strikeout", "Superscript",
    "Subscript", "SmallCaps", "Quoted", "Cite", "Code", "Space", "SoftBreak",
    "LineBreak", "Math", "RawInline", "Link", "Image", "Note", "Span",
})
_BINARY_OUTPUT_FORMATS = frozenset({"pdf", "docx", "odt", "epub", "epub2", "epub3", "pptx"})
_VALID_PDF_PRESETS = frozenset({"article", "report", "book", "letter", "resume", "slides"})
_DOC_BUSY_MSG = "Document is busy (active operation or walk in progress)"


def _refuse_host_files(**callbacks: Any) -> None:
    for name, callback in callbacks.items():
        if callback is not None:
            raise native_only(name)


def emit_progress(progress: Optional[Callable[[Dict[str, Any]], None]], stage: str) -> None:
    if progress is not None:
        progress({"stage": stage, "file_index": None, "file_total": None, "message": None})


def _meta_value_plain(value: MetaValue) -> Any:
    if value.t == "MetaMap":
        return {k: _meta_value_plain(v) for k, v in value.c.items()}
    if value.t == "MetaList":
        return [_meta_value_plain(v) for v in value.c]
    if value.t == "MetaBool":
        return bool(value.c)
    if value.t == "MetaString":
        return str(value.c)
    return stringify(value)


def _coerce_node(value: Any, kind: type) -> Node:
    if isinstance(value, kind):
        return value
    if isinstance(value, dict):
        node = kind.from_dict(value)
        if kind is Inline and node.t not in _INLINE_TYPES:
            raise TypeError(f"expected an Inline node, got {node.t!r}")
        if kind is Block and node.t not in _BLOCK_TYPES:
            raise TypeError(f"expected a Block node, got {node.t!r}")
        return node
    raise TypeError(
        f"callback returned {value!r}. Return None, a node dict, a {kind.__name__}, or a list."
    )


def _apply_selective_walk(doc: Document, callbacks: Dict[str, Callable[[Dict[str, Any]], Any]]) -> Document:
    if not isinstance(callbacks, dict):
        raise TypeError("callbacks must be a dict mapping AST node type names to callables.")
    block_cbs: Dict[str, Callable[[Dict[str, Any]], Any]] = {}
    inline_cbs: Dict[str, Callable[[Dict[str, Any]], Any]] = {}
    any_block: Optional[Callable[[Dict[str, Any]], Any]] = None
    any_inline: Optional[Callable[[Dict[str, Any]], Any]] = None
    for key, fn in callbacks.items():
        if not isinstance(key, str):
            raise TypeError("callbacks keys must be AST node type strings.")
        if not callable(fn):
            raise TypeError(f"callback for {key!r} must be callable.")
        if key in ("Block", "block"):
            any_block = fn
        elif key in ("Inline", "inline"):
            any_inline = fn
        elif key in _BLOCK_TYPES:
            block_cbs[key] = fn
        elif key in _INLINE_TYPES:
            inline_cbs[key] = fn
        else:
            raise ValueError(f"unknown AST node type {key!r} in walk callbacks.")

    if not block_cbs and not inline_cbs and any_block is None and any_inline is None:
        return doc

    def on_block(node: Block) -> Any:
        cb = block_cbs.get(node.t) or any_block
        if cb is None:
            return None
        res = cb(node.to_dict())
        if res is None:
            return None
        if isinstance(res, (list, tuple)):
            return [_coerce_node(item, Block) for item in res]
        return _coerce_node(res, Block)

    def on_inline(node: Inline) -> Any:
        cb = inline_cbs.get(node.t) or any_inline
        if cb is None:
            return None
        res = cb(node.to_dict())
        if res is None:
            return None
        if isinstance(res, (list, tuple)):
            return [_coerce_node(item, Inline) for item in res]
        return _coerce_node(res, Inline)

    return walk(
        doc,
        block=on_block if (block_cbs or any_block is not None) else None,
        inline=on_inline if (inline_cbs or any_inline is not None) else None,
    )


class _NativeDocument(Document):
    """Zero-copy ``Document`` backed directly by a Rust ``Arc<Mutex<Pandoc>>``."""

    def __init__(self, inner: Any) -> None:
        # Intentionally do not invoke ast.Document.__init__ so no JSON parsing occurs
        # and ``self.meta`` resolves to the ``meta()`` method below.
        self._inner = inner

    def to_format(
        self,
        to: str,
        *,
        compat: Union[str, int] = "native",
        standalone: bool = False,
        math: str = "mathml",
        toc: bool = False,
        cancel_token: Any = None,
        progress: Any = None,
        read_file: Any = None,
        fetch: Any = None,
    ) -> Union[str, bytes]:
        host = HostCalls(read_file=read_file, fetch=fetch, progress=progress, cancel_token=cancel_token)
        mode = mode_name(resolve_mode(CompatMode.NATIVE, compat))
        _c_string(to, "to")
        _c_string(math, "math")
        with host.errors():
            return self._inner.to_format(to, mode, standalone, math, toc, host)

    def to_pdf(
        self,
        *,
        preset: Optional[str] = None,
        standard: Optional[Union[str, Sequence[str]]] = None,
        css: Optional[str] = None,
        cancel_token: Any = None,
        progress: Any = None,
        read_file: Any = None,
        fetch: Any = None,
    ) -> bytes:
        host = HostCalls(read_file=read_file, fetch=fetch, progress=progress, cancel_token=cancel_token)
        for name, value in (("preset", preset), ("css", css)):
            _c_string(value, name)
        standards = [standard] if isinstance(standard, str) else standard
        with host.errors():
            return self._inner.to_pdf(preset, standards, css, host)

    def to_json(self) -> str:
        return self._inner.to_json()

    def to_dict(self) -> Dict[str, Any]:
        """Returns the Pandoc JSON AST of this document as a Python ``dict``."""
        return json.loads(self.to_json())

    def blocks_len(self) -> int:
        return self._inner.blocks_len()

    def meta(self) -> Dict[str, Any]:  # type: ignore[override]
        return self._inner.meta()

    def walk(self, callbacks: Dict[str, Callable[[Dict[str, Any]], Any]]) -> "_NativeDocument":
        self._inner.walk(callbacks)
        return self

    def chunks(
        self,
        *,
        max_tokens: int = 512,
        overlap: int = 0,
        clean: bool = False,
        cancel_token: Any = None,
        progress: Any = None,
    ) -> List[Dict[str, Any]]:
        host = HostCalls(progress=progress, cancel_token=cancel_token)
        with host.errors():
            return self._inner.chunks(_size(max_tokens, "max_tokens"), _size(overlap, "overlap"), clean, host)

    def lint(
        self,
        *,
        format: str = "json",
        cancel_token: Any = None,
        progress: Any = None,
    ) -> Any:
        host = HostCalls(progress=progress, cancel_token=cancel_token)
        _c_string(format, "format")
        with host.errors():
            return self._inner.lint(format, host)


class _CtypesDocument(Document):
    """Fallback ``Document`` implementing the managed document API over ``ctypes``."""

    def __init__(self, doc: Document) -> None:
        # Store the underlying ast.Document without overwriting ``meta()`` method.
        self._doc = doc
        self._busy = False

    def _check_not_busy(self) -> None:
        if self._busy:
            raise WeavonConvertError(_DOC_BUSY_MSG, 2)

    def to_format(
        self,
        to: str,
        *,
        compat: Union[str, int] = "native",
        standalone: bool = False,
        math: str = "mathml",
        toc: bool = False,
        cancel_token: Any = None,
        progress: Any = None,
        read_file: Any = None,
        fetch: Any = None,
    ) -> Union[str, bytes]:
        self._check_not_busy()
        _refuse_host_files(read_file=read_file, fetch=fetch)
        check_not_cancelled(cancel_token)
        emit_progress(progress, "write")
        mode = resolve_mode(CompatMode.NATIVE, compat)
        data = default_client().render_bytes(
            self._doc,
            to,
            mode=mode,
            standalone=standalone,
            math=math,
            toc=toc,
            cancel_token=cancel_token,
        )
        check_not_cancelled(cancel_token)
        base = to.split("+", 1)[0].split("-", 1)[0].lower()
        if base in _BINARY_OUTPUT_FORMATS:
            return data
        try:
            return data.decode("utf-8")
        except UnicodeDecodeError:
            return data

    def to_pdf(
        self,
        *,
        preset: Optional[str] = None,
        standard: Optional[Union[str, Sequence[str]]] = None,
        css: Optional[str] = None,
        cancel_token: Any = None,
        progress: Any = None,
        read_file: Any = None,
        fetch: Any = None,
    ) -> bytes:
        self._check_not_busy()
        _refuse_host_files(read_file=read_file, fetch=fetch)
        if preset is not None and (not isinstance(preset, str) or preset not in _VALID_PDF_PRESETS):
            raise WeavonInvalidArgError(
                f"unknown PDF preset '{preset}'. Use article, report, book, letter, resume or slides.",
                1,
            )
        check_not_cancelled(cancel_token)
        emit_progress(progress, "layout")
        target = self._doc
        if preset is not None or standard is not None or css is not None:
            target = copy.deepcopy(self._doc)
            if preset is not None:
                target.meta["pdf-preset"] = MetaValue("MetaString", preset)
            if standard is not None:
                if isinstance(standard, str):
                    target.meta["pdf-standard"] = MetaValue("MetaString", standard)
                else:
                    target.meta["pdf-standard"] = MetaValue(
                        "MetaList", [MetaValue("MetaString", s) for s in standard]
                    )
            if css is not None:
                target.meta["pdf-css"] = MetaValue("MetaString", css)
        emit_progress(progress, "write")
        pdf = default_client().render_bytes(
            target, "pdf", mode=CompatMode.NATIVE, cancel_token=cancel_token
        )
        check_not_cancelled(cancel_token)
        return pdf

    def to_json(self) -> str:
        self._check_not_busy()
        return self._doc.to_json()

    def to_dict(self) -> Dict[str, Any]:
        """Returns the Pandoc JSON AST of this document as a Python ``dict``."""
        self._check_not_busy()
        return self._doc.to_dict()

    def blocks_len(self) -> int:
        self._check_not_busy()
        return len(self._doc.blocks)

    def meta(self) -> Dict[str, Any]:  # type: ignore[override]
        self._check_not_busy()
        return {k: _meta_value_plain(v) for k, v in self._doc.meta.items()}

    def walk(self, callbacks: Dict[str, Callable[[Dict[str, Any]], Any]]) -> "_CtypesDocument":
        self._check_not_busy()
        self._busy = True
        try:
            self._doc = _apply_selective_walk(self._doc, callbacks)
        finally:
            self._busy = False
        return self

    def chunks(
        self,
        *,
        max_tokens: int = 512,
        overlap: int = 0,
        clean: bool = False,
        cancel_token: Any = None,
        progress: Any = None,
    ) -> List[Dict[str, Any]]:
        self._check_not_busy()
        check_not_cancelled(cancel_token)
        emit_progress(progress, "chunk")
        return default_client().chunk(
            self._doc.to_json(),
            "json",
            max_tokens=max_tokens,
            overlap_tokens=overlap,
            clean=clean,
            cancel_token=cancel_token,
        )

    def lint(
        self,
        *,
        format: str = "json",
        cancel_token: Any = None,
        progress: Any = None,
    ) -> Any:
        self._check_not_busy()
        check_not_cancelled(cancel_token)
        emit_progress(progress, "lint")
        return default_client().lint(self._doc.to_json(), "json", format=format)


def parse_document(
    data: Source,
    from_format: Optional[str] = None,
    *,
    compat: Union[str, int] = "native",
    standalone: bool = False,
    main_content: bool = False,
    clean: bool = False,
    base_url: Optional[str] = None,
    cancel_token: Any = None,
    progress: Any = None,
    read_file: Any = None,
    fetch: Any = None,
) -> Document:
    mode = resolve_mode(CompatMode.NATIVE, compat)
    if _native_mod is not None:
        host = HostCalls(read_file=read_file, fetch=fetch, progress=progress, cancel_token=cancel_token)
        _c_string(from_format, "from_format")
        _c_string(base_url, "base_url")
        with host.errors():
            return _NativeDocument(
                _native_mod.Document.parse(
                    _source_bytes(data), from_format, mode_name(mode), standalone, main_content, clean, base_url, host
                )
            )

    _refuse_host_files(read_file=read_file, fetch=fetch)
    check_not_cancelled(cancel_token)
    emit_progress(progress, "read")
    document = default_client().parse(
        data,
        from_format,
        mode=mode,
        main_content=main_content,
        clean=clean,
        base_url=base_url,
        standalone=standalone,
        cancel_token=cancel_token,
    )
    check_not_cancelled(cancel_token)
    return _CtypesDocument(document)
