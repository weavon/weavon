import importlib
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

with mock.patch.dict(os.environ, {"TMPDIR": tempfile.gettempdir(), "WEAVON_ORACLE_PANDOC": "pandoc"}):
    cli_diff = importlib.import_module("cli_diff")

CASE = {"args": ["-o", "out.bin"], "files": {}}


def written_files(content: bytes) -> dict:
    with tempfile.TemporaryDirectory() as root:
        with open(os.path.join(root, "out.bin"), "wb") as handle:
            handle.write(content)
        return cli_diff.normalise(root, CASE, 0, b"", b"", cli_diff.snapshot(root, set()))["files"]


class WrittenFiles(unittest.TestCase):
    def test_a_difference_after_64_kib_is_a_difference(self):
        head = b"x" * 65536
        self.assertNotEqual(written_files(head + b"A"), written_files(head + b"B"))

    def test_bytes_that_are_not_utf_8_are_compared_as_bytes(self):
        self.assertNotEqual(written_files(b"\xff"), written_files(b"\xfe"))

    def test_equal_files_are_equal(self):
        self.assertEqual(written_files(b"same\n"), written_files(b"same\n"))


class Streams(unittest.TestCase):
    def test_standard_output_and_error_are_compared_as_bytes(self):
        def result(out, err):
            with tempfile.TemporaryDirectory() as root:
                return cli_diff.normalise(root, CASE, 0, out, err, {})
        self.assertNotEqual(result(b"\xff", b"")["out"], result(b"\xfe", b"")["out"])
        self.assertNotEqual(result(b"", b"\xff")["err"], result(b"", b"\xfe")["err"])


if __name__ == "__main__":
    unittest.main()
