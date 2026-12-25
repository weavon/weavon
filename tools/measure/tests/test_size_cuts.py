import contextlib
import io
import json
import struct
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[3]
sys.path[:0] = [str(ROOT / "tools/measure"), str(Path(__file__).resolve().parent)]
import size_cuts  # noqa: E402
from size_breakdown import BreakdownError  # noqa: E402
from test_size_breakdown import CODE, bl, linkedit, macho  # noqa: E402

BASE = 0x100000000
TEXT, CONST, DATA = 0x1000, 0x3000, 0x5000
SENTENCES = [b"the file %d is not a valid document of this format" % n for n in range(10)]
DENSE = bytes((n * n * 7919 + n * 104729) >> 5 & 0xFF for n in range(600))
PLAIN = b"\x01\x02" * 300
TEMPLATE = b"\x07read a \xc0\x05 file\x00"


MANGLED = {
    "<alloc::vec::Vec<weavon_docx::Part>>::push": "__RNvMNtCs1_5alloc3vecINtB2_3VecNtCs2_11weavon_docx4PartE4push",
    "<alloc::vec::Vec<weavon_cos::Object>>::push": "__RNvMNtCs1_5alloc3vecINtB2_3VecNtCs3_10weavon_cos6ObjectE4push",
    "core::ptr::drop_glue::<weavon_docx::Part>": "__RINvNtCs1_4core3ptr9drop_glueNtCs2_11weavon_docx4PartEB4_",
}


def demangle(symbols: list[str]) -> list[str]:
    names = {symbol: name for name, symbol in MANGLED.items()}
    return [names.get(symbol, symbol) for symbol in symbols]


def layout(start: int, items: list[tuple[str, int]]) -> list[tuple[str, int, int]]:
    rows = []
    for name, size in items:
        rows.append((name, start, size))
        start += size
    return rows


FUNCTIONS = layout(TEXT, [
    ("weavon_docx::writer::write", 640),
    ("<alloc::vec::Vec<weavon_docx::Part>>::push", 200),
    ("<alloc::vec::Vec<weavon_cos::Object>>::push", 120),
    ("core::ptr::drop_glue::<weavon_docx::Part>", 80),
    ("<weavon_docx::Part as core::fmt::Debug>::fmt", 40),
    ("_OUTLINED_FUNCTION_1", 16),
    ("_lua_pushnil", 24),
    ("core::panicking::panic", 8),
])
CONSTANTS = layout(CONST, [
    ("weavon_docx::dense", len(DENSE)),
    ("weavon_docx::plain", len(PLAIN)),
    ("weavon_docx::template", len(TEMPLATE)),
    ("weavon_docx::number", 4),
    *((f"weavon_docx::message{n}", len(text)) for n, text in enumerate(SENTENCES)),
])


def program() -> bytes:
    code = sum(size for _, _, size in FUNCTIONS)
    const = sum(size for _, _, size in CONSTANTS)
    data = bytearray(macho(
        {
            "__TEXT": [("__text", TEXT, code, CODE), ("__const", CONST, const, 0), ("__unwind_info", 0x4F00, 48, 0)],
            "__DATA_CONST": [("__const", DATA, 32, 0)],
        },
        [linkedit(0x1D, 0x6000, 256)],
        0x6100,
    ))
    panic = FUNCTIONS[-1][1]
    for at in (TEXT, TEXT + 4, FUNCTIONS[2][1]):
        data[at : at + 4] = struct.pack("<I", bl(BASE + at, BASE + panic))
    data[CONST : CONST + const] = b"".join([DENSE, PLAIN, TEMPLATE, b"\xff\xfe\xfd\xfc", *SENTENCES])
    return bytes(data)


def linker_map(*, code: int | None = None) -> str:
    size = code or sum(size for _, _, size in FUNCTIONS)
    const = sum(size for _, _, size in CONSTANTS)
    symbols = [*FUNCTIONS, *CONSTANTS, ("weavon_docx::VTABLE", DATA, 24)]
    return "\n".join([
        "# Path: weavon", "# Object files:", "[  0] /t/weavon.o", "# Sections:",
        f"0x{BASE + TEXT:x}\t0x{size:x}\t__TEXT\t__text",
        f"0x{BASE + CONST:x}\t0x{const:x}\t__TEXT\t__const",
        f"0x{BASE + DATA:x}\t0x20\t__DATA_CONST\t__const",
        "# Symbols:", *(f"0x{BASE + at:x}\t0x{size:x}\t[  0] {MANGLED.get(name, name)}" for name, at, size in symbols), "",
    ])


def report() -> dict:
    return size_cuts.build_report("weavon", program(), linker_map(), size_cuts.Sources(Path("/absent")), demangle)


class ReportTest(unittest.TestCase):
    def test_the_rows_give_each_byte_of_the_file_one_time(self):
        result = report()
        rows = sum(sum(row.values()) for row in result["crates"].values()) + sum(result["rest"].values())
        self.assertEqual(rows, len(program()))
        self.assertEqual(result["rest"]["unwind"], 48)
        self.assertEqual(result["rest"]["linkedit"], 256)
        self.assertEqual(result["rest"]["unattributed"], 8)

    def test_each_kind_of_code_and_data_has_its_own_column(self):
        self.assertEqual(report()["crates"], {
            "weavon_docx": {
                "own": 640, "library": 200, "drop": 80, "derived": 40, "dense": len(DENSE), "packable": len(PLAIN),
                "format": len(TEMPLATE), "small": 4, "text": sum(map(len, SENTENCES)), "pointers": 24,
            },
            "weavon_cos": {"library": 120},
            "other": {"outlined": 16, "foreign": 24},
            "core": {"own": 8},
        })

    def test_the_ceiling_of_a_generic_function_is_the_code_that_a_larger_copy_has_too(self):
        first_instruction_of_the_small_copy = 4
        self.assertEqual(report()["families"], [{
            "family": "<alloc::vec::Vec>::push", "copies": 2, "bytes": 320, "ceiling": 120 - first_instruction_of_the_small_copy,
            "crates": ["weavon_docx", "weavon_cos"],
        }])

    def test_a_table_that_is_packed_already_has_no_ceiling(self):
        tables = {row["name"]: row for row in report()["tables"]}
        self.assertEqual(tables["weavon_docx::dense"]["ceiling"], 0)
        self.assertGreater(tables["weavon_docx::plain"]["ceiling"], 550)
        self.assertEqual(set(tables), {"weavon_docx::dense", "weavon_docx::plain"})

    def test_the_sentences_of_a_crate_have_one_packed_size(self):
        (row,) = report()["texts"]
        self.assertEqual((row["crate"], row["sentences"], row["bytes"]), ("weavon_docx", 11, sum(map(len, [TEMPLATE, *SENTENCES]))))
        self.assertLess(row["packed"], row["bytes"] / 3)
        self.assertEqual(row["ceiling"], row["bytes"] - row["packed"])

    def test_the_calls_of_panic_functions_count_for_the_crate_of_the_caller(self):
        self.assertEqual(report()["panic_calls"], {"weavon_docx": 2, "weavon_cos": 1})

    def test_a_symbol_that_goes_into_the_next_one_is_an_error(self):
        first = f"0x{640:x}"
        text = linker_map()
        self.assertEqual(text.count(f"\t{first}\t"), 1)
        with self.assertRaisesRegex(BreakdownError, "have the same byte: weavon_docx::writer::write and "):
            size_cuts.build_report("weavon", program(), text.replace(f"\t{first}\t", f"\t0x{644:x}\t"), size_cuts.Sources(Path("/absent")), demangle)

    def test_a_map_of_a_different_build_is_an_error(self):
        with self.assertRaisesRegex(BreakdownError, "The map is of a different build"):
            size_cuts.build_report("weavon", program(), linker_map(code=900), size_cuts.Sources(Path("/absent")), demangle)


class RepeatedCodeTest(unittest.TestCase):
    ADD, LOAD, STORE, COMPARE, CALL = 0x91000000, 0xF9400000, 0xF9000000, 0xF100001F, 0x94000000

    @classmethod
    def code(cls, *operations: int, register: int = 0, immediate: int = 0) -> bytes:
        words = (op | immediate if op == cls.CALL else op | immediate << 10 | register << 5 for op in operations)
        return b"".join(struct.pack("<I", word) for word in words)

    def test_a_copy_with_other_registers_offsets_and_call_targets_is_repeated_code(self):
        body = (self.LOAD, self.ADD, self.CALL, self.STORE) * 3
        copies = [self.code(*body, register=1, immediate=8), self.code(*body, register=2, immediate=64)]
        self.assertEqual(size_cuts.repeated_bytes(copies), 48)

    def test_only_the_common_part_of_a_copy_counts_in_each_order(self):
        common = (self.LOAD, self.ADD, self.STORE, self.COMPARE) * 2
        copies = [self.code(*common, *(self.ADD,) * 12), self.code(*(self.STORE,) * 10, *common)]
        self.assertEqual(size_cuts.repeated_bytes(copies), 32)
        self.assertEqual(size_cuts.repeated_bytes(copies[::-1]), 32)

    def test_a_short_common_run_is_chance_and_does_not_count(self):
        common = (self.LOAD, self.ADD, self.STORE, self.COMPARE)
        copies = [self.code(*common, *(self.ADD,) * 9), self.code(*common, *(self.STORE,) * 9)]
        self.assertEqual(size_cuts.repeated_bytes(copies), 0)


class NamesTest(unittest.TestCase):
    def test_copies_of_one_generic_function_have_one_name(self):
        names = [
            "weavon_lua::filter::in_scope::<(), weavon_lua::pool::create::{closure#1}>::{closure#0}",
            "weavon_lua::filter::in_scope::<alloc::vec::Vec<u8>, fn(&str) -> bool>::{closure#0} (.421)",
        ]
        self.assertEqual({size_cuts.without_types(name) for name in names}, {"weavon_lua::filter::in_scope::{closure#0}"})

    def test_the_type_of_an_impl_stays_in_the_name(self):
        name = "<weavon_docx::writer::DocxWriter<'_> as weavon_core::format::BinaryWriter>::write"
        self.assertEqual(size_cuts.without_types(name), "<weavon_docx::writer::DocxWriter as weavon_core::format::BinaryWriter>::write")

    def test_the_owner_of_a_static_table_is_the_function_that_fills_it(self):
        name = (
            "<std::sync::once::Once>::call_once_force::<<std::sync::once_lock::OnceLock<weavon_lua::chunks::Bundle>>::initialize"
            "<<std::sync::once_lock::OnceLock<weavon_lua::chunks::Bundle>>::get_or_init<weavon_lua::chunks::bundle::{closure#0}>"
            "::{closure#0}, !>::{closure#0}>::{closure#0}"
        )
        self.assertEqual(size_cuts.owner(name), "weavon_lua::chunks::bundle")
        self.assertEqual(size_cuts.owner("weavon_cos::encoding::glyph_name"), "weavon_cos::encoding::glyph_name")

    def test_a_format_template_has_an_argument_and_an_end(self):
        self.assertTrue(size_cuts.is_format_template(TEMPLATE))
        self.assertTrue(size_cuts.is_format_template(b"\xc1\x20\x00\x00\x60\x02: \xc0\x00"))
        self.assertFalse(size_cuts.is_format_template(b"\x05plain\x00"))
        self.assertFalse(size_cuts.is_format_template(TEMPLATE[:-1]))
        self.assertFalse(size_cuts.is_format_template(b"\x81\xc0\x00"))


class SourcesTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        source = Path(folder.name) / "crates/weavon-light/src"
        (source / "inline").mkdir(parents=True)
        (source / "lib.rs").write_text("pub fn read() {}\n")
        (source / "read.rs").write_text("\npub(crate) fn read() {}\nfn twice() {}\nfn twice() {}\n")
        (source / "inline/delimiters.rs").write_text("impl Parser {\n    fn parse(&self) {}\n}\n")
        (source / "inline/mod.rs").write_text("struct Other;\nimpl Other {\n    fn parse(&self) {}\n}\n")
        self.sources = size_cuts.Sources(Path(folder.name))

    def test_the_module_path_selects_the_file(self):
        self.assertEqual(self.sources.find("weavon_light::read::read"), "crates/weavon-light/src/read.rs:2")
        self.assertEqual(self.sources.find("weavon_light::read"), "crates/weavon-light/src/lib.rs:1")

    def test_a_method_is_in_the_module_of_its_impl_block(self):
        symbol = "__RNvMNtNtCsiJxMhpxn7TH_12weavon_light6inline10delimitersNtB4_6Parser5parse"
        self.assertEqual(self.sources.find("<weavon_light::inline::Parser>::parse", symbol), "crates/weavon-light/src/inline/delimiters.rs:2")

    def test_a_name_that_is_two_times_in_a_file_gives_the_file(self):
        self.assertEqual(self.sources.find("weavon_light::read::twice::<u8>"), "crates/weavon-light/src/read.rs")

    def test_an_unknown_function_or_crate_has_no_source(self):
        self.assertEqual(self.sources.find("weavon_light::read::absent"), "")
        self.assertEqual(self.sources.find("zlib_rs::inflate::inflate"), "")


class CommandTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.program, self.map = self.folder / "weavon", self.folder / "weavon.map"
        self.program.write_bytes(program())
        self.map.write_text(linker_map())

    def run_tool(self, *args: object) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(size_cuts, "demangle", demangle), contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = size_cuts.main([str(self.program), "--map", str(self.map), *map(str, args)])
        return code, out.getvalue(), err.getvalue()

    def test_the_report_names_the_bytes_that_must_go(self):
        code, out, _ = self.run_tool("--goal", 20_000, "--crates", 1)
        self.assertEqual(code, 0)
        self.assertIn(f"so {len(program()) - 20_000:,} bytes must go", out)
        self.assertIn(f"| Sum, equal to the file | {len(program()):,} |", out)
        self.assertIn(f"| {3} other crates | {168} |", out)

    def test_a_later_build_shows_the_change_of_each_crate(self):
        old = self.folder / "old.json"
        self.assertEqual(self.run_tool("--json", old)[0], 0)
        report = json.loads(old.read_text())
        report["file_bytes"] -= 100
        report["crates"]["weavon_docx"]["own"] -= 100
        old.write_text(json.dumps(report))
        _, out, _ = self.run_tool("--since", old)
        self.assertIn(f"Change of +{100} bytes", out)
        self.assertIn("| `weavon_docx` | +100 | own +100 |", out)

    def test_an_input_that_is_not_a_report_is_an_error(self):
        bad = self.folder / "bad.json"
        bad.write_text('{"kind": "other"}')
        code, out, err = self.run_tool("--since", bad)
        self.assertEqual((code, out), (2, ""))
        self.assertIn("is not a weavon-size-cuts report", err)

    def test_a_system_without_a_demangler_gives_an_error(self):
        with mock.patch.object(size_cuts.shutil, "which", return_value=None), self.assertRaisesRegex(BreakdownError, "no demangler"):
            size_cuts.demangle(["__RNvCs1_1a1b"])


if __name__ == "__main__":
    unittest.main()
