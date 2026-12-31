from __future__ import annotations

import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import check_facts  # noqa: E402
import site_data  # noqa: E402

ORACLE = "3.14"
OLD = "3.13"
OTHER = "3.10"
NEXT = "3.15"


def allowlist(*pairs: tuple[str, str]) -> dict[tuple[str, str], check_facts.AllowlistEntry]:
    entries = [check_facts.AllowlistEntry("docs/DEMO.md", text, reason, "record") for text, reason in pairs]
    return {(entry.path, entry.text): entry for entry in entries}


class AllowlistOracleVersionTests(unittest.TestCase):
    def test_a_reason_that_names_an_old_oracle_version_fails(self) -> None:
        old = allowlist(("| `hs/Demo` | 62 | the tests call internal Haskell functions |", f"upstream Pandoc {OLD} Haskell-only test group count"))
        findings = check_facts.check_allowlist_oracle_versions(old, ORACLE)
        self.assertEqual([(f.fact, f.status) for f in findings], [("allowlist_oracle_version", "stale")])
        self.assertIn(f"Pandoc {OLD}", findings[0].found)

    def test_the_oracle_version_and_a_version_that_the_text_names_pass(self) -> None:
        entries = allowlist(
            ("| `hs/Demo` | 62 | the tests call internal Haskell functions |", f"upstream Pandoc {ORACLE} Haskell-only test group count"),
            (f'`"pandoc-{OLD}"` is an alias of `"pandoc-{ORACLE}"`', f"backward-compatible --compat=pandoc-{OLD} alias string"),
            (f"If you compare output with Pandoc {OTHER} or older, add", f"historical Pandoc {OTHER} legacy math flag example"),
        )
        self.assertEqual(check_facts.check_allowlist_oracle_versions(entries, ORACLE), [])


class HelpVersionRewriteTests(unittest.TestCase):
    def test_a_rewrite_changes_the_oracle_version_and_keeps_each_alias(self) -> None:
        text = f"Same output as Pandoc {ORACLE}. The names pandoc-{ORACLE} and pandoc-{OLD} stay.\n"
        self.assertEqual(
            check_facts._rewrite_help_pandoc_versions(text, NEXT),
            f"Same output as Pandoc {NEXT}. The names pandoc-{ORACLE} and pandoc-{OLD} stay.\n",
        )


class TestSuiteResultScopeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tokens = check_facts.build_fact_tokens(site_data._REPO)
        self.result = self.tokens["pandoc_testsuite_of"].value

    def unscoped_lines(self, text: str) -> list[int]:
        return [f.line for f in check_facts._scope_findings("CHANGELOG.md", text, self.tokens)]

    def test_a_released_section_keeps_its_result_without_the_tree_count(self) -> None:
        text = (
            "# Changelog\n\n## [Unreleased]\n\n- Fix a reader.\n\n"
            f"## [0.1.0] - 2026-12-01\n\n- {self.result} tests pass.\n"
        )
        self.assertEqual(self.unscoped_lines(text), [])

    def test_the_unreleased_section_states_the_tree_count_with_the_result(self) -> None:
        text = (
            f"# Changelog\n\n## [Unreleased]\n\n- {self.result} tests pass.\n\n"
            "## [0.1.0] - 2026-12-01\n\n- Fix a reader.\n"
        )
        self.assertEqual(self.unscoped_lines(text), [5])


class StructuredMarkdownCodeSpanTests(unittest.TestCase):
    def test_inline_code_spans_check_pandoc_version_and_keep_aliases(self) -> None:
        root = Path(tempfile.mkdtemp(prefix="weavon-facts-span-"))
        self.addCleanup(shutil.rmtree, root, True)
        repo = site_data._REPO
        ver = repo["weavonVersion"]
        msrv = repo["msrv"]
        tc = repo["rustToolchain"]
        pver = repo["pandocVersion"]
        (root / "Cargo.toml").write_text(
            f'[workspace.package]\nversion = "{ver}"\nrust-version = "{msrv}"\n',
            encoding="utf-8",
        )
        (root / "rust-toolchain.toml").write_text(
            f'[toolchain]\nchannel = "{tc}"\n',
            encoding="utf-8",
        )
        for rel in check_facts.PR.MANIFESTS:
            path = root / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("", encoding="utf-8")
        (root / "bindings/node").mkdir(parents=True)
        readme = root / "bindings/node/README.md"
        open_tag = "<!-- " + "fact:pandoc_version -->"
        close_tag = "<!-- " + "/fact -->"
        alias = check_facts._PANDOC_ALIASES[0]
        readme.write_text(
            f'Pass `compat: "pandoc"` or `compat: "pandoc-{OTHER}"` for {open_tag}Pandoc {pver}{close_tag}. '
            f'`"{alias}"` stays as an alias of `"pandoc-{pver}"`.\n',
            encoding="utf-8",
        )
        findings, _ = check_facts._check_structured_manifests(root, repo)
        node_findings = [
            (f.fact, f.path, f.line, f.status, f.found, f.expected)
            for f in findings
            if f.path == "bindings/node/README.md"
        ]
        self.assertEqual(
            node_findings,
            [
                ("pandoc_version", "bindings/node/README.md", 1, "stale", OTHER, pver),
                ("pandoc_version", "bindings/node/README.md", 1, "ok", pver, pver),
            ],
        )
        readme.write_text(
            f'Pass `compat: "pandoc"` or `compat: "pandoc-{pver}"` for {open_tag}Pandoc {pver}{close_tag}. '
            f'`"{alias}"` stays as an alias of `"pandoc-{pver}"`.\n',
            encoding="utf-8",
        )
        findings, _ = check_facts._check_structured_manifests(root, repo)
        node_findings = [
            (f.fact, f.path, f.line, f.status, f.found, f.expected)
            for f in findings
            if f.path == "bindings/node/README.md"
        ]
        self.assertEqual(
            node_findings,
            [
                ("pandoc_version", "bindings/node/README.md", 1, "ok", pver, pver),
                ("pandoc_version", "bindings/node/README.md", 1, "ok", pver, pver),
            ],
        )

    def test_fact_markers_in_multiline_code_span_and_blockquoted_fences_fail(self) -> None:
        open_tag = "<!-- " + "fact:pandoc_version_num -->"
        close_tag = "<!-- " + "/fact -->"
        pver = site_data._REPO["pandocVersion"]

        multiline = f"Pass `version\npandoc {open_tag}{pver}{close_tag}`.\n"
        findings_ml = check_facts._fact_markers_in_markdown_code("README.md", multiline)
        self.assertEqual([(f.fact, f.line, f.status) for f in findings_ml], [("bound_span_in_code", 2, "stale")])

        quoted_fence = f"> ```text\n> {open_tag}{pver}{close_tag}\n> ```\n"
        findings_qf = check_facts._fact_markers_in_markdown_code("README.md", quoted_fence)
        self.assertEqual([(f.fact, f.line, f.status) for f in findings_qf], [("bound_span_in_code", 2, "stale")])

        nested_tilde = f"> > ~~~\n> > {open_tag}{pver}{close_tag}\n> > ~~~\n"
        findings_nt = check_facts._fact_markers_in_markdown_code("README.md", nested_tilde)
        self.assertEqual([(f.fact, f.line, f.status) for f in findings_nt], [("bound_span_in_code", 2, "stale")])

        clean_prose = (
            f"Weavon targets {open_tag}{pver}{close_tag} in `compat` mode.\n\n"
            f"> ```text\n> plain code\n> ```\n\n"
            f"Version {open_tag}{pver}{close_tag} stays clean outside code.\n"
        )
        self.assertEqual(check_facts._fact_markers_in_markdown_code("README.md", clean_prose), [])


if __name__ == "__main__":
    unittest.main()
