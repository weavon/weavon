"""The typed Pandoc AST and the in-process filter walker (ADR 29).

A ``Node`` keeps the exact ``{"t": ..., "c": ...}`` structure of the Pandoc
JSON AST. The walker knows where each node type keeps its child blocks and
inlines, so ``walk`` reaches every block and inline. A node type that the
walker does not know keeps its content without a change, so
``Document.from_json(raw).to_json()`` gives the same JSON again.
"""

from __future__ import annotations

import copy
import json
from dataclasses import dataclass, field
from typing import Any, Callable, Dict, Iterable, List, Optional, Sequence, Tuple, TypeVar, Union

from ._errors import WeavonInvalidArgError

Source = Union[str, bytes, bytearray, memoryview]

__all__ = [
    "Attr",
    "Block",
    "BlockQuote",
    "BulletList",
    "Code",
    "CodeBlock",
    "Div",
    "Document",
    "Emph",
    "Figure",
    "Header",
    "HorizontalRule",
    "Image",
    "Inline",
    "LineBreak",
    "Link",
    "MAX_DEPTH",
    "Math",
    "MetaValue",
    "Node",
    "Note",
    "OrderedList",
    "Para",
    "Plain",
    "RawBlock",
    "RawInline",
    "SoftBreak",
    "Space",
    "Span",
    "Str",
    "Strikeout",
    "Strong",
    "Table",
    "Target",
    "Underline",
    "stringify",
    "walk",
]

#: The Pandoc API version of the documents that this module makes.
PANDOC_API_VERSION = [1, 24]

#: The deepest nesting of lists, dicts and nodes that the AST functions
#: accept. A deeper value gives ``WeavonInvalidArgError``, not a
#: ``RecursionError``. One AST node takes 2 to 9 levels.
MAX_DEPTH = 400

_T = TypeVar("_T")


def _too_deep(what: str) -> WeavonInvalidArgError:
    return WeavonInvalidArgError(
        f"{what} accepts values nested at most {MAX_DEPTH} levels deep.", 1
    )


def _check_depth(value: Any, what: str) -> None:
    """Raises ``WeavonInvalidArgError`` for a value deeper than ``MAX_DEPTH``.

    The check uses an explicit stack, so it cannot raise ``RecursionError``.
    """
    stack = [(value, 0)]
    while stack:
        item, level = stack.pop()
        if isinstance(item, Node):
            children: Iterable[Any] = (item.c,)
        elif isinstance(item, Document):
            children = (item.meta, item.blocks)
        elif isinstance(item, dict):
            children = item.values()
        elif isinstance(item, (list, tuple)):
            children = item
        else:
            continue
        if level > MAX_DEPTH:
            raise _too_deep(what)
        stack.extend((child, level + 1) for child in children)


def _guarded(what: str, value: Any, run: Callable[[], _T]) -> _T:
    """Checks the depth of ``value`` and runs ``run``.

    A ``RecursionError`` can still occur when the recursion limit of the
    interpreter is low. It becomes ``WeavonInvalidArgError`` too.
    """
    _check_depth(value, what)
    try:
        return run()
    except RecursionError as exc:
        raise _too_deep(what) from exc


class _NoContent:
    """The marker of a node with no ``c`` field, for example ``Space``."""

    _instance = None

    def __new__(cls) -> "_NoContent":
        if cls._instance is None:
            cls._instance = super().__new__(cls)
        return cls._instance

    def __repr__(self) -> str:
        return "NO_CONTENT"

    def __deepcopy__(self, memo: Dict[int, Any]) -> "_NoContent":
        return self


NO_CONTENT = _NoContent()


@dataclass
class Attr:
    """The attributes of a node. They are an identifier, classes and key-value pairs."""

    identifier: str = ""
    classes: List[str] = field(default_factory=list)
    attributes: List[Tuple[str, str]] = field(default_factory=list)

    @classmethod
    def from_json(cls, raw: Sequence[Any]) -> "Attr":
        identifier, classes, attributes = raw
        return cls(identifier, list(classes), [(k, v) for k, v in attributes])

    def to_json(self) -> List[Any]:
        return [self.identifier, list(self.classes), [[k, v] for k, v in self.attributes]]


@dataclass
class Target:
    """The URL and the title of a link or an image."""

    url: str = ""
    title: str = ""

    @classmethod
    def from_json(cls, raw: Sequence[str]) -> "Target":
        return cls(raw[0], raw[1])

    def to_json(self) -> List[str]:
        return [self.url, self.title]


# The position of each typed field in ``c``. ``None`` means that ``c`` is the
# field itself.
_ATTR_INDEX = {
    "Code": 0, "CodeBlock": 0, "Link": 0, "Image": 0, "Span": 0,
    "Div": 0, "Header": 1, "Table": 0, "Figure": 0,
}
_TEXT_INDEX = {
    "Str": None, "Code": 1, "CodeBlock": 1, "Math": 1, "RawInline": 1, "RawBlock": 1,
}
_CONTENT_INDEX = {
    "Emph": None, "Underline": None, "Strong": None, "Strikeout": None,
    "Superscript": None, "Subscript": None, "SmallCaps": None,
    "Para": None, "Plain": None, "BlockQuote": None, "Note": None,
    "Quoted": 1, "Cite": 1, "Link": 1, "Image": 1, "Span": 1,
    "Div": 1, "Header": 2, "Figure": 2,
}
_FORMAT_INDEX = {"RawInline": 0, "RawBlock": 0}

_INLINE_TYPES = frozenset({
    "Str", "Emph", "Underline", "Strong", "Strikeout", "Superscript", "Subscript",
    "SmallCaps", "Quoted", "Cite", "Code", "Space", "SoftBreak", "LineBreak", "Math",
    "RawInline", "Link", "Image", "Note", "Span",
})
_META_TYPES = frozenset({
    "MetaMap", "MetaList", "MetaBool", "MetaString", "MetaInlines", "MetaBlocks",
})


class Node:
    """One node of the Pandoc AST, with the type ``t`` and the content ``c``.

    The content keeps the Pandoc JSON structure. Child blocks and inlines are
    ``Block`` and ``Inline`` objects. All other values are plain JSON values.
    """

    __slots__ = ("t", "c")

    def __init__(self, t: str, c: Any = NO_CONTENT) -> None:
        self.t = t
        self.c = c

    def __repr__(self) -> str:
        if self.c is NO_CONTENT:
            return f"{type(self).__name__}({self.t!r})"
        return f"{type(self).__name__}({self.t!r}, {self.c!r})"

    def __eq__(self, other: object) -> bool:
        return type(other) is type(self) and other.t == self.t and other.c == self.c

    __hash__ = None  # type: ignore[assignment]

    def __deepcopy__(self, memo: Dict[int, Any]) -> "Node":
        return type(self)(self.t, copy.deepcopy(self.c, memo))

    @classmethod
    def from_dict(cls, raw: Dict[str, Any]) -> "Node":
        """Makes a node from Pandoc JSON. The result does not share data with ``raw``."""
        return _guarded("Node.from_dict", raw, lambda: cls._from_raw(copy.deepcopy(raw)))

    @classmethod
    def _from_raw(cls, raw: Dict[str, Any]) -> "Node":
        if not isinstance(raw, dict) or not isinstance(raw.get("t"), str):
            raise TypeError(f"A Pandoc AST node must be a dict with a 't' string, not {raw!r}.")
        kind = cls
        if cls is Node:
            if raw["t"] in _META_TYPES:
                kind = MetaValue
            elif raw["t"] in _INLINE_TYPES:
                kind = Inline
            else:
                kind = Block
        content = raw.get("c", NO_CONTENT)
        return kind(raw["t"], _map(raw["t"], content, _load_blocks, _load_inlines, _load_meta))

    def to_dict(self) -> Dict[str, Any]:
        """Returns the Pandoc JSON of the node."""
        return _guarded("Node.to_dict", self, self._to_dict)

    def _to_dict(self) -> Dict[str, Any]:
        if self.c is NO_CONTENT:
            return {"t": self.t}
        return {"t": self.t, "c": _map(self.t, self.c, _dump_list, _dump_list, _dump_node)}

    def _field(self, table: Dict[str, Optional[int]], name: str) -> Any:
        if self.t not in table:
            raise AttributeError(f"A {self.t} node has no {name}.")
        index = table[self.t]
        return self.c if index is None else self.c[index]

    def _set_field(self, table: Dict[str, Optional[int]], name: str, value: Any) -> None:
        if self.t not in table:
            raise AttributeError(f"A {self.t} node has no {name}.")
        index = table[self.t]
        if index is None:
            self.c = value
        else:
            self.c[index] = value

    @property
    def attr(self) -> Attr:
        """The attributes of a node with attributes, for example ``Header``."""
        return Attr.from_json(self._field(_ATTR_INDEX, "attr"))

    @attr.setter
    def attr(self, value: Attr) -> None:
        self._set_field(_ATTR_INDEX, "attr", value.to_json())

    @property
    def text(self) -> str:
        """The text of ``Str``, ``Code``, ``CodeBlock``, ``Math``, ``RawInline`` or ``RawBlock``."""
        return self._field(_TEXT_INDEX, "text")

    @text.setter
    def text(self, value: str) -> None:
        self._set_field(_TEXT_INDEX, "text", value)

    @property
    def content(self) -> List[Any]:
        """The child inlines or blocks, for example of ``Emph``, ``Para`` or ``Div``."""
        return self._field(_CONTENT_INDEX, "content")

    @content.setter
    def content(self, value: List[Any]) -> None:
        self._set_field(_CONTENT_INDEX, "content", list(value))

    @property
    def format(self) -> str:
        """The format of ``RawInline`` or ``RawBlock``, for example ``html``."""
        return self._field(_FORMAT_INDEX, "format")

    @property
    def level(self) -> int:
        """The level of a ``Header``, from 1."""
        return self._field({"Header": 0}, "level")

    @level.setter
    def level(self, value: int) -> None:
        self._set_field({"Header": 0}, "level", value)

    @property
    def target(self) -> Target:
        """The target of a ``Link`` or an ``Image``."""
        return Target.from_json(self._field({"Link": 2, "Image": 2}, "target"))

    @target.setter
    def target(self, value: Target) -> None:
        self._set_field({"Link": 2, "Image": 2}, "target", value.to_json())


class Block(Node):
    """A block node, for example ``Para`` or ``Header``."""

    __slots__ = ()


class Inline(Node):
    """An inline node, for example ``Str`` or ``Emph``."""

    __slots__ = ()


class MetaValue(Node):
    """A metadata value, for example ``MetaInlines`` or ``MetaMap``."""

    __slots__ = ()


BlockMapper = Callable[[List[Any]], List[Any]]
InlineMapper = Callable[[List[Any]], List[Any]]
MetaMapper = Callable[[Any], Any]


def _map(t: str, c: Any, blocks: BlockMapper, inlines: InlineMapper, meta: MetaMapper) -> Any:
    """Rebuilds ``c`` and applies the mappers to each child list.

    This function is the one schema of the AST: it knows where each node type
    keeps blocks, inlines and metadata values. Other values stay the same
    objects. A type that it does not know keeps ``c`` without a change.
    """
    if c is NO_CONTENT:
        return c
    if t in ("Emph", "Underline", "Strong", "Strikeout", "Superscript", "Subscript",
             "SmallCaps", "Para", "Plain", "MetaInlines"):
        return inlines(c)
    if t in ("BlockQuote", "Note", "MetaBlocks"):
        return blocks(c)
    if t in ("Quoted", "Span"):
        return [c[0], inlines(c[1])]
    if t in ("Link", "Image"):
        return [c[0], inlines(c[1]), c[2]]
    if t == "Cite":
        return [[_map_citation(item, inlines) for item in c[0]], inlines(c[1])]
    if t == "Header":
        return [c[0], c[1], inlines(c[2])]
    if t == "LineBlock":
        return [inlines(line) for line in c]
    if t == "BulletList":
        return [blocks(item) for item in c]
    if t == "OrderedList":
        return [c[0], [blocks(item) for item in c[1]]]
    if t == "DefinitionList":
        return [[inlines(term), [blocks(d) for d in defs]] for term, defs in c]
    if t == "Div":
        return [c[0], blocks(c[1])]
    if t == "Figure":
        return [c[0], _map_caption(c[1], blocks, inlines), blocks(c[2])]
    if t == "Table":
        attr, caption, specs, head, bodies, foot = c
        return [
            attr,
            _map_caption(caption, blocks, inlines),
            specs,
            [head[0], [_map_row(row, blocks) for row in head[1]]],
            [
                [body[0], body[1], [_map_row(r, blocks) for r in body[2]],
                 [_map_row(r, blocks) for r in body[3]]]
                for body in bodies
            ],
            [foot[0], [_map_row(row, blocks) for row in foot[1]]],
        ]
    if t == "MetaMap":
        return {key: meta(value) for key, value in c.items()}
    if t == "MetaList":
        return [meta(value) for value in c]
    return c


def _map_citation(citation: Dict[str, Any], inlines: InlineMapper) -> Dict[str, Any]:
    result = dict(citation)
    result["citationPrefix"] = inlines(citation["citationPrefix"])
    result["citationSuffix"] = inlines(citation["citationSuffix"])
    return result


def _map_caption(caption: List[Any], blocks: BlockMapper, inlines: InlineMapper) -> List[Any]:
    short, long = caption
    return [None if short is None else inlines(short), blocks(long)]


def _map_row(row: List[Any], blocks: BlockMapper) -> List[Any]:
    attr, cells = row
    return [attr, [[cell[0], cell[1], cell[2], cell[3], blocks(cell[4])] for cell in cells]]


def _load_blocks(raw: List[Any]) -> List[Block]:
    return [Block._from_raw(item) for item in raw]


def _load_inlines(raw: List[Any]) -> List[Inline]:
    return [Inline._from_raw(item) for item in raw]


def _load_meta(raw: Any) -> "MetaValue":
    return MetaValue._from_raw(raw)


def _dump_node(node: Any) -> Dict[str, Any]:
    if not isinstance(node, Node):
        raise TypeError(f"Expected a Node in the AST, not {type(node).__name__}: {node!r}.")
    return node._to_dict()


def _dump_list(nodes: List[Any]) -> List[Dict[str, Any]]:
    return [_dump_node(node) for node in nodes]


@dataclass
class Document:
    """A Pandoc document with the API version, the metadata and the blocks."""

    pandoc_api_version: List[int] = field(default_factory=lambda: list(PANDOC_API_VERSION))
    meta: Dict[str, MetaValue] = field(default_factory=dict)
    blocks: List[Block] = field(default_factory=list)

    @classmethod
    def from_dict(cls, raw: Dict[str, Any]) -> "Document":
        """Makes a document from the parsed Pandoc JSON."""
        return _guarded("Document.from_dict", raw, lambda: cls._from_owned(copy.deepcopy(raw)))

    @classmethod
    def _from_owned(cls, raw: Dict[str, Any]) -> "Document":
        """Makes a document from Pandoc JSON that no caller shares."""
        try:
            version = raw["pandoc-api-version"]
            meta = raw["meta"]
            blocks = raw["blocks"]
        except (KeyError, TypeError) as exc:
            raise ValueError(
                "A Pandoc JSON document needs 'pandoc-api-version', 'meta' and 'blocks'."
            ) from exc
        return cls(
            list(version),
            {key: MetaValue._from_raw(value) for key, value in meta.items()},
            _load_blocks(blocks),
        )

    @classmethod
    def from_json(cls, raw: Union[str, bytes]) -> "Document":
        """Makes a document from Pandoc JSON text."""
        try:
            parsed = json.loads(raw)
        except RecursionError as exc:
            raise _too_deep("Document.from_json") from exc
        # The parsed value is new, so it needs no copy.
        return _guarded("Document.from_json", parsed, lambda: cls._from_owned(parsed))

    def to_dict(self) -> Dict[str, Any]:
        """Returns the Pandoc JSON of the document as a dict."""
        return _guarded("Document.to_dict", self, self._to_dict)

    def _to_dict(self) -> Dict[str, Any]:
        return {
            "pandoc-api-version": list(self.pandoc_api_version),
            "meta": {key: _dump_node(value) for key, value in self.meta.items()},
            "blocks": _dump_list(self.blocks),
        }

    def to_json(self) -> str:
        """Returns the Pandoc JSON text of the document."""
        return json.dumps(self.to_dict(), ensure_ascii=False, separators=(",", ":"))

    @classmethod
    def parse(
        cls,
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
    ) -> _ManagedDocument:
        """Parses text or bytes into an in-memory ``Document``.

        Use ``to_format``, ``to_pdf`` and ``walk`` on the result. Use
        ``weavon.parse`` to access the blocks and metadata as Python objects.

        Security note: when a custom ``fetch`` callback is supplied on the
        native backend, Weavon validates that requested URLs use ``http://`` or
        ``https://`` before invoking the callback and enforces response size
        limits before copying into Rust. User-supplied ``fetch`` callbacks are
        responsible for their own network, host-allowlist, SSRF, timeout, and
        redirect policies.
        """
        from ._document import parse_document

        return parse_document(
            data,
            from_format,
            compat=compat,
            standalone=standalone,
            main_content=main_content,
            clean=clean,
            base_url=base_url,
            cancel_token=cancel_token,
            progress=progress,
            read_file=read_file,
            fetch=fetch,
        )


class _ManagedDocument(Document):
    __repr__ = object.__repr__
    __eq__ = object.__eq__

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
        raise NotImplementedError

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
        raise NotImplementedError

    def blocks_len(self) -> int:
        raise NotImplementedError

    def meta(self) -> Dict[str, Any]:  # type: ignore[override]
        raise NotImplementedError

    def walk(self, callbacks: Dict[str, Callable[[Dict[str, Any]], Any]]) -> _ManagedDocument:
        raise NotImplementedError

    def chunks(
        self,
        *,
        max_tokens: int = 512,
        overlap: int = 0,
        clean: bool = False,
        cancel_token: Any = None,
        progress: Any = None,
    ) -> List[Dict[str, Any]]:
        raise NotImplementedError

    def lint(
        self,
        *,
        format: str = "json",
        cancel_token: Any = None,
        progress: Any = None,
    ) -> Any:
        raise NotImplementedError


BlockResult = Union[None, Block, Sequence[Block]]
InlineResult = Union[None, Inline, Sequence[Inline]]
BlockCallback = Callable[[Block], BlockResult]
InlineCallback = Callable[[Inline], InlineResult]
MetaCallback = Callable[[Dict[str, MetaValue]], Optional[Dict[str, MetaValue]]]


class _Walker:
    def __init__(self, block: Optional[BlockCallback], inline: Optional[InlineCallback]) -> None:
        self.block = block
        self.inline = inline

    def blocks(self, nodes: List[Block]) -> List[Block]:
        return self._list(nodes, Block, self.block, "block")

    def inlines(self, nodes: List[Inline]) -> List[Inline]:
        return self._list(nodes, Inline, self.inline, "inline")

    def meta(self, value: MetaValue) -> MetaValue:
        return MetaValue(value.t, _map(value.t, value.c, self.blocks, self.inlines, self.meta))

    def _list(self, nodes: List[Any], kind: type, callback: Any, name: str) -> List[Any]:
        out: List[Any] = []
        for node in nodes:
            if not isinstance(node, kind):
                raise TypeError(f"Expected {kind.__name__} in a {name} list, not {node!r}.")
            node = kind(node.t, _map(node.t, node.c, self.blocks, self.inlines, self.meta))
            result = None if callback is None else callback(node)
            if result is None:
                out.append(node)
            elif isinstance(result, kind):
                out.append(result)
            elif isinstance(result, (list, tuple)):
                for item in result:
                    if not isinstance(item, kind):
                        raise TypeError(
                            f"The {name} callback returned a list with {item!r}. "
                            f"Each item must be a {kind.__name__}."
                        )
                    out.append(item)
            else:
                raise TypeError(
                    f"The {name} callback returned {result!r}. Return None, "
                    f"a {kind.__name__} or a list of {kind.__name__}."
                )
        return out


def walk(
    doc: Document,
    *,
    block: Optional[BlockCallback] = None,
    inline: Optional[InlineCallback] = None,
    meta: Optional[MetaCallback] = None,
) -> Document:
    """Applies filter callbacks to each node and returns a new document.

    The walk is bottom-up. It visits the children of a node before the node,
    so a callback gets a node with filtered children. The walk reaches the
    blocks and inlines in metadata, notes, table cells and captions too.

    A ``block`` or ``inline`` callback returns ``None`` to keep the node, a
    node to replace it, or a list of nodes. An empty list deletes the node.
    A list with more nodes puts all of them in the place of the node. The
    walk does not visit the nodes that a callback returns.

    The ``meta`` callback gets the filtered metadata dict last. It returns
    ``None`` to keep the dict, or a new dict.

    The walk does not change ``doc``. A document deeper than ``MAX_DEPTH``
    gives ``WeavonInvalidArgError``.
    """
    return _guarded("walk", doc, lambda: _walk(doc, block, inline, meta))


def _walk(
    doc: Document,
    block: Optional[BlockCallback],
    inline: Optional[InlineCallback],
    meta: Optional[MetaCallback],
) -> Document:
    doc = copy.deepcopy(doc)
    walker = _Walker(block, inline)
    blocks = walker.blocks(doc.blocks)
    metadata = {key: walker.meta(value) for key, value in doc.meta.items()}
    if meta is not None:
        result = meta(metadata)
        if result is not None:
            if not isinstance(result, dict):
                raise TypeError(f"The meta callback returned {result!r}. Return None or a dict.")
            metadata = result
    return Document(list(doc.pandoc_api_version), metadata, blocks)


def stringify(value: Union[Document, Node, Iterable[Node]]) -> str:
    """Returns the plain text of a document, a node or a list of nodes.

    Spaces and line breaks become one space. Blocks are separated by a new
    line. Notes and raw content give no text.
    """
    if not isinstance(value, (Document, Node)):
        value = list(value)
    return _guarded("stringify", value, lambda: _stringify(value))


def _stringify(value: Union[Document, Node, Iterable[Node]]) -> str:
    if isinstance(value, Document):
        return _stringify(value.blocks)
    if isinstance(value, Node):
        return _stringify_node(value)
    nodes = list(value)
    separator = "\n" if nodes and isinstance(nodes[0], Block) else ""
    return separator.join(_stringify_node(node) for node in nodes)


def _stringify_node(node: Node) -> str:
    t = node.t
    if t in ("Str", "Code", "Math", "CodeBlock"):
        return node.text
    if t in ("Space", "SoftBreak", "LineBreak"):
        return " "
    if t in ("Note", "RawInline", "RawBlock", "HorizontalRule"):
        return ""
    if t == "Cite":
        return _stringify(node.content)
    if t == "Quoted":
        quote = "“%s”" if node.c[0]["t"] == "DoubleQuote" else "‘%s’"
        return quote % _stringify(node.content)
    if t == "MetaString":
        return node.c
    if t == "MetaBool":
        return "true" if node.c else "false"
    parts: List[str] = []

    def collect_block(nodes: List[Block]) -> List[Block]:
        parts.append(_stringify(nodes))
        return nodes

    def collect_inline(nodes: List[Inline]) -> List[Inline]:
        parts.append(_stringify(nodes))
        return nodes

    def collect_meta(value: MetaValue) -> MetaValue:
        parts.append(_stringify_node(value))
        return value

    _map(t, node.c, collect_block, collect_inline, collect_meta)
    separator = "\n" if isinstance(node, Block) else ""
    return separator.join(part for part in parts if part)


# Typed constructors. Each one makes a node with the exact Pandoc JSON shape.

def _attr(attr: Optional[Attr]) -> List[Any]:
    return (attr or Attr()).to_json()


def Str(text: str) -> Inline:
    """Makes a ``Str`` inline."""
    return Inline("Str", text)


def Space() -> Inline:
    """Makes a ``Space`` inline."""
    return Inline("Space")


def SoftBreak() -> Inline:
    """Makes a ``SoftBreak`` inline."""
    return Inline("SoftBreak")


def LineBreak() -> Inline:
    """Makes a ``LineBreak`` inline."""
    return Inline("LineBreak")


def Emph(content: Iterable[Inline]) -> Inline:
    """Makes an ``Emph`` inline."""
    return Inline("Emph", list(content))


def Strong(content: Iterable[Inline]) -> Inline:
    """Makes a ``Strong`` inline."""
    return Inline("Strong", list(content))


def Strikeout(content: Iterable[Inline]) -> Inline:
    """Makes a ``Strikeout`` inline."""
    return Inline("Strikeout", list(content))


def Underline(content: Iterable[Inline]) -> Inline:
    """Makes an ``Underline`` inline."""
    return Inline("Underline", list(content))


def Code(text: str, attr: Optional[Attr] = None) -> Inline:
    """Makes a ``Code`` inline."""
    return Inline("Code", [_attr(attr), text])


def Math(text: str, display: bool = False) -> Inline:
    """Makes a ``Math`` inline. ``display=True`` makes display math."""
    return Inline("Math", [{"t": "DisplayMath" if display else "InlineMath"}, text])


def RawInline(format: str, text: str) -> Inline:
    """Makes a ``RawInline`` inline, for example ``RawInline("html", "<br>")``."""
    return Inline("RawInline", [format, text])


def Link(content: Iterable[Inline], url: str, title: str = "", attr: Optional[Attr] = None) -> Inline:
    """Makes a ``Link`` inline."""
    return Inline("Link", [_attr(attr), list(content), [url, title]])


def Image(content: Iterable[Inline], url: str, title: str = "", attr: Optional[Attr] = None) -> Inline:
    """Makes an ``Image`` inline. ``content`` is the alternative text."""
    return Inline("Image", [_attr(attr), list(content), [url, title]])


def Span(content: Iterable[Inline], attr: Optional[Attr] = None) -> Inline:
    """Makes a ``Span`` inline."""
    return Inline("Span", [_attr(attr), list(content)])


def Note(blocks: Iterable[Block]) -> Inline:
    """Makes a ``Note`` inline (a footnote)."""
    return Inline("Note", list(blocks))


def Para(content: Iterable[Inline]) -> Block:
    """Makes a ``Para`` block."""
    return Block("Para", list(content))


def Plain(content: Iterable[Inline]) -> Block:
    """Makes a ``Plain`` block."""
    return Block("Plain", list(content))


def Header(level: int, content: Iterable[Inline], attr: Optional[Attr] = None) -> Block:
    """Makes a ``Header`` block."""
    return Block("Header", [level, _attr(attr), list(content)])


def CodeBlock(text: str, attr: Optional[Attr] = None) -> Block:
    """Makes a ``CodeBlock`` block."""
    return Block("CodeBlock", [_attr(attr), text])


def RawBlock(format: str, text: str) -> Block:
    """Makes a ``RawBlock`` block."""
    return Block("RawBlock", [format, text])


def BlockQuote(blocks: Iterable[Block]) -> Block:
    """Makes a ``BlockQuote`` block."""
    return Block("BlockQuote", list(blocks))


def BulletList(items: Iterable[Iterable[Block]]) -> Block:
    """Makes a ``BulletList`` block. Each item is a list of blocks."""
    return Block("BulletList", [list(item) for item in items])


def OrderedList(
    items: Iterable[Iterable[Block]],
    start: int = 1,
    style: str = "Decimal",
    delimiter: str = "Period",
) -> Block:
    """Makes an ``OrderedList`` block. Each item is a list of blocks."""
    return Block(
        "OrderedList",
        [[start, {"t": style}, {"t": delimiter}], [list(item) for item in items]],
    )


def HorizontalRule() -> Block:
    """Makes a ``HorizontalRule`` block."""
    return Block("HorizontalRule")


def Div(blocks: Iterable[Block], attr: Optional[Attr] = None) -> Block:
    """Makes a ``Div`` block."""
    return Block("Div", [_attr(attr), list(blocks)])


def Figure(blocks: Iterable[Block], caption: Iterable[Block] = (), attr: Optional[Attr] = None) -> Block:
    """Makes a ``Figure`` block with a caption of blocks."""
    return Block("Figure", [_attr(attr), [None, list(caption)], list(blocks)])


def _cell(blocks: Iterable[Block]) -> List[Any]:
    return [_attr(None), {"t": "AlignDefault"}, 1, 1, list(blocks)]


def _row(cells: Iterable[Iterable[Block]]) -> List[Any]:
    return [_attr(None), [_cell(cell) for cell in cells]]


def Table(
    header: Iterable[Iterable[Block]],
    rows: Iterable[Iterable[Iterable[Block]]],
    caption: Iterable[Block] = (),
    attr: Optional[Attr] = None,
) -> Block:
    """Makes a simple ``Table`` block.

    ``header`` is one row, and each cell of a row is a list of blocks. Each
    column has the default alignment and width.
    """
    head_row = _row(header)
    body_rows = [_row(row) for row in rows]
    columns = max([len(head_row[1])] + [len(row[1]) for row in body_rows])
    specs = [[{"t": "AlignDefault"}, {"t": "ColWidthDefault"}] for _ in range(columns)]
    head = [_attr(None), [head_row] if head_row[1] else []]
    body = [_attr(None), 0, [], body_rows]
    foot = [_attr(None), []]
    return Block("Table", [_attr(attr), [None, list(caption)], specs, head, [body], foot])
