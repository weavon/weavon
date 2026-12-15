"""The homepage charts show the numbers of the tracked benchmark result file."""

from __future__ import annotations

import json
from html import unescape
import re
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import build_site
import site_data as D
import site_home

FACTS = build_site.facts_tokens()
DATA = build_site.benchmarks_json()


def record() -> dict:
    """The headline result file, read without site_data, so that the test checks the parser too."""
    return json.loads((D.ROOT / D.HEADLINE_BENCH["path"]).read_text(encoding="utf-8"))


def conversion(doc: dict) -> dict[str, dict]:
    return {w["id"]: w["tools"] for w in doc["workloads"] if w["suite"] == "conversion"}


def ticks(markup: str, klass: str, extra: str = "") -> list[tuple[float, str]]:
    row = re.search(rf'<div class="{klass} num" aria-hidden="true"{extra}>(.*?)</div>', markup).group(1)
    return [(float(x), text) for x, text in re.findall(r'<span style="--x:([0-9.]+)">([^<]*)</span>', row)]


class SpeedRowsTest(unittest.TestCase):
    def test_rows_share_one_time_scale_from_zero(self) -> None:
        tools = conversion(record())
        markup = site_home.v03_section(FACTS, site_home.release_cases(DATA))
        scale = ticks(markup, "dl-ax")
        self.assertEqual(scale[0], (0.0, "0"))
        self.assertTrue(scale[-1][1].endswith(" ms"))
        top = float(scale[-1][1].removesuffix(" ms").replace(",", ""))
        bars = re.findall(r'--o:([0-9.]+)"></i><i class="dl-new" style="--w:([0-9.]+)"', markup)
        self.assertEqual(len(bars), len(site_home.V03_SPOTLIGHT_SLUGS))
        pandoc_max = max(tools[slug]["pandoc"]["median_ms"] for slug in site_home.V03_SPOTLIGHT_SLUGS)
        self.assertGreaterEqual(top, pandoc_max)
        for slug, (old, new) in zip(site_home.V03_SPOTLIGHT_SLUGS, bars):
            with self.subTest(slug=slug):
                self.assertAlmostEqual(float(old) * top, tools[slug]["pandoc"]["median_ms"], delta=top * 5e-5)
                self.assertAlmostEqual(float(new) * top, tools[slug]["weavon"]["median_ms"], delta=top * 5e-5)

    def test_round_ticks(self) -> None:
        self.assertEqual(site_home.axis_ticks(115.05, 5), [0, 25, 50, 75, 100, 125])
        self.assertEqual(site_home.axis_ticks(29.5, 5), [0, 10, 20, 30])
        self.assertEqual(site_home.axis_ticks(3739.89, 5), [0, 1000, 2000, 3000, 4000])
        self.assertEqual(site_home.axis_ticks(0.9, 5), [0, 0.2, 0.4, 0.6, 0.8, 1])


class WorkloadChartTest(unittest.TestCase):
    def test_bars_are_the_recorded_ratios_on_a_scale_per_metric(self) -> None:
        tools = conversion(record())
        markup = site_home.bench(site_home.bench_data(DATA))
        axes = {m: float(top) for m, top in re.findall(r'class="wl-ax num" aria-hidden="true" data-m="([a-z]+)" data-top="([0-9.]+)"', markup)}
        self.assertEqual(sorted(axes), ["rss", "time"])
        buttons = re.findall(r'<span>([a-z-]+)</span><span class="num" data-r>([0-9.,]+)×</span><i class="wl-v" aria-hidden="true" style="--r:([0-9.]+);', markup)
        self.assertEqual([slug for slug, _, _ in buttons], list(tools))
        for slug, shown, share in buttons:
            with self.subTest(slug=slug):
                ratio = tools[slug]["pandoc"]["median_ms"] / tools[slug]["weavon"]["median_ms"]
                self.assertEqual(shown, f"{ratio:.1f}")
                self.assertAlmostEqual(float(share) * axes["time"], round(ratio, 1), delta=0.01)
        for metric, key in (("time", "median_ms"), ("rss", "peak_memory_mib")):
            with self.subTest(metric=metric):
                largest = max(t["pandoc"][key] / t["weavon"][key] for t in tools.values())
                scale = ticks(markup, "wl-ax", f' data-m="{metric}" data-top="[0-9.]+"' + ("" if metric == "time" else " hidden"))
                self.assertEqual(scale[0], (0.0, "0"))
                self.assertEqual(scale[-1][1], f"{axes[metric]:g}×")
                self.assertGreaterEqual(axes[metric], round(largest, 1))


class ReleaseSectionTest(unittest.TestCase):
    def test_heading_and_dock_name_the_current_release(self) -> None:
        release = f"v{D.WEAVON_VERSION}"
        markup = site_home.v03_section(FACTS, site_home.release_cases(DATA))
        self.assertIn(f'<h2 class="h2" id="v03-h">{release}</h2>', markup)
        dock = site_home.home_extras()
        self.assertIn(f'<a href="#v03" data-sec="v03" aria-label="{release}">', dock)
        self.assertIn(f'<span class="lbl">{release}</span>', dock)


class ExamplesTest(unittest.TestCase):
    def test_each_change_has_a_command(self) -> None:
        markup = site_home.v03_section(FACTS, site_home.release_cases(DATA))
        folds = re.findall(r'<details class="fold">.*?</details>', markup, re.DOTALL)
        self.assertEqual(len(folds), len(D.V03_HIGHLIGHTS))
        for fold in folds:
            self.assertRegex(fold, r'<pre class="v3-ex"><span class="ps" aria-hidden="true">\$ </span><kbd>[^<]+</kbd>')

    def test_overview_uses_measured_versions_and_results(self) -> None:
        raw = record()
        with mock.patch.object(D, "WEAVON_VERSION", "9.9.9"), mock.patch.object(D, "PANDOC_VERSION", "8.8"):
            data = build_site.benchmarks_json()
            markup = site_home.home_main(FACTS, data)
        self.assertEqual(D.MEASURED_VERSION, raw["weavon"]["version"].split()[1])
        published = json.loads((D.ROOT / "site" / "data" / f"benchmarks-{D.MEASURED_VERSION}.json").read_text(encoding="utf-8"))
        race = json.loads(unescape(re.search(r'data-bench="([^"]+)"', markup)[1]))
        for tool in race["tools"]:
            key = tool["n"]
            version = raw["tools"][key]["version"].split()[1]
            self.assertEqual(tool["v"], version)
            self.assertEqual(published[key + "Version"], version)
            self.assertIn(f"{key.title()} {version}", markup.split('class="bench-date num">')[1].split("</span>")[0])
        self.assertEqual(len(race["cases"]), len(published["wallTime"]["rows"]))
        for case, row in zip(race["cases"], published["wallTime"]["rows"], strict=True):
            self.assertEqual(case["r"], [[row[key + "Ms"], row[key + "PeakRssMiB"]] for key in ("weavon", "pandoc")])
            self.assertEqual(case["x"], row["speedup"])
        sizes = {item["key"]: item["bytes"] for item in published["binarySize"]}
        self.assertEqual(race["size"], [round(sizes[key] / 1e6, 2) for key in ("weavon", "pandoc")])
        self.assertIn(f'{FACTS["deliberate_units"]} intentional differences', markup)


if __name__ == "__main__":
    unittest.main()
