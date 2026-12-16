import importlib
import os
import shutil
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


BLOB = bytes(range(256)) * 320


class Programs(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = folder.name
        diff = os.path.join(self.dir, "diff")
        os.makedirs(diff)
        private = mock.patch.object(cli_diff, "DIFF", diff)
        private.start()
        self.addCleanup(private.stop)

    def program(self, name, data):
        blob = os.path.join(self.dir, f"{name}.bin")
        with open(blob, "wb") as handle:
            handle.write(data)
        path = os.path.join(self.dir, name)
        with open(path, "w") as handle:
            handle.write(f'#!{shutil.which("sh")}\ncat "{blob}"\ncat "{blob}" >&2\ncat "{blob}" > out.bin\n')
        os.chmod(path, 0o755)
        return path

    def differences(self, oracle, weavon):
        with (
            mock.patch.object(cli_diff, "ORACLE", self.program("oracle", oracle)),
            mock.patch.object(cli_diff, "WEAVON", self.program("weavon", weavon)),
        ):
            return cli_diff.compare({"id": "c", "opt": "-o", "args": ["-o", "out.bin"], "files": {}})["diff"]

    def test_a_byte_that_differs_at_offset_70000_differs_in_each_output(self):
        changed = bytearray(BLOB)
        changed[70_000] ^= 1
        self.assertEqual(self.differences(BLOB, bytes(changed)), ["out", "err", "files"])

    def test_bytes_ff_and_fe_differ_in_each_output(self):
        self.assertEqual(self.differences(b"\xff", b"\xfe"), ["out", "err", "files"])

    def test_equal_outputs_larger_than_64_kib_are_equal(self):
        self.assertEqual(self.differences(BLOB, BLOB), [])


if __name__ == "__main__":
    unittest.main()
