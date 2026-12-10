"""A drop-in replacement for the conversion functions of pypandoc.

Change one import line, and the calls stay the same. The conversion runs in
the process through ``libweavon_c`` (or ``weavon._native``), with no ``pandoc``
program and no subprocess.

    from weavon import compat as pypandoc

    html = pypandoc.convert_text("# Hello", "html", format="md")
    pypandoc.convert_file("notes.md", "docx", outputfile="notes.docx")

The functions write output that matches Pandoc 3.14. A PDF comes from the
built-in PDF engine, so it needs no TeX. ``extra_args`` supports the in-process
options in ``SUPPORTED_EXTRA_ARGS`` (including ``-s`` / ``--standalone``,
``--toc``, and HTML math flags). CLI-only options raise ``CompatError``, which
is a ``RuntimeError``, like the conversion errors of pypandoc.
"""

from __future__ import annotations

import base64
import mimetypes
import os
import re
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable, List, Optional, Sequence, Tuple, Union
from urllib.parse import unquote, urlparse

from ._errors import WeavonError, WeavonLibraryNotFoundError
from ._ffi import CompatMode, default_client
from .ast import Document, Inline, Target, walk

__all__ = [
    "CompatError",
    "PANDOC_VERSION",
    "SUPPORTED_EXTRA_ARGS",
    "convert_file",
    "convert_text",
    "get_pandoc_formats",
    "get_pandoc_path",
    "get_pandoc_version",
]

PANDOC_VERSION = "3.14"
"""The Pandoc version whose output the functions match."""

SUPPORTED_EXTRA_ARGS = (
    "-s",
    "--standalone",
    "--toc",
    "--table-of-contents",
    "--mathml",
    "--mathjax",
    "--katex",
    "--math-svg",
    "--pdf-engine=embedded",
)
"""The options that ``extra_args`` accepts."""

_BINARY_OUTPUTS = frozenset({"docx", "odt", "epub", "epub2", "epub3", "pptx", "pdf", "chunkedhtml"})
_BINARY_INPUTS = frozenset({"docx", "odt", "epub", "pptx", "xlsx"})
_MAX_IMAGE_BYTES = 64 * 1024 * 1024
_IMAGE_MIME_TYPES = {
    ".png": "image/png",
    ".jpg": "image/jpeg",
    ".jpeg": "image/jpeg",
    ".gif": "image/gif",
    ".svg": "image/svg+xml",
    ".webp": "image/webp",
    ".bmp": "image/bmp",
    ".tif": "image/tiff",
    ".tiff": "image/tiff",
    ".pdf": "application/pdf",
}

# The input format of each file extension, for convert_file with no format.
# It is `EXTENSION_FORMATS` in crates/weavon/src/formats.rs, and a test checks
# that the two tables are equal.
_EXTENSION_FORMATS = {
    ".adoc": "asciidoc",
    ".asciidoc": "asciidoc",
    ".bib": "biblatex",
    ".context": "context",
    ".csv": "csv",
    ".ctx": "context",
    ".db": "docbook",
    ".dj": "djot",
    ".djvu": "djvu",
    ".doc": "doc",
    ".docx": "docx",
    ".dokuwiki": "dokuwiki",
    ".epub": "epub",
    ".fb2": "fb2",
    ".fodt": "fodt",
    ".htm": "html",
    ".html": "html",
    ".icml": "icml",
    ".ipynb": "ipynb",
    ".json": "json",
    ".latex": "latex",
    ".lhs": "markdown+lhs",
    ".ltx": "latex",
    ".markdown": "markdown",
    ".markua": "markua",
    ".md": "markdown",
    ".mdown": "markdown",
    ".mdwn": "markdown",
    ".mkd": "markdown",
    ".mkdn": "markdown",
    ".ms": "ms",
    ".muse": "muse",
    ".native": "native",
    ".odf": "odf",
    ".odp": "odp",
    ".ods": "ods",
    ".odt": "odt",
    ".opml": "opml",
    ".org": "org",
    ".pdf": "pdf",
    ".pod": "pod",
    ".pptx": "pptx",
    ".ris": "ris",
    ".roff": "ms",
    ".rst": "rst",
    ".rtf": "rtf",
    ".s5": "s5",
    ".t2t": "t2t",
    ".tei": "tei",
    ".tex": "latex",
    ".texi": "texinfo",
    ".texinfo": "texinfo",
    ".text": "markdown",
    ".textile": "textile",
    ".tsv": "tsv",
    ".txt": "markdown",
    ".typ": "typst",
    ".wiki": "mediawiki",
    ".xhtml": "html",
    ".xls": "xls",
    ".xlsx": "xlsx",
    ".xml": "xml",
    ".zip": "zip",
}

PathArg = Union[str, "os.PathLike[str]"]


def _input_format(path: Path) -> str:
    suffix = path.suffix.lower()
    if re.fullmatch(r"\.[1-9]", suffix):
        return "man"
    return _EXTENSION_FORMATS.get(suffix, "markdown")


class CompatError(WeavonError, RuntimeError):
    """An error of ``weavon.compat``. It is a ``RuntimeError``, like the errors of pypandoc."""


@dataclass(frozen=True)
class _CompatOptions:
    standalone: bool = False
    toc: bool = False
    math: Optional[str] = None


def get_pandoc_version() -> str:
    """Returns the Pandoc version whose output Weavon matches, for example ``"3.14"``."""
    return PANDOC_VERSION


def get_pandoc_formats() -> Tuple[List[str], List[str]]:
    """Returns ``(input_formats, output_formats)`` supported in Pandoc 3.14 compatibility mode."""
    from . import _native_mod

    try:
        if _native_mod is not None and hasattr(_native_mod, "list_input_formats"):
            return (
                list(_native_mod.list_input_formats("pandoc-3.14")),
                list(_native_mod.list_output_formats("pandoc-3.14")),
            )
        client = default_client()
        return (
            client.input_formats(CompatMode.PANDOC_3_14),
            client.output_formats(CompatMode.PANDOC_3_14),
        )
    except WeavonLibraryNotFoundError:
        raise
    except WeavonError as error:
        raise CompatError(str(error), error.status) from error


def get_pandoc_path() -> str:
    """Returns the path to the loaded in-process Weavon library."""
    from . import _native_mod

    if _native_mod is not None:
        native_file = getattr(_native_mod, "__file__", None)
        if native_file:
            return str(native_file)
    return str(default_client().library_path)


# pypandoc accepts these short names, so the functions accept them too.
_ALIASES = {"md": "markdown", "tex": "latex", "dbk": "docbook"}


def _normalize(name: str) -> str:
    """Replaces a short format name, so ``md+smart`` gives ``markdown+smart``."""
    base = _base_format(name)
    return _ALIASES[base] + name[len(base):] if base in _ALIASES else name


def _base_format(name: str) -> str:
    """Returns the format name without its extensions, so ``markdown+smart`` gives ``markdown``."""
    for index, char in enumerate(name):
        if char in "+-" and index > 0:
            return name[:index]
    return name


def _parse_options(extra_args: Sequence[str], filters: Optional[Iterable[str]]) -> _CompatOptions:
    if filters:
        raise CompatError(
            "weavon.compat does not run filter programs. Use the AST functions of weavon, "
            "for example weavon.parse and weavon.render, to change the document in Python."
        )
    if isinstance(extra_args, (str, bytes)) or not all(isinstance(arg, str) for arg in extra_args):
        raise CompatError("extra_args must be a list of strings, for example ['--standalone'].")
    standalone = False
    toc = False
    math: Optional[str] = None
    args = list(extra_args)
    index = 0
    while index < len(args):
        arg = args[index]
        if arg in ("-s", "--standalone"):
            standalone = True
        elif arg in ("--toc", "--table-of-contents"):
            toc = True
        elif arg == "--mathml":
            math = "mathml"
        elif arg == "--mathjax":
            math = "mathjax"
        elif arg == "--katex":
            math = "katex"
        elif arg == "--math-svg":
            math = "svg"
        elif arg == "--pdf-engine" or arg.startswith("--pdf-engine="):
            if arg == "--pdf-engine":
                index += 1
                engine = args[index] if index < len(args) else ""
            else:
                engine = arg.split("=", 1)[1]
            if engine != "embedded":
                raise CompatError(
                    f"weavon.compat writes PDF with the built-in engine, not with {engine or 'no engine'}. "
                    "Use --pdf-engine=embedded or leave the option out."
                )
        else:
            raise CompatError(
                f"weavon.compat does not support the option {arg}. It supports "
                + ", ".join(SUPPORTED_EXTRA_ARGS)
                + ". Run the weavon program for the other Pandoc options."
            )
        index += 1
    return _CompatOptions(standalone=standalone, toc=toc, math=math)


def _resolve_local_image(url: str, search_dirs: Sequence[Path]) -> Optional[Path]:
    if not url or url.startswith("#"):
        return None
    parsed = urlparse(url)
    # Reject any URI scheme (including file:, http:, https:, data:, drive letters) or netloc.
    if parsed.scheme or parsed.netloc:
        return None
    raw_path = unquote(parsed.path)
    if not raw_path or "\x00" in raw_path or "\\" in raw_path or raw_path.startswith("/"):
        return None
    path_obj = Path(raw_path)
    if path_obj.is_absolute() or path_obj.drive or path_obj.root:
        return None
    if any(part == ".." for part in path_obj.parts) or ".." in raw_path.split("/"):
        return None
    for base_dir in search_dirs:
        try:
            root = base_dir.resolve()
        except (OSError, RuntimeError):
            continue
        candidate = root
        has_symlink = False
        for part in path_obj.parts:
            candidate = candidate / part
            try:
                if candidate.is_symlink():
                    has_symlink = True
                    break
            except OSError:
                has_symlink = True
                break
        if has_symlink:
            continue
        try:
            resolved = candidate.resolve(strict=True)
        except (OSError, RuntimeError):
            continue
        if not resolved.is_file():
            continue
        try:
            resolved.relative_to(root)
        except ValueError:
            continue
        return resolved
    return None


def _image_to_data_uri(path: Path) -> Optional[str]:
    try:
        if path.stat().st_size > _MAX_IMAGE_BYTES:
            return None
        raw = path.read_bytes()
    except OSError:
        return None
    ext = path.suffix.lower()
    mime = _IMAGE_MIME_TYPES.get(ext) or mimetypes.guess_type(str(path))[0] or "application/octet-stream"
    encoded = base64.b64encode(raw).decode("ascii")
    return f"data:{mime};base64,{encoded}"


def _inline_local_images(
    source: Union[str, bytes],
    format: Optional[str],
    mode: CompatMode,
    standalone: bool,
    search_dirs: Sequence[Path],
) -> Optional[bytes]:
    """Parses text input to Pandoc JSON and embeds referenced local images as data URIs."""
    from . import convert_bytes as _pkg_convert_bytes

    raw_json = _pkg_convert_bytes(
        source,
        "json",
        format,
        mode=mode,
        standalone=standalone,
    )
    doc = Document.from_json(raw_json)
    replaced = False

    def rewrite_image(node: Inline) -> Optional[Inline]:
        nonlocal replaced
        if node.t != "Image":
            return None
        target = node.target
        resolved = _resolve_local_image(target.url, search_dirs)
        if resolved is None:
            return None
        data_uri = _image_to_data_uri(resolved)
        if data_uri is None:
            return None
        replaced = True
        node.target = Target(data_uri, target.title)
        return node

    updated = walk(doc, inline=rewrite_image)
    if not replaced:
        return None
    return updated.to_json().encode("utf-8")


def _convert(
    source: Union[str, bytes],
    to: str,
    format: Optional[str],
    outputfile: Optional[PathArg],
    options: _CompatOptions,
    search_dirs: Sequence[Path] = (),
) -> str:
    if not isinstance(to, str) or not to:
        raise CompatError("to must be the name of an output format, for example 'html'.")
    to = _normalize(to)
    format = _normalize(format) if format else None
    base_to = _base_format(to)
    binary = base_to in _BINARY_OUTPUTS
    if binary and outputfile is None:
        raise CompatError(f"Output to {to} only works with an outputfile, because {to} is a binary format.")
    # PDF and SVG math are native Weavon features; all other conversions match Pandoc 3.14.
    mode = CompatMode.NATIVE if (base_to == "pdf" or options.math == "svg") else CompatMode.PANDOC_3_14
    try:
        from . import convert_bytes as _pkg_convert_bytes

        effective_source: Union[str, bytes] = source
        effective_format = format
        if search_dirs and binary and (format is None or _base_format(format) not in _BINARY_INPUTS):
            inlined = _inline_local_images(source, format, mode, options.standalone, search_dirs)
            if inlined is not None:
                effective_source = inlined
                effective_format = "json"
        kwargs = {
            "mode": mode,
            "standalone": options.standalone,
            "toc": options.toc,
        }
        if options.math is not None:
            kwargs["math"] = options.math
        data = _pkg_convert_bytes(effective_source, to, effective_format, **kwargs)
    except WeavonLibraryNotFoundError:
        raise
    except WeavonError as error:
        raise CompatError(str(error), error.status) from error
    if not binary:
        # The pandoc program ends each text output with a newline, so pypandoc returns one.
        try:
            text = data.decode("utf-8")
        except UnicodeDecodeError:
            raise CompatError(f"The {to} output is binary. Give an outputfile.") from None
        data = (text if text.endswith("\n") else text + "\n").encode("utf-8")
    if outputfile is not None:
        Path(outputfile).write_bytes(data)
        return ""
    return data.decode("utf-8")


def convert_text(
    source: Union[str, bytes],
    to: str,
    format: Optional[str] = None,
    extra_args: Sequence[str] = (),
    encoding: str = "utf-8",
    outputfile: Optional[PathArg] = None,
    filters: Optional[Iterable[str]] = None,
) -> str:
    """Converts ``source`` and returns the output text, like ``pypandoc.convert_text``.

    ``format`` is the input format. With no ``format``, the input is
    Markdown. With an ``outputfile``, the function writes the output to that
    file and returns ``""``. A binary output format, for example ``docx`` or
    ``pdf``, needs an ``outputfile``.
    """
    options = _parse_options(extra_args, filters)
    if isinstance(source, (bytes, bytearray)) and encoding.lower().replace("_", "-") not in ("utf-8", "utf8"):
        source = bytes(source).decode(encoding)
    return _convert(source, to, format, outputfile, options)


def _read_inputs(paths: List[Path], format: str, encoding: str) -> Union[str, bytes]:
    base = _base_format(_normalize(format))
    if base not in get_pandoc_formats()[0]:
        # The library gives its own refusal for a format that has no reader.
        return ""
    if base in _BINARY_INPUTS:
        if len(paths) != 1:
            raise CompatError(f"weavon.compat reads one {format} file at a time.")
        return paths[0].read_bytes()
    # Pandoc reads several text inputs as one document, with a blank line between them.
    return "\n\n".join(p.read_text(encoding=encoding) for p in paths)


def convert_file(
    source_file: Union[PathArg, Sequence[PathArg]],
    to: str,
    format: Optional[str] = None,
    extra_args: Sequence[str] = (),
    encoding: str = "utf-8",
    outputfile: Optional[PathArg] = None,
    filters: Optional[Iterable[str]] = None,
) -> str:
    """Converts a file, or a list of files, like ``pypandoc.convert_file``.

    With no ``format``, the file extension selects the input format, and a
    file with an unknown extension is read as Markdown. With an
    ``outputfile``, the function writes the output to that file and returns
    ``""``. Local images referenced from text inputs are resolved relative to
    the input file directories when writing DOCX, PDF, or other packaged
    outputs.
    """
    options = _parse_options(extra_args, filters)
    items = [source_file] if isinstance(source_file, (str, os.PathLike)) else list(source_file)
    if not items:
        raise CompatError("source_file must name at least one file.")
    paths = [Path(item) for item in items]
    missing = [str(p) for p in paths if not p.is_file()]
    if missing:
        raise CompatError("weavon.compat could not find the file " + ", ".join(missing) + ".")
    if format is None:
        guessed = {_input_format(p) for p in paths}
        if len(guessed) > 1:
            raise CompatError("The input files have different formats. Give the format argument.")
        format = guessed.pop()
    search_dirs: List[Path] = []
    for p in paths:
        try:
            parent = p.parent.resolve()
        except (OSError, RuntimeError):
            continue
        if parent not in search_dirs:
            search_dirs.append(parent)
    return _convert(_read_inputs(paths, format, encoding), to, format, outputfile, options, search_dirs)
