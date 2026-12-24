#!/usr/bin/env python3
"""Builds the compact compressed Liang/Knuth hyphenation table for weavon-typeset.

Fetches strictly permissive hyphenation patterns from `hyphenation/tex-hyphen`
at a pinned commit, verifies each file's licence header, front-codes and
zlib-compresses each language independently, and writes:
  - crates/weavon-typeset/src/hyphen_data/patterns.bin
  - third_party/licences/tex-hyphen.txt
"""

from __future__ import annotations

import hashlib
import pathlib
import struct
import urllib.request
import zlib

COMMIT = "5684c0f51c0b81133db2efbe60a408b4155a3ff5"
BASE_URL = (
    f"https://raw.githubusercontent.com/hyphenation/tex-hyphen/{COMMIT}"
    "/hyph-utf8/tex/generic/hyph-utf8/patterns"
)

# Every entry has been audited for a strictly permissive licence compatible
# with Weavon's `MIT OR Apache-2.0` licence (NO GPL/LGPL/MPL/LPPL-only data).
LANGUAGES: list[tuple[str, str, int, int, str]] = [
    ("en-us", "hyph-en-us", 2, 3, "All-permissive (Kuiken / Knuth)"),
    ("en-gb", "hyph-en-gb", 2, 3, "MIT"),
    ("de", "hyph-de-1996", 2, 2, "MIT"),
    ("fr", "hyph-fr", 2, 2, "MIT"),
    ("es", "hyph-es", 2, 2, "MIT/X11"),
    ("it", "hyph-it", 2, 2, "MIT (dual LPPL-1.3+ OR MIT)"),
    ("pt", "hyph-pt", 2, 3, "BSD-3-Clause"),
    ("nl", "hyph-nl", 2, 2, "MIT"),
    ("pl", "hyph-pl", 2, 2, "MIT (dual MIT OR TeX PD)"),
    ("da", "hyph-da", 2, 2, "MIT (dual LPPL-1.3+ OR MIT)"),
    ("la", "hyph-la", 2, 2, "MIT (dual MIT OR LPPL)"),
]


def fetch(url: str, optional: bool = False) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": "weavon-hyphen-builder"})
    try:
        with urllib.request.urlopen(req, timeout=20) as resp:
            return resp.read()
    except Exception:
        if optional:
            return b""
        raise


def extract_licence_header(tex_source: str) -> str:
    lines: list[str] = []
    for line in tex_source.splitlines():
        if line.startswith("% "):
            lines.append(line[2:])
        elif line == "%":
            lines.append("")
        elif line.startswith("%"):
            lines.append(line[1:])
        elif lines:
            break
    out: list[str] = []
    keep = False
    for line in lines:
        if line.startswith("==="):
            break
        lower = line.lower()
        is_top_key = bool(line) and not line.startswith(" ") and ":" in line
        if is_top_key:
            keep = any(
                lower.startswith(prefix)
                for prefix in ("title:", "copyright:", "licence:", "authors:")
            )
        if keep:
            out.append(line.rstrip())
    return "\n".join(out).strip()


def encode_language(patterns: list[str], exceptions: list[str]) -> bytes:
    pats = sorted({p.strip() for p in patterns if p.strip()})
    excs = sorted({e.strip() for e in exceptions if e.strip()})
    buf = bytearray()
    prev = b""
    for pat in pats:
        raw = pat.encode("utf-8")
        lcp = 0
        limit = min(len(prev), len(raw), 254)
        while lcp < limit and prev[lcp] == raw[lcp]:
            lcp += 1
        buf.append(lcp)
        buf.extend(raw[lcp:])
        buf.append(0)
        prev = raw
    buf.append(255)
    for exc in excs:
        buf.extend(exc.encode("utf-8"))
        buf.append(0)
    return zlib.compress(bytes(buf), level=9)


def main() -> None:
    repo_root = pathlib.Path(__file__).resolve().parents[3]
    out_bin = (
        repo_root
        / "crates"
        / "weavon-typeset"
        / "src"
        / "hyphen_data"
        / "patterns.bin"
    )
    out_bin.parent.mkdir(parents=True, exist_ok=True)
    out_lic = repo_root / "third_party" / "licences" / "tex-hyphen.txt"

    payloads: list[tuple[str, int, int, bytes]] = []
    licence_sections: list[str] = [
        "TeX Hyphenation Patterns (hyphenation/tex-hyphen)",
        f"Source repository: https://github.com/hyphenation/tex-hyphen",
        f"Pinned commit: {COMMIT}",
        "",
        "Only strictly permissive pattern files (MIT, BSD-3-Clause, or Kuiken/Knuth",
        "all-permissive notice) are included in Weavon. Where an upstream file is",
        "dual-licensed, Weavon elects the MIT licence option.",
        "",
    ]

    for code, stem, left_min, right_min, summary in LANGUAGES:
        pat_bytes = fetch(f"{BASE_URL}/txt/{stem}.pat.txt")
        hyp_bytes = fetch(f"{BASE_URL}/txt/{stem}.hyp.txt", optional=True)
        tex_bytes = fetch(f"{BASE_URL}/tex/{stem}.tex")

        tex_text = tex_bytes.decode("utf-8")
        # Sanity-verify permissive notice exists in upstream header.
        lower_tex = tex_text[:6000].lower()
        assert any(
            marker in lower_tex
            for marker in (
                "permission is hereby granted",
                "name: mit",
                "bsd 3-clause",
                "without royalty provided the copyright",
            )
        ), f"Licence check failed for {stem}"

        pats = pat_bytes.decode("utf-8").splitlines()
        hyps = hyp_bytes.decode("utf-8").splitlines() if hyp_bytes else []
        blob = encode_language(pats, hyps)
        payloads.append((code, left_min, right_min, blob))

        pat_sha = hashlib.sha256(pat_bytes).hexdigest()[:16]
        print(
            f"{code:6s} ({stem:12s}): {len(pats):5d} pats, {len(hyps):3d} hyps, "
            f"{len(blob):6d} B zlib9 [{summary}] sha256:{pat_sha}"
        )

        licence_sections.append("=" * 72)
        licence_sections.append(f"Language: {code} ({stem}.tex) — Elected licence: {summary}")
        licence_sections.append("-" * 72)
        licence_sections.append(extract_licence_header(tex_text))
        licence_sections.append("")

    # Assemble single indexed binary:
    # Header: "WVHY" (4) + version (1) + count (1) + reserved (2) = 8 bytes
    # Table: count * 20 bytes: code[8] + left_min(1) + right_min(1) + pad(2) + offset(4) + len(4)
    header_size = 8 + len(payloads) * 20
    offset = header_size
    table = bytearray()
    body = bytearray()
    for code, left_min, right_min, blob in payloads:
        code_bytes = code.encode("ascii")
        assert len(code_bytes) <= 8
        padded = code_bytes + b"\0" * (8 - len(code_bytes))
        table.extend(
            struct.pack("<8sBBHII", padded, left_min, right_min, 0, offset, len(blob))
        )
        body.extend(blob)
        offset += len(blob)

    binary = struct.pack("<4sBBH", b"WVHY", 1, len(payloads), 0) + bytes(table) + bytes(body)
    out_bin.write_bytes(binary)
    out_lic.write_text("\n".join(licence_sections), encoding="utf-8")
    print(f"\nWrote {out_bin} ({len(binary)} bytes, {len(binary)/1024:.1f} KiB)")
    print(f"Wrote {out_lic} ({out_lic.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
