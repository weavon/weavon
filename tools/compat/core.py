from __future__ import annotations

import email.parser
import email.policy
import html
import http.client
import io
import json
import re
import socket
import sys
import threading
import time
import traceback
import urllib.parse
import uuid
from collections.abc import Callable, Iterator, Mapping
from contextlib import contextmanager
from dataclasses import dataclass
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from backend import Backend

MAX_BODY = 64 << 20
MAX_OUTPUT = 64 << 20
MAX_PARTS = 256
MAX_HEADER_BYTES = 64 << 10
MAX_CHUNK_LINE = 1024
MAX_CHUNK_HEX_DIGITS = 16
MAX_TRAILER_BYTES = 8 << 10
MAX_TRAILER_LINES = 64
MAX_CONNECTIONS = 64
READ_TIMEOUT = 15.0
IDLE_READ_TIMEOUT = 3.0
DRAIN_SECONDS = 1.0
ASCII_DIGITS = re.compile(r"^[0-9]+$")
CHUNK_SIZE = re.compile(rb"^[0-9A-Fa-f]{1," + str(MAX_CHUNK_HEX_DIGITS).encode() + rb"}$")
CHUNK_EXT = re.compile(
    rb'^(?:;[ \t]*[!#$%&\'*+\-.^_`|~0-9A-Za-z]+'
    rb'(?:[ \t]*=[ \t]*(?:[!#$%&\'*+\-.^_`|~0-9A-Za-z]+'
    rb'|"(?:[\t \x21\x23-\x5b\x5d-\x7e\x80-\xff]|\\[\t \x21-\x7e\x80-\xff])*"))?)+$'
)
SAFETY_HEADERS = (
    ("X-Content-Type-Options", "nosniff"),
    ("Content-Security-Policy", "default-src 'none'; sandbox"),
    ("Cache-Control", "no-store"),
)


class HttpError(Exception):
    def __init__(self, status: int, message: str) -> None:
        super().__init__(message)
        self.status = status
        self.message = message


@dataclass(frozen=True)
class Upload:
    field: str
    name: str
    content_type: str
    data: bytes


@dataclass(frozen=True)
class Form:
    fields: Mapping[str, tuple[str, ...]]
    files: tuple[Upload, ...]

    def value(self, name: str) -> str | None:
        values = self.fields.get(name)
        return values[-1] if values else None


@dataclass(frozen=True)
class Request:
    method: str
    path: str
    query: Mapping[str, list[str]]
    headers: Mapping[str, str]
    body: bytes
    body_limit: int = MAX_BODY

    def header(self, name: str) -> str:
        return self.headers.get(name.lower(), "")

    def form(self) -> Form:
        return parse_multipart(self.header("content-type"), self.body)


@dataclass(frozen=True)
class Response:
    status: int
    body: bytes
    content_type: str
    headers: tuple[tuple[str, str], ...] = ()

    @staticmethod
    def json(value: object, status: int = 200, headers: tuple[tuple[str, str], ...] = ()) -> Response:
        return Response(status, json.dumps(value, ensure_ascii=False).encode("utf-8"), "application/json", headers)

    @staticmethod
    def text(value: str, status: int = 200, content_type: str = "text/plain; charset=UTF-8") -> Response:
        return Response(status, value.encode("utf-8"), content_type)

    def with_headers(self, *headers: tuple[str, str]) -> Response:
        return Response(self.status, self.body, self.content_type, self.headers + headers)


Handler = Callable[[Request, "Backend"], Response]


def _same(_request: Request, response: Response) -> Response:
    return response


@dataclass(frozen=True)
class Service:
    name: str
    default_port: int
    routes: Mapping[tuple[str, str], Handler]
    error: Callable[[int, str], Response]
    contract: tuple[Check, ...]
    failed_status: int
    finish: Callable[[Request, Response], Response] = _same


def html_page(fragment: str, title: str) -> str:
    return (f'<!DOCTYPE html>\n<html><head><meta charset="utf-8"><title>{html.escape(title)}</title></head>\n'
            f"<body>\n{fragment}</body></html>\n")


def safe_name(raw: str) -> str:
    name = raw.replace("\\", "/").rsplit("/", 1)[-1]
    name = "".join(ch for ch in name if ch.isprintable()).strip()
    if name in ("", ".", "..") or len(name.encode("utf-8")) > 255:
        raise HttpError(400, f"the upload name {raw!r} is not a valid file name")
    return name


def parse_multipart(content_type: str, body: bytes) -> Form:
    if not content_type.lower().startswith("multipart/form-data") or "boundary=" not in content_type:
        raise HttpError(400, "the request must be multipart/form-data with a boundary")
    head = f"Content-Type: {content_type}\r\nMIME-Version: 1.0\r\n\r\n".encode("latin-1", "replace")
    message = email.parser.BytesParser(policy=email.policy.HTTP).parsebytes(head + body)
    parts = message.get_payload() if message.is_multipart() else None
    if not isinstance(parts, list):
        raise HttpError(400, "the multipart body has no parts")
    if len(parts) > MAX_PARTS:
        raise HttpError(400, f"the multipart body has more than {MAX_PARTS} parts")
    fields: dict[str, list[str]] = {}
    files: list[Upload] = []
    for part in parts:
        name = part.get_param("name", header="content-disposition")
        if not isinstance(name, str):
            raise HttpError(400, "a multipart part has no form field name")
        data = part.get_payload(decode=True) or b""
        filename = part.get_filename()
        if filename is None:
            fields.setdefault(name, []).append(data.decode("utf-8", "replace"))
        else:
            files.append(Upload(name, safe_name(filename), part.get_content_type(), data))
    names = [upload.name for upload in files]
    if len(names) != len(set(names)):
        raise HttpError(400, "two uploads have the same file name")
    return Form({key: tuple(values) for key, values in fields.items()}, tuple(files))


def _header_values(headers: object, name: str) -> list[str]:
    get_all = getattr(headers, "get_all", None)
    if callable(get_all):
        return list(get_all(name) or ())
    if isinstance(headers, Mapping):
        lower = name.lower()
        return [value for key, value in headers.items() if key.lower() == lower]
    return []


def _read_line_crlf(rfile: io.BufferedIOBase, max_len: int, error_message: str) -> bytes:
    line = rfile.readline(max_len + 1)
    if not line or len(line) > max_len or not line.endswith(b"\r\n"):
        raise HttpError(400, error_message)
    return line[:-2]


def _read_exact(rfile: io.BufferedIOBase, size: int, error_message: str) -> bytes:
    if size == 0:
        return b""
    buf = bytearray()
    read_step = getattr(rfile, "read1", rfile.read)
    while len(buf) < size:
        piece = read_step(min(size - len(buf), 1 << 16))
        if not piece:
            raise HttpError(400, error_message)
        buf += piece
    return bytes(buf)


def _read_chunked(rfile: io.BufferedIOBase, limit: int) -> bytes:
    body = bytearray()
    while True:
        raw_line = _read_line_crlf(rfile, MAX_CHUNK_LINE, "the chunked body has a malformed chunk header")
        size_part, sep, ext = raw_line.partition(b";")
        if not CHUNK_SIZE.fullmatch(size_part):
            raise HttpError(400, "the chunked body has a bad chunk size")
        if sep and not CHUNK_EXT.fullmatch(b";" + ext):
            raise HttpError(400, "the chunked body has a bad chunk extension")
        size = int(size_part, 16)
        if size == 0:
            trailer_bytes = 0
            for _ in range(MAX_TRAILER_LINES + 1):
                line = rfile.readline(MAX_CHUNK_LINE + 1)
                if not line or len(line) > MAX_CHUNK_LINE or not line.endswith(b"\r\n") or b"\r" in line[:-2]:
                    raise HttpError(400, "the chunked body has malformed trailers")
                if line == b"\r\n":
                    return bytes(body)
                trailer_bytes += len(line)
                if trailer_bytes > MAX_TRAILER_BYTES:
                    raise HttpError(400, "the chunked body trailers exceed the limit")
            raise HttpError(400, "the chunked body has too many trailer lines")
        if size > limit - len(body):
            raise HttpError(413, f"the request body is larger than {limit} bytes")
        body += _read_exact(rfile, size, "the chunked body ended early")
        if _read_exact(rfile, 2, "the chunked body ended before CRLF") != b"\r\n":
            raise HttpError(400, "the chunk data is not followed by CRLF")


def _read_body(handler: BaseHTTPRequestHandler, limit: int) -> bytes:
    te_values = _header_values(handler.headers, "Transfer-Encoding")
    cl_values = _header_values(handler.headers, "Content-Length")
    if te_values and cl_values:
        raise HttpError(400, "Transfer-Encoding and Content-Length cannot both be sent")
    try:
        if te_values:
            codings = [token.strip().lower() for value in te_values for token in value.split(",") if token.strip()]
            if codings != ["chunked"]:
                raise HttpError(400, "only chunked Transfer-Encoding is supported")
            return _read_chunked(handler.rfile, limit)
        if not cl_values:
            return b""
        if len(cl_values) > 1:
            raise HttpError(400, "multiple Content-Length headers are not allowed")
        raw = cl_values[0].strip(" \t")
        if not ASCII_DIGITS.fullmatch(raw):
            raise HttpError(400, "the Content-Length header is not a number")
        norm = raw.lstrip("0") or "0"
        if len(norm) > 19 or int(norm) > limit:
            raise HttpError(413, f"the request body is larger than {limit} bytes")
        return _read_exact(handler.rfile, int(norm), "the request body ended before Content-Length bytes")
    except TimeoutError:
        raise HttpError(408, "the request timed out while reading the body") from None


class _DeadlineReader(io.RawIOBase):
    def __init__(self, connection: socket.socket) -> None:
        self._connection = connection
        self._raw = socket.SocketIO(connection, "r")
        self._deadline: float | None = None
        self._idle_timeout: float | None = None

    def readable(self) -> bool:
        return True

    def set_budget(self, deadline: float | None, idle_timeout: float | None) -> None:
        self._deadline = deadline
        self._idle_timeout = idle_timeout
        if deadline is None and idle_timeout is None:
            self._connection.settimeout(None)

    def readinto(self, buffer: bytearray | memoryview) -> int | None:
        timeout = self._idle_timeout
        if self._deadline is not None:
            remaining = self._deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("request read timed out")
            timeout = remaining if timeout is None else min(timeout, remaining)
        self._connection.settimeout(timeout)
        return self._raw.readinto(buffer)

    def close(self) -> None:
        try:
            self._raw.close()
        finally:
            super().close()


def make_handler(service: Service, backend: Backend, limit: int, max_output: int = MAX_OUTPUT,
                 read_timeout: float = READ_TIMEOUT) -> type[BaseHTTPRequestHandler]:
    from backend import BackendUnavailable, ConversionFailed, OutputTooLarge

    class ShimHandler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        server_version = f"weavon-compat-{service.name}"

        def setup(self) -> None:
            super().setup()
            self.rfile.close()
            self._reader = _DeadlineReader(self.connection)
            self.rfile = io.BufferedReader(self._reader)
            self._requests_handled = 0

        def version_string(self) -> str:
            return self.server_version

        def log_message(self, format: str, *args: object) -> None:
            pass

        def handle_one_request(self) -> None:
            idle = min(IDLE_READ_TIMEOUT, read_timeout)
            self._reader.set_budget(time.monotonic() + read_timeout, idle)
            self.raw_requestline = b""
            self.command = ""
            self.request_version = self.protocol_version
            try:
                self.raw_requestline = self.rfile.readline(65537)
                if len(self.raw_requestline) > 65536:
                    self.requestline = ""
                    self.close_connection = True
                    self._send(service.finish(Request("", "", {}, {}, b"", limit),
                                              service.error(414, "the request URI is too long")))
                    self.wfile.flush()
                    return
                if not self.raw_requestline:
                    self.close_connection = True
                    return
                if not self.parse_request():
                    return
                method = getattr(self, "do_" + self.command, None)
                if method is None:
                    self.close_connection = True
                    self._send(service.finish(Request(self.command, self.path, {}, {}, b"", limit),
                                              service.error(405, f"{self.command} is not supported")))
                    self.wfile.flush()
                    return
                method()
                self.wfile.flush()
            except TimeoutError:
                self.close_connection = True
                if self._requests_handled == 0 or self.raw_requestline:
                    try:
                        self.connection.settimeout(DRAIN_SECONDS)
                        self._send(service.finish(Request("", "", {}, {}, b"", limit),
                                                  service.error(408, "the request timed out")))
                        self.wfile.flush()
                    except OSError:
                        pass

        def _dispatch(self) -> None:
            self._requests_handled += 1
            url = urllib.parse.urlsplit(self.path)
            headers = {key.lower(): value for key, value in self.headers.items()}
            request = Request(self.command, url.path, urllib.parse.parse_qs(url.query), headers, b"", limit)
            body_read = False
            timed_out = False
            try:
                if sum(len(k) + len(v) for k, v in self.headers.items()) > MAX_HEADER_BYTES:
                    raise HttpError(431, f"the request headers exceed {MAX_HEADER_BYTES} bytes")
                route = service.routes.get((self.command, url.path))
                if route is None:
                    known = any(path == url.path for _, path in service.routes)
                    raise HttpError(405 if known else 404, f"{self.command} {url.path} is not a route of this server")
                body = _read_body(self, limit)
                body_read = True
                self._reader.set_budget(None, None)
                request = Request(self.command, url.path, request.query, headers, body, limit)
                response = route(request, backend)
            except HttpError as error:
                timed_out = error.status == 408
                response = service.error(error.status, error.message)
            except BackendUnavailable as error:
                response = service.error(503, str(error))
            except OutputTooLarge as error:
                response = service.error(413, str(error))
            except ConversionFailed as error:
                response = service.error(service.failed_status, str(error))
            except Exception:
                traceback.print_exc(file=sys.stderr)
                response = service.error(500, "the server failed to answer the request")
            final = service.finish(request, response)
            if len(final.body) > max_output:
                final = service.finish(
                    request,
                    service.error(413, f"the response body is larger than {max_output} bytes"),
                )
            self.close_connection = self.close_connection or not body_read or timed_out
            self._send(final)
            if not body_read and not timed_out:
                self._drain()

        def _send(self, response: Response) -> None:
            self.send_response(response.status)
            self.send_header("Content-Type", response.content_type)
            self.send_header("Content-Length", str(len(response.body)))
            for name, value in SAFETY_HEADERS + response.headers:
                self.send_header(name, value)
            if self.close_connection:
                self.send_header("Connection", "close")
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(response.body)

        def _drain(self) -> None:
            """Half-closes, then reads the unread body within DRAIN_SECONDS total.

            A client that still sends then gets the answer, not a reset.
            """
            try:
                self.wfile.flush()
                self.connection.shutdown(socket.SHUT_WR)
                deadline = time.monotonic() + DRAIN_SECONDS
                for _ in range(64):
                    remaining = deadline - time.monotonic()
                    if remaining <= 0:
                        break
                    self.connection.settimeout(remaining)
                    if not self.connection.recv(1 << 16):
                        break
            except OSError:
                pass

        do_GET = do_PUT = do_POST = do_DELETE = do_HEAD = _dispatch

    return ShimHandler


def _busy_bytes(service: Service) -> bytes:
    response = service.finish(
        Request("", "", {}, {}, b""),
        service.error(503, "the server has too many open connections"),
    )
    lines = [
        f"HTTP/1.1 {response.status} Service Unavailable",
        f"Server: weavon-compat-{service.name}",
        f"Content-Type: {response.content_type}",
        f"Content-Length: {len(response.body)}",
        *(f"{name}: {value}" for name, value in SAFETY_HEADERS + response.headers),
        "Connection: close",
        "",
        "",
    ]
    return "\r\n".join(lines).encode("latin-1") + response.body


class _Server(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 128

    def __init__(self, server_address: tuple[str, int], handler_cls: type[BaseHTTPRequestHandler],
                 service: Service, max_connections: int = MAX_CONNECTIONS) -> None:
        self._service = service
        self._slots = threading.BoundedSemaphore(max_connections)
        super().__init__(server_address, handler_cls)

    def process_request(self, request: socket.socket, client_address: tuple[str, int]) -> None:
        if not self._slots.acquire(blocking=False):
            try:
                request.settimeout(0.05)
                request.sendall(_busy_bytes(self._service))
            except OSError:
                pass
            finally:
                self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except Exception:
            self._slots.release()
            raise

    def process_request_thread(self, request: socket.socket, client_address: tuple[str, int]) -> None:
        try:
            super().process_request_thread(request, client_address)
        finally:
            self._slots.release()


@dataclass
class Running:
    service: Service
    server: ThreadingHTTPServer
    thread: threading.Thread

    @property
    def url(self) -> str:
        host, port = self.server.server_address[:2]
        return f"http://{host}:{port}"


@contextmanager
def running(service: Service, backend: Backend, host: str = "127.0.0.1", port: int = 0,
            limit: int = MAX_BODY, max_output: int = MAX_OUTPUT,
            max_connections: int = MAX_CONNECTIONS, read_timeout: float = READ_TIMEOUT) -> Iterator[Running]:
    handler = make_handler(service, backend, limit, max_output=max_output, read_timeout=read_timeout)
    server = _Server((host, port), handler, service, max_connections=max_connections)
    thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05},
                              name=f"compat-{service.name}", daemon=True)
    thread.start()
    try:
        yield Running(service, server, thread)
    finally:
        server.shutdown()
        server.server_close()
        thread.join()


@dataclass(frozen=True)
class Reply:
    status: int
    headers: Mapping[str, str]
    body: bytes

    def header(self, name: str) -> str:
        return self.headers.get(name.lower(), "")

    def json(self) -> object:
        return json.loads(self.body)

    def text(self) -> str:
        return self.body.decode("utf-8", "replace")


FilePart = tuple[str, str, str, bytes]


def encode_multipart(files: list[FilePart], fields: list[tuple[str, str]]) -> tuple[str, bytes]:
    boundary = uuid.uuid4().hex
    body = bytearray()
    for name, value in fields:
        body += f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n{value}\r\n'.encode()
    for name, filename, content_type, data in files:
        body += (f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"; filename="{filename}"\r\n'
                 f"Content-Type: {content_type}\r\n\r\n").encode()
        body += data + b"\r\n"
    body += f"--{boundary}--\r\n".encode()
    return f"multipart/form-data; boundary={boundary}", bytes(body)


class Client:
    def __init__(self, base_url: str, timeout: float = 60.0) -> None:
        url = urllib.parse.urlsplit(base_url)
        if url.scheme != "http" or url.hostname is None:
            raise ValueError(f"the contract client needs an http:// URL, not {base_url!r}")
        self.host = url.hostname
        self.port = url.port or 80
        self.timeout = timeout

    def request(self, method: str, path: str, body: bytes = b"", headers: Mapping[str, str] | None = None) -> Reply:
        connection = http.client.HTTPConnection(self.host, self.port, timeout=self.timeout)
        try:
            connection.request(method, path, body=body, headers=dict(headers or {}))
            response = connection.getresponse()
            return Reply(response.status, {k.lower(): v for k, v in response.getheaders()}, response.read())
        finally:
            connection.close()

    def multipart(self, path: str, files: list[FilePart], fields: list[tuple[str, str]] | None = None,
                  headers: Mapping[str, str] | None = None) -> Reply:
        content_type, body = encode_multipart(files, fields or [])
        return self.request("POST", path, body, {"Content-Type": content_type, **(headers or {})})

    def oversized(self, method: str, path: str, content_type: str) -> Reply:
        return self.request(method, path, headers={"Content-Type": content_type, "Content-Length": str(1 << 40)})


class ContractFailure(AssertionError):
    pass


def expect(condition: object, message: str) -> None:
    if not condition:
        raise ContractFailure(message)


def expect_status(reply: Reply, status: int) -> None:
    expect(reply.status == status, f"status {reply.status}, expected {status}: {reply.text()[:200]!r}")


@dataclass(frozen=True)
class Check:
    name: str
    run: Callable[[Client], None]


def status_check(name: str, status: int, send: Callable[[Client], Reply]) -> Check:
    return Check(name, lambda client: expect_status(send(client), status))


def detail_check(name: str, status: int, send: Callable[[Client], Reply]) -> Check:
    def run(client: Client) -> None:
        reply = send(client)
        expect_status(reply, status)
        expect(isinstance(reply.json().get("detail"), str), f"error body {reply.text()[:200]!r}")
    return Check(name, run)


@dataclass(frozen=True)
class SuiteResult:
    service: str
    passed: tuple[str, ...]
    failed: tuple[tuple[str, str], ...] = ()

    @property
    def total(self) -> int:
        return len(self.passed) + len(self.failed)

    def as_json(self) -> dict[str, object]:
        return {"passed": len(self.passed), "total": self.total,
                "failures": [{"check": name, "reason": reason} for name, reason in self.failed]}


def run_suite(service: Service, base_url: str) -> SuiteResult:
    client = Client(base_url)
    passed: list[str] = []
    failed: list[tuple[str, str]] = []
    for check in service.contract:
        try:
            check.run(client)
        except ContractFailure as failure:
            failed.append((check.name, str(failure)))
        except Exception as error:
            failed.append((check.name, f"{type(error).__name__}: {error}"))
        else:
            passed.append(check.name)
    return SuiteResult(service.name, tuple(passed), tuple(failed))
