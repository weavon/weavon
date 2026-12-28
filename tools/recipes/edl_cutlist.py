#!/usr/bin/env python3

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import tempfile
import xml.etree.ElementTree as ET
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

RECIPES = Path(__file__).resolve().parent
TIMECODE_RE = re.compile(
    r"(?P<h>\d{1,2}:)?(?P<m>\d{2}):(?P<s>\d{2})(?:[.,](?P<ms>\d{1,3}))?"
)


@dataclass(frozen=True)
class WordSpan:
    text: str
    start: float
    end: float


@dataclass(frozen=True)
class Cue:
    index: int
    start: float
    end: float
    text: str
    words: tuple[WordSpan, ...] = ()


@dataclass(frozen=True)
class Cut:
    source: str
    start: float
    end: float
    reel: str = "AX"
    cue_only: bool = True
    note: str = ""


def parse_timestamp(raw: str) -> float:
    text = raw.strip()
    match = TIMECODE_RE.fullmatch(text)
    if not match:
        try:
            return float(text)
        except ValueError as exc:
            raise ValueError(f"Invalid timestamp {raw!r}.") from exc
    hours = int(match.group("h")[:-1]) if match.group("h") else 0
    minutes = int(match.group("m"))
    seconds = int(match.group("s"))
    millis_str = match.group("ms") or "0"
    millis = int(millis_str.ljust(3, "0"))
    return hours * 3600.0 + minutes * 60.0 + seconds + millis / 1000.0


def format_vtt_time(seconds: float) -> str:
    ms = max(0, int(round(seconds * 1000)))
    hours, rem = divmod(ms, 3_600_000)
    minutes, rem = divmod(rem, 60_000)
    secs, millis = divmod(rem, 1000)
    return f"{hours:02d}:{minutes:02d}:{secs:02d}.{millis:03d}"


def format_srt_time(seconds: float) -> str:
    return format_vtt_time(seconds).replace(".", ",")


def format_smpte(seconds: float, fps: int) -> str:
    total_frames = max(0, int(round(seconds * fps)))
    frames = total_frames % fps
    total_secs = total_frames // fps
    secs = total_secs % 60
    mins = (total_secs // 60) % 60
    hours = total_secs // 3600
    return f"{hours:02d}:{mins:02d}:{secs:02d}:{frames:02d}"


def parse_captions(text: str) -> list[Cue]:
    cues: list[Cue] = []
    blocks = re.split(r"\r?\n\s*\r?\n", text.lstrip("\ufeff").strip())
    for block in blocks:
        lines = [line.rstrip() for line in block.splitlines() if line.strip()]
        if not lines:
            continue
        if lines[0].upper().startswith(("WEBVTT", "NOTE", "STYLE", "REGION")):
            continue
        arrow_idx = next((i for i, line in enumerate(lines) if "-->" in line), None)
        if arrow_idx is None:
            continue
        left, _, right = lines[arrow_idx].partition("-->")
        start = parse_timestamp(left.strip())
        end = parse_timestamp(right.strip().split()[0])
        body = "\n".join(lines[arrow_idx + 1:]).strip()
        if end > start and body:
            cues.append(Cue(index=len(cues) + 1, start=start, end=end, text=body))
    return cues


def load_cues(path: Path) -> list[Cue]:
    if path.suffix.lower() == ".json":
        payload = json.loads(path.read_text(encoding="utf-8-sig"))
        rows = payload.get("cues", payload) if isinstance(payload, dict) else payload
        cues: list[Cue] = []
        for row in rows:
            words = tuple(
                WordSpan(str(w["text"]), float(w["start"]), float(w["end"]))
                for w in row.get("words", [])
            )
            cues.append(Cue(
                index=len(cues) + 1,
                start=parse_timestamp(str(row["start"])),
                end=parse_timestamp(str(row["end"])),
                text=str(row["text"]),
                words=words,
            ))
        return cues
    return parse_captions(path.read_text(encoding="utf-8-sig"))


def _has_word_timing(cues: list[Cue], boundary: float, tolerance: float = 0.05) -> bool:
    for cue in cues:
        for word in cue.words:
            if abs(word.start - boundary) <= tolerance or abs(word.end - boundary) <= tolerance:
                return True
    return False


def resolve_cuts(raw_cuts: list[dict[str, Any]], cues: list[Cue], default_source: str) -> list[Cut]:
    resolved: list[Cut] = []
    for item in raw_cuts:
        start = parse_timestamp(str(item.get("start", item.get("in"))))
        end = parse_timestamp(str(item.get("end", item.get("out"))))
        if end <= start:
            raise ValueError(f"Cut end {end} must be after start {start}.")
        explicit_mode = str(item.get("precision", item.get("mode", ""))).strip().lower()
        if explicit_mode in ("word", "words", "frame", "sample"):
            cue_only = False
        elif explicit_mode == "cue-only":
            cue_only = True
        else:
            cue_only = not (_has_word_timing(cues, start) and _has_word_timing(cues, end))
        resolved.append(Cut(
            source=str(item.get("source") or default_source),
            start=start,
            end=end,
            reel=str(item.get("reel") or "AX"),
            cue_only=cue_only,
            note=str(item.get("note") or ""),
        ))
    return resolved


def render_edl(cuts: list[Cut], title: str, fps: int, weavon_bin: str | None = None) -> str:
    if weavon_bin and Path(weavon_bin).is_file():
        md_lines = [
            "---",
            f"title: {json.dumps(title)}",
            f"fps: {fps}",
            "---",
            "",
            "| source | reel | in | out | precision | note |",
            "| --- | --- | --- | --- | --- | --- |",
        ]
        for cut in cuts:
            mode = "cue-only" if cut.cue_only else "word"
            md_lines.append(
                f"| {cut.source} | {cut.reel} | {cut.start:.3f} | {cut.end:.3f} | {mode} | {cut.note} |"
            )
        with tempfile.TemporaryDirectory(prefix="weavon-edl-") as tmp:
            src = Path(tmp) / "cuts.md"
            src.write_text("\n".join(md_lines) + "\n", encoding="utf-8")
            done = subprocess.run(
                [weavon_bin, str(src), "-t", str(RECIPES / "edl.lua")],
                capture_output=True,
                text=True,
                stdin=subprocess.DEVNULL,
                check=True,
            )
            return done.stdout
    lines = [f"TITLE: {title}", "FCM: NON-DROP FRAME", ""]
    cursor = 0.0
    for idx, cut in enumerate(cuts, start=1):
        duration = cut.end - cut.start
        reel = re.sub(r"\s+", "", cut.reel)[:8] or "AX"
        lines.append(
            f"{idx:03d}  {reel:<8} AA/V  C        "
            f"{format_smpte(cut.start, fps)} {format_smpte(cut.end, fps)} "
            f"{format_smpte(cursor, fps)} {format_smpte(cursor + duration, fps)}"
        )
        lines.append(f"* FROM CLIP NAME: {cut.source}")
        if cut.cue_only:
            lines.append("* WARNING: CUE-ONLY CUT")
        if cut.note:
            lines.append(f"* COMMENT: {cut.note}")
        lines.append("")
        cursor += duration
    return "\n".join(lines)


def retime_cues_for_cuts(cues: list[Cue], cuts: list[Cut]) -> list[Cue]:
    retimed: list[Cue] = []
    cursor = 0.0
    for cut in cuts:
        for cue in cues:
            clipped_start = max(cue.start, cut.start)
            clipped_end = min(cue.end, cut.end)
            if clipped_end <= clipped_start:
                continue
            new_start = cursor + (clipped_start - cut.start)
            new_end = cursor + (clipped_end - cut.start)
            words = tuple(
                WordSpan(
                    word.text,
                    cursor + (max(word.start, clipped_start) - cut.start),
                    cursor + (min(word.end, clipped_end) - cut.start),
                )
                for word in cue.words
                if word.start < clipped_end and word.end > clipped_start
            )
            if cue.words and not words:
                continue
            text = cue.text if len(words) == len(cue.words) else " ".join(word.text for word in words)
            retimed.append(Cue(len(retimed) + 1, new_start, new_end, text, words))
        cursor += cut.end - cut.start
    return retimed


def shift_and_scale_cues(cues: list[Cue], offset: float, rate: float) -> list[Cue]:
    if rate <= 0:
        raise ValueError("Rate must be positive.")
    out: list[Cue] = []
    for cue in cues:
        start = max(0.0, cue.start * rate + offset)
        end = max(start + 0.001, cue.end * rate + offset)
        out.append(Cue(index=len(out) + 1, start=start, end=end, text=cue.text))
    return out


def format_captions(cues: list[Cue], kind: str) -> str:
    if kind == "srt":
        blocks = [
            f"{i}\n{format_srt_time(c.start)} --> {format_srt_time(c.end)}\n{c.text}"
            for i, c in enumerate(cues, start=1)
        ]
        return "\n\n".join(blocks) + ("\n" if blocks else "")
    blocks = ["WEBVTT"]
    for c in cues:
        blocks.append(f"{format_vtt_time(c.start)} --> {format_vtt_time(c.end)}\n{c.text}")
    return "\n\n".join(blocks) + "\n"


def render_ssml(cues: list[Cue], lang: str = "en-US", min_gap_ms: int = 250) -> str:
    ns = "http://www.w3.org/2001/10/synthesis"
    ET.register_namespace("", ns)
    root = ET.Element(f"{{{ns}}}speak", {"version": "1.1", "{http://www.w3.org/XML/1998/namespace}lang": lang})
    prev_end: float | None = None
    for cue in cues:
        if prev_end is not None:
            gap_ms = int(round((cue.start - prev_end) * 1000))
            if gap_ms >= min_gap_ms:
                ET.SubElement(root, f"{{{ns}}}break", {"time": f"{gap_ms}ms"})
        para = ET.SubElement(root, f"{{{ns}}}p")
        para.text = cue.text
        prev_end = cue.end
    ET.indent(root, space="  ")
    return '<?xml version="1.0" encoding="UTF-8"?>\n' + ET.tostring(root, encoding="unicode") + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Build CMX 3600 EDL cut lists, retime captions, and write SSML.")
    sub = parser.add_subparsers(dest="cmd", required=True)

    cut_p = sub.add_parser("cut")
    cut_p.add_argument("cues", type=Path)
    cut_p.add_argument("--cuts", type=Path, required=True)
    cut_p.add_argument("--source", default="source.wav")
    cut_p.add_argument("--title", default="Weavon Edit")
    cut_p.add_argument("--fps", type=int, default=30)
    cut_p.add_argument("--edl", type=Path, required=True)
    cut_p.add_argument("--captions", type=Path)
    cut_p.add_argument("--report", type=Path)
    cut_p.add_argument("--weavon", default=os.environ.get("WEAVON_BIN"))

    retime_p = sub.add_parser("retime")
    retime_p.add_argument("cues", type=Path)
    retime_p.add_argument("--offset", type=float, default=0.0)
    retime_p.add_argument("--rate", type=float, default=1.0)
    retime_p.add_argument("-o", "--output", type=Path, required=True)

    ssml_p = sub.add_parser("ssml")
    ssml_p.add_argument("cues", type=Path)
    ssml_p.add_argument("--lang", default="en-US")
    ssml_p.add_argument("--min-gap-ms", type=int, default=250)
    ssml_p.add_argument("-o", "--output", type=Path, required=True)

    args = parser.parse_args(argv)
    try:
        cues = load_cues(args.cues)
        if args.cmd == "cut":
            raw_cuts = json.loads(args.cuts.read_text(encoding="utf-8-sig"))
            if isinstance(raw_cuts, dict):
                raw_cuts = raw_cuts.get("cuts", [])
            cuts = resolve_cuts(raw_cuts, cues, args.source)
            edl_text = render_edl(cuts, args.title, args.fps, args.weavon)
            args.edl.write_text(edl_text, encoding="utf-8")
            retimed = retime_cues_for_cuts(cues, cuts)
            if args.captions:
                kind = "srt" if args.captions.suffix.lower() == ".srt" else "vtt"
                args.captions.write_text(format_captions(retimed, kind), encoding="utf-8")
            if args.report:
                report = {
                    "title": args.title,
                    "fps": args.fps,
                    "cut_count": len(cuts),
                    "cue_only_count": sum(1 for c in cuts if c.cue_only),
                    "total_duration": round(sum(c.end - c.start for c in cuts), 3),
                    "retimed_cue_count": len(retimed),
                    "cuts": [asdict(c) for c in cuts],
                }
                args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        elif args.cmd == "retime":
            shifted = shift_and_scale_cues(cues, args.offset, args.rate)
            kind = "srt" if args.output.suffix.lower() == ".srt" else "vtt"
            args.output.write_text(format_captions(shifted, kind), encoding="utf-8")
        elif args.cmd == "ssml":
            args.output.write_text(render_ssml(cues, args.lang, args.min_gap_ms), encoding="utf-8")
    except (OSError, ValueError, KeyError, json.JSONDecodeError, subprocess.CalledProcessError) as exc:
        parser.error(str(exc))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
