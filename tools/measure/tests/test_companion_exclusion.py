import io
import json
import runpy
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import check_companion_exclusion as gate


def measurement():
    return {
        "base": {"stripped_bytes": 100, "sections": {".text": 60, ".data": 20}},
        "candidate": {"stripped_bytes": 99, "sections": {".text": 59, ".data": 20}},
    }


def ledger():
    return {
        "bytes": 20,
        "ranges": [
            {"start": 0, "end": 8, "owner": "W16", "offset": "tables", "default": measurement(), "next": measurement()},
            {"start": 8, "end": 20, "owner": "W23", "offset": "code", "default": measurement(), "next": measurement()},
        ],
    }


class LedgerTests(unittest.TestCase):
    def test_only_counts_each_companion_range_once_per_feature(self):
        data = ledger()
        data["ranges"][1]["next"]["candidate"]["stripped_bytes"] = 100
        self.assertEqual(gate.check_ledger(data), {"default": (-1, -1), "next": (0, -1)})

    def test_rejects_gaps_overlaps_empty_ranges_and_bad_owners(self):
        for change in (
            {"start": 7}, {"start": 9}, {"end": 8}, {"end": 19}, {"end": 21},
            {"end": 20.0}, {"owner": ""}, {"owner": "W16"}, {"owner": ["W16", "W23"]},
            {"offset": " "}, {"offset": ["a", "b"]}, {"offset": "tables"}, {"offset": " tables "},
        ):
            with self.subTest(change=change), self.assertRaises(ValueError):
                data = ledger()
                data["ranges"][1].update(change)
                gate.check_ledger(data)

    def test_no_credit_twice_even_within_one_owner(self):
        data = ledger()
        data["ranges"][0].update(owner="W23", offset="code")
        with self.assertRaisesRegex(ValueError, "code"):
            gate.check_ledger(data)

    def test_requires_the_declared_extent_and_both_feature_sets(self):
        for field in ("bytes", "ranges", "default", "next", "base", "candidate"):
            with self.subTest(field=field), self.assertRaises(ValueError):
                data = ledger()
                row = data["ranges"][0]
                for obj in (data, row, row["next"]):
                    obj.pop(field, None)
                gate.check_ledger(data)

    def test_rejects_missing_or_impossible_section_data(self):
        for sections in (None, [], {}, {"": 1}, {".text": 0, ".data": 0}, {".text": 60},
                         {".text": True}, {".text": 1.5}, {".text": -1}, {".text": 110}):
            with self.subTest(sections=sections), self.assertRaises(ValueError):
                data = ledger()
                data["ranges"][1]["next"]["candidate"]["sections"] = sections
                gate.check_ledger(data)

    def test_file_and_section_growth_fail_independently_of_other_savings(self):
        for change in ({"stripped_bytes": 101}, {"sections": {".text": 61, ".data": 20}}):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "W23.*next"):
                data = ledger()
                data["ranges"][1]["next"]["candidate"].update(change)
                gate.check_ledger(data)

    def test_growth_in_one_section_needs_an_explanation_even_if_the_sum_shrinks(self):
        data = ledger()
        pair = data["ranges"][1]["default"]
        pair["candidate"]["sections"] = {".text": 54, ".data": 22}
        for reasons in ({}, {".data": " "}, {".text": "moved a table"}):
            with self.subTest(reasons=reasons), self.assertRaises(ValueError):
                pair["explanations"] = reasons
                gate.check_ledger(data)
        pair["explanations"] = {".data": "moved a constant out of code"}
        self.assertEqual(gate.check_ledger(data)["default"], (-1, -4))
        pair["candidate"]["sections"][".data"] = 27
        with self.assertRaises(ValueError):
            gate.check_ledger(data)


class ExclusionTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.manifest = self.root / "Cargo.toml"
        self.manifest.write_text('[workspace]\nmembers = ["crates/core"]\nexclude = ["companions"]\n')
        self.ledger = self.root / "ledger.json"
        self.ledger.write_text(json.dumps(ledger()))
        self.package = {
            "id": f"path+file://{self.root}/crates/core#core@0.1.0",
            "name": "core", "manifest_path": str(self.root / "crates/core/Cargo.toml"),
            "dependencies": [{"name": "weavon-companion-ipc", "path": str(self.root / "crates/ipc")}],
        }
        self.tree = self.root / "clean.tree"
        self.map = self.root / "clean.map"
        self.symbols = self.root / "clean.nm"
        self.tree.write_text("weavon-cli v1\n└── weavon-companion-ipc v1\n")
        self.map.write_text(
            "00001000 T weavon_cos::stage::decode_brotli\n"
            r"104150  literal string: \007Object \300\t, filter \300\020 /BrotliDecode: \300\001." + "\n"
            r"104203  literal string: \017/BrotliDecode: \300\001." + "\n"
            r"105207  literal string: \007filter \300\020 /BrotliDecode: \300" + "\n"
            "106000  literal string: *.sch\n"
            "106010  literal string: .xsd .sch .xslt .xsl .xml\n"
        )
        self.symbols.write_text(
            "00001000 T weavon_cli::companion::pdf::Stages::brotli\n"
            "00001004 T __ZN10weavon_cli9companion3pdf6Stages6brotli17h0123456789abcdefE\n"
            "00001008 T _RNvMNtNtCs1234_10weavon_cli9companion3pdf6Stages6brotli\n"
            "0000100c T _RNvINtCs1234_4core3ptr13drop_in_placeNCNvMNtNtCs1234_10weavon_cli9companion3pdf6Stages6brotli0E\n"
            "00001010 T weavon_cos::pdfx::facturx::check_facturx\n"
            "00001020 T weavon_companion_ipc::protocol::JobMeta::PdfBrotli\n"
        )

    def default_dumps(self):
        return [
            "--tree", self.tree, self.tree,
            "--map", self.map, self.map,
            "--symbols", self.symbols, self.symbols,
        ]

    def run_gate(self, *args, next_metadata=None, code=0, with_dumps=True):
        calls = []

        def cargo(command, **kwargs):
            calls.append(command)
            metadata = {
                "packages": [self.package],
                "resolve": {"nodes": [{"id": self.package["id"], "dependencies": [], "deps": []}]},
            }
            if "--features" in command and next_metadata is not None:
                metadata = next_metadata
            return subprocess.CompletedProcess(command, code, json.dumps(metadata), "metadata failed")

        extra = list(args) if args or not with_dumps else self.default_dumps()
        with (
            patch.object(subprocess, "run", cargo),
            redirect_stderr(io.StringIO()) as err,
            redirect_stdout(io.StringIO()) as out,
        ):
            status = gate.main(["--root", str(self.root), "--ledger", str(self.ledger), *map(str, extra)])
        self.output = out.getvalue() + err.getvalue()
        self.commands = calls
        return status

    def test_command_help_describes_the_ledger(self):
        with patch.object(sys, "argv", [gate.__file__, "--help"]), redirect_stdout(io.StringIO()) as out:
            with self.assertRaises(SystemExit) as exit:
                runpy.run_path(gate.__file__, run_name="__main__")
        self.assertEqual(exit.exception.code, 0)
        self.assertIn("stripped_bytes", out.getvalue())
        self.assertIn("raw nm", out.getvalue())

    def test_both_feature_sets_and_all_dump_formats(self):
        for label, text in (
            ("elf", "0000000000401000 T weavon_core::read"),
            ("macho", "# Symbols:\n0x100000480 0x14 [  2] _weavon_core"),
            ("pe", "0001:00000110 ?read@weavon_core@@YAHXZ 140001110 core.obj"),
            ("tree", "weavon-cli v1\n└── weavon-companion-ipc v1"),
        ):
            (self.root / label).write_text(text)
        args = []
        for option, label in (("--map", "macho"), ("--symbols", "elf"), ("--map", "pe"), ("--tree", "tree")):
            args.extend([option, self.root / label, self.root / label])
        self.assertEqual(self.run_gate(*args), 0, self.output)
        self.assertEqual(len(self.commands), 2)
        self.assertNotIn("--features", self.commands[0])
        self.assertIn("weavon-cli/next", self.commands[1])
        for command in self.commands:
            self.assertNotIn("--no-deps", command)
            self.assertIn("--format-version", command)
        self.assertIn("default", self.output)
        self.assertIn("next", self.output)

    def test_root_members_workspace_dependencies_and_patches(self):
        for manifest in (
            '[workspace]\nmembers = ["./companions/*"]',
            '[workspace.dependencies]\nalias = { path = "crates/../companions/x" }',
            '[workspace]\n[patch.crates-io]\nfoo = { path = "companions/foo" }',
            '[workspace.dependencies]\nalias = { package = "weavon-press", version = "1" }',
        ):
            with self.subTest(manifest=manifest):
                self.manifest.write_text(manifest)
                self.assertNotEqual(self.run_gate(), 0)
                self.assertIn("Cargo.toml", self.output)

    def test_next_only_member_and_optional_build_dev_target_dependencies(self):
        for kind in (None, "build", "dev"):
            dep = {"name": "foreign", "rename": "alias", "kind": kind, "optional": True,
                   "path": str(self.root / "companions/foreign"), "target": "cfg(windows)"}
            package = dict(self.package, dependencies=[dep])
            meta = {
                "packages": [package],
                "resolve": {"nodes": [{"id": package["id"], "dependencies": [], "deps": []}]},
            }
            with self.subTest(kind=kind):
                self.assertNotEqual(self.run_gate(next_metadata=meta), 0)
                self.assertIn("next", self.output)
                self.assertIn("foreign", self.output)
        self.package["manifest_path"] = str(self.root / "companions/foreign/Cargo.toml")
        self.assertNotEqual(self.run_gate(), 0)

    def test_separate_workspace_must_be_excluded(self):
        (self.root / "companions").mkdir()
        self.assertEqual(self.run_gate(), 0, self.output)
        self.manifest.write_text('[workspace]\nmembers = ["crates/core"]\n')
        self.assertNotEqual(self.run_gate(), 0)
        self.assertIn("exclude", self.output)

    def test_symlink_and_renamed_package_edges(self):
        (self.root / "companions").mkdir()
        (self.root / "alias").symlink_to(self.root / "companions", target_is_directory=True)
        for dep in ({"name": "other", "path": str(self.root / "alias/lib")},
                    {"name": "weavon-brotli", "rename": "reader"}):
            with self.subTest(dep=dep):
                self.package["dependencies"] = [dep]
                self.assertNotEqual(self.run_gate(), 0)

    def test_cargo_failure_or_invalid_metadata_cannot_pass(self):
        self.assertNotEqual(self.run_gate(code=1), 0)
        self.assertIn("metadata failed", self.output)
        for data in ({}, {"packages": []}, {"packages": [{}]}, {"packages": [self.package], "resolve": None}):
            with self.subTest(data=data):
                self.assertNotEqual(self.run_gate(next_metadata=data), 0)

    def test_requires_paired_tree_map_and_symbols_dumps(self):
        self.assertNotEqual(self.run_gate(with_dumps=False), 0)
        for omitted in ("--tree", "--map", "--symbols"):
            args = []
            for option, path in (("--tree", self.tree), ("--map", self.map), ("--symbols", self.symbols)):
                if option != omitted:
                    args.extend([option, path, path])
            with self.subTest(omitted=omitted):
                self.assertNotEqual(self.run_gate(*args), 0)
                self.assertIn(omitted, self.output)

    def test_rejects_leaked_symbols_assets_and_tree_paths_in_either_build(self):
        clean, dirty = self.root / "clean", self.root / "dirty"
        clean.write_text("00001000 T core")
        for leak in (
            "libweavon_brotli.a", "__ZN13weavon_press4mainE", "weavon_proof::glyph",
            "weavon_einvoice_eval.obj", "_kBrotliDictionary", "BrotliGetDictionary",
            "brotli/static_dict.bin", "GLYPH_OPTICS_REFERENCE_TABLES", "glyph-optics/references.dat",
            "brotli::dictionary", "libbrotli_common.a(dictionary.o)", "glyph_reference_table", "weavon_glyph_optics",
            "browser_editor_wasm_payload", "web/editor_bg.wasm", "weavon_wasm_bg.wasm",
            r"C:\src\companions\unlisted\lib.obj", "companions/other/src/lib.rs",
            "brotli v" + "7.0.0", "brotli2 v" + "0.3.3", "brotli3 v" + "1.0.0",
            "brotlic-sys v" + "0.1.0", "brotli-rs v" + "0.1.0", "brotli-no-stdlib v" + "0.1.0",
            "brotli-decompressor v" + "4.0.1", "libbrotlidec.a",
            "brotli_decompressor::decode::BrotliDecompressStream",
            "_BrotliDecoderDecompressStream",
            "_BrotliBuildHuffmanTable",
            "brotli::enc::BrotliCompress",
            "__ZN6brotli3enc8compressE",
            "_RNvNtCs1a2b_6brotli3enc8compress",
            "6brotli3enc",
            "_XRECHNUNG_SCHEMATRON_RULES", "_FACTURX_CII_D25A1_XSD", "_CEN_EN16931_CLOSURE_BIN",
            "PEPPOL_EN16931_UBL_SCH", "CEN-EN16931-UBL.sch", "invoice_rules.sch",
            "Factur-X_1.07.2_EXTENDED.xsd",
            'path="companions/press/src/lib.rs"', "path='companions/other/src/lib.rs'",
            "src=companions/other/lib.rs",
        ):
            dirty.write_text(f"symbols\n00001010 T {leak}\n")
            for option, files in (("--map", (dirty, clean)), ("--symbols", (clean, dirty)), ("--tree", (dirty, clean))):
                args = []
                for flag, default_file in (("--tree", self.tree), ("--map", self.map), ("--symbols", self.symbols)):
                    pair = files if flag == option else (default_file, default_file)
                    args.extend([flag, *pair])
                with self.subTest(leak=leak, option=option):
                    self.assertNotEqual(self.run_gate(*args), 0)
                    self.assertIn("dirty:2", self.output)

    def test_rejects_forbidden_entries_in_cargo_lock(self):
        for crate in ("brotli", "brotli3", "brotlic-sys", "brotli-rs", "brotli-no-stdlib"):
            with self.subTest(crate=crate):
                (self.root / "Cargo.lock").write_text(
                    f'version = 4\n[[package]]\nname = "{crate}"\nversion = "7.0.0"\n'
                )
                self.assertNotEqual(self.run_gate(), 0)
                self.assertIn("Cargo.lock", self.output)

    def test_tolerates_raw_non_utf8_bytes_in_linker_map_and_still_catches_leaks(self):
        raw_clean = self.root / "ld64-clean.map"
        raw_clean.write_bytes(
            b"# Symbols:\n"
            b"0x100001000\t0x10\t[  1] literal string: \xc0\x80\xff /BrotliDecode: \xfe.\n"
        )
        raw_dirty = self.root / "ld64-dirty.map"
        raw_dirty.write_bytes(
            b"# Symbols:\n"
            b"0x100001000\t0x10\t[  1] literal string: \xc0\x80\xff\n"
            b"0x100001010\t0x20\t[  2] _BrotliBuildHuffmanTable\n"
        )
        base = ["--tree", self.tree, self.tree, "--symbols", self.symbols, self.symbols]
        self.assertEqual(self.run_gate(*base, "--map", raw_clean, raw_clean), 0, self.output)
        self.assertNotEqual(self.run_gate(*base, "--map", raw_dirty, raw_clean), 0)
        self.assertIn("ld64-dirty.map:3", self.output)

    def test_empty_or_missing_dump_fails(self):
        path = self.root / "dump"
        base = ["--tree", self.tree, self.tree, "--symbols", self.symbols, self.symbols]
        self.assertNotEqual(self.run_gate(*base, "--map", path, path), 0)
        for bad in (b"", b"  \n", b"\xef\xbb\xbf", b"\xff\xfe", b"\xfe\xff", b"\x00\x00", b"\x80\x81\x82"):
            with self.subTest(bad=bad):
                path.write_bytes(bad)
                self.assertNotEqual(self.run_gate(*base, "--map", path, path), 0)

    def test_real_cargo_metadata_catches_transitive_and_direct_leaks(self):
        def build_workspace(name: str, cli_deps: str, cli_next: str = "", bridge_deps: str = ""):
            ws = self.root / name
            (ws / "crates/weavon-cli/src").mkdir(parents=True)
            (ws / "vendor/bridge/src").mkdir(parents=True)
            (ws / "vendor/brotli/src").mkdir(parents=True)
            (ws / "companions/press/src").mkdir(parents=True)
            (ws / "companions/secret/src").mkdir(parents=True)
            (ws / "Cargo.toml").write_text(
                '[workspace]\nresolver = "2"\nmembers = ["crates/weavon-cli"]\n'
                'exclude = ["companions", "vendor/bridge", "vendor/brotli"]\n'
            )
            (ws / "crates/weavon-cli/Cargo.toml").write_text(
                f'[package]\nname = "weavon-cli"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[features]\nnext = [{cli_next}]\n'
                f'[dependencies]\n{cli_deps}\n'
            )
            (ws / "crates/weavon-cli/src/lib.rs").write_text("")
            (ws / "vendor/bridge/Cargo.toml").write_text(
                '[workspace]\n[package]\nname = "bridge"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[dependencies]\n{bridge_deps}\n'
            )
            (ws / "vendor/bridge/src/lib.rs").write_text("")
            (ws / "vendor/brotli/Cargo.toml").write_text(
                '[workspace]\n[package]\nname = "brotli"\nversion = "7.0.0"\nedition = "2021"\n'
            )
            (ws / "vendor/brotli/src/lib.rs").write_text("")
            (ws / "companions/press/Cargo.toml").write_text(
                '[workspace]\n[package]\nname = "weavon-press"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (ws / "companions/press/src/lib.rs").write_text("")
            (ws / "companions/secret/Cargo.toml").write_text(
                '[workspace]\n[package]\nname = "harmless-helper"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (ws / "companions/secret/src/lib.rs").write_text("")
            subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=ws, check=True, capture_output=True)
            return ws

        def run_real(ws: Path) -> tuple[int, str]:
            with redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()) as err:
                status = gate.main(["--root", str(ws), "--ledger", str(self.ledger), *map(str, self.default_dumps())])
            return status, out.getvalue() + err.getvalue()

        status, output = run_real(build_workspace("real-clean", 'bridge = { path = "../../vendor/bridge" }'))
        self.assertEqual(status, 0, output)

        for label, cli_deps, cli_next, bridge_deps, expected in (
            ("real-transitive", 'bridge = { path = "../../vendor/bridge" }', "",
             'weavon-press = { path = "../../companions/press" }', ("weavon-press",)),
            ("real-path-only-transitive", 'bridge = { path = "../../vendor/bridge" }', "",
             'harmless-helper = { path = "../../companions/secret" }', ("harmless-helper",)),
            ("real-next-only", 'bridge = { path = "../../vendor/bridge", optional = true }', '"dep:bridge"',
             'harmless-helper = { path = "../../companions/secret" }', ("next", "harmless-helper")),
            ("real-brotli", 'brotli = { path = "../../vendor/brotli" }', "", "", ("brotli",)),
        ):
            with self.subTest(case=label):
                ws = build_workspace(label, cli_deps, cli_next=cli_next, bridge_deps=bridge_deps)
                status, output = run_real(ws)
                self.assertNotEqual(status, 0, output)
                for needle in expected:
                    self.assertIn(needle, output)

    def test_duplicate_or_invalid_json_fails(self):
        for text in ("{", "null", self.ledger.read_text().replace('".text": 60', '".text": 0, ".text": 60')):
            with self.subTest(text=text[:30]):
                self.ledger.write_text(text)
                self.assertNotEqual(self.run_gate(), 0)


if __name__ == "__main__":
    unittest.main()
