#!/usr/bin/env python3

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check_crates.py"

LAYERS = {
    "weavon-ast": ("0", ""),
    "weavon-buildutil": ("0", ""),
    "weavon-pages": ("0", ""),
    "weavon-layout": ("0", ""),
    "weavon-layout-core": ("0", ""),
    "weavon-core": ("1", ""),
    "weavon-typeset": ("1", ""),
    "weavon-html": ("2a", ""),
    "weavon-latex": ("2a", ""),
    "weavon-latex-core": ("2a", ""),
    "weavon-markdown": ("2b", "`weavon-html`"),
    "weavon-cli": ("5", ""),
}
LINKS = {
    "weavon-ast": [],
    "weavon-buildutil": [],
    "weavon-layout": ["weavon-layout-core"],
    "weavon-layout-core": [],
    "weavon-core": ["weavon-ast"],
    "weavon-html": ["weavon-core"],
    "weavon-latex": ["weavon-latex-core"],
    "weavon-latex-core": ["weavon-layout-core"],
    "weavon-markdown": ["weavon-html"],
    "weavon-cli": ["weavon-markdown"],
}
PLANNED = {"weavon-pages": "none", "weavon-typeset": "`weavon-ast`, `weavon-core`, `weavon-pages`, `weavon-buildutil` (build only)"}
TYPESET = ["weavon-ast", "weavon-core", "weavon-pages"]
ALLOWLIST = [("weavon-latex-core", "weavon-layout-core")]
DISALLOWED = [("weavon-typeset", "weavon_core::Host::fetch"), ("weavon-typeset", "weavon_core::Host::fetch_url")]
BARRED = [("weavon-core", "weavon-html", 2, 2)]
ROOT_CLIPPY = "allow-unwrap-in-tests = true\ntoo-many-lines-threshold = 200\n"
TYPESET_CLIPPY = ROOT_CLIPPY + 'disallowed-methods = [\n    "weavon_core::Host::fetch",\n    { path = "weavon_core::Host::fetch_url", reason = "no network" },\n]\n'
TYPESET_LIB = "#![cfg_attr(not(test), deny(clippy::disallowed_methods))]\n"
TYPESET_SOURCES = {"weavon-typeset/clippy.toml": TYPESET_CLIPPY, "weavon-typeset/src/lib.rs": TYPESET_LIB}
MODELS = {"P0": "weavon-core", "P1": "weavon-ast", "P2": "weavon-scene", "P3": "weavon-pages", "P6": "weavon-cos"}
ARROWS = [("Typesetting", "P1, P2", "P3", "weavon-typeset")]


def record_text(layers: dict, planned: dict, allowlist: list, disallowed: list, barred: list) -> str:
    lines = [
        "# 0006. Crates and layers",
        "",
        "| Crate | Plane | Inputs | Outputs | Allowed dependencies |",
        "| --- | --- | --- | --- | --- |",
        *(f"| `{crate}` | P3 | In | Out | {allowed} |" for crate, allowed in planned.items()),
        "",
        "| Crate | Layer | Format links |",
        "| --- | --- | --- |",
        *(f"| `{crate}` | {layer} | {links} |" for crate, (layer, links) in layers.items()),
        "",
        "| From | To | Reason |",
        "| --- | --- | --- |",
        *(f"| `{source}` | `{target}` | Test |" for source, target in allowlist),
        "",
        "| Crate | Disallowed method | Reason |",
        "| --- | --- | --- |",
        *(f"| `{crate}` | `{method}` | Test |" for crate, method in disallowed),
        "",
        "| From | Must not reach | Dependents | Dependents with dev links | Reason |",
        "| --- | --- | --- | --- | --- |",
        *(f"| `{source}` | `{target}` | {built} | {tested} | Reason |" for source, target, built, tested in barred),
        "",
    ]
    return "\n".join(lines)


def planes_text(arrows: list) -> str:
    lines = [
        "# 0005. Four planes",
        "",
        "   | Arrow | From | To | Owner |",
        "   | --- | --- | --- | --- |",
        *(f"   | {name} | {source} | {target} | `{owner}` |" for name, source, target, owner in arrows),
        "",
        "   | Plane | Model crate |",
        "   | --- | --- |",
        *(f"   | {plane} | `{crate}` |" for plane, crate in MODELS.items()),
        "",
    ]
    return "\n".join(lines)


def metadata(links: dict, dev: dict, build: dict, folder: Path) -> dict:
    return {
        "workspace_root": str(folder.parent),
        "packages": [
            {
                "name": crate,
                "manifest_path": str(folder / crate / "Cargo.toml"),
                "dependencies": [{"name": dep, "kind": None} for dep in deps]
                + [{"name": dep, "kind": "dev"} for dep in dev.get(crate, [])]
                + [{"name": dep, "kind": "build"} for dep in build.get(crate, [])],
            }
            for crate, deps in links.items()
        ]
    }


class CheckCratesTest(unittest.TestCase):
    def run_check(self, layers=None, links=None, planned=None, allowlist=None, dev=None, build=None, arrows=None, sources=None, text=None, planes=None, barred=()):
        with tempfile.TemporaryDirectory(prefix="weavon-adr-") as tmp:
            record = Path(tmp, "0006-crates.md")
            record.write_text(
                text
                if text is not None
                else record_text(
                    layers or LAYERS,
                    PLANNED if planned is None else planned,
                    ALLOWLIST if allowlist is None else allowlist,
                    DISALLOWED,
                    barred,
                ),
                encoding="utf-8",
            )
            planes_path = Path(tmp, "0005-four-planes.md")
            planes_path.write_text(planes if planes is not None else planes_text(ARROWS if arrows is None else arrows), encoding="utf-8")
            Path(tmp, "clippy.toml").write_text(ROOT_CLIPPY, encoding="utf-8")
            for relative, content in (sources or {}).items():
                path = Path(tmp, "crates", relative)
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content, encoding="utf-8")
            meta = Path(tmp, "metadata.json")
            meta.write_text(json.dumps(metadata(links or LINKS, dev or {}, build or {}, Path(tmp, "crates"))), encoding="utf-8")
            return subprocess.run(
                [sys.executable, "-B", str(SCRIPT), "--record", str(record), "--planes", str(planes_path), "--metadata", str(meta)],
                capture_output=True,
                text=True,
                check=False,
            )

    def assertFailsWith(self, result, message: str) -> None:
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(message, result.stderr)

    def test_the_workspace_and_the_record_agree(self) -> None:
        result = self.run_check()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("planned: weavon-pages\nplanned: weavon-typeset\n", result.stdout)
        self.assertIn(f"{len(LINKS)} crates and {sum(map(len, LINKS.values()))} links agree", result.stdout)

    def test_a_crate_folder_with_no_row_fails(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-new": ["weavon-core"]})
        self.assertFailsWith(result, "weavon-new: crate folder with no row in the layer table")

    def test_a_row_with_no_crate_fails(self) -> None:
        result = self.run_check(layers={**LAYERS, "weavon-gone": ("1", "")})
        self.assertFailsWith(result, "weavon-gone: row names no workspace crate and no planned crate")

    def test_an_upward_link_fails(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-core": ["weavon-ast", "weavon-markdown"]})
        self.assertFailsWith(result, "weavon-core -> weavon-markdown: goes up from layer 1 to layer 2b")

    def test_an_upward_dev_dependency_fails(self) -> None:
        result = self.run_check(dev={"weavon-core": ["weavon-cli"]})
        self.assertFailsWith(result, "weavon-core -> weavon-cli: goes up from layer 1 to layer 5")

    def test_an_upward_build_dependency_fails(self) -> None:
        result = self.run_check(build={"weavon-ast": ["weavon-core"]})
        self.assertFailsWith(result, "weavon-ast -> weavon-core: goes up from layer 0 to layer 1")

    def test_a_temporary_allowlist_entry_covers_a_dev_dependency(self) -> None:
        result = self.run_check(dev={"weavon-core": ["weavon-cli"]}, allowlist=[*ALLOWLIST, ("weavon-core", "weavon-cli")])
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_temporary_allowlist_entry_fails_when_the_dev_dependency_goes(self) -> None:
        result = self.run_check(allowlist=[*ALLOWLIST, ("weavon-core", "weavon-cli")])
        self.assertFailsWith(result, "weavon-core -> weavon-cli: allowlist entry with no such dependency")

    def test_a_2a_crate_with_a_format_link_fails(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-html": ["weavon-core", "weavon-latex"]})
        self.assertFailsWith(result, "weavon-html -> weavon-latex: a 2a crate links to the format crate weavon-latex")

    def test_a_2b_link_outside_its_fixed_list_fails(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-markdown": ["weavon-html", "weavon-latex"]})
        self.assertFailsWith(result, "weavon-markdown -> weavon-latex: format link not in the fixed list of weavon-markdown")

    def test_a_2b_link_of_one_hop_passes(self) -> None:
        result = self.run_check(
            layers={**LAYERS, "weavon-ipynb": ("2b", "`weavon-markdown`")},
            links={**LINKS, "weavon-ipynb": ["weavon-markdown"]},
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_2b_link_of_two_hops_fails(self) -> None:
        result = self.run_check(
            layers={**LAYERS, "weavon-ipynb": ("2b", "`weavon-markdown`"), "weavon-book": ("2b", "`weavon-ipynb`")},
            links={**LINKS, "weavon-ipynb": ["weavon-markdown"], "weavon-book": ["weavon-ipynb"]},
        )
        self.assertFailsWith(result, "weavon-book -> weavon-ipynb: more than one hop, because weavon-ipynb links to the 2b crate weavon-markdown")

    def test_a_stale_entry_of_a_fixed_list_fails(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-markdown": ["weavon-core"]})
        self.assertFailsWith(result, "weavon-markdown: the fixed list names weavon-html, but weavon-markdown has no link to it")

    def test_format_links_on_a_crate_that_is_not_2b_fail(self) -> None:
        result = self.run_check(layers={**LAYERS, "weavon-html": ("2a", "`weavon-latex`")})
        self.assertFailsWith(result, "weavon-html: only a 2b crate has format links")

    def test_a_split_crate_used_by_a_different_crate_fails(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-html": ["weavon-core", "weavon-layout-core"]})
        self.assertFailsWith(result, "weavon-html -> weavon-layout-core: only weavon-layout can depend on its split crate weavon-layout-core")

    def test_a_cold_split_crate_used_by_a_different_crate_fails(self) -> None:
        result = self.run_check(
            layers={**LAYERS, "weavon-html-cold": ("2a", "")},
            links={**LINKS, "weavon-html-cold": [], "weavon-latex": ["weavon-latex-core", "weavon-html-cold"]},
        )
        self.assertFailsWith(result, "weavon-latex -> weavon-html-cold: only weavon-html can depend on its split crate weavon-html-cold")

    def test_a_split_crate_in_a_different_layer_from_its_parent_fails(self) -> None:
        result = self.run_check(layers={**LAYERS, "weavon-latex-core": ("1", "")})
        self.assertFailsWith(result, "weavon-latex-core: split crate in layer 1, but its parent weavon-latex is in layer 2a")

    def test_the_allowlist_entry_is_the_exception(self) -> None:
        result = self.run_check(allowlist=[])
        self.assertFailsWith(result, "weavon-latex-core -> weavon-layout-core: only weavon-layout can depend on its split crate")

    def test_an_allowlist_entry_with_no_dependency_fails(self) -> None:
        result = self.run_check(allowlist=[*ALLOWLIST, ("weavon-html", "weavon-layout-core")])
        self.assertFailsWith(result, "weavon-html -> weavon-layout-core: allowlist entry with no such dependency")

    def test_a_planned_crate_with_no_layer_row_fails(self) -> None:
        layers = {crate: row for crate, row in LAYERS.items() if crate != "weavon-pages"}
        result = self.run_check(layers=layers)
        self.assertFailsWith(result, "weavon-pages: planned crate with no row in the layer table")

    def test_a_planned_crate_whose_allowed_dependency_goes_up_fails(self) -> None:
        result = self.run_check(planned={**PLANNED, "weavon-pages": "`weavon-core`"})
        self.assertFailsWith(result, "weavon-pages -> weavon-core: allowed dependency goes up from layer 0 to layer 1")

    def test_a_planned_crate_whose_allowed_dependency_has_no_row_fails(self) -> None:
        result = self.run_check(planned={**PLANNED, "weavon-pages": "`weavon-nonexistent`"})
        self.assertFailsWith(result, "weavon-pages -> weavon-nonexistent: allowed dependency with no row in the layer table")

    def test_a_planned_crate_whose_allowed_dependency_is_a_split_crate_of_a_different_crate_fails(self) -> None:
        result = self.run_check(planned={**PLANNED, "weavon-typeset": "`weavon-ast`, `weavon-layout-core`"})
        self.assertFailsWith(result, "weavon-typeset -> weavon-layout-core: allowed dependency is a split crate of weavon-layout")

    def test_a_built_planned_crate_with_a_dependency_outside_its_list_fails(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-pages": ["weavon-ast"]})
        self.assertFailsWith(result, "weavon-pages -> weavon-ast: not an allowed dependency of this planned crate")

    def test_a_built_planned_crate_inside_its_list_passes(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-pages": []})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("planned: weavon-pages", result.stdout)

    def test_a_build_only_dependency_as_a_build_dependency_passes(self) -> None:
        result = self.run_check(
            links={**LINKS, "weavon-pages": [], "weavon-typeset": TYPESET},
            build={"weavon-typeset": ["weavon-buildutil"]},
            sources=TYPESET_SOURCES,
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_build_only_dependency_as_a_normal_or_dev_dependency_fails(self) -> None:
        built = {**LINKS, "weavon-pages": []}
        cases = {
            "normal": {"links": {**built, "weavon-typeset": [*TYPESET, "weavon-buildutil"]}},
            "dev": {"links": {**built, "weavon-typeset": TYPESET}, "dev": {"weavon-typeset": ["weavon-buildutil"]}},
        }
        for kind, case in cases.items():
            with self.subTest(kind=kind):
                result = self.run_check(**case, sources=TYPESET_SOURCES)
                self.assertFailsWith(result, f"weavon-typeset -> weavon-buildutil: {kind} dependency, but the record allows only a build dependency")

    def test_a_crate_across_two_planes_with_no_arrow_fails(self) -> None:
        result = self.run_check(
            layers={**LAYERS, "weavon-html": ("1", "")},
            links={**LINKS, "weavon-html": ["weavon-ast", "weavon-pages"], "weavon-pages": []},
        )
        self.assertFailsWith(result, "weavon-html: reaches the model crates of P1 and P3, but owns no arrow between them")

    def test_a_crate_with_the_tree_and_a_typed_layer_needs_no_arrow(self) -> None:
        result = self.run_check(
            layers={**LAYERS, "weavon-scene": ("1", ""), "weavon-docx": ("2a", "")},
            links={**LINKS, "weavon-scene": ["weavon-ast"], "weavon-docx": ["weavon-ast", "weavon-scene"]},
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def run_pdf(self, model: str, allowlist: list):
        return self.run_check(
            layers={**LAYERS, "weavon-cos": ("1", ""), "weavon-font": ("1", ""), "weavon-pdf": ("2b", "")},
            links={
                **LINKS,
                "weavon-cos": ["weavon-core"],
                "weavon-font": ["weavon-ast"],
                "weavon-pages": [],
                "weavon-pdf": ["weavon-ast", "weavon-core", "weavon-font", model],
            },
            planned={**PLANNED, "weavon-cos": "`weavon-core`"},
            allowlist=allowlist,
            arrows=[*ARROWS, ("PDF reading", "P6", "P3", "weavon-pdf"), ("PDF writing", "P3", "P6", "weavon-pdf")],
        )

    def test_an_allowlist_entry_covers_the_tree_link_of_the_pdf_crate(self) -> None:
        for model in ("weavon-cos", "weavon-pages"):
            with self.subTest(model=model):
                result = self.run_pdf(model, [*ALLOWLIST, ("weavon-pdf", "weavon-ast")])
                self.assertEqual(result.returncode, 0, result.stderr)

    def test_the_tree_link_of_the_pdf_crate_fails_with_no_allowlist_entry(self) -> None:
        cases = {"weavon-cos": "P1 and P6", "weavon-pages": "P1 and P3"}
        for model, pair in cases.items():
            with self.subTest(model=model):
                result = self.run_pdf(model, ALLOWLIST)
                self.assertFailsWith(result, f"weavon-pdf: reaches the model crates of {pair}, but owns no arrow between them")

    def test_a_model_crate_reached_through_a_different_crate_counts(self) -> None:
        result = self.run_check(
            layers={**LAYERS, "weavon-cos": ("1", ""), "weavon-trust": ("1", ""), "weavon-sign": ("1", "")},
            links={**LINKS, "weavon-cos": ["weavon-core"], "weavon-trust": ["weavon-core", "weavon-cos"], "weavon-sign": ["weavon-ast", "weavon-trust"]},
        )
        self.assertFailsWith(result, "weavon-sign: reaches the model crates of P1 and P6, but owns no arrow between them")

    def test_a_planned_crate_reaches_model_crates_through_allowed_dependencies(self) -> None:
        result = self.run_check(
            layers={**LAYERS, "weavon-cos": ("1", ""), "weavon-trust": ("1", ""), "weavon-sign": ("1", "")},
            planned={
                **PLANNED,
                "weavon-cos": "`weavon-core`",
                "weavon-trust": "`weavon-core`, `weavon-cos`",
                "weavon-sign": "`weavon-ast`, `weavon-trust`",
            },
        )
        self.assertFailsWith(result, "weavon-sign: reaches the model crates of P1 and P6, but owns no arrow between them")

    def test_the_reach_stops_at_an_arrow_owner(self) -> None:
        result = self.run_check(
            layers={**LAYERS, "weavon-render": ("1", "")},
            planned={**PLANNED, "weavon-render": "`weavon-ast`, `weavon-typeset`"},
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_the_reach_stops_at_a_runtime_crate(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-html": ["weavon-core", "weavon-pages"], "weavon-pages": []})
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_planned_crate_across_two_planes_with_no_arrow_fails(self) -> None:
        result = self.run_check(arrows=[("Typesetting", "P1, P2", "P3", "weavon-html")])
        self.assertFailsWith(result, "weavon-typeset: reaches the model crates of P1 and P3, but owns no arrow between them")

    def test_a_program_across_two_planes_needs_no_arrow(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-cli": ["weavon-markdown", "weavon-ast", "weavon-pages"], "weavon-pages": []})
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_two_owners_for_one_pair_of_planes_fail(self) -> None:
        result = self.run_check(arrows=[*ARROWS, ("Layer typesetting", "P2", "P3", "weavon-core")])
        self.assertFailsWith(result, "P2 -> P3: more than one owner, weavon-core, weavon-typeset")

    def test_an_arrow_owner_with_no_layer_row_fails(self) -> None:
        result = self.run_check(arrows=[*ARROWS, ("Alignment", "P1", "P2", "weavon-align")])
        self.assertFailsWith(result, "weavon-align: owner of the arrow 'Alignment' with no row in the layer table")

    def test_a_barred_path_that_no_crate_takes_passes(self) -> None:
        result = self.run_check(barred=BARRED)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_barred_path_through_other_crates_fails(self) -> None:
        cases = {
            "normal": {"links": {**LINKS, "weavon-core": ["weavon-ast", "weavon-layout"], "weavon-layout-core": ["weavon-html"], "weavon-html": []}},
            "dev": {"links": {**LINKS, "weavon-core": ["weavon-ast", "weavon-layout"]}, "dev": {"weavon-layout-core": ["weavon-html"]}},
        }
        for kind, case in cases.items():
            with self.subTest(kind=kind):
                result = self.run_check(**case, barred=BARRED)
                self.assertFailsWith(
                    result,
                    "weavon-core must not reach weavon-html, but the path weavon-core -> weavon-layout -> weavon-layout-core -> weavon-html exists",
                )

    def test_a_new_dependent_of_a_barred_crate_fails(self) -> None:
        result = self.run_check(links={**LINKS, "weavon-new": ["weavon-html"]}, layers={**LAYERS, "weavon-new": ("5", "")}, barred=BARRED)
        for column in ("Dependents", "Dependents with dev links"):
            self.assertFailsWith(result, f"weavon-html: the column {column!r} says 2, but the count is 3: weavon-cli, weavon-markdown, weavon-new")

    def test_a_dev_link_counts_only_in_the_column_with_dev_links(self) -> None:
        case = {"layers": {**LAYERS, "weavon-lua": ("3", "")}, "links": {**LINKS, "weavon-lua": []}, "dev": {"weavon-lua": ["weavon-html"]}}
        result = self.run_check(**case, barred=[("weavon-core", "weavon-html", 2, 3)])
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_barred_path_with_no_such_crate_fails(self) -> None:
        result = self.run_check(barred=[("weavon-core", "weavon-gone", 0, 0)])
        self.assertFailsWith(result, "weavon-gone: barred path names no workspace crate")

    def run_typeset(self, clippy: str | None = TYPESET_CLIPPY, lib: str = TYPESET_LIB):
        sources = {"weavon-typeset/src/lib.rs": lib}
        if clippy is not None:
            sources["weavon-typeset/clippy.toml"] = clippy
        return self.run_check(links={**LINKS, "weavon-pages": [], "weavon-typeset": TYPESET}, sources=sources)

    def test_a_built_crate_with_its_disallowed_methods_in_clippy_toml_passes(self) -> None:
        result = self.run_typeset()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_built_crate_with_no_clippy_toml_fails(self) -> None:
        result = self.run_typeset(clippy=None)
        self.assertFailsWith(result, "weavon-typeset: clippy.toml has no disallowed-methods entry for weavon_core::Host::fetch\n")

    def test_a_disallowed_method_missing_from_clippy_toml_fails(self) -> None:
        result = self.run_typeset(clippy=ROOT_CLIPPY + 'disallowed-methods = ["weavon_core::Host::fetch"]\n')
        self.assertFailsWith(result, "weavon-typeset: clippy.toml has no disallowed-methods entry for weavon_core::Host::fetch_url")

    def test_a_root_clippy_key_missing_from_the_crate_clippy_toml_fails(self) -> None:
        result = self.run_typeset(clippy=TYPESET_CLIPPY.replace("too-many-lines-threshold = 200\n", ""))
        self.assertFailsWith(result, "weavon-typeset: clippy.toml does not repeat the key too-many-lines-threshold of the root clippy.toml")

    def test_a_crate_whose_lib_does_not_deny_disallowed_methods_fails(self) -> None:
        result = self.run_typeset(lib="//! Typesetting.\n")
        self.assertFailsWith(result, "weavon-typeset: src/lib.rs does not deny clippy::disallowed_methods")

    def test_a_second_row_for_one_key_is_an_input_error(self) -> None:
        record = record_text(LAYERS, PLANNED, ALLOWLIST, DISALLOWED, BARRED)
        planes = planes_text(ARROWS)
        cases = {
            "layer": ("record", "| `weavon-html` | 2a |  |", "| `weavon-html` | 2b | `weavon-latex` |"),
            "planned": ("record", "| `weavon-pages` | P3 | In | Out | none |", "| `weavon-pages` | P3 | In | Out | `weavon-core` |"),
            "allowlist": ("record", "| `weavon-latex-core` | `weavon-layout-core` | Test |", "| `weavon-latex-core` | `weavon-layout-core` | Again |"),
            "arrow": ("planes", "| Typesetting | P1, P2 | P3 | `weavon-typeset` |", "| Typesetting | P1 | P3 | `weavon-align` |"),
            "model": ("planes", "| P1 | `weavon-ast` |", "| P2 | `weavon-ast` |"),
            "barred": ("record", "| `weavon-core` | `weavon-html` | 2 | 2 | Reason |", "| `weavon-core` | `weavon-html` | 3 | 3 | Again |"),
            "disallowed": ("record", "| `weavon-typeset` | `weavon_core::Host::fetch` | Test |", "| `weavon-typeset` | `weavon_core::Host::fetch` | Again |"),
        }
        for table, (document, row, second) in cases.items():
            with self.subTest(table=table):
                texts = {"record": record, "planes": planes}
                self.assertIn(row, texts[document])
                texts[document] = texts[document].replace(row, f"{row}\n   {second}")
                result = self.run_check(text=texts["record"], planes=texts["planes"])
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("more than one row for", result.stderr)

    def assertInputError(self, result, message: str) -> None:
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn(message, result.stderr)

    def test_a_row_with_a_wrong_cell_count_is_an_input_error(self) -> None:
        record = record_text(LAYERS, PLANNED, ALLOWLIST, DISALLOWED, BARRED).replace("| `weavon-html` | 2a |  |", "| `weavon-html` | 2a |")
        self.assertInputError(self.run_check(text=record), "has 2 cells, not 3")

    def test_a_cell_that_names_two_crates_is_an_input_error(self) -> None:
        record = record_text(LAYERS, PLANNED, ALLOWLIST, DISALLOWED, BARRED).replace("| `weavon-html` | 2a |  |", "| `weavon-html` `weavon-latex` | 2a |  |")
        self.assertInputError(self.run_check(text=record), "must name one crate")

    def test_an_unknown_layer_is_an_input_error(self) -> None:
        record = record_text(LAYERS, PLANNED, ALLOWLIST, DISALLOWED, BARRED).replace("| `weavon-html` | 2a |  |", "| `weavon-html` | 9 |  |")
        self.assertInputError(self.run_check(text=record), "weavon-html: unknown layer '9'")

    def test_a_model_row_with_no_plane_is_an_input_error(self) -> None:
        planes = planes_text(ARROWS).replace("| P1 | `weavon-ast` |", "| none | `weavon-ast` |")
        self.assertInputError(self.run_check(planes=planes), "names no plane")

    def test_a_model_row_with_two_planes_is_an_input_error(self) -> None:
        planes = planes_text(ARROWS).replace("| P1 | `weavon-ast` |", "| P1, P3 | `weavon-ast` |")
        self.assertInputError(self.run_check(planes=planes), "cell 'P1, P3' must name one plane")

    def test_a_record_with_no_layer_table_is_an_input_error(self) -> None:
        result = self.run_check(text="# 0006. Crates and layers\n")
        self.assertEqual(result.returncode, 2)
        self.assertIn("no table with the header '| Crate | Layer | Format links |'", result.stderr)

    def test_a_missing_cargo_is_reported_as_a_missing_tool(self) -> None:
        with tempfile.TemporaryDirectory(prefix="weavon-adr-") as tmp:
            result = subprocess.run(
                [sys.executable, "-B", str(SCRIPT)],
                capture_output=True,
                text=True,
                check=False,
                env={"PATH": tmp},
            )
        self.assertEqual((result.returncode, result.stdout), (77, ""))
        self.assertEqual(result.stderr, "check_crates: cargo is not on PATH\n")


if __name__ == "__main__":
    unittest.main()
