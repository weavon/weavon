#!/usr/bin/env python3

from __future__ import annotations

import argparse
import json
import os
import posixpath
import re
import subprocess
import tempfile
import xml.etree.ElementTree as ET
import zipfile
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

XHTML_NS = "http://www.w3.org/1999/xhtml"
EPUB_NS = "http://www.idpf.org/2007/ops"
OPF_NS = "http://www.idpf.org/2007/opf"
DC_NS = "http://purl.org/dc/elements/1.1/"
SMIL_NS = "http://www.w3.org/ns/SMIL"

TIMECODE_RE = re.compile(r"(?P<h>\d{1,2}:)?(?P<m>\d{2}):(?P<s>\d{2})(?:[.,](?P<ms>\d{1,3}))?")
AUDIO_MIME = {
    ".mp3": "audio/mpeg",
    ".m4a": "audio/mp4",
    ".mp4": "audio/mp4",
    ".ogg": "audio/ogg",
    ".opus": "audio/ogg",
    ".wav": "audio/wav",
}
PASSAGE_TAGS = {f"{{{XHTML_NS}}}{tag}" for tag in ("p", "h1", "h2", "h3", "h4", "h5", "h6", "li")}


@dataclass(frozen=True)
class Cue:
    index: int
    start_ms: int
    end_ms: int
    text: str


@dataclass(frozen=True)
class Gap:
    after_cue: int
    before_cue: int
    from_ms: int
    to_ms: int
    gap_ms: int


def parse_ms(raw: str) -> int:
    match = TIMECODE_RE.fullmatch(raw.strip())
    if not match:
        raise ValueError(f"Invalid cue timestamp {raw!r}.")
    hours = int(match.group("h")[:-1]) if match.group("h") else 0
    minutes = int(match.group("m"))
    seconds = int(match.group("s"))
    millis = int((match.group("ms") or "0").ljust(3, "0"))
    return ((hours * 3600 + minutes * 60 + seconds) * 1000) + millis


def format_smil_time(ms: int) -> str:
    ms = max(0, ms)
    hours, rem = divmod(ms, 3_600_000)
    minutes, rem = divmod(rem, 60_000)
    seconds, millis = divmod(rem, 1000)
    return f"{hours:02d}:{minutes:02d}:{seconds:02d}.{millis:03d}"


def parse_cues(text: str) -> list[Cue]:
    cues: list[Cue] = []
    for block in re.split(r"\r?\n\s*\r?\n", text.lstrip("\ufeff").strip()):
        lines = [line.rstrip() for line in block.splitlines() if line.strip()]
        if not lines or lines[0].upper().startswith(("WEBVTT", "NOTE", "STYLE", "REGION")):
            continue
        arrow = next((i for i, line in enumerate(lines) if "-->" in line), None)
        if arrow is None:
            continue
        left, _, right = lines[arrow].partition("-->")
        start_ms = parse_ms(left.strip())
        end_ms = parse_ms(right.strip().split()[0])
        body = " ".join(lines[arrow + 1:]).strip()
        if end_ms > start_ms and body:
            cues.append(Cue(index=len(cues) + 1, start_ms=start_ms, end_ms=end_ms, text=body))
    return cues


def detect_gaps(cues: list[Cue], threshold_ms: int = 500) -> list[Gap]:
    gaps: list[Gap] = []
    for prev, curr in zip(cues, cues[1:]):
        gap_ms = curr.start_ms - prev.end_ms
        if gap_ms >= threshold_ms:
            gaps.append(Gap(prev.index, curr.index, prev.end_ms, curr.start_ms, gap_ms))
    return gaps


def _norm_words(text: str) -> list[str]:
    return re.findall(r"[a-z0-9]+", text.lower())


def _similarity(left: str, right: str) -> float:
    lw = _norm_words(left)
    rw = _norm_words(right)
    if not lw or not rw:
        return 0.0
    if lw == rw:
        return 1.0
    lset, rset = set(lw), set(rw)
    return len(lset & rset) / max(len(lset), len(rset))


def _element_text(element: ET.Element) -> str:
    return " ".join("".join(element.itertext()).split())


def _relative_href(from_dir: str, to_path: str) -> str:
    return posixpath.relpath(to_path, from_dir)


def _find_opf_path(archive: zipfile.ZipFile) -> str:
    root = ET.fromstring(archive.read("META-INF/container.xml"))
    for elem in root.iter():
        if elem.tag.endswith("rootfile") and "full-path" in elem.attrib:
            return elem.attrib["full-path"]
    raise ValueError("EPUB container.xml has no rootfile.")


def _smil_document(chapter_href: str, audio_href: str, pairs: list[tuple[str, Cue]]) -> bytes:
    ET.register_namespace("", SMIL_NS)
    ET.register_namespace("epub", EPUB_NS)
    smil = ET.Element(f"{{{SMIL_NS}}}smil", {"version": "3.0"})
    body = ET.SubElement(smil, f"{{{SMIL_NS}}}body")
    seq = ET.SubElement(body, f"{{{SMIL_NS}}}seq", {"id": "seq1", f"{{{EPUB_NS}}}textref": chapter_href})
    for idx, (frag_id, cue) in enumerate(pairs, start=1):
        par = ET.SubElement(seq, f"{{{SMIL_NS}}}par", {"id": f"par{idx}"})
        ET.SubElement(par, f"{{{SMIL_NS}}}text", {"src": f"{chapter_href}#{frag_id}"})
        ET.SubElement(par, f"{{{SMIL_NS}}}audio", {
            "src": audio_href,
            "clipBegin": format_smil_time(cue.start_ms),
            "clipEnd": format_smil_time(cue.end_ms),
        })
    ET.indent(smil, space="  ")
    return ('<?xml version="1.0" encoding="UTF-8"?>\n' + ET.tostring(smil, encoding="unicode") + "\n").encode("utf-8")


def build_read_along(
    source: Path,
    cues_path: Path,
    audio_path: Path,
    output: Path,
    weavon_bin: str,
    gap_threshold_ms: int = 500,
) -> dict[str, Any]:
    if not audio_path.is_file():
        raise ValueError(f"Audio file not found: {audio_path}")
    audio_mime = AUDIO_MIME.get(audio_path.suffix.lower())
    if audio_mime is None:
        raise ValueError(f"Unsupported audio extension {audio_path.suffix!r}.")
    cues = parse_cues(cues_path.read_text(encoding="utf-8-sig"))
    if not cues:
        raise ValueError("No timed cues found in the media-overlays file.")
    audio_bytes = audio_path.read_bytes()

    with tempfile.TemporaryDirectory(prefix="weavon-read-along-") as tmp:
        base_epub = Path(tmp) / "base.epub"
        subprocess.run(
            [weavon_bin, "--sandbox", str(source), "-t", "epub3", "-o", str(base_epub)],
            check=True,
            stdin=subprocess.DEVNULL,
        )
        with zipfile.ZipFile(base_epub, "r") as zin:
            entries = {info.filename: zin.read(info.filename) for info in zin.infolist()}
            opf_path = _find_opf_path(zin)

    opf_dir = posixpath.dirname(opf_path)
    ET.register_namespace("", OPF_NS)
    ET.register_namespace("dc", DC_NS)
    ET.register_namespace("opf", OPF_NS)
    opf_root = ET.fromstring(entries[opf_path])
    metadata = opf_root.find(f"{{{OPF_NS}}}metadata")
    manifest = opf_root.find(f"{{{OPF_NS}}}manifest")
    spine = opf_root.find(f"{{{OPF_NS}}}spine")
    if metadata is None or manifest is None or spine is None:
        raise ValueError("OPF document is missing metadata, manifest, or spine.")

    items_by_id = {
        item.attrib["id"]: item
        for item in manifest.findall(f"{{{OPF_NS}}}item")
        if "id" in item.attrib
    }

    spine_chapters: list[tuple[str, str, ET.Element]] = []
    for itemref in spine.findall(f"{{{OPF_NS}}}itemref"):
        item_id = itemref.attrib.get("idref", "")
        item = items_by_id.get(item_id)
        if item is None or item.attrib.get("media-type") != "application/xhtml+xml":
            continue
        href = item.attrib["href"]
        full_href = posixpath.normpath(posixpath.join(opf_dir, href))
        if "nav" in item.attrib.get("properties", "").split() or full_href.endswith("title_page.xhtml"):
            continue
        spine_chapters.append((item_id, full_href, item))

    ET.register_namespace("", XHTML_NS)
    ET.register_namespace("epub", EPUB_NS)
    parsed_chapters: dict[str, ET.Element] = {}
    passages: list[tuple[str, ET.Element, str]] = []
    for _, full_href, _ in spine_chapters:
        tree = ET.fromstring(entries[full_href])
        parsed_chapters[full_href] = tree
        body = tree.find(f"{{{XHTML_NS}}}body")
        if body is None:
            continue
        for elem in body.iter():
            if elem.tag in PASSAGE_TAGS:
                text = _element_text(elem)
                if text:
                    passages.append((full_href, elem, text))

    matched_by_chapter: dict[str, list[tuple[str, Cue]]] = {}
    matched_records: list[dict[str, Any]] = []
    unmatched_passages: list[dict[str, str]] = []
    unmatched_cues: list[dict[str, Any]] = []
    cue_pos = 0
    assigned_id = 0

    for full_href, elem, passage_text in passages:
        best_idx: int | None = None
        best_score = 0.0
        for probe in range(cue_pos, min(len(cues), cue_pos + 4)):
            score = _similarity(passage_text, cues[probe].text)
            if score > best_score:
                best_score = score
                best_idx = probe
        if best_idx is not None and best_score >= 0.5:
            while cue_pos < best_idx:
                skipped = cues[cue_pos]
                unmatched_cues.append({
                    "cue_index": skipped.index,
                    "start": format_smil_time(skipped.start_ms),
                    "end": format_smil_time(skipped.end_ms),
                    "text": skipped.text,
                })
                cue_pos += 1
            cue = cues[best_idx]
            cue_pos = best_idx + 1
            assigned_id += 1
            frag_id = elem.attrib.get("id") or f"mo-p{assigned_id:04d}"
            elem.attrib["id"] = frag_id
            matched_by_chapter.setdefault(full_href, []).append((frag_id, cue))
            matched_records.append({
                "chapter": full_href,
                "id": frag_id,
                "cue_index": cue.index,
                "clip_begin": format_smil_time(cue.start_ms),
                "clip_end": format_smil_time(cue.end_ms),
                "text": passage_text,
            })
        else:
            unmatched_passages.append({"chapter": full_href, "text": passage_text})

    while cue_pos < len(cues):
        skipped = cues[cue_pos]
        unmatched_cues.append({
            "cue_index": skipped.index,
            "start": format_smil_time(skipped.start_ms),
            "end": format_smil_time(skipped.end_ms),
            "text": skipped.text,
        })
        cue_pos += 1

    audio_rel = f"audio/{audio_path.name}"
    audio_full = posixpath.normpath(posixpath.join(opf_dir, audio_rel))
    entries[audio_full] = audio_bytes
    ET.SubElement(manifest, f"{{{OPF_NS}}}item", {
        "id": "mo-audio-1",
        "href": audio_rel,
        "media-type": audio_mime,
    })

    total_duration_ms = 0
    for _, full_href, manifest_item in spine_chapters:
        pairs = matched_by_chapter.get(full_href)
        if not pairs:
            continue
        entries[full_href] = (
            '<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE html>\n'
            + ET.tostring(parsed_chapters[full_href], encoding="unicode")
            + "\n"
        ).encode("utf-8")
        stem = Path(full_href).stem
        smil_rel = f"media/{stem}.smil"
        smil_full = posixpath.normpath(posixpath.join(opf_dir, smil_rel))
        smil_dir = posixpath.dirname(smil_full)
        smil_id = f"mo-{stem}"
        entries[smil_full] = _smil_document(
            _relative_href(smil_dir, full_href),
            _relative_href(smil_dir, audio_full),
            pairs,
        )
        ET.SubElement(manifest, f"{{{OPF_NS}}}item", {
            "id": smil_id,
            "href": smil_rel,
            "media-type": "application/smil+xml",
        })
        manifest_item.attrib["media-overlay"] = smil_id
        chapter_ms = sum(cue.end_ms - cue.start_ms for _, cue in pairs)
        total_duration_ms += chapter_ms
        meta_dur = ET.SubElement(metadata, f"{{{OPF_NS}}}meta", {
            "property": "media:duration",
            "refines": f"#{smil_id}",
        })
        meta_dur.text = format_smil_time(chapter_ms)

    total_meta = ET.SubElement(metadata, f"{{{OPF_NS}}}meta", {"property": "media:duration"})
    total_meta.text = format_smil_time(total_duration_ms)
    active_meta = ET.SubElement(metadata, f"{{{OPF_NS}}}meta", {"property": "media:active-class"})
    active_meta.text = "-epub-media-overlay-active"

    for name, raw in list(entries.items()):
        if name.endswith(".css"):
            css = raw.decode("utf-8", "replace")
            if "-epub-media-overlay-active" not in css:
                css += "\n.-epub-media-overlay-active { background-color: #fff3a3; color: #111111; }\n"
                entries[name] = css.encode("utf-8")

    ET.indent(opf_root, space="  ")
    entries[opf_path] = ('<?xml version="1.0" encoding="UTF-8"?>\n' + ET.tostring(opf_root, encoding="unicode") + "\n").encode("utf-8")

    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, "w") as zout:
        zout.writestr(zipfile.ZipInfo("mimetype"), b"application/epub+zip", compress_type=zipfile.ZIP_STORED)
        for name, data in entries.items():
            if name == "mimetype":
                continue
            zout.writestr(name, data, compress_type=zipfile.ZIP_DEFLATED)

    gaps = detect_gaps(cues, gap_threshold_ms)
    return {
        "output": str(output),
        "audio": audio_full,
        "matched_count": len(matched_records),
        "unmatched_passage_count": len(unmatched_passages),
        "unmatched_cue_count": len(unmatched_cues),
        "gap_count": len(gaps),
        "total_duration": format_smil_time(total_duration_ms),
        "matched": matched_records,
        "unmatched_passages": unmatched_passages,
        "unmatched_cues": unmatched_cues,
        "gaps": [asdict(g) for g in gaps],
    }


def validate_epub_overlays(epub_path: Path) -> list[str]:
    problems: list[str] = []
    with zipfile.ZipFile(epub_path, "r") as archive:
        infos = archive.infolist()
        if not infos or infos[0].filename != "mimetype":
            problems.append("mimetype is not the first archive entry")
        elif infos[0].compress_type != zipfile.ZIP_STORED or archive.read("mimetype") != b"application/epub+zip":
            problems.append("mimetype must be stored uncompressed with application/epub+zip")
        names = set(archive.namelist())
        opf_path = _find_opf_path(archive)
        opf_dir = posixpath.dirname(opf_path)
        opf_root = ET.fromstring(archive.read(opf_path))
        metadata = opf_root.find(f"{{{OPF_NS}}}metadata")
        manifest = opf_root.find(f"{{{OPF_NS}}}manifest")
        if metadata is None or manifest is None:
            return ["OPF missing metadata or manifest"]
        active_classes = [
            m.text for m in metadata.findall(f"{{{OPF_NS}}}meta")
            if m.attrib.get("property") == "media:active-class"
        ]
        if not active_classes:
            problems.append("OPF metadata missing media:active-class")
        smil_items = {}
        for item in manifest.findall(f"{{{OPF_NS}}}item"):
            full = posixpath.normpath(posixpath.join(opf_dir, item.attrib["href"]))
            if full not in names:
                problems.append(f"manifest target missing from zip: {full}")
            if item.attrib.get("media-type") == "application/smil+xml":
                smil_items[item.attrib["id"]] = full
        if not smil_items:
            problems.append("no SMIL media-overlay items in manifest")
        for smil_id, smil_full in smil_items.items():
            smil_dir = posixpath.dirname(smil_full)
            smil_root = ET.fromstring(archive.read(smil_full))
            pars = list(smil_root.iter(f"{{{SMIL_NS}}}par"))
            if not pars:
                problems.append(f"{smil_full} has no <par> elements")
            for par in pars:
                text_el = par.find(f"{{{SMIL_NS}}}text")
                audio_el = par.find(f"{{{SMIL_NS}}}audio")
                if text_el is None or audio_el is None:
                    problems.append(f"{smil_full} <par> missing text or audio")
                    continue
                target_href, _, frag = text_el.attrib.get("src", "").partition("#")
                target_full = posixpath.normpath(posixpath.join(smil_dir, target_href))
                if target_full not in names or not frag:
                    problems.append(f"{smil_full} bad text src {text_el.attrib.get('src')!r}")
                else:
                    xhtml = ET.fromstring(archive.read(target_full))
                    ids = {el.attrib["id"] for el in xhtml.iter() if "id" in el.attrib}
                    if frag not in ids:
                        problems.append(f"{smil_full} fragment #{frag} not found in {target_full}")
                audio_full = posixpath.normpath(posixpath.join(smil_dir, audio_el.attrib.get("src", "")))
                if audio_full not in names:
                    problems.append(f"{smil_full} audio missing: {audio_full}")
                if not audio_el.attrib.get("clipBegin") or not audio_el.attrib.get("clipEnd"):
                    problems.append(f"{smil_full} audio missing clipBegin or clipEnd")
    return problems


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Build an EPUB 3 Media Overlays read-along edition.")
    parser.add_argument("input", type=Path)
    parser.add_argument("--media-overlays", type=Path, required=True)
    parser.add_argument("--audio", type=Path, required=True)
    parser.add_argument("-o", "--output", type=Path, required=True)
    parser.add_argument("--report", type=Path)
    parser.add_argument("--gap-ms", type=int, default=500)
    parser.add_argument("--weavon", default=os.environ.get("WEAVON_BIN", "weavon"))
    args = parser.parse_args(argv)
    try:
        report = build_read_along(args.input, args.media_overlays, args.audio, args.output, args.weavon, args.gap_ms)
        problems = validate_epub_overlays(args.output)
        if problems:
            raise ValueError("EPUB overlay validation failed: " + "; ".join(problems))
        if args.report:
            args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print(
            f"Built {args.output.name} matched {report['matched_count']} passages, "
            f"unmatched passages {report['unmatched_passage_count']}, "
            f"unmatched cues {report['unmatched_cue_count']}, gaps {report['gap_count']}."
        )
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as exc:
        parser.error(str(exc))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
