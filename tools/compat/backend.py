from __future__ import annotations

import hashlib
import html
import io
import json
import math
import os
import re
import selectors
import struct
import subprocess
import tempfile
import time
import zipfile
import zlib
from collections.abc import Iterator, Mapping, Sequence
from dataclasses import dataclass
from enum import Enum
from pathlib import Path
from typing import Literal, Protocol

import fixtures
from core import MAX_OUTPUT, Upload


class BackendUnavailable(Exception):
    pass


class ConversionFailed(Exception):
    pass


class OutputTooLarge(Exception):
    pass


MAX_ZIP_ENTRIES = 10_000
MAX_ZIP_CD_BYTES = 16 << 20
MAX_STDERR = 64 << 10
ZIP_READERS = frozenset({"docx", "odt", "pptx", "xlsx", "epub"})


@dataclass(frozen=True)
class Format:
    mime: str
    reader: str
    extensions: tuple[str, ...]


FORMATS = (
    Format("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "docx", (".docx",)),
    Format("application/vnd.oasis.opendocument.text", "odt", (".odt",)),
    Format("application/vnd.openxmlformats-officedocument.presentationml.presentation", "pptx", (".pptx",)),
    Format("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "xlsx", (".xlsx",)),
    Format("application/epub+zip", "epub", (".epub",)),
    Format("application/rtf", "rtf", (".rtf",)),
    Format("application/pdf", "pdf", (".pdf",)),
    Format("text/html", "html", (".html", ".htm", ".xhtml")),
    Format("text/markdown", "markdown", (".md", ".markdown")),
    Format("text/x-rst", "rst", (".rst",)),
    Format("application/x-tex", "latex", (".tex", ".latex")),
    Format("text/csv", "csv", (".csv",)),
    Format("application/x-ipynb+json", "ipynb", (".ipynb",)),
    Format("text/plain", "markdown", (".txt", ".text")),
)
BY_MIME = {f.mime: f for f in FORMATS}
BY_EXTENSION = {extension: f for f in FORMATS for extension in f.extensions}
ALIASES = {"text/rtf": "application/rtf", "application/xhtml+xml": "text/html", "text/x-markdown": "text/markdown"}
PDF = BY_MIME["application/pdf"]
MAGIC = (
    (b"%PDF-", "application/pdf"),
    (b"{\\rtf", "application/rtf"),
    (b"\x89PNG\r\n\x1a\n", "image/png"),
    (b"\xff\xd8\xff", "image/jpeg"),
    (b"GIF8", "image/gif"),
)
OOXML = (("word/", "docx"), ("ppt/", "pptx"), ("xl/", "xlsx"))


def _zip_within_limits(data: bytes, max_entries: int = MAX_ZIP_ENTRIES) -> bool:
    end = len(data)
    search_start = max(0, end - 65557)
    pos = data.rfind(b"PK\x05\x06", search_start)
    while pos != -1:
        if pos + 22 <= end:
            comment_len = struct.unpack_from("<H", data, pos + 20)[0]
            if pos + 22 + comment_len == end:
                break
        pos = data.rfind(b"PK\x05\x06", search_start, pos)
    if pos == -1:
        return False
    _, _, _, total_entries, cd_size, cd_offset = struct.unpack_from("<HHHHII", data, pos + 4)
    if total_entries == 0xFFFF or cd_size == 0xFFFFFFFF or cd_offset == 0xFFFFFFFF:
        if pos < 20 or data[pos - 20:pos - 16] != b"PK\x06\x07":
            return False
        z64_offset = struct.unpack_from("<Q", data, pos - 12)[0]
        if z64_offset + 56 > end or data[z64_offset:z64_offset + 4] != b"PK\x06\x06":
            return False
        total_entries, cd_size, cd_offset = struct.unpack_from("<QQQ", data, z64_offset + 32)
    if total_entries > max_entries or cd_size > MAX_ZIP_CD_BYTES or cd_offset + cd_size > end:
        return False
    cursor = cd_offset
    cd_end = cd_offset + cd_size
    seen = 0
    while cursor < cd_end:
        if cursor + 46 > cd_end or data[cursor:cursor + 4] != b"PK\x01\x02":
            return False
        seen += 1
        if seen > max_entries:
            return False
        name_len, extra_len, comment_len = struct.unpack_from("<HHH", data, cursor + 28)
        cursor += 46 + name_len + extra_len + comment_len
    return cursor == cd_end


def _check_archive(upload: Upload, source: Format) -> None:
    if source.reader in ZIP_READERS and upload.data.startswith(b"PK\x03\x04") and not _zip_within_limits(upload.data):
        raise ConversionFailed(f"the {source.reader} archive is invalid or has more than {MAX_ZIP_ENTRIES} entries")


def _zip_type(data: bytes) -> str:
    if not _zip_within_limits(data):
        return "application/zip"
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            names = archive.namelist()
            if "mimetype" in names and archive.getinfo("mimetype").file_size < 256:
                return archive.read("mimetype").decode("ascii", "replace").strip()
            if "[Content_Types].xml" in names:
                for prefix, reader in OOXML:
                    if any(name.startswith(prefix) for name in names):
                        return next(f.mime for f in FORMATS if f.reader == reader)
    except (zipfile.BadZipFile, EOFError, RuntimeError, ValueError, zlib.error):
        pass
    return "application/zip"


def sniff(data: bytes) -> str | None:
    for prefix, mime in MAGIC:
        if data.startswith(prefix):
            return mime
    if data.startswith(b"PK\x03\x04"):
        return _zip_type(data)
    head = data[:4096]
    if b"\x00" in head:
        return None
    try:
        text = head.decode("utf-8")
    except UnicodeDecodeError as error:
        if error.start < len(head) - 3:
            return None
        text = head[:error.start].decode("utf-8")
    if text.lstrip("\ufeff \t\r\n").lower().startswith(("<!doctype html", "<html")):
        return "text/html"
    return "text/plain"


def canonical(mime: str) -> str:
    base = mime.split(";", 1)[0].strip().lower()
    return ALIASES.get(base, base)


def detect(data: bytes, filename: str = "", declared: str = "") -> str:
    magic = sniff(data)
    if magic not in (None, "text/plain", "application/zip"):
        return magic
    by_name = BY_EXTENSION.get(Path(filename).suffix.lower()) if filename else None
    if by_name:
        return by_name.mime
    if canonical(declared) in BY_MIME:
        return canonical(declared)
    return magic or "application/octet-stream"


def format_of(upload: Upload) -> Format | None:
    return BY_MIME.get(detect(upload.data, upload.name, upload.content_type))


class Kind(Enum):
    TITLE = "Title"
    NARRATIVE = "NarrativeText"
    LIST_ITEM = "ListItem"
    TABLE = "Table"


@dataclass(frozen=True)
class Box:
    page: int
    left: float
    top: float
    right: float
    bottom: float
    page_width: float
    page_height: float


@dataclass(frozen=True)
class Block:
    kind: Kind
    text: str
    locator: str
    level: int = 0
    rows: tuple[tuple[str, ...], ...] = ()
    box: Box | None = None


@dataclass(frozen=True)
class Document:
    mime: str
    revision: str
    metadata: Mapping[str, str]
    blocks: tuple[Block, ...]


def revision(data: bytes) -> str:
    return "sha256:" + hashlib.sha256(data).hexdigest()


def _text(node: object) -> str:
    if isinstance(node, list):
        return "".join(_text(child) for child in node)
    if not isinstance(node, dict):
        return ""
    kind, content = node.get("t"), node.get("c")
    if kind == "Str":
        return str(content)
    if kind in ("Space", "SoftBreak"):
        return " "
    if kind == "LineBreak":
        return "\n"
    if kind in ("Code", "Math", "CodeBlock") and isinstance(content, list):
        return str(content[-1])
    if kind in ("Note", "RawInline", "RawBlock"):
        return ""
    return _text(content)


def _meta_text(value: Mapping[str, object]) -> str:
    kind, content = value.get("t"), value.get("c")
    if kind == "MetaString":
        return str(content)
    if kind == "MetaBool":
        return "true" if content else "false"
    if kind == "MetaList" and isinstance(content, list):
        return "; ".join(_meta_text(item) for item in content if isinstance(item, dict))
    if kind in ("MetaInlines", "MetaBlocks"):
        return _text(content).strip()
    return ""


def _table_rows(content: list) -> tuple[tuple[str, ...], ...]:
    head, bodies, foot = content[3], content[4], content[5]
    rows = list(head[1]) + [row for body in bodies for row in body[2] + body[3]] + list(foot[1])
    return tuple(tuple(_text(cell[4]).strip() for cell in row[1]) for row in rows)


def _metadata(ast: Mapping[str, object]) -> dict[str, str]:
    meta = ast.get("meta", {})
    raw = {key: _meta_text(value) for key, value in meta.items()} if isinstance(meta, dict) else {}
    return {key: value for key, value in raw.items() if value}


def _block_from_node(node: object, where: str, box: Box | None = None, ast_pointer: bool = True) -> Iterator[Block]:
    if not isinstance(node, dict):
        return
    kind, content = node.get("t"), node.get("c")
    if kind == "Header":
        yield Block(Kind.TITLE, _text(content[2]).strip(), where, level=content[0], box=box)
    elif kind in ("Para", "Plain", "LineBlock", "CodeBlock", "DefinitionList"):
        if text := _text(content).strip():
            yield Block(Kind.NARRATIVE, text, where, box=box)
    elif kind in ("BulletList", "OrderedList"):
        items = content if kind == "BulletList" else content[1]
        base = (f"{where}/c" if kind == "BulletList" else f"{where}/c/1") if ast_pointer else where
        for number, item in enumerate(items):
            if text := " ".join(_text(block).strip() for block in item).strip():
                yield Block(Kind.LIST_ITEM, text, f"{base}/{number}", box=box)
    elif kind == "Table":
        rows = _table_rows(content)
        yield Block(Kind.TABLE, "\n".join(" ".join(row) for row in rows), where, rows=rows, box=box)
    elif kind == "BlockQuote":
        yield from _blocks(content, f"{where}/c" if ast_pointer else where, box, ast_pointer)
    elif kind == "Div":
        yield from _blocks(content[1], f"{where}/c/1" if ast_pointer else where, box, ast_pointer)
    elif kind == "Figure":
        yield from _blocks(content[2], f"{where}/c/2" if ast_pointer else where, box, ast_pointer)


def _blocks(nodes: list, pointer: str, box: Box | None = None, ast_pointer: bool = True) -> Iterator[Block]:
    for index, node in enumerate(nodes):
        where = f"{pointer}/{index}" if ast_pointer or len(nodes) > 1 else pointer
        yield from _block_from_node(node, where, box, ast_pointer)


def _stream_box(record: Mapping[str, object]) -> Box | None:
    bbox = record.get("bbox")
    if not isinstance(bbox, dict):
        return None
    try:
        page = int(record.get("original_page") or record.get("page") or 0)
        page_w = float(record["page_w"])
        page_h = float(record["page_h"])
        left = float(bbox["l"])
        top = float(bbox["t"])
        right = float(bbox["r"])
        bottom = float(bbox["b"])
    except (KeyError, TypeError, ValueError):
        return None
    if page < 1 or page_w <= 0 or page_h <= 0:
        return None
    origin = str(record.get("coord_origin", "top-left")).strip().lower()
    if origin == "bottom-left":
        top, bottom = page_h - top, page_h - bottom
    return Box(page, min(left, right), min(top, bottom), max(left, right), max(top, bottom), page_w, page_h)


def stream_document(raw: str, mime: str, digest: str, metadata: Mapping[str, str] | None = None) -> Document:
    blocks: list[Block] = []
    for line in raw.splitlines():
        text = line.strip()
        if not text:
            continue
        try:
            record = json.loads(text)
        except ValueError:
            raise ConversionFailed("weavon wrote a JSON line that does not parse") from None
        if not isinstance(record, dict) or record.get("record") != "block" or record.get("furniture"):
            continue
        node = record.get("block")
        if not isinstance(node, dict):
            continue
        locator = str(record.get("locator") or "").removeprefix("./") or f"/blocks/{len(blocks)}"
        blocks.extend(_block_from_node(node, locator, _stream_box(record), ast_pointer=False))
    return Document(mime, digest, dict(metadata or {}), tuple(blocks))


def ast_document(ast: Mapping[str, object], mime: str, digest: str) -> Document:
    blocks = ast.get("blocks", [])
    return Document(mime, digest, _metadata(ast),
                    tuple(_blocks(blocks if isinstance(blocks, list) else [], "/blocks")))


Target = Literal["pdf", "html", "markdown", "plain"]
SUFFIX: Mapping[str, str] = {"pdf": "pdf", "html": "html", "markdown": "md", "plain": "txt"}


class Backend(Protocol):
    def version(self) -> str: ...

    def convert(self, sources: Sequence[Upload], source: Format, to: Target) -> bytes: ...

    def read(self, upload: Upload, source: Format) -> Document: ...


class CliBackend:
    def __init__(self, program: str, timeout: float = 120.0, max_output: int = MAX_OUTPUT) -> None:
        self.program = program
        self.timeout = timeout
        self.max_output = max_output

    def _run(self, args: list[str], cwd: Path | None = None, env: Mapping[str, str] | None = None,
             output_path: Path | None = None) -> bytes:
        try:
            proc = subprocess.Popen(
                [self.program, *args], cwd=cwd, env=env,
                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            )
        except OSError as error:
            raise BackendUnavailable(f"cannot run {self.program}: {error.strerror}") from None
        assert proc.stdout is not None and proc.stderr is not None
        stdout = bytearray()
        stderr = bytearray()
        deadline = time.monotonic() + self.timeout
        selector = selectors.DefaultSelector()
        try:
            selector.register(proc.stdout, selectors.EVENT_READ, "stdout")
            selector.register(proc.stderr, selectors.EVENT_READ, "stderr")
            while selector.get_map():
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    proc.kill()
                    proc.wait()
                    raise BackendUnavailable(f"weavon did not finish within {self.timeout:g} seconds")
                wait = min(remaining, 0.2) if output_path is not None else remaining
                for key, _ in selector.select(timeout=wait):
                    chunk = os.read(key.fd, 1 << 16)
                    if not chunk:
                        selector.unregister(key.fileobj)
                        continue
                    if key.data == "stdout":
                        if len(stdout) + len(chunk) > self.max_output:
                            proc.kill()
                            proc.wait()
                            raise OutputTooLarge(f"weavon output exceeded {self.max_output} bytes")
                        stdout += chunk
                    elif len(stderr) < MAX_STDERR:
                        stderr += chunk[:MAX_STDERR - len(stderr)]
                if output_path is not None:
                    try:
                        if output_path.stat().st_size > self.max_output:
                            proc.kill()
                            proc.wait()
                            raise OutputTooLarge(f"weavon output file exceeded {self.max_output} bytes")
                    except FileNotFoundError:
                        pass
            remaining = max(0.0, deadline - time.monotonic())
            try:
                returncode = proc.wait(timeout=remaining)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
                raise BackendUnavailable(f"weavon did not finish within {self.timeout:g} seconds") from None
        except BaseException:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            raise
        finally:
            selector.close()
            proc.stdout.close()
            proc.stderr.close()
        if returncode != 0:
            lines = bytes(stderr).decode("utf-8", "replace").strip().splitlines()
            raise ConversionFailed(f"weavon could not convert the input: {lines[0] if lines else returncode}")
        return bytes(stdout)

    def version(self) -> str:
        return self._run(["--version"]).decode("utf-8", "replace").splitlines()[0]

    def _inputs(self, work: Path, sources: Sequence[Upload]) -> list[str]:
        folder = work / "in"
        folder.mkdir()
        for upload in sources:
            (folder / upload.name).write_bytes(upload.data)
        return [f"./{upload.name}" for upload in sources]

    def convert(self, sources: Sequence[Upload], source: Format, to: Target) -> bytes:
        for upload in sources:
            _check_archive(upload, source)
        with tempfile.TemporaryDirectory(prefix="weavon-compat-") as tmp:
            work = Path(tmp)
            names = self._inputs(work, sources)
            output = work / f"output.{SUFFIX[to]}"
            self._run(["--sandbox", "-f", source.reader, "-t", to, *names, "-o", str(output)],
                      work / "in", output_path=output)
            if output.stat().st_size > self.max_output:
                raise OutputTooLarge(f"weavon output file exceeded {self.max_output} bytes")
            return output.read_bytes()

    def read(self, upload: Upload, source: Format) -> Document:
        _check_archive(upload, source)
        with tempfile.TemporaryDirectory(prefix="weavon-compat-") as tmp:
            work = Path(tmp)
            names = self._inputs(work, [upload])
            raw = self._run(["--sandbox", "-f", source.reader, "-t", "json", *names], work / "in")
            try:
                ast = json.loads(raw)
            except ValueError:
                raise ConversionFailed("weavon wrote JSON that does not parse") from None
            if source is PDF:
                timeout = str(max(1, math.ceil(self.timeout)))
                stream_raw = self._run(
                    ["extract", "--stream", "-f", source.reader, "--timeout", timeout, "--", *names],
                    work / "in",
                    env={**os.environ, "WEAVON_OFFLINE": "1"},
                )
                return stream_document(stream_raw.decode("utf-8", "replace"), source.mime,
                                       revision(upload.data), _metadata(ast))
        return ast_document(ast, source.mime, revision(upload.data))


def _mock_lines(upload: Upload, source: Format) -> str:
    if source.reader in ("docx", "odt"):
        _check_archive(upload, source)
        try:
            with zipfile.ZipFile(io.BytesIO(upload.data)) as archive:
                member = "word/document.xml" if source.reader == "docx" else "content.xml"
                if archive.getinfo(member).file_size > MAX_OUTPUT:
                    raise OutputTooLarge(f"the {source.reader} XML part exceeded {MAX_OUTPUT} bytes")
                xml = archive.read(member).decode()
        except (zipfile.BadZipFile, KeyError, UnicodeDecodeError):
            raise ConversionFailed(f"the input is not a valid {source.reader} package") from None
        paragraphs = re.findall(r"<(w:p|text:[ph])\b([^>]*)>(.*?)</\1>", xml)
        return "\n\n".join(("# " if "Heading" in body or tag == "text:h" else "")
                           + html.unescape(re.sub(r"<[^>]+>", "", body)) for tag, _, body in paragraphs)
    if source.reader == "pdf":
        if not upload.data.startswith(b"%PDF-"):
            raise ConversionFailed("the input is not a PDF file")
        shown = re.findall(rb"\(((?:\\.|[^\\)])*)\) Tj", upload.data)
        return "\n\n".join(re.sub(r"\\(.)", r"\1", line.decode("latin-1")) for line in shown)
    text = upload.data.decode("utf-8", "replace")
    if source.reader == "rtf":
        return "\n\n".join(re.findall(r"\\pard (.*?)\\par", text))
    if source.reader == "html":
        text = re.sub(r"<h1[^>]*>", "\n\n# ", text)
        text = html.unescape(re.sub(r"<[^>]+>", "\n\n", re.sub(r"<title>.*?</title>", "", text, flags=re.S)))
    return text


def _front_matter(text: str) -> tuple[dict[str, str], str]:
    match = re.match(r"---\n(.*?)\n---\n", text, re.S)
    if not match:
        return {}, text
    pairs = (line.split(":", 1) for line in match.group(1).splitlines() if ":" in line)
    return {key.strip(): value.strip() for key, value in pairs}, text[match.end():]


def _mock_box(index: int) -> Box:
    top = 72.0 + (index % 30) * 22.0
    return Box(1 + index // 30, 72.0, top, 540.0, top + 16.0, 612.0, 792.0)


class MockBackend:
    def version(self) -> str:
        return "mock"

    def convert(self, sources: Sequence[Upload], source: Format, to: Target) -> bytes:
        text = "\n\n".join(_front_matter(_mock_lines(upload, source))[1] for upload in sources)
        paragraphs = [part.strip() for part in text.split("\n\n") if part.strip()]
        if to == "pdf":
            return fixtures.pdf(tuple(paragraphs) or ("",))
        if to == "html":
            return "".join(f"<p>{html.escape(part)}</p>\n" for part in paragraphs).encode("utf-8")
        return "\n\n".join(paragraphs).encode("utf-8")

    def read(self, upload: Upload, source: Format) -> Document:
        metadata, text = _front_matter(_mock_lines(upload, source))
        blocks: list[Block] = []
        groups = [part.strip() for part in text.split("\n\n") if part.strip()]
        for index, group in enumerate(groups):
            lines = group.splitlines()
            where = f"/blocks/{index}"
            if group.startswith("#"):
                level = len(group) - len(group.lstrip("#"))
                blocks.append(Block(Kind.TITLE, group.lstrip("# "), where, level=level))
            elif all(re.match(r"([-*]|\d+\.) ", line) for line in lines):
                blocks += [Block(Kind.LIST_ITEM, line.split(" ", 1)[1], f"{where}/c/{n}") for n, line in enumerate(lines)]
            elif group.startswith("|"):
                rows = tuple(tuple(cell.strip() for cell in line.strip("|").split("|"))
                             for line in lines if not re.fullmatch(r"[|\s:-]+", line))
                blocks.append(Block(Kind.TABLE, "\n".join(" ".join(row) for row in rows), where, rows=rows))
            else:
                blocks.append(Block(Kind.NARRATIVE, " ".join(lines), where))
        placed = tuple(Block(b.kind, b.text, b.locator, b.level, b.rows, _mock_box(n)) for n, b in enumerate(blocks))
        return Document(source.mime, revision(upload.data), metadata, placed)
