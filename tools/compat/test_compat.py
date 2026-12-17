from __future__ import annotations

import io
import json
import shutil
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
import fixtures  # noqa: E402
from backend import BackendUnavailable, ConversionFailed, Kind  # noqa: E402
from core import HttpError, Upload  # noqa: E402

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


if __name__ == "__main__":
    unittest.main()
