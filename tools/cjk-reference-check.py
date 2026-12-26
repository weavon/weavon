#!/usr/bin/env python3
"""Compare Weavon CJK PDF layout against a Tectonic (XeTeX + xeCJK) reference.

Covers six layout properties from the CJK verification suite:
  Item 1   Ruby overhang onto kana (up to 0.5 * ruby size) and not onto kanji
  Item 2   Constant line pitch across lines with ruby and emphasis marks
  Item 3   Even CJK justification without extra holes after punctuation
  Item 4   Latin hyphenation inside CJK paragraphs and no bare mid-digit breaks
  Item 5   Korean word-space-first justification with bounded syllable spacing
  Item 10  Avoidance of a 1-character CJK widow on the final line of a paragraph

Why this is a documented local command rather than a GitHub Actions CI job:
  1. Generating the LaTeX reference requires the Pandoc 3.15 oracle binary,
     which is GPL-2.0+ and is excluded from the public CI runners.
  2. Tectonic downloads TeX Live bundle files over the network on demand,
     which would couple CI pass/fail status to external TeX bundle mirrors.

Usage:
  . .local/env.sh
  uv run --with pdfminer.six python3 tools/cjk-reference-check.py
  uv run --with pdfminer.six python3 tools/cjk-reference-check.py --download-tectonic
"""

from __future__ import annotations

import argparse
import hashlib
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

from paths import cargo_binary

try:
    from pdfminer.high_level import extract_pages
    from pdfminer.layout import LTChar, LTComponent
except ImportError:
    sys.stderr.write(
        "error: pdfminer.six is required.\n"
        "Run with: uv run --with pdfminer.six python3 tools/cjk-reference-check.py\n"
    )
    sys.exit(2)


TECTONIC_VERSION = "0.17.0"
TECTONIC_ASSETS: dict[tuple[str, str], tuple[str, str]] = {
    ("Darwin", "arm64"): (
        "https://github.com/tectonic-typesetting/tectonic/releases/download/"
        "tectonic%400.17.0/tectonic-0.17.0-aarch64-apple-darwin.tar.gz",
        "a3f1cac7c5678f01661a92212f58480ae3b0634115d880dbc59e2953ded45667",
    ),
    ("Darwin", "x86_64"): (
        "https://github.com/tectonic-typesetting/tectonic/releases/download/"
        "tectonic%400.17.0/tectonic-0.17.0-x86_64-apple-darwin.tar.gz",
        "7c90ef5b6ddb1eb1937e4337add5237b79338e4b9676459fa91187d24d6cdf80",
    ),
    ("Linux", "x86_64"): (
        "https://github.com/tectonic-typesetting/tectonic/releases/download/"
        "tectonic%400.17.0/tectonic-0.17.0-x86_64-unknown-linux-gnu.tar.gz",
        "1a715688baf591e650c8aeb160ae934e181685eecbb38b317de30b269ac5d606",
    ),
    ("Linux", "aarch64"): (
        "https://github.com/tectonic-typesetting/tectonic/releases/download/"
        "tectonic%400.17.0/tectonic-0.17.0-aarch64-unknown-linux-musl.tar.gz",
        "b10954a95404f3ab2328d2fa59a5ebab8e657f893fab096f98be8db7c0c979b8",
    ),
}


def cjk_font_name(lang: str) -> str:
    """Pick an installed system CJK font family name for Tectonic xeCJK."""
    if platform.system() == "Darwin":
        return {
            "ja": "Hiragino Sans",
            "zh-CN": "Songti SC",
            "zh-TW": "Songti TC",
            "ko": "AppleGothic",
        }[lang]
    return {
        "ja": "Noto Sans CJK JP",
        "zh-CN": "Noto Serif CJK SC",
        "zh-TW": "Noto Serif CJK TC",
        "ko": "Noto Sans CJK KR",
    }[lang]


def is_cjk_ideograph(ch: str) -> bool:
    if len(ch) != 1:
        return False
    cp = ord(ch)
    return 0x4E00 <= cp <= 0x9FFF or 0x3400 <= cp <= 0x4DBF


def is_kana(ch: str) -> bool:
    if len(ch) != 1:
        return False
    cp = ord(ch)
    return 0x3040 <= cp <= 0x30FF


def is_hangul(ch: str) -> bool:
    if len(ch) != 1:
        return False
    cp = ord(ch)
    return 0xAC00 <= cp <= 0xD7AF


def is_cjk_body_char(ch: str) -> bool:
    return is_cjk_ideograph(ch) or is_kana(ch) or is_hangul(ch)


def walk_chars(obj: object) -> list[LTChar]:
    out: list[LTChar] = []
    if isinstance(obj, LTChar):
        out.append(obj)
    elif hasattr(obj, "__iter__"):
        for child in obj:  # type: ignore[union-attr]
            if isinstance(child, LTComponent):
                out.extend(walk_chars(child))
    return out


def extract_body_lines(pdf_path: Path, min_size: float = 7.5) -> list[tuple[float, list[LTChar]]]:
    """Group page 1 body glyphs into lines sorted top-to-bottom, left-to-right."""
    pages = list(extract_pages(str(pdf_path)))
    if not pages:
        return []
    chars = [
        c
        for c in walk_chars(pages[0])
        if c.size >= min_size and c.y0 >= 72.0 and c.get_text() != "\n"
    ]
    chars.sort(key=lambda c: (-round(c.y0, 1), c.x0))
    lines: list[tuple[float, list[LTChar]]] = []
    for ch in chars:
        if not lines or abs(lines[-1][0] - ch.y0) > 2.5:
            lines.append((ch.y0, [ch]))
        else:
            lines[-1][1].append(ch)
    result: list[tuple[float, list[LTChar]]] = []
    for _y, grp in lines:
        grp.sort(key=lambda c: c.x0)
        med_y = statistics.median(c.y0 for c in grp)
        result.append((med_y, grp))
    result.sort(key=lambda item: -item[0])
    return result


def ensure_tectonic(explicit: str | None, download: bool) -> Path:
    if explicit:
        p = Path(explicit)
        if not p.is_file():
            raise FileNotFoundError(f"tectonic binary not found: {p}")
        return p
    found = shutil.which("tectonic")
    if found:
        return Path(found)
    cache_bin = Path.home() / ".cache" / "weavon-cjk-ref" / f"tectonic-{TECTONIC_VERSION}"
    if cache_bin.is_file():
        return cache_bin
    if not download:
        raise FileNotFoundError(
            "tectonic not found on PATH; pass --tectonic PATH or --download-tectonic"
        )
    key = (platform.system(), platform.machine())
    if key not in TECTONIC_ASSETS:
        raise RuntimeError(f"unsupported platform for --download-tectonic: {key}")
    url, expected_sha = TECTONIC_ASSETS[key]
    cache_bin.parent.mkdir(parents=True, exist_ok=True)
    archive_path = cache_bin.parent / Path(url).name
    print(f"Downloading Tectonic {TECTONIC_VERSION} from {url} ...")
    urllib.request.urlretrieve(url, archive_path)
    actual_sha = hashlib.sha256(archive_path.read_bytes()).hexdigest()
    if actual_sha != expected_sha:
        archive_path.unlink(missing_ok=True)
        raise RuntimeError(
            f"SHA-256 mismatch for {archive_path.name}: expected {expected_sha}, got {actual_sha}"
        )
    with tarfile.open(archive_path, "r:gz") as tf:
        member = next((m for m in tf.getmembers() if m.name.endswith("tectonic")), None)
        if member is None:
            raise RuntimeError("tectonic binary missing inside archive")
        data = tf.extractfile(member)
        if data is None:
            raise RuntimeError("failed to extract tectonic binary")
        cache_bin.write_bytes(data.read())
    cache_bin.chmod(0o755)
    archive_path.unlink(missing_ok=True)
    return cache_bin


def resolve_weavon(explicit: str | None) -> Path:
    if explicit:
        p = Path(explicit)
        if not p.is_file():
            raise FileNotFoundError(f"weavon binary not found: {p}")
        return p
    for profile in ("release", "debug"):
        cand = cargo_binary("weavon", profile)
        if cand.is_file():
            return cand
    found = shutil.which("weavon")
    if found:
        return Path(found)
    raise FileNotFoundError("weavon binary not found; build it or pass --weavon PATH")


def resolve_pandoc(explicit: str | None) -> Path:
    if explicit:
        p = Path(explicit)
        if not p.is_file():
            raise FileNotFoundError(f"pandoc binary not found: {p}")
        return p
    env_p = os.environ.get("WEAVON_ORACLE_PANDOC")
    if env_p and Path(env_p).is_file():
        return Path(env_p)
    found = shutil.which("pandoc")
    if found:
        return Path(found)
    raise FileNotFoundError(
        "pandoc oracle not found; set WEAVON_ORACLE_PANDOC or pass --pandoc PATH"
    )


def render_pair(
    name: str,
    md_text: str,
    lang: str,
    workdir: Path,
    weavon: Path,
    pandoc: Path,
    tectonic: Path,
    extra_weavon: list[str] | None = None,
    extra_pandoc: list[str] | None = None,
) -> tuple[Path, Path]:
    md_path = workdir / f"{name}.md"
    tex_path = workdir / f"{name}.tex"
    tex_pdf = workdir / f"{name}.tex.pdf"
    weavon_pdf = workdir / f"{name}.weavon.pdf"
    md_path.write_text(md_text, encoding="utf-8")

    # 1. Weavon PDF (Letter, 1in margins, 11pt)
    w_cmd = [
        str(weavon),
        str(md_path),
        "-f",
        "markdown",
        "-t",
        "pdf",
        "-V",
        f"lang={lang}",
        "-V",
        "papersize=letter",
        "-V",
        "fontsize=11pt",
        "-V",
        "geometry:margin=1in",
        *(extra_weavon or []),
        "-o",
        str(weavon_pdf),
    ]
    res = subprocess.run(w_cmd, capture_output=True, text=True)
    if res.returncode != 0:
        raise RuntimeError(f"weavon failed on {name}: {res.stderr}")

    # 2. Pandoc 3.15 -> LaTeX -> Tectonic XeTeX + xeCJK
    p_cmd = [
        str(pandoc),
        str(md_path),
        "-f",
        "markdown",
        "-t",
        "latex",
        "-s",
        "-V",
        "documentclass=article",
        "-V",
        "papersize=letter",
        "-V",
        "fontsize=11pt",
        "-V",
        "geometry:margin=1in",
        "-V",
        f"CJKmainfont={cjk_font_name(lang)}",
        "-V",
        "CJKoptions=Scale=1",
        *(extra_pandoc or []),
        "-o",
        str(tex_path),
    ]
    res = subprocess.run(p_cmd, capture_output=True, text=True)
    if res.returncode != 0:
        raise RuntimeError(f"pandoc failed on {name}: {res.stderr}")

    t_cmd = [
        str(tectonic),
        "-X",
        "compile",
        str(tex_path),
        "--outdir",
        str(workdir),
    ]
    res = subprocess.run(t_cmd, capture_output=True, text=True)
    if res.returncode != 0:
        raise RuntimeError(f"tectonic failed on {name}: {res.stderr}")
    raw_pdf = workdir / f"{name}.pdf"
    if not raw_pdf.is_file():
        raise RuntimeError(f"tectonic produced no PDF for {name}")
    raw_pdf.replace(tex_pdf)
    return weavon_pdf, tex_pdf


def check_item1_ruby_overhang(workdir: Path, weavon: Path, pandoc: Path, tectonic: Path) -> tuple[bool, str]:
    md = (
        "今日は<ruby>東京<rt>とうきょう</rt></ruby>の天気が良く、散歩に出かけました。"
        "また<ruby>漢<rt>かんじよみ</rt></ruby>の例文と<ruby>漢<rt>かんじよみ</rt></ruby>字の"
        "間隔を比べるための日本語段落です。\n"
    )
    w_pdf, t_pdf = render_pair("item1", md, "ja", workdir, weavon, pandoc, tectonic)
    w_lines = extract_body_lines(w_pdf)
    t_lines = extract_body_lines(t_pdf)

    # Measure Tectonic normal Japanese body step (em-normalized and pt) on line 1.
    t_ratios = [
        (b.x0 - a.x0) / a.size
        for a, b in zip(t_lines[0][1], t_lines[0][1][1:])
        if is_cjk_body_char(a.get_text()) and is_cjk_body_char(b.get_text())
    ]
    t_steps = [
        b.x0 - a.x0
        for a, b in zip(t_lines[0][1], t_lines[0][1][1:])
        if is_cjk_body_char(a.get_text()) and is_cjk_body_char(b.get_text())
    ]
    t_ratio = statistics.median(t_ratios)
    t_step = statistics.median(t_steps)

    # Measure Weavon: 京->の step (overhangs kana), 漢->の step (overhangs kana), 漢->字 step (no overhang onto kanji).
    w_chars = [c for _y, line in w_lines for c in line]
    kyo_no = None
    kyo_no_em = None
    kan_no = None
    kan_ji = None
    for a, b in zip(w_chars, w_chars[1:]):
        pair = a.get_text() + b.get_text()
        if abs(a.y0 - b.y0) > 2.5:
            continue
        if pair == "京の" and kyo_no is None:
            kyo_no = b.x0 - a.x0
            kyo_no_em = kyo_no / a.size
        elif pair == "漢の" and kan_no is None:
            kan_no = b.x0 - a.x0
        elif pair == "漢字" and kan_ji is None:
            kan_ji = b.x0 - a.x0

    ok = (
        kyo_no is not None
        and kyo_no_em is not None
        and kan_no is not None
        and kan_ji is not None
        and abs(kyo_no_em - t_ratio) <= 0.08
        and (kan_ji - kan_no) >= 1.5
    )
    msg = (
        f"weavon 京->の={kyo_no:.2f}pt ({kyo_no_em:.2f}em, tectonic body={t_step:.2f}pt / {t_ratio:.2f}em), "
        f"weavon 漢->の={kan_no:.2f}pt vs 漢->字={kan_ji:.2f}pt"
        if kyo_no is not None and kyo_no_em is not None and kan_no is not None and kan_ji is not None
        else "missing target glyph pairs"
    )
    return ok, msg


def check_item2_line_pitch(workdir: Path, weavon: Path, pandoc: Path, tectonic: Path) -> tuple[bool, str]:
    md = (
        "日本語の組版では行送りを一定に保つことが非常に重要です。"
        "段落の途中でルビや圏点が入っても行間が広がらないように設計します。"
        "たとえば<ruby>東京<rt>とうきょう</rt></ruby>や<ruby>日本語組版<rt>にほんごくみはん</rt></ruby>のような"
        "長いルビを含む行でも行送りは変わりません。"
        "さらに[圏点による強調]{.bouten}を含む行でも基準となる行送りを厳密に維持し、"
        "版面全体のリズムが崩れないように組み上げる必要があります。"
        "最後の行まで一定の行送りが保たれることを確認します。\n"
    )
    w_pdf, t_pdf = render_pair("item2", md, "ja", workdir, weavon, pandoc, tectonic)
    w_lines = extract_body_lines(w_pdf)
    t_lines = extract_body_lines(t_pdf)
    w_dys = [w_lines[i][0] - w_lines[i + 1][0] for i in range(len(w_lines) - 1)]
    t_dys = [t_lines[i][0] - t_lines[i + 1][0] for i in range(len(t_lines) - 1)]
    w_med = statistics.median(w_dys)
    t_med = statistics.median(t_dys)
    w_spread = max(abs(d - w_med) for d in w_dys)
    t_spread = max(abs(d - t_med) for d in t_dys)
    ok = len(w_dys) >= 3 and w_spread <= 0.25 and t_spread <= 0.25
    msg = (
        f"weavon dy={w_med:.2f}pt spread={w_spread:.2f}pt ({len(w_lines)} lines); "
        f"tectonic dy={t_med:.2f}pt spread={t_spread:.2f}pt"
    )
    return ok, msg


def check_item3_punct_holes(workdir: Path, weavon: Path, pandoc: Path, tectonic: Path) -> tuple[bool, str]:
    md = (
        "在现代分布式存储系统中，节点故障、网络分区、磁盘损坏、时钟漂移、"
        "消息重排、副本落后以及元数据不一致等问题经常同时出现，因此系统必须在设计阶段"
        "充分考虑数据持久性、线性一致性、高可用性、故障恢复与容量规划等多个核心目标，"
        "并在实际运行中持续监控各项关键指标以确保服务稳定。\n"
    )
    w_pdf, t_pdf = render_pair("item3", md, "zh-CN", workdir, weavon, pandoc, tectonic)

    def punct_excess(pdf_path: Path) -> tuple[float, float]:
        lines = extract_body_lines(pdf_path)
        punct_gaps: list[float] = []
        han_gaps: list[float] = []
        for _y, grp in lines[:-1]:
            for a, b in zip(grp, grp[1:]):
                step = b.x0 - a.x0
                ca, cb = a.get_text(), b.get_text()
                if ca in "、，。" and is_cjk_ideograph(cb):
                    punct_gaps.append(step - a.size)
                elif is_cjk_ideograph(ca) and is_cjk_ideograph(cb):
                    han_gaps.append(step - a.size)
        med_han = statistics.median(han_gaps) if han_gaps else 0.0
        max_p = max(punct_gaps) if punct_gaps else 0.0
        return max_p, med_han

    w_p, w_h = punct_excess(w_pdf)
    t_p, t_h = punct_excess(t_pdf)
    ok = (w_p - w_h) <= 0.8 and (t_p - t_h) <= 1.2
    msg = (
        f"weavon max_punct_extra={w_p:.2f}pt med_han_extra={w_h:.2f}pt (diff={w_p - w_h:.2f}pt); "
        f"tectonic max_punct_extra={t_p:.2f}pt med_han_extra={t_h:.2f}pt"
    )
    return ok, msg


def check_item4_latin_hyphenation(workdir: Path, weavon: Path, pandoc: Path, tectonic: Path) -> tuple[bool, str]:
    md = (
        "重要：以下資料僅供學術研究參考，不構成任何投資建議。超長識別碼："
        "TaiwanSemiconductorManufacturingCompanyLimitedAdvancedPackagingCoWoS2024Roadmap 不應溢出版面。\n\n"
        "注意：超長識別符測試段落，檢查無斷點識別符 "
        "VeryLongIdentifierWithoutAnyBreakOpportunityThatExceedsTheLineWidthForSureXYZ1234567890 "
        "是否不會在數字中間無連字號斷行。\n"
    )
    w_pdf, t_pdf = render_pair("item4", md, "zh-TW", workdir, weavon, pandoc, tectonic)

    def first_line_han_gap(pdf_path: Path) -> float:
        lines = extract_body_lines(pdf_path)
        gaps = [
            (b.x0 - a.x0) - a.size
            for a, b in zip(lines[0][1], lines[0][1][1:])
            if is_cjk_ideograph(a.get_text()) and is_cjk_ideograph(b.get_text())
        ]
        return statistics.median(gaps) if gaps else 0.0

    w_gap = first_line_han_gap(w_pdf)
    t_gap = first_line_han_gap(t_pdf)
    w_lines_text = ["".join(c.get_text() for c in grp) for _y, grp in extract_body_lines(w_pdf)]
    digits_intact = any("XYZ1234567890" in line for line in w_lines_text)
    ok = w_gap <= 1.5 and digits_intact
    msg = (
        f"weavon line1 med_han_extra={w_gap:.2f}pt (tectonic={t_gap:.2f}pt), "
        f"XYZ1234567890 intact={digits_intact}"
    )
    return ok, msg


def check_item5_korean_spacing(workdir: Path, weavon: Path, pandoc: Path, tectonic: Path) -> tuple[bool, str]:
    md = (
        "한국어 조판에서는 어절 사이의 띄어쓰기 간격이 먼저 조정되어야 하며 "
        "음절 사이가 과도하게 벌어지면 가독성이 크게 떨어집니다. "
        "긴 영문 식별자 Electroencephalographically_Measured_Response_Coefficient 와 함께 "
        "문장이 이어질 때도 한글 음절 간격은 엄격하게 제한되어야 합니다.\n\n"
        "짧은 한글 도입부 다음에 "
        "https://example.org/unbreakable/path/segment/for/testing/underfull/korean/justification/line "
        "주소가 놓여도 앞줄의 한글 음절이 벌어지지 않아야 합니다.\n"
    )
    w_pdf, t_pdf = render_pair("item5", md, "ko", workdir, weavon, pandoc, tectonic)

    # Build the set of intra-word Hangul bigrams from the source text so word
    # spaces (which xeCJK emits as horizontal kerns without a space glyph) are
    # never misclassified as intra-word syllable letter-spacing.
    intra_word_bigrams = {
        a + b
        for word in md.split()
        for a, b in zip(word, word[1:])
        if is_hangul(a) and is_hangul(b)
    }

    def max_hangul_extra(pdf_path: Path) -> float:
        lines = extract_body_lines(pdf_path)
        extras: list[float] = []
        for _y, grp in lines:
            for a, b in zip(grp, grp[1:]):
                ca, cb = a.get_text(), b.get_text()
                if (ca + cb) in intra_word_bigrams:
                    extras.append((b.x0 - a.x0) - a.size)
        return max(extras) if extras else 0.0

    w_max = max_hangul_extra(w_pdf)
    t_max = max_hangul_extra(t_pdf)
    ok = w_max <= 0.5 and w_max <= max(t_max, 0.5)
    msg = f"weavon max_hangul_extra={w_max:.2f}pt; tectonic max_hangul_extra={t_max:.2f}pt"
    return ok, msg


def check_item10_widow_avoidance(workdir: Path, weavon: Path, pandoc: Path, tectonic: Path) -> tuple[bool, str]:
    # 43 ideographs + comma (0.5em) + period (0.5em) = 44.0em (484pt > 468pt):
    # a greedy break fits 42 ideographs + comma (467.5pt) on line 1 and leaves
    # a 1-character widow ("件。") on line 2.
    md = (
        "在分布式一致性协议工程实现过程中，系统必须严格核对每一次状态转换以及所有关键前置校验条"
        "件。\n"
    )
    w_pdf, t_pdf = render_pair("item10", md, "zh-CN", workdir, weavon, pandoc, tectonic)

    def last_line_cjk_count(pdf_path: Path) -> tuple[int, int, str]:
        lines = extract_body_lines(pdf_path)
        text = "".join(c.get_text() for c in lines[-1][1])
        count = sum(1 for ch in text if is_cjk_body_char(ch))
        return len(lines), count, text

    w_nlines, w_cnt, w_txt = last_line_cjk_count(w_pdf)
    t_nlines, t_cnt, t_txt = last_line_cjk_count(t_pdf)
    ok = w_nlines >= 2 and w_cnt >= 2
    msg = (
        f"weavon {w_nlines} lines last={w_txt!r} ({w_cnt} chars); "
        f"tectonic {t_nlines} lines last={t_txt!r} ({t_cnt} chars)"
    )
    return ok, msg


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--weavon", help="Path to weavon binary")
    ap.add_argument("--pandoc", help="Path to Pandoc 3.15 oracle binary")
    ap.add_argument("--tectonic", help="Path to Tectonic 0.17.0 binary")
    ap.add_argument(
        "--download-tectonic",
        action="store_true",
        help="Download official Tectonic 0.17.0 binary and verify SHA-256",
    )
    ap.add_argument("--keep-dir", help="Keep generated Markdown, TeX, and PDF files here")
    args = ap.parse_args()

    weavon = resolve_weavon(args.weavon)
    pandoc = resolve_pandoc(args.pandoc)
    tectonic = ensure_tectonic(args.tectonic, args.download_tectonic)

    checks = [
        ("Item 1 (ruby overhang)", check_item1_ruby_overhang),
        ("Item 2 (line pitch)", check_item2_line_pitch),
        ("Item 3 (punct holes)", check_item3_punct_holes),
        ("Item 4 (Latin hyphenation)", check_item4_latin_hyphenation),
        ("Item 5 (Korean spacing)", check_item5_korean_spacing),
        ("Item 10 (widow avoidance)", check_item10_widow_avoidance),
    ]

    if args.keep_dir:
        workdir = Path(args.keep_dir)
        workdir.mkdir(parents=True, exist_ok=True)
        cm = None
    else:
        cm = tempfile.TemporaryDirectory(prefix="weavon-cjk-ref-")
        workdir = Path(cm.name)

    failed = 0
    try:
        for label, fn in checks:
            ok, detail = fn(workdir, weavon, pandoc, tectonic)
            status = "PASS" if ok else "FAIL"
            print(f"[{status}] {label}: {detail}")
            if not ok:
                failed += 1
    finally:
        if cm is not None:
            cm.cleanup()

    print(f"\nSummary: {len(checks) - failed}/{len(checks)} reference checks passed.")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
