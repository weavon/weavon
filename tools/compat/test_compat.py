from __future__ import annotations

import base64
import concurrent.futures
import contextlib
import dataclasses
import http.client
import io
import json
import shutil
import socket
import stat
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import backend  # noqa: E402
import core  # noqa: E402
import docling_serve  # noqa: E402
import fixtures  # noqa: E402
import gotenberg  # noqa: E402
import tika  # noqa: E402
import unstructured  # noqa: E402
from backend import BackendUnavailable, ConversionFailed, Kind  # noqa: E402
from core import Client, HttpError, Response, Upload  # noqa: E402

SERVICES = (gotenberg.SERVICE, tika.SERVICE, docling_serve.SERVICE, unstructured.SERVICE)

DOCX = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
ODT = "application/vnd.oasis.opendocument.text"
AST = {
    "pandoc-api-version": [1, 23, 1, 2],
    "meta": {
        "title": {"t": "MetaInlines", "c": [{"t": "Str", "c": "Probe"}, {"t": "Space"}, {"t": "Str", "c": "Doc"}]},
        "author": {"t": "MetaList", "c": [{"t": "MetaInlines", "c": [{"t": "Str", "c": "Ann"}]},
                                          {"t": "MetaInlines", "c": [{"t": "Str", "c": "Bo"}]}]},
    },
    "blocks": [
        {"t": "Header", "c": [2, ["intro", [], []], [{"t": "Str", "c": "Intro"}]]},
        {"t": "Para", "c": [{"t": "Emph", "c": [{"t": "Str", "c": "Hi"}]}, {"t": "Space"},
                            {"t": "Code", "c": [["", [], []], "x=1"]}, {"t": "Note", "c": []}]},
        {"t": "OrderedList", "c": [[1, {"t": "Decimal"}, {"t": "Period"}],
                                   [[{"t": "Plain", "c": [{"t": "Str", "c": "one"}]}],
                                    [{"t": "Plain", "c": [{"t": "Str", "c": "two"}]}]]]},
        {"t": "Div", "c": [["", [], []], [{"t": "BlockQuote", "c": [{"t": "Para", "c": [{"t": "Str", "c": "deep"}]}]}]]},
        {"t": "Table", "c": [
            ["", [], []], [None, []], [[{"t": "AlignDefault"}, {"t": "ColWidthDefault"}]] * 2,
            [["", [], []], [[["", [], []], [[["", [], []], {"t": "AlignDefault"}, 1, 1, [{"t": "Plain", "c": [{"t": "Str", "c": "a"}]}]],
                                            [["", [], []], {"t": "AlignDefault"}, 1, 1, [{"t": "Plain", "c": [{"t": "Str", "c": "b"}]}]]]]]],
            [[["", [], []], 0, [], [[["", [], []], [[["", [], []], {"t": "AlignDefault"}, 1, 1, [{"t": "Plain", "c": [{"t": "Str", "c": "1"}]}]],
                                                    [["", [], []], {"t": "AlignDefault"}, 1, 1, [{"t": "Plain", "c": [{"t": "Str", "c": "2"}]}]]]]]]],
            [["", [], []], []]]},
        {"t": "HorizontalRule"},
    ],
}


def stub_program(folder: Path, body: str) -> str:
    path = folder / "weavon"
    path.write_text(
        f"#!{sys.executable}\n"
        "import json, os, sys, time\n"
        "args = sys.argv[1:]\n"
        f"with open({str(folder / 'calls.jsonl')!r}, 'a') as log:\n"
        "    log.write(json.dumps({'args': args, 'cwd': os.getcwd(), 'files': sorted(os.listdir('.'))}) + '\\n')\n"
        + body,
        encoding="utf-8",
    )
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return str(path)


WRITE_OUTPUT = (
    "if args == ['--version']:\n    print('weavon stub')\n"
    "elif '-o' in args:\n    open(args[args.index('-o') + 1], 'wb').write(b'%PDF-1.4 stub\\n%%EOF\\n')\n"
    "else:\n    print(json.dumps({'blocks': [{'t': 'Para', 'c': [{'t': 'Str', 'c': 'stub'}]}]}))\n"
)


def calls(folder: Path) -> list[dict]:
    return [json.loads(line) for line in (folder / "calls.jsonl").read_text().splitlines()]


class MultipartTests(unittest.TestCase):
    def test_binary_bytes_and_fields_round_trip(self):
        data = bytes(range(256)) + b"\r\n--\r\n" + bytes(range(256))
        content_type, body = core.encode_multipart([("files", "blob.bin", "application/octet-stream", data)],
                                                   [("merge", "true"), ("to_formats", "md"), ("to_formats", "json")])
        form = core.parse_multipart(content_type, body)
        self.assertEqual(form.files, (Upload("files", "blob.bin", "application/octet-stream", data),))
        self.assertEqual(form.fields, {"merge": ("true",), "to_formats": ("md", "json")})
        self.assertEqual(form.value("to_formats"), "json")

    def test_upload_names_lose_their_folders(self):
        cases = {"../../etc/passwd": "passwd", "/abs/report.docx": "report.docx", "a\\b\\c.md": "c.md",
                 "tab\tname.md": "tabname.md", "  spaced.md ": "spaced.md"}
        for raw, wanted in cases.items():
            with self.subTest(raw=raw):
                self.assertEqual(core.safe_name(raw), wanted)

    def test_names_with_no_file_part_are_400(self):
        for raw in ("", "..", "a/..", "folder/", "\x00\x01", "x" * 256):
            with self.subTest(raw=raw), self.assertRaises(HttpError) as caught:
                core.safe_name(raw)
            self.assertEqual(caught.exception.status, 400)

    def test_bad_forms_are_400(self):
        content_type, body = core.encode_multipart([("files", "../a.md", "text/plain", b"1"),
                                                    ("files", "a.md", "text/plain", b"2")], [])
        bodies = {"duplicate names": (content_type, body), "not multipart": ("application/json", b"{}"),
                  "no boundary": ("multipart/form-data", b"--x--")}
        for label, (kind, raw) in bodies.items():
            with self.subTest(label), self.assertRaises(HttpError) as caught:
                core.parse_multipart(kind, raw)
            self.assertEqual(caught.exception.status, 400)


class DetectTests(unittest.TestCase):
    def test_types_from_magic_name_and_declaration(self):
        zipped = io.BytesIO()
        with zipfile.ZipFile(zipped, "w") as archive:
            archive.writestr("[Content_Types].xml", "<Types/>")
            archive.writestr("ppt/presentation.xml", "<p/>")
        cases = [
            ((fixtures.pdf(), "report.docx", DOCX), "application/pdf"),
            ((fixtures.docx(), "", ""), DOCX),
            ((fixtures.odt(), "", ""), ODT),
            ((zipped.getvalue(), "", ""), "application/vnd.openxmlformats-officedocument.presentationml.presentation"),
            ((b"# Title\n", "notes.md", "text/plain"), "text/markdown"),
            ((b"# Title\n", "", "text/x-markdown; charset=utf-8"), "text/markdown"),
            ((b"<!DOCTYPE html><p>x</p>", "", ""), "text/html"),
            ((b"plain words", "", ""), "text/plain"),
            ((b"PK\x03\x04broken", "", ""), "application/zip"),
            ((bytes(range(256)), "", ""), "application/octet-stream"),
            ((fixtures.PNG, "picture.md", "text/markdown"), "image/png"),
        ]
        for (data, name, declared), wanted in cases:
            with self.subTest(name=name, wanted=wanted):
                self.assertEqual(backend.detect(data, name, declared), wanted)


class AstTests(unittest.TestCase):
    def test_blocks_get_kinds_text_and_json_pointers(self):
        document = backend.ast_document(AST, "text/markdown", "sha256:00")
        self.assertEqual(document.metadata, {"title": "Probe Doc", "author": "Ann; Bo"})
        self.assertEqual([(b.kind, b.text, b.locator) for b in document.blocks], [
            (Kind.TITLE, "Intro", "/blocks/0"),
            (Kind.NARRATIVE, "Hi x=1", "/blocks/1"),
            (Kind.LIST_ITEM, "one", "/blocks/2/c/1/0"),
            (Kind.LIST_ITEM, "two", "/blocks/2/c/1/1"),
            (Kind.NARRATIVE, "deep", "/blocks/3/c/1/0/c/0"),
            (Kind.TABLE, "a b\n1 2", "/blocks/4"),
        ])
        self.assertEqual(document.blocks[0].level, 2)
        self.assertEqual(document.blocks[-1].rows, (("a", "b"), ("1", "2")))

    def test_each_locator_resolves_in_the_ast(self):
        for block in backend.ast_document(AST, "text/markdown", "sha256:00").blocks:
            node: object = AST
            for token in block.locator.split("/")[1:]:
                node = node[int(token)] if isinstance(node, list) else node[token]
            with self.subTest(block.locator):
                self.assertIsInstance(node, (dict, list))


class CliBackendTests(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp(prefix="compat-test-"))
        self.addCleanup(shutil.rmtree, self.folder)

    def test_runs_sandboxed_in_a_folder_of_its_own(self):
        cli = backend.CliBackend(stub_program(self.folder, WRITE_OUTPUT))
        upload = Upload("files", "-o.md", "text/markdown", b"# A\n")
        self.assertEqual(cli.convert([upload], backend.BY_MIME["text/markdown"], "pdf"), b"%PDF-1.4 stub\n%%EOF\n")
        document = cli.read(upload, backend.BY_MIME["text/markdown"])
        self.assertEqual([b.text for b in document.blocks], ["stub"])
        self.assertEqual(document.revision, backend.revision(b"# A\n"))
        first, second = calls(self.folder)
        self.assertEqual(first["args"][:6], ["--sandbox", "-f", "markdown", "-t", "pdf", "./-o.md"])
        self.assertEqual(second["args"], ["--sandbox", "-f", "markdown", "-t", "json", "./-o.md"])
        for call in (first, second):
            self.assertEqual(call["files"], ["-o.md"])
            self.assertFalse(Path(call["cwd"]).exists())

    def test_a_failed_run_is_a_conversion_failure(self):
        cli = backend.CliBackend(stub_program(self.folder, "sys.stderr.write('error: bad input\\n'); sys.exit(3)\n"))
        with self.assertRaisesRegex(ConversionFailed, "error: bad input"):
            cli.convert([Upload("files", "a.md", "", b"x")], backend.BY_MIME["text/markdown"], "plain")

    def test_a_slow_or_missing_program_is_unavailable(self):
        slow = backend.CliBackend(stub_program(self.folder, "time.sleep(30)\n"), timeout=0.5)
        with self.assertRaisesRegex(BackendUnavailable, f"within {slow.timeout:g} seconds"):
            slow.read(Upload("files", "a.md", "", b"x"), backend.BY_MIME["text/markdown"])
        with self.assertRaises(BackendUnavailable):
            backend.CliBackend(str(self.folder / "missing")).version()



class BrokenBackend:
    def version(self) -> str:
        return "broken"

    def convert(self, sources, source, to) -> bytes:
        return b"not a document"

    def read(self, upload, source) -> backend.Document:
        return backend.Document(source.mime, "sha256:0", {}, ())


class DownBackend(BrokenBackend):
    def version(self) -> str:
        raise BackendUnavailable("weavon did not finish in time")

    convert = read = lambda self, *args: DownBackend.version(self)


class Recorder(backend.MockBackend):
    def __init__(self) -> None:
        self.calls: list[tuple[str, list[Upload], str]] = []

    def convert(self, sources, source, to) -> bytes:
        self.calls.append(("convert", list(sources), to))
        return super().convert(sources, source, to)

    def read(self, upload, source) -> backend.Document:
        self.calls.append(("read", [upload], "document"))
        return super().read(upload, source)


def answers_200_to_everything(service: core.Service) -> core.Service:
    ok = lambda *_: Response.json({})  # noqa: E731
    return dataclasses.replace(service, routes={key: ok for key in service.routes}, error=ok, finish=lambda _, r: r)


class ContractTests(unittest.TestCase):
    def test_each_suite_passes_against_its_shim(self):
        for service in SERVICES:
            with self.subTest(service.name), core.running(service, backend.MockBackend()) as server:
                result = core.run_suite(service, server.url)
                self.assertEqual(result.failed, ())
                self.assertEqual(len(result.passed), len(service.contract))

    def test_each_check_fails_against_a_server_that_answers_200_to_everything(self):
        for service in SERVICES:
            fake = answers_200_to_everything(service)
            with self.subTest(service.name), core.running(fake, backend.MockBackend()) as server:
                self.assertEqual(core.run_suite(service, server.url).passed, ())

    def test_a_backend_with_wrong_content_fails_the_content_checks(self):
        content = {
            "gotenberg": {"libreoffice-docx-to-pdf", "libreoffice-odt-to-pdf", "libreoffice-rtf-to-pdf",
                          "libreoffice-md-to-pdf", "libreoffice-merge-to-one-pdf", "chromium-html-with-asset",
                          "chromium-markdown", "pdfengines-merge", "output-filename-header", "untrusted-content-headers",
                          "broken-docx-400"},
            "tika": {"markdown-to-text", "markdown-to-html", "markdown-to-markdown", "no-accept-means-text",
                     "docx-to-text", "odt-to-text", "pdf-to-text", "type-from-content-disposition", "meta-json",
                     "rmeta-text", "rmeta-json", "untrusted-content-headers", "broken-docx-422"},
            "docling": {"file-markdown-by-default", "file-all-formats", "file-docx-to-md", "file-odt-to-html",
                        "file-pdf-to-text", "source-base64-file", "source-legacy-file-sources",
                        "broken-docx-is-a-failure-result"},
            "unstructured": {"element-types", "element-fields-and-provenance", "element-ids-stable",
                             "coordinates-when-present", "no-coordinates-by-default", "chunking-by-title",
                             "chunking-basic", "docx-elements", "odt-elements", "pdf-elements",
                             "many-files-give-many-lists", "untrusted-content-headers", "broken-docx-422"},
        }
        for service in SERVICES:
            with self.subTest(service.name), core.running(service, BrokenBackend()) as server:
                failed = {name for name, _ in core.run_suite(service, server.url).failed}
                self.assertEqual(failed, content[service.name])

    def test_a_dropped_trace_header_fails_only_the_trace_checks(self):
        service = dataclasses.replace(gotenberg.SERVICE, finish=lambda _, response: response)
        with core.running(service, backend.MockBackend()) as server:
            failed = {name for name, _ in core.run_suite(service, server.url).failed}
        self.assertEqual(failed, {"trace-header-echoed", "trace-header-generated"})


class ServiceTests(unittest.TestCase):
    def serve(self, service: core.Service, engine=None, limit: int = core.MAX_BODY) -> Client:
        server = self.enterContext(core.running(service, engine or backend.MockBackend(), limit=limit))
        return Client(server.url)

    def test_an_unavailable_backend_is_503(self):
        requests = [
            (gotenberg.SERVICE, lambda c: c.request("GET", "/health")),
            (tika.SERVICE, lambda c: c.request("PUT", "/tika", b"# A\n", {"Content-Type": "text/markdown"})),
            (docling_serve.SERVICE, lambda c: c.multipart(docling_serve.FILE, [("files", "a.md", "text/markdown", b"# A\n")])),
            (unstructured.SERVICE, lambda c: c.multipart(unstructured.GENERAL, [("files", "a.md", "text/markdown", b"# A\n")])),
        ]
        for service, send in requests:
            with self.subTest(service.name):
                reply = send(self.serve(service, DownBackend()))
                self.assertEqual(reply.status, 503)
                self.assertIn("did not finish", reply.text())

    def test_unstructured_coordinates_are_the_block_boxes(self):
        client = self.serve(unstructured.SERVICE)
        reply = client.multipart(unstructured.GENERAL, [("files", "a.md", "text/markdown", fixtures.MARKDOWN.encode())],
                                 [("coordinates", "true")])
        first = reply.json()[0]["metadata"]
        self.assertEqual(first["page_number"], 1)
        self.assertEqual(first["coordinates"], {"points": [[72.0, 72.0], [72.0, 88.0], [540.0, 88.0], [540.0, 72.0]],
                                                "system": "PixelSpace", "layout_width": 612.0, "layout_height": 792.0})
        self.assertTrue(all("coordinates" in item["metadata"] for item in reply.json()))

    def test_docling_page_range_keeps_the_json_items_of_those_pages(self):
        text = "\n\n".join(f"paragraph {n}" for n in range(40)).encode()
        client = self.serve(docling_serve.SERVICE)
        reply = client.multipart(docling_serve.FILE, [("files", "long.md", "text/markdown", text)],
                                 [("to_formats", "json"), ("to_formats", "md"), ("page_range", "2"), ("page_range", "2")])
        document = reply.json()["document"]
        tree = document["json_content"]
        self.assertEqual([item["text"] for item in tree["texts"]], [f"paragraph {n}" for n in range(30, 40)])
        self.assertEqual(list(tree["pages"]), ["2"])
        self.assertEqual(tree["texts"][0]["prov"][0]["page_no"], 2)
        self.assertIn("paragraph 0", document["md_content"])

    def test_gotenberg_gives_weavon_one_page_with_assets_and_markdown_inside(self):
        recorder = Recorder()
        client = self.serve(gotenberg.SERVICE, recorder)
        page = fixtures.HTML.encode()
        client.multipart(gotenberg.HTML_PAGE, [("files", "index.html", "text/html", page),
                                               ("files", "dot.png", "image/png", fixtures.PNG)])
        (_, [html], to), = recorder.calls
        self.assertEqual((html.name, to), ("index.html", "pdf"))
        self.assertIn(f'src="data:image/png;base64,{base64.b64encode(fixtures.PNG).decode()}"', html.data.decode())
        recorder.calls.clear()
        client.multipart(gotenberg.MARKDOWN_PAGE, [("files", "index.html", "text/html", fixtures.MARKDOWN_PAGE.encode()),
                                                   ("files", "body.md", "text/markdown", fixtures.MARKDOWN.encode())])
        self.assertEqual([(call, [u.name for u in uploads], to) for call, uploads, to in recorder.calls],
                         [("convert", ["body.md"], "html"), ("convert", ["index.html"], "pdf")])
        final = recorder.calls[1][1][0].data.decode()
        self.assertIn(f"<p>{fixtures.PARAGRAPH}</p>", final)
        self.assertNotIn("toHTML", final)

    def test_gotenberg_merges_pdfs_in_name_order(self):
        client = self.serve(gotenberg.SERVICE)
        reply = client.multipart(gotenberg.MERGE, [("files", "b.pdf", "application/pdf", fixtures.pdf(("second",))),
                                                   ("files", "a.pdf", "application/pdf", fixtures.pdf(("first",)))])
        self.assertLess(reply.body.index(b"(first) Tj"), reply.body.index(b"(second) Tj"))

    def test_tika_answers_with_the_type_of_the_highest_q_value(self):
        client = self.serve(tika.SERVICE)
        cases = [
            ("text/html;q=0.5, text/markdown", 200, "text/markdown"),
            ("text/html, text/plain", 200, "text/html"),
            ("text/*;q=0.2, text/plain;q=0.9", 200, "text/plain"),
            ("text/html;q=0, */*", 200, "text/plain"),
            ("*/*;q=0", 406, None),
            ("text/plain;q=0, text/html;q=0, text/markdown;q=0, */*", 406, None),
            ("text/plain;q=2", 400, None),
        ]
        for accept, status, answer in cases:
            with self.subTest(accept):
                reply = client.request("PUT", "/tika", b"# A\n", {"Content-Type": "text/markdown", "Accept": accept})
                self.assertEqual(reply.status, status, reply.text())
                if answer:
                    self.assertEqual(reply.header("content-type").split(";")[0], answer)

    def test_docling_url_sources_never_reach_the_backend(self):
        recorder = Recorder()
        client = self.serve(docling_serve.SERVICE, recorder)
        for url in ("http://127.0.0.1:1/", "https://169.254.169.254/latest", "file:///etc/passwd", "gopher://x"):
            with self.subTest(url):
                body = json.dumps({"sources": [{"kind": "http", "url": url}]}).encode()
                reply = client.request("POST", docling_serve.SOURCE, body, {"Content-Type": "application/json"})
                self.assertIn(reply.status, (400, 403))
        self.assertEqual(recorder.calls, [])

    def test_upload_names_with_folders_stay_in_the_work_folder(self):
        folder = Path(tempfile.mkdtemp(prefix="compat-test-"))
        self.addCleanup(shutil.rmtree, folder)
        client = self.serve(gotenberg.SERVICE, backend.CliBackend(stub_program(folder, WRITE_OUTPUT)))
        reply = client.multipart(gotenberg.OFFICE, [("files", "../../escape.md", "text/markdown", b"# A\n")])
        self.assertEqual(reply.status, 200)
        (call,) = calls(folder)
        self.assertEqual(call["files"], ["escape.md"])
        self.assertIn("./escape.md", call["args"])
        work = Path(call["cwd"])
        self.assertEqual(work.name, "in")
        self.assertTrue(work.parent.name.startswith("weavon-compat-"))
        self.assertFalse((work.parent.parent / "escape.md").exists())

    def test_body_limit_counts_real_bytes_and_chunks(self):
        client = self.serve(tika.SERVICE, limit=1024)
        cases = [(b"x" * 1025, False, 413), ([b"x" * 512] * 4, True, 413), ([b"chunked words"] * 2, True, 200)]
        for body, chunked, status in cases:
            with self.subTest(chunked=chunked, status=status):
                connection = http.client.HTTPConnection(client.host, client.port, timeout=10)
                self.addCleanup(connection.close)
                headers = {"Content-Type": "text/plain", **({"Transfer-Encoding": "chunked"} if chunked else {})}
                connection.request("PUT", "/tika", body=body, headers=headers, encode_chunked=chunked)
                response = connection.getresponse()
                text = response.read()
                self.assertEqual(response.status, status)
                if status == 200:
                    self.assertIn(b"chunked words", text)

    def test_a_body_left_unread_is_never_read_as_a_request(self):
        client = self.serve(tika.SERVICE)
        hidden = b"GET /tika HTTP/1.1\r\nHost: x\r\n\r\n"
        answers = b""
        with socket.create_connection((client.host, client.port), timeout=2) as raw:
            raw.sendall(b"POST /tika HTTP/1.1\r\nHost: x\r\nContent-Length: %d\r\n\r\n%s" % (len(hidden), hidden))
            with contextlib.suppress(TimeoutError):
                while chunk := raw.recv(1 << 16):
                    answers += chunk
        self.assertEqual(answers.count(b"HTTP/1.1 "), 1, answers)
        self.assertTrue(answers.startswith(b"HTTP/1.1 405 "), answers)
        self.assertIn(b"\r\nConnection: close\r\n", answers)

    def test_concurrent_requests_keep_their_own_results(self):
        tika_client = self.serve(tika.SERVICE)
        elements_client = self.serve(unstructured.SERVICE)

        def tika_text(n: int) -> bool:
            reply = tika_client.request("PUT", "/tika", f"paragraph {n}".encode(), {"Content-Type": "text/plain"})
            return reply.text().strip() == f"paragraph {n}"

        def elements(n: int) -> bool:
            reply = elements_client.multipart(unstructured.GENERAL, [("files", f"{n}.md", "text/markdown", f"# Title {n}".encode())])
            return reply.json()[0]["text"] == f"Title {n}" and reply.json()[0]["metadata"]["filename"] == f"{n}.md"

        with concurrent.futures.ThreadPoolExecutor(max_workers=16) as pool:
            results = list(pool.map(tika_text, range(32))) + list(pool.map(elements, range(32)))
        self.assertEqual(results, [True] * 64)


if __name__ == "__main__":
    unittest.main()
