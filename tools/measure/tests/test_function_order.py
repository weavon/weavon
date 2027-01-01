import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools/measure"))
import function_order
import lazy_link

MAIN, READ, WRITE = (lazy_link.TEXT_START + start for start in (0x1000, 0x1040, 0x1080))
# Frame 3 is code of a system library, and frame 4 has no address.
PROFILE = {
    "libs": [{"debugName": "weavon"}, {"debugName": "libsystem_kernel.dylib"}],
    "threads": [
        {
            "frameTable": {"func": [0, 0, 0, 1, 2], "address": [0x1004, 0x107F, 0x1080, 0x1004, -1]},
            "funcTable": {"resource": [0, 1, -1]},
            "resourceTable": {"lib": [0, 1]},
            "stackTable": {"frame": [0, 1, 1, 3, 2, 4], "prefix": [None, 0, 1, 2, 0, 4]},
            "samples": {"stack": [3, 5, 0, None]},
        }
    ],
}


class FunctionOrder(unittest.TestCase):
    def test_each_sample_counts_each_function_of_its_stack_once(self) -> None:
        counts = function_order.function_samples(PROFILE, "weavon", [MAIN, READ, WRITE])
        self.assertEqual(counts, {MAIN: 3, READ: 1, WRITE: 1})

    def test_a_program_that_has_no_sample_gives_no_function(self) -> None:
        self.assertEqual(function_order.function_samples(PROFILE, "weavon-c", [MAIN]), {})

    def test_the_reader_tools_import_after_function_order(self) -> None:
        folders = [str(ROOT / "tools/readers"), str(ROOT / "tools/measure")]
        code = f"import sys; sys.path[:0] = {folders!r}; import function_order, readers"
        result = subprocess.run([sys.executable, "-B", "-c", code], capture_output=True, text=True, check=False)
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
