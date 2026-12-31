#!/usr/bin/env python3
"""Planted-fault tests for the rules `default-features` and `inventory-claims` of tools/check_repo_hygiene.py."""

from __future__ import annotations

import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_repo_hygiene as hygiene  # noqa: E402

FILES = {
    "crates/weavon-cli/Cargo.toml": '[package]\nname = "weavon-cli"\n\n[features]\ndefault = ["lua", "index"]\nindex = []\nlua = []\nnext = []\n',
    "crates/weavon-c/include/weavon.h": (
        "/*\n * Returns the version, for example weavon_version(). Do not free it.\n */\n"
        "const char *weavon_version(void);\n"
        "WeavonResult weavon_convert(const uint8_t *input, size_t input_len,\n                            const char *from);\n"
        "void weavon_result_free(WeavonResult *result);\n"
    ),
    "docs/ARCHITECTURE.md": (
        "# Architecture\n\n## C ABI\n\n`weavon-c` exports `weavon_convert`, `weavon_result_free` and `weavon_version`.\n\n"
        "## Python and Node bindings\n\nThey call `weavon_check`.\n"
    ),
    "crates/weavon-wasm/js/weavon.d.ts": (
        "export declare function createWeavon(source: WasmSource): Promise<WeavonWasm>;\n\n"
        "export declare class WeavonWasm {\n  version(): WeavonVersion;\n  lint(options: LintOptions): string;\n"
        "  lint(options: LintOptions): LintFinding[];\n  check(options: DocumentOptions): CheckResult;\n}\n"
    ),
    "site/llms-full.txt": "# Weavon\n\n## WebAssembly\n\nThe operations are `version`, `lint`, and `check`.\n\n## Benchmarks\n\nNone.\n",
    "plugins/vscode/extension.js": 'const CHECKS = { lint: { args: ["lint", "--diagnostics=json"] } };\n',
    "site/install.html": '<main><article class="install-card" id="vscode"><p>Reports lint findings from <code>weavon lint</code>.</p></article></main>\n',
    "docs/NATIVE_FEATURES.md": "# Native features\n\nA PPTX slide has a `pN` address.\n",
    "changelog.d/search.md": "### Added\n\n- `weavon grep` finds text.\n",
}


def write_claim_sources(root: Path) -> Path:
    for rel, text in FILES.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    return root


class ClaimTestCase(unittest.TestCase):
    def setUp(self) -> None:
        self.root = write_claim_sources(Path(tempfile.mkdtemp(prefix="weavon-claims-")))
        self.addCleanup(shutil.rmtree, self.root, True)

    def write(self, rel: str, text: str) -> None:
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def replace(self, rel: str, old: str, new: str) -> None:
        text = (self.root / rel).read_text(encoding="utf-8")
        self.assertIn(old, text)
        self.write(rel, text.replace(old, new))

    def findings(self, rule: str) -> list[str]:
        return hygiene.run_checks(self.root, only=[rule])[rule]


class DefaultFeaturesTests(ClaimTestCase):
    def test_the_fixture_passes(self) -> None:
        self.assertEqual(self.findings("default-features"), [])

    def test_each_opt_in_form_of_a_default_feature_fails(self) -> None:
        for sentence in (
            "Build with `--features index` to search a folder.",
            "Run `cargo install weavon-cli --features=lua,index`.",
            "Add `weavon grep` behind the `index` feature of `weavon-cli`.",
            "These modes also need the `index` feature.",
            "With the `index` feature, `weavon grep` finds text.",
        ):
            with self.subTest(sentence=sentence):
                self.write("changelog.d/search.md", f"### Added\n\n- {sentence}\n")
                findings = self.findings("default-features")
                self.assertEqual(len(findings), 1, findings)
                self.assertTrue(findings[0].startswith("changelog.d/search.md:3: "), findings[0])

    def test_an_opt_in_sentence_in_a_site_page_fails(self) -> None:
        self.write("site/search.html", "<p>Search</p>\n<p>The command needs the <code>index</code> feature. It is fast.</p>\n")
        self.assertEqual(
            self.findings("default-features"),
            ["site/search.html:1: 'needs the index feature' tells the reader to opt in to a feature of the default build (lua, index)"],
        )

    def test_a_sentence_about_a_build_without_the_default_features_passes(self) -> None:
        self.write(
            "docs/SEARCH.md",
            "# Search\n\nThe commands need the `index` feature, which the default build has.\n"
            "Run `cargo build --no-default-features --features index` for a small build.\n"
            "A build without the `index` feature prints the install command.\n",
        )
        self.assertEqual(self.findings("default-features"), [])

    def test_a_feature_outside_the_default_build_passes(self) -> None:
        self.write("README.md", "# Weavon\n\nBuild with `--features next` to try the next reader.\n")
        self.assertEqual(self.findings("default-features"), [])

    def test_a_file_outside_the_documents_passes(self) -> None:
        self.write("crates/weavon-demo/README.md", "Build with `--features index`.\n")
        self.write("CHANGELOG.md", "## [0.3.0]\n\n- Build with `--features index`.\n")
        self.assertEqual(self.findings("default-features"), [])


class InventoryClaimsTests(ClaimTestCase):
    def test_the_fixture_passes(self) -> None:
        self.assertEqual(self.findings("inventory-claims"), [])

    def test_a_c_function_that_the_architecture_leaves_out_fails(self) -> None:
        self.write("crates/weavon-c/include/weavon.h", FILES["crates/weavon-c/include/weavon.h"] + "WeavonResult weavon_inspect(const uint8_t *input);\n")
        self.assertEqual(
            self.findings("inventory-claims"),
            ["docs/ARCHITECTURE.md:3: the C ABI section does not name weavon_inspect of crates/weavon-c/include/weavon.h"],
        )

    def test_a_c_function_that_the_header_does_not_declare_fails(self) -> None:
        self.replace("docs/ARCHITECTURE.md", "`weavon_version`", "`weavon_version` and `weavon_convert_cancellable`")
        self.assertEqual(
            self.findings("inventory-claims"),
            ["docs/ARCHITECTURE.md:3: the C ABI section names weavon_convert_cancellable, which crates/weavon-c/include/weavon.h does not declare"],
        )

    def test_a_missing_c_abi_section_fails(self) -> None:
        self.write("docs/ARCHITECTURE.md", "# Architecture\n")
        self.assertEqual(len(self.findings("inventory-claims")), 3)

    def test_a_wasm_method_that_llms_full_leaves_out_fails(self) -> None:
        self.replace("site/llms-full.txt", "`version`, `lint`, and `check`", "`version` and `lint`")
        self.assertEqual(
            self.findings("inventory-claims"),
            ["site/llms-full.txt:3: the WebAssembly section does not name check of crates/weavon-wasm/js/weavon.d.ts"],
        )

    def test_a_wasm_method_named_in_another_section_fails(self) -> None:
        self.replace("site/llms-full.txt", "`version`, `lint`, and `check`.\n\n## Benchmarks\n\nNone.", "`version` and `lint`.\n\n## Benchmarks\n\nIt times `check`.")
        self.assertEqual(len(self.findings("inventory-claims")), 1)

    def test_a_vscode_card_that_names_weavon_lsp_fails_until_the_extension_runs_lsp(self) -> None:
        self.replace("site/install.html", "<code>weavon lint</code>", "<code>weavon lsp</code>")
        self.assertEqual(
            self.findings("inventory-claims"),
            ["site/install.html:1: the VS Code card names weavon lsp, which plugins/vscode/extension.js never runs"],
        )
        self.write("plugins/vscode/extension.js", 'const server = spawn("weavon", ["lsp"]);\n')
        self.assertEqual(self.findings("inventory-claims"), [])

    def test_a_stale_claim_fails(self) -> None:
        self.write("docs/NATIVE_FEATURES.md", "# Native features\n\nA slide of a PPTX file and a cell range of an XLSX file have no address yet.\n")
        findings = self.findings("inventory-claims")
        self.assertEqual(len(findings), 1, findings)
        self.assertTrue(findings[0].startswith("docs/NATIVE_FEATURES.md:3: 'have no address yet' is stale."), findings[0])

    def test_pypi_wheel_claims_match_publish_workflow(self) -> None:
        self.write(".github/workflows/publish.yml", 'env:\n  WEAVON_PYTHON_NATIVE: "1"\n')
        self.write("site/install.html", "<p>Prebuilt wheels bundle libweavon_c via ctypes and optional PyO3.</p>\n")
        findings = self.findings("inventory-claims")
        self.assertEqual(
            findings,
            ["site/install.html:1: 'optional PyO3' contradicts .github/workflows/publish.yml which builds native PyO3 wheels"],
        )
        self.write("site/install.html", "<p>Prebuilt wheels bundle the native PyO3 extension and libweavon_c.</p>\n")
        self.assertEqual(self.findings("inventory-claims"), [])

    def test_pypi_wheel_claims_check_both_jobs_disabled_workflow_and_inline_markup(self) -> None:
        disabled = (
            "jobs:\n"
            "  build-python-wheels:\n"
            "    steps:\n"
            "      - name: Build\n"
            "        env:\n"
            '          WEAVON_PYTHON_NATIVE: "0"\n'
            "  build-python-wheels-linux:\n"
            "    steps:\n"
            "      - name: Build\n"
            "        env:\n"
            '          WEAVON_PYTHON_NATIVE: "0"\n'
        )
        self.write(".github/workflows/publish.yml", disabled)
        self.write(
            "bindings/python/README.md",
            "The wheels for macOS, Linux and Windows have the native extension `weavon._native`.\n",
        )
        self.write("tools/site/site_copy.py", 'COPY = "Prebuilt Python PyO3 wheels on PyPI."\n')
        self.assertEqual(
            self.findings("inventory-claims"),
            [
                "bindings/python/README.md:1: 'wheels for macOS, Linux and Windows have the native extension' contradicts .github/workflows/publish.yml which disables native PyO3 wheels",
                "tools/site/site_copy.py:1: 'Prebuilt Python PyO3 wheels' contradicts .github/workflows/publish.yml which disables native PyO3 wheels",
            ],
        )

        self.write("bindings/python/README.md", "PyPI ships `ctypes` wheels with `libweavon_c`.\n")
        self.write("tools/site/site_copy.py", 'COPY = "Prebuilt Python ctypes wheels."\n')
        self.assertEqual(self.findings("inventory-claims"), [])

        mixed = disabled.replace('WEAVON_PYTHON_NATIVE: "0"', 'WEAVON_PYTHON_NATIVE: "1"', 1)
        self.write(".github/workflows/publish.yml", mixed)
        self.write("bindings/python/README.md", "PyPI ships Prebuilt Python PyO3 wheels.\n")
        self.write("tools/site/site_copy.py", 'COPY = "Weavon Python package."\n')
        mixed_findings = self.findings("inventory-claims")
        self.assertEqual(len(mixed_findings), 2, mixed_findings)
        self.assertTrue(mixed_findings[0].startswith(".github/workflows/publish.yml:"), mixed_findings)
        self.assertTrue(mixed_findings[1].startswith("bindings/python/README.md:1:"), mixed_findings)

        enabled = disabled.replace('WEAVON_PYTHON_NATIVE: "0"', 'WEAVON_PYTHON_NATIVE: "1"')
        self.write(".github/workflows/publish.yml", enabled)
        self.write("bindings/python/README.md", "The wheels bundle `weavon._native`.\n")
        self.write("README.md", "PyPI ships only `ctypes` wheels.\n")
        self.write("site/install.html", "<p>PyPI ships only <code>ctypes</code> wheels.</p>\n")
        self.assertEqual(
            self.findings("inventory-claims"),
            [
                "README.md:1: 'ctypes wheels' contradicts .github/workflows/publish.yml which builds native PyO3 wheels",
                "site/install.html:1: 'ctypes wheels' contradicts .github/workflows/publish.yml which builds native PyO3 wheels",
            ],
        )

    def test_unqualified_byte_identical_sdk_claim_fails(self) -> None:
        self.write("site/pandoc-wasm-browser.html", "<p>Pass compat for byte-identical Pandoc output.</p>\n")
        findings = self.findings("inventory-claims")
        self.assertEqual(
            findings,
            ["site/pandoc-wasm-browser.html:1: unqualified 'byte-identical' SDK claim; qualify text, structured data, and archive parity and cite docs/ISSUES.md"],
        )
        self.write(
            "site/pandoc-wasm-browser.html",
            "<p>Text matches exact bytes, data matches independent of key order, and archives match by content (docs/ISSUES.md).</p>\n",
        )
        self.assertEqual(self.findings("inventory-claims"), [])

    def test_sdk_byte_identical_isolated_per_block_and_requires_real_qualification(self) -> None:
        self.write(
            "site/pandoc-wasm-browser.html",
            '<main><dl><dd>Text formats match exact bytes, structured data matches independent of key order, and archives match by content (<a href="https://github.com/weavon/weavon/blob/main/docs/ISSUES.md"><code>docs/ISSUES.md</code></a>).</dd></dl>\n'
            "<p>All outputs are byte-identical.</p>\n"
            "<p>All outputs are byte-identical. See docs/ISSUES.md.</p></main>\n",
        )
        self.write(
            "bindings/node/README.md",
            "- Text output is byte-identical; archives match by content (docs/ISSUES.md).\n"
            "- All outputs are byte-identical.\n",
        )
        self.assertEqual(
            self.findings("inventory-claims"),
            [
                "bindings/node/README.md:2: unqualified 'byte-identical' SDK claim; qualify text, structured data, and archive parity and cite docs/ISSUES.md",
                "site/pandoc-wasm-browser.html:2: unqualified 'byte-identical' SDK claim; qualify text, structured data, and archive parity and cite docs/ISSUES.md",
                "site/pandoc-wasm-browser.html:3: unqualified 'byte-identical' SDK claim; qualify text, structured data, and archive parity and cite docs/ISSUES.md",
            ],
        )

    def test_sdk_blanket_archive_and_zip_claims_are_rejected(self) -> None:
        self.write(
            "site/pandoc-wasm-browser.html",
            '<main><dl><dd>Text formats match exact bytes, structured data matches independent of key order, and archives match by content (<a href="https://github.com/weavon/weavon/blob/main/docs/ISSUES.md"><code>docs/ISSUES.md</code></a>).</dd></dl>\n'
            "<p>All outputs, including archives, are byte-identical. See docs/ISSUES.md.</p>\n"
            "<p>All outputs are byte-identical. For ZIP support, see docs/ISSUES.md.</p></main>\n",
        )
        self.write(
            "bindings/node/README.md",
            "Text formats match Pandoc output byte for byte where covered by the conformance suite, structured formats such as JSON match by parsed content regardless of key order, and packaged archive formats match by archive contents rather than ZIP byte layout. See docs/ISSUES.md.\n\n"
            "All outputs, including archives, are byte-identical. See docs/ISSUES.md.\n\n"
            "All outputs are byte-identical. For ZIP support, see docs/ISSUES.md.\n",
        )
        self.assertEqual(
            self.findings("inventory-claims"),
            [
                "bindings/node/README.md:3: unqualified 'byte-identical' SDK claim; qualify text, structured data, and archive parity and cite docs/ISSUES.md",
                "bindings/node/README.md:5: unqualified 'byte-identical' SDK claim; qualify text, structured data, and archive parity and cite docs/ISSUES.md",
                "site/pandoc-wasm-browser.html:2: unqualified 'byte-identical' SDK claim; qualify text, structured data, and archive parity and cite docs/ISSUES.md",
                "site/pandoc-wasm-browser.html:3: unqualified 'byte-identical' SDK claim; qualify text, structured data, and archive parity and cite docs/ISSUES.md",
            ],
        )


if __name__ == "__main__":
    unittest.main()
