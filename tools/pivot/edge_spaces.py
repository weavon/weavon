#!/usr/bin/env python3
"""Compare Weavon and Pandoc text writers on blocks with edge spaces and breaks."""

import argparse
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

UUID_RE = re.compile(
    rb'"id": "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}"'
)

ROOT = Path(__file__).resolve().parents[2]
API_VERSION = [1, 23, 1, 2]
EMPTY_ATTR = ["", [], []]
BINARY_FORMATS = {
    "chunkedhtml",
    "docx",
    "epub",
    "epub2",
    "epub3",
    "odt",
    "pdf",
    "pptx",
}


def node(tag, content=None):
    if content is None:
        return {"t": tag}
    return {"t": tag, "c": content}


def str_node(text):
    return node("Str", text)


def make_table(caption_blocks, head_blocks, body_blocks):
    cell_head = [EMPTY_ATTR, node("AlignDefault"), 1, 1, head_blocks]
    cell_body = [EMPTY_ATTR, node("AlignDefault"), 1, 1, body_blocks]
    return node(
        "Table",
        [
            EMPTY_ATTR,
            [None, caption_blocks],
            [[node("AlignDefault"), node("ColWidthDefault")]],
            [EMPTY_ATTR, [[EMPTY_ATTR, [cell_head]]]],
            [[EMPTY_ATTR, 0, [], [[EMPTY_ATTR, [cell_body]]]]],
            [EMPTY_ATTR, []],
        ],
    )


def make_figure(caption_blocks):
    img = node("Image", [EMPTY_ATTR, [str_node("alt")], ["a.png", ""]])
    return node("Figure", [EMPTY_ATTR, [None, caption_blocks], [node("Plain", [img])]])


def make_blocks(kind, inlines):
    if kind == "plain":
        return [node("Plain", inlines)]
    if kind == "para":
        return [node("Para", inlines)]
    if kind == "bullet_plain":
        return [node("BulletList", [[node("Plain", inlines)]])]
    if kind == "bullet_para":
        return [node("BulletList", [[node("Para", inlines)]])]
    if kind == "ordered_plain":
        return [
            node(
                "OrderedList",
                [[1, node("Decimal"), node("Period")], [[node("Plain", inlines)]]],
            )
        ]
    if kind == "header":
        return [node("Header", [1, ["h", [], []], inlines])]
    if kind == "table_head_plain":
        return [make_table([], [node("Plain", inlines)], [node("Plain", [str_node("b")])])]
    if kind == "table_body_para":
        return [make_table([], [node("Plain", [str_node("h")])], [node("Para", inlines)])]
    if kind == "table_caption":
        return [
            make_table(
                [node("Plain", inlines)],
                [node("Plain", [str_node("h")])],
                [node("Plain", [str_node("b")])],
            )
        ]
    if kind == "figure_caption":
        return [make_figure([node("Plain", inlines)])]
    if kind == "def_term":
        return [node("DefinitionList", [[inlines, [[node("Plain", [str_node("d")])]]]])]
    if kind == "def_body":
        return [node("DefinitionList", [[[str_node("t")], [[node("Plain", inlines)]]]])]
    if kind == "line_block_first":
        return [node("LineBlock", [inlines, [str_node("b")]])]
    if kind == "line_block_last":
        return [node("LineBlock", [[str_node("a")], inlines])]
    if kind == "blockquote_para":
        return [node("BlockQuote", [node("Para", inlines)])]
    raise ValueError(f"unknown block kind: {kind}")


BLOCK_KINDS = [
    "plain",
    "para",
    "bullet_plain",
    "bullet_para",
    "ordered_plain",
    "header",
    "table_head_plain",
    "table_body_para",
    "table_caption",
    "figure_caption",
    "def_term",
    "def_body",
    "line_block_first",
    "line_block_last",
    "blockquote_para",
]

EDGE_KINDS = [
    ("space", node("Space")),
    ("softbreak", node("SoftBreak")),
    ("linebreak", node("LineBreak")),
]


def build_cases():
    cases = []
    # Exact checkbox repro from org reader.
    checkbox_doc = {
        "pandoc-api-version": API_VERSION,
        "meta": {},
        "blocks": [node("BulletList", [[node("Plain", [str_node("\u2610"), node("Space")])]])],
    }
    cases.append(("checkbox_bullet_end_space", json.dumps(checkbox_doc, ensure_ascii=False).encode()))

    for block_kind in BLOCK_KINDS:
        for edge_name, edge_node in EDGE_KINDS:
            for pos, inlines in [
                ("start", [edge_node, str_node("x")]),
                ("end", [str_node("x"), edge_node]),
            ]:
                doc = {
                    "pandoc-api-version": API_VERSION,
                    "meta": {},
                    "blocks": make_blocks(block_kind, inlines),
                }
                name = f"{block_kind}__{pos}_{edge_name}"
                payload = json.dumps(doc, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
                cases.append((name, payload))
    return cases


def list_formats(binary):
    res = subprocess.run(
        [str(binary), "--list-output-formats"],
        capture_output=True,
        text=True,
        check=True,
    )
    return [line.strip() for line in res.stdout.splitlines() if line.strip()]


def run_conv(binary, fmt, payload, timeout=15):
    res = subprocess.run(
        [str(binary), "-f", "json", "-t", fmt],
        input=payload,
        capture_output=True,
        timeout=timeout,
    )
    return res.returncode, res.stdout, res.stderr


def normalize_output(fmt, data):
    if fmt == "ipynb":
        return UUID_RE.sub(b'"id": "<uuid>"', data)
    return data


def check_writer(weavon, oracle, fmt, cases):
    diffs = []
    for name, payload in cases:
        o_rc, o_out, o_err = run_conv(oracle, fmt, payload)
        w_rc, w_out, w_err = run_conv(weavon, fmt, payload)
        if o_rc != w_rc or normalize_output(fmt, o_out) != normalize_output(fmt, w_out):
            diffs.append((name, o_rc, o_out, o_err, w_rc, w_out, w_err))
    return fmt, diffs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--weavon",
        type=Path,
        default=Path(os.environ.get("WEAVON_BIN", ROOT / "target/debug/weavon")),
    )
    parser.add_argument(
        "--oracle",
        type=Path,
        default=Path(os.environ.get("WEAVON_ORACLE_PANDOC", "")),
    )
    parser.add_argument("--writers", help="Comma-separated list of writers to check.")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--show-diffs", action="store_true")
    parser.add_argument("--max-diffs", type=int, default=50)
    args = parser.parse_args()

    if not args.oracle or not args.oracle.exists():
        parser.error("set WEAVON_ORACLE_PANDOC or pass --oracle")
    if not args.weavon.exists():
        parser.error(f"weavon binary not found: {args.weavon}")

    weavon_fmts = set(list_formats(args.weavon))
    oracle_fmts = set(list_formats(args.oracle))

    if args.writers:
        selected = [w.strip() for w in args.writers.split(",") if w.strip()]
    else:
        selected = sorted((weavon_fmts & oracle_fmts) - BINARY_FORMATS)

    cases = build_cases()
    print(f"Checking {len(selected)} writers x {len(cases)} cases = {len(selected) * len(cases)} pairs", file=sys.stderr)

    results = []
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        futures = [pool.submit(check_writer, args.weavon, args.oracle, fmt, cases) for fmt in selected]
        for fut in futures:
            results.append(fut.result())

    results.sort(key=lambda r: r[0])
    total_diffs = 0
    differing_writers = 0
    print(f"{'Writer':<24} {'Diffs':>6} {'Total':>6}")
    print("-" * 38)
    for fmt, diffs in results:
        total_diffs += len(diffs)
        if diffs:
            differing_writers += 1
        if diffs or args.writers:
            print(f"{fmt:<24} {len(diffs):>6} {len(cases):>6}")
    print("-" * 38)
    print(f"{'TOTAL':<24} {total_diffs:>6} {len(selected) * len(cases):>6}  ({differing_writers}/{len(selected)} writers differ)")

    if args.show_diffs and total_diffs:
        print()
        for fmt, diffs in results:
            if not diffs:
                continue
            print(f"=== {fmt} ({len(diffs)} diffs) ===")
            for item in diffs[: args.max_diffs]:
                name, o_rc, o_out, o_err, w_rc, w_out, w_err = item
                print(f"  [{name}] rc oracle={o_rc} weavon={w_rc}")
                print(f"    oracle: {o_out!r}")
                print(f"    weavon: {w_out!r}")
                if o_err:
                    print(f"    o_err:  {o_err!r}")
                if w_err:
                    print(f"    w_err:  {w_err!r}")
            if len(diffs) > args.max_diffs:
                print(f"  ... ({len(diffs) - args.max_diffs} more omitted)")

    return 1 if total_diffs else 0


if __name__ == "__main__":
    sys.exit(main())
