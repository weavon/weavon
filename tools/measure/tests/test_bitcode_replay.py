from __future__ import annotations

import io
import json
import os
import shutil
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import bitcode_replay  # noqa: E402
import dist_build  # noqa: E402

PROGRAM = """
#![no_std]
#![no_main]
#[panic_handler]
fn stop(_: &core::panic::PanicInfo) -> ! { loop {} }
#[inline(never)]
fn scale(value: u32) -> u32 { value.wrapping_mul(value).wrapping_add(7).rotate_left(3) ^ 0x5bd1 }
#[unsafe(no_mangle)]
pub extern "C" fn first(value: u32) -> u32 { scale(value).wrapping_add(scale(value ^ 1)) }
#[unsafe(no_mangle)]
pub extern "C" fn second(value: &mut [u32; 9]) { for item in value { *item = scale(*item); } }
#[unsafe(no_mangle)]
pub extern "C" fn main() -> u32 {
    let mut items = [1, 2, 3, 4, 5, 6, 7, 8, 9];
    second(&mut items);
    first(items[4])
}
"""
FLAG = "-inline-threshold=100000"
UNKNOWN_FLAG = "-no-such-flag-of-llvm"


def missing_tools() -> str:
    host = dist_build.host_triple()
    if os.name == "nt":
        return "the replacement of the linker is a shell script"
    if not host or not shutil.which("rustc"):
        return "rustc is not installed"
    folder = dist_build.bundled_linkers(host).parent
    return "" if (folder / "opt").is_file() else "the rustup component llvm-tools is not installed"


def run(*args: str | Path) -> tuple[int, str, str]:
    out, err = io.StringIO(), io.StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        code = bitcode_replay.main([str(arg) for arg in args])
    return code, out.getvalue(), err.getvalue()


class RustcSettings(unittest.TestCase):
    def test_it_keeps_each_value_of_an_option_in_order(self) -> None:
        command = ["rustc", "-C", "opt-level=3", "-Copt-level=z", "-Cllvm-args=-one=1 -two", "-C", "llvm-args=-three", "-Cprefer-dynamic"]
        expected = {"opt-level": ["3", "z"], "llvm-args": ["-one=1 -two", "-three"], "prefer-dynamic": [""]}
        self.assertEqual(bitcode_replay.rustc_settings(command), expected)


@unittest.skipIf(missing_tools(), f"{missing_tools()}, I-SETUP-04")
class Replay(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        cls.source = cls.root / "program.rs"
        cls.source.write_text(PROGRAM, encoding="utf-8")
        cls.saved = cls.root / "saved"
        cls.captured = run("capture", cls.saved, "--target", dist_build.host_triple(), "--source", cls.source)

    def copy(self) -> Path:
        folder = Path(tempfile.mkdtemp(dir=self.root))
        return Path(shutil.copytree(self.saved, folder / "copy"))

    def assert_refused(self, folder: Path, *args: str) -> None:
        code, out, err = run("replay", folder, f"--try={FLAG}", *args)
        self.assertEqual((code, out), (bitcode_replay.EXIT_NO_PROOF, ""))
        self.assertIn("no calibration", err)

    def test_the_replay_of_an_unchanged_build_is_equal_to_rustc(self) -> None:
        self.assertEqual(self.captured[0], 0, self.captured)
        for start in ([], ["--optimized"]):
            with self.subTest(start=start):
                code, out, err = run("replay", self.saved, "--try=", *start)
                self.assertEqual(code, 0, err)
                self.assertRegex(err, r"calibration: \d+ sections are equal")
                self.assertIn("no section has a different size", out)

    def test_a_flag_gives_the_sections_of_a_rustc_build_with_that_flag(self) -> None:
        built = self.root / "built"
        self.assertEqual(run("capture", built, "--target", dist_build.host_triple(), "--source", self.source, f"--llvm-arg={FLAG}")[0], 0)
        code, out, err = run("replay", built, "--json")
        self.assertEqual(code, 0, err)
        expected = json.loads(out)["base"]
        [result] = json.loads(run("replay", self.saved, f"--try={FLAG}", "--json")[1])["tries"]
        self.assertEqual({name: sizes["after"] for name, sizes in result["sections"].items() if sizes["after"]}, expected)
        self.assertTrue(any(sizes["before"] != sizes["after"] for sizes in result["sections"].values()), result)

    def test_a_changed_function_shows_its_instructions(self) -> None:
        symbol = "_main" if sys.platform == "darwin" else "main"
        code, out, err = run("replay", self.saved, f"--try={FLAG}", "--symbol", symbol)
        self.assertEqual(code, 0, err)
        self.assertIn("+++ after", out)

    def test_a_flag_that_llvm_refuses_does_not_stop_the_other_flags(self) -> None:
        code, out, _ = run("replay", self.saved, f"--try={UNKNOWN_FLAG}", "--try=", "--json")
        failed, passed = json.loads(out)["tries"]
        self.assertEqual(code, 1)
        self.assertIn(UNKNOWN_FLAG, failed["error"])
        self.assertIn("sections", passed)

    def test_an_object_of_another_build_gives_no_numbers(self) -> None:
        folder = self.copy()
        record = json.loads((folder / "capture.json").read_text(encoding="utf-8"))
        record["llvm_args"] = [FLAG]
        (folder / "capture.json").write_text(json.dumps(record), encoding="utf-8")
        self.assert_refused(folder)

    def test_a_capture_of_another_llvm_gives_no_numbers(self) -> None:
        folder = self.copy()
        record = json.loads((folder / "capture.json").read_text(encoding="utf-8"))
        (folder / "capture.json").write_text(json.dumps({**record, "llvm": "1.0.0"}), encoding="utf-8")
        self.assert_refused(folder)

    def test_a_capture_without_the_object_of_rustc_gives_no_numbers(self) -> None:
        folder = self.copy()
        (folder / "rustc.o").unlink()
        self.assert_refused(folder)
        self.assert_refused(folder, "--optimized")

    def test_the_files_of_another_build_tool_calibrate_too(self) -> None:
        folder = self.root / "own"
        files = ["--merged", self.saved / "merged.bc", "--object", self.saved / "rustc.o"]
        self.assertEqual(run("capture", folder, "--target", dist_build.host_triple(), *files)[0], 0)
        self.assertEqual(run("replay", folder)[0], 0)
        self.assert_refused(folder, "--optimized")

    def test_bitcode_without_an_object_of_rustc_is_refused(self) -> None:
        code, _, err = run("capture", self.root / "none", "--target", "x", "--merged", self.saved / "merged.bc")
        self.assertEqual(code, bitcode_replay.EXIT_NO_PROOF)
        self.assertIn("--object", err)


if __name__ == "__main__":
    unittest.main()
