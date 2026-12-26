#!/usr/bin/env python3
"""Reproducible Lua filter walk benchmark comparing Weavon against Pandoc.

Generates four 30,000-node test documents (wide flat paragraphs and deep Div
chains at depths 30, 60, and 120) and three Lua filters (noop, rebuild, mut),
verifies exact stdout byte equality between Pandoc and Weavon on every filter,
and reports paired walk-only deltas (`t_filter - t_none`) with min, median,
max, IQR, and standard deviation across interleaved rounds.
"""

from __future__ import annotations

import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools"))
import paths as repo_paths  # noqa: E402

PANDOC_API_VERSION = [1, 23, 1, 2]

FILTERS: dict[str, str] = {
    "noop": "function Str(s) end\n",
    "rebuild": (
        "function Str(s) return pandoc.Str(s.text) end\n"
        "function Div(d) return d end\n"
    ),
    "mut": (
        "function Str(s) s.text = s.text .. '!'; return s end\n"
        "function Div(d) d.classes:insert('k'); return d end\n"
    ),
}

DOC_SHAPES: list[tuple[str, str, int, int]] = [
    ("wide-30k", "wide", 1000, 15),
    ("deep-30k-d30", "deep", 937, 30),
    ("deep-30k-d60", "deep", 483, 60),
    ("deep-30k-d120", "deep", 245, 120),
]


def make_json_doc(kind: str, chains: int, param: int) -> bytes:
    if kind == "wide":
        inlines: list[dict[str, object]] = []
        for idx in range(param):
            if idx > 0:
                inlines.append({"t": "Space"})
            inlines.append({"t": "Str", "c": f"w{idx}"})
        para = {"t": "Para", "c": inlines}
        blocks = [para for _ in range(chains)]
    else:
        node: dict[str, object] = {"t": "Para", "c": [{"t": "Str", "c": "x"}]}
        for _ in range(param):
            node = {"t": "Div", "c": [["", [], []], [node]]}
        blocks = [node for _ in range(chains)]
    doc = {
        "pandoc-api-version": PANDOC_API_VERSION,
        "meta": {},
        "blocks": blocks,
    }
    return (json.dumps(doc, separators=(",", ":")) + "\n").encode("utf-8")


def make_native_doc(kind: str, chains: int, param: int) -> bytes:
    if kind == "wide":
        parts = []
        for idx in range(param):
            if idx > 0:
                parts.append("Space")
            parts.append(f'Str "w{idx}"')
        line = "Para [ " + " , ".join(parts) + " ]"
    else:
        node = 'Para [ Str "x" ]'
        for _ in range(param):
            node = f'Div ( "" , [] , [] ) [ {node} ]'
        line = node
    lines = [f"[ {line}"] + [f", {line}" for _ in range(chains - 1)] + ["]\n"]
    return "\n".join(lines).encode("utf-8")


def run_once(cmd: list[str], capture_stdout: bool) -> tuple[float, bytes]:
    start = time.perf_counter()
    proc = subprocess.run(
        cmd,
        stdout=subprocess.PIPE if capture_stdout else subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        check=False,
    )
    elapsed = time.perf_counter() - start
    if proc.returncode != 0:
        err = proc.stderr.decode("utf-8", errors="replace")[:400]
        raise RuntimeError(f"command failed ({proc.returncode}): {' '.join(cmd)}\n{err}")
    return elapsed, proc.stdout if capture_stdout else b""


def iqr(values: list[float]) -> float:
    if len(values) < 4:
        return max(values) - min(values)
    q = statistics.quantiles(values, n=4)
    return q[2] - q[0]


def fmt_stats(values_ms: list[float]) -> str:
    med = statistics.median(values_ms)
    sd = statistics.stdev(values_ms) if len(values_ms) > 1 else 0.0
    return (
        f"med={med:6.1f}ms "
        f"(min={min(values_ms):5.1f} max={max(values_ms):5.1f} "
        f"iqr={iqr(values_ms):4.1f} sd={sd:4.1f})"
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--weavon",
        default=str(repo_paths.cargo_binary("weavon", "release", root=ROOT)),
        help="Path to the weavon release binary.",
    )
    parser.add_argument(
        "--pandoc",
        default=os.environ.get("WEAVON_ORACLE_PANDOC", "pandoc"),
        help="Path to the Pandoc 3.15 binary.",
    )
    parser.add_argument(
        "--format",
        choices=("json", "native"),
        default="json",
        help="Input and output format (default: json, to minimize reader/writer noise).",
    )
    parser.add_argument(
        "--runs",
        type=int,
        default=10,
        help="Number of measured interleaved rounds per document (default: 10).",
    )
    parser.add_argument(
        "--warmup",
        type=int,
        default=1,
        help="Number of discarded warmup rounds per document (default: 1).",
    )
    args = parser.parse_args()

    weavon_bin = str(Path(args.weavon).resolve())
    pandoc_bin = str(Path(args.pandoc).resolve()) if os.path.sep in args.pandoc else args.pandoc
    if args.runs < 1:
        sys.exit("--runs must be >= 1")

    with tempfile.TemporaryDirectory(prefix="weavon-bench-walk-") as tmp:
        tmp_dir = Path(tmp)
        filter_paths: dict[str, str] = {}
        for name, code in FILTERS.items():
            path = tmp_dir / f"{name}.lua"
            path.write_text(code, encoding="utf-8")
            filter_paths[name] = str(path)

        print(
            f"# format={args.format} runs={args.runs} warmup={args.warmup} "
            f"pandoc={pandoc_bin} weavon={weavon_bin}",
            flush=True,
        )

        programs = [
            ("pandoc", [pandoc_bin, "-f", args.format, "-t", args.format]),
            ("weavon", [weavon_bin, "--compat=pandoc-3.15", "-f", args.format, "-t", args.format]),
        ]

        for doc_name, kind, chains, param in DOC_SHAPES:
            doc_path = tmp_dir / f"{doc_name}.{args.format}"
            if args.format == "json":
                doc_path.write_bytes(make_json_doc(kind, chains, param))
            else:
                doc_path.write_bytes(make_native_doc(kind, chains, param))

            # Byte-equality check across baseline and all filters before timing.
            for flt in ("none", *FILTERS.keys()):
                extra = [] if flt == "none" else ["--lua-filter", filter_paths[flt]]
                outputs: dict[str, bytes] = {}
                for prog_name, base_cmd in programs:
                    _, out = run_once(base_cmd + extra + [str(doc_path)], capture_stdout=True)
                    outputs[prog_name] = out
                if outputs["pandoc"] != outputs["weavon"]:
                    raise RuntimeError(
                        f"output mismatch on {doc_name}/{flt}: "
                        f"pandoc={len(outputs['pandoc'])}B vs weavon={len(outputs['weavon'])}B"
                    )

            none_ms: dict[str, list[float]] = {"pandoc": [], "weavon": []}
            deltas_ms: dict[str, dict[str, list[float]]] = {
                flt: {"pandoc": [], "weavon": []} for flt in FILTERS
            }

            total_rounds = args.warmup + args.runs
            for r in range(total_rounds):
                order = programs if (r % 2 == 0) else list(reversed(programs))
                for prog_name, base_cmd in order:
                    t_none, _ = run_once(base_cmd + [str(doc_path)], capture_stdout=False)
                    if r >= args.warmup:
                        none_ms[prog_name].append(t_none * 1000.0)
                    for flt, flt_path in filter_paths.items():
                        t_flt, _ = run_once(
                            base_cmd + ["--lua-filter", flt_path, str(doc_path)],
                            capture_stdout=False,
                        )
                        if r >= args.warmup:
                            deltas_ms[flt][prog_name].append((t_flt - t_none) * 1000.0)

            p_base = statistics.median(none_ms["pandoc"])
            w_base = statistics.median(none_ms["weavon"])
            print(
                f"{doc_name:14} baseline none    "
                f"pandoc med={p_base:6.1f}ms | weavon med={w_base:6.1f}ms | bytes=EQUAL",
                flush=True,
            )
            for flt in FILTERS:
                p_vals = deltas_ms[flt]["pandoc"]
                w_vals = deltas_ms[flt]["weavon"]
                p_med = statistics.median(p_vals)
                w_med = statistics.median(w_vals)
                speedup = (p_med / w_med) if w_med > 0 else float("inf")
                print(
                    f"{doc_name:14} walk {flt:10} "
                    f"pandoc {fmt_stats(p_vals)} | "
                    f"weavon {fmt_stats(w_vals)} | "
                    f"walk_speedup={speedup:5.2f}x",
                    flush=True,
                )

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
