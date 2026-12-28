#!/usr/bin/env python3

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import tempfile
from dataclasses import asdict, dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

TZ_SUFFIX = re.compile(r"(?:Z|[+-]\d{2}:?\d{2})$", re.IGNORECASE)
EPOCH_NUMBER = re.compile(r"^\d+(?:\.\d+)?$")


@dataclass(frozen=True)
class Attachment:
    name: str
    path: str
    sha256: str
    status: str


@dataclass(frozen=True)
class MessageVersion:
    export_name: str
    export_sha256: str
    message_id: str
    sender: str
    timestamp: str
    tz_missing: bool
    text: str
    reply_to: str
    edited: bool
    attachments: tuple[Attachment, ...]

    def signature(self) -> tuple[object, ...]:
        return (
            self.sender,
            self.timestamp,
            self.text,
            self.reply_to,
            self.edited,
            tuple((a.name, a.sha256, a.status) for a in self.attachments),
        )


@dataclass(frozen=True)
class MergedMessage:
    message_id: str
    versions: tuple[MessageVersion, ...]
    provenance: tuple[tuple[str, str], ...]
    conflicts: tuple[str, ...]


def _has_timezone(timestamp: str) -> bool:
    raw = timestamp.strip()
    if not raw:
        return True
    if EPOCH_NUMBER.fullmatch(raw):
        return True
    return bool(TZ_SUFFIX.search(raw))


def _sort_key(timestamp: str, fallback_index: int) -> tuple[int, float, int]:
    raw = timestamp.strip()
    if not raw:
        return (1, 0.0, fallback_index)
    if EPOCH_NUMBER.fullmatch(raw):
        return (0, float(raw), fallback_index)
    try:
        iso = raw[:-1] + "+00:00" if raw.endswith(("Z", "z")) else raw
        parsed = datetime.fromisoformat(iso)
        return (0, parsed.timestamp(), fallback_index)
    except ValueError:
        return (1, 0.0, fallback_index)


def _extract_text(raw: Any) -> str:
    if isinstance(raw, str):
        return raw
    if isinstance(raw, list):
        parts = []
        for item in raw:
            if isinstance(item, str):
                parts.append(item)
            elif isinstance(item, dict) and isinstance(item.get("text"), str):
                parts.append(item["text"])
        return "".join(parts)
    if isinstance(raw, dict):
        if "parts" in raw and isinstance(raw["parts"], list):
            return "\n".join(str(p) for p in raw["parts"] if p is not None)
        if isinstance(raw.get("text"), str):
            return raw["text"]
    return ""


def _parse_attachments(raw: Any, attachments_dir: Path | None) -> tuple[Attachment, ...]:
    if not isinstance(raw, list):
        return ()
    out: list[Attachment] = []
    for item in raw:
        if isinstance(item, str):
            item = {"name": Path(item).name, "path": item}
        if not isinstance(item, dict):
            continue
        name = str(item.get("name") or item.get("filename") or Path(str(item.get("path") or "unnamed")).name)
        rel_path = str(item.get("path") or item.get("file") or name)
        declared_hash = str(item.get("sha256") or "")
        explicit_missing = bool(item.get("missing")) or str(item.get("status", "")).lower() == "missing"
        status = "missing" if explicit_missing else "present"
        if not explicit_missing and attachments_dir is not None:
            candidate = (attachments_dir / rel_path).resolve()
            root = attachments_dir.resolve()
            if not candidate.is_relative_to(root) or not candidate.is_file():
                status = "missing"
            elif not declared_hash:
                declared_hash = hashlib.sha256(candidate.read_bytes()).hexdigest()
        out.append(Attachment(name=name, path=rel_path, sha256=declared_hash, status=status))
    return tuple(out)


def _raw_entries(payload: Any) -> list[dict[str, Any]]:
    if isinstance(payload, list):
        return [item for item in payload if isinstance(item, dict)]
    if not isinstance(payload, dict):
        raise ValueError("Chat export JSON must be an object or a list of messages.")
    for key in ("messages", "chat_messages", "items"):
        if isinstance(payload.get(key), list):
            return [item for item in payload[key] if isinstance(item, dict)]
    mapping = payload.get("mapping")
    if isinstance(mapping, dict):
        rows: list[dict[str, Any]] = []
        for node_id, node in mapping.items():
            if not isinstance(node, dict) or not isinstance(node.get("message"), dict):
                continue
            msg = node["message"]
            author = msg.get("author") if isinstance(msg.get("author"), dict) else {}
            rows.append({
                "id": msg.get("id") or node_id,
                "sender": author.get("name") or author.get("role") or "unknown",
                "timestamp": str(msg.get("create_time") or ""),
                "text": _extract_text(msg.get("content")),
                "reply_to": node.get("parent") or "",
                "edited": bool(msg.get("update_time") and msg.get("update_time") != msg.get("create_time")),
                "attachments": msg.get("attachments") or [],
            })
        return rows
    raise ValueError("Chat export JSON has no messages, chat_messages, items, or mapping field.")


def load_export(path: Path, attachments_dir: Path | None = None) -> tuple[str, list[MessageVersion]]:
    raw_bytes = path.read_bytes()
    digest = "sha256:" + hashlib.sha256(raw_bytes).hexdigest()
    payload = json.loads(raw_bytes.decode("utf-8-sig"))
    entries = _raw_entries(payload)
    versions: list[MessageVersion] = []
    for index, entry in enumerate(entries):
        msg_id = str(entry.get("id") or entry.get("message_id") or entry.get("ts") or f"row-{index + 1}").strip()
        sender = entry.get("sender") or entry.get("author") or entry.get("from") or entry.get("role") or "unknown"
        if isinstance(sender, dict):
            sender = sender.get("name") or sender.get("id") or sender.get("role") or "unknown"
        timestamp = str(entry.get("timestamp") or entry.get("date") or entry.get("created_at") or "").strip()
        text = _extract_text(entry.get("text") if "text" in entry else entry.get("content", entry.get("body", "")))
        reply_to = str(entry.get("reply_to") or entry.get("reply_to_message_id") or entry.get("parent") or "").strip()
        edited = bool(entry.get("edited") or entry.get("edited_at"))
        attachments = _parse_attachments(entry.get("attachments") or entry.get("files") or [], attachments_dir)
        versions.append(MessageVersion(
            export_name=path.name,
            export_sha256=digest,
            message_id=msg_id,
            sender=str(sender),
            timestamp=timestamp,
            tz_missing=not _has_timezone(timestamp),
            text=text,
            reply_to=reply_to,
            edited=edited,
            attachments=attachments,
        ))
    return digest, versions


def _conflict_fields(versions: list[MessageVersion]) -> tuple[str, ...]:
    if len(versions) < 2:
        return ()
    fields: list[str] = []
    if len({v.text for v in versions}) > 1:
        fields.append("text")
    if len({v.sender for v in versions}) > 1:
        fields.append("sender")
    if len({v.timestamp for v in versions}) > 1:
        fields.append("timestamp")
    if len({v.reply_to for v in versions}) > 1:
        fields.append("reply_to")
    if len({v.edited for v in versions}) > 1:
        fields.append("edited")
    if len({tuple((a.name, a.sha256, a.status) for a in v.attachments) for v in versions}) > 1:
        fields.append("attachments")
    return tuple(fields)


def merge_exports(paths: list[Path], attachments_dir: Path | None = None) -> tuple[list[dict[str, str]], list[MergedMessage]]:
    sources: list[dict[str, str]] = []
    grouped: dict[str, list[MessageVersion]] = {}
    order: list[str] = []
    for path in paths:
        digest, versions = load_export(path, attachments_dir)
        sources.append({"file": path.name, "sha256": digest, "messages": str(len(versions))})
        for version in versions:
            if version.message_id not in grouped:
                grouped[version.message_id] = []
                order.append(version.message_id)
            grouped[version.message_id].append(version)

    merged: list[MergedMessage] = []
    for msg_id in order:
        raw_versions = grouped[msg_id]
        provenance = tuple(dict.fromkeys((v.export_name, v.export_sha256) for v in raw_versions))
        unique: list[MessageVersion] = []
        seen_sigs: set[tuple[object, ...]] = set()
        for version in raw_versions:
            sig = version.signature()
            if sig not in seen_sigs:
                seen_sigs.add(sig)
                unique.append(version)
        merged.append(MergedMessage(
            message_id=msg_id,
            versions=tuple(unique),
            provenance=provenance,
            conflicts=_conflict_fields(unique),
        ))

    indexed = list(enumerate(merged))
    indexed.sort(key=lambda pair: _sort_key(pair[1].versions[0].timestamp, pair[0]))
    return sources, [item for _, item in indexed]


def render_markdown(sources: list[dict[str, str]], messages: list[MergedMessage], title: str) -> str:
    conflict_count = sum(1 for m in messages if m.conflicts)
    missing_attachments = sum(
        1 for m in messages for v in m.versions for a in v.attachments if a.status == "missing"
    )
    missing_tz = sum(1 for m in messages for v in m.versions if v.tz_missing)
    lines = [
        "---",
        f"title: {json.dumps(title)}",
        "---",
        "",
        f"# {title}",
        "",
        "## Export provenance",
        "",
        "| Export | Messages | SHA-256 |",
        "| --- | ---: | --- |",
    ]
    for src in sources:
        lines.append(f"| `{src['file']}` | {src['messages']} | `{src['sha256']}` |")
    lines.extend([
        "",
        f"Merged {len(messages)} messages across {len(sources)} exports. "
        f"Conflicts kept {conflict_count}. Missing attachments {missing_attachments}. "
        f"Timestamps without time zones {missing_tz}.",
        "",
        "## Timeline",
        "",
    ])
    for msg in messages:
        header = f"### Message `{msg.message_id}`"
        if msg.conflicts:
            header += f" (conflict in {', '.join(msg.conflicts)})"
        lines.append(header)
        lines.append("")
        seen_in = ", ".join(f"`{name}`" for name, _ in msg.provenance)
        lines.append(f"- Seen in {seen_in}")
        for idx, version in enumerate(msg.versions, start=1):
            label = f"Version {idx} from `{version.export_name}`" if len(msg.versions) > 1 else f"Source `{version.export_name}`"
            ts_note = f"{version.timestamp} (missing time zone)" if version.tz_missing else (version.timestamp or "no timestamp")
            meta_parts = [label, f"sender `{version.sender}`", f"time `{ts_note}`"]
            if version.reply_to:
                meta_parts.append(f"reply to `{version.reply_to}`")
            if version.edited:
                meta_parts.append("edited")
            lines.append(f"- {'; '.join(meta_parts)}")
            lines.append("")
            for body_line in (version.text or "(empty)").splitlines():
                lines.append(f"  > {body_line}")
            lines.append("")
            for att in version.attachments:
                tag = "MISSING ATTACHMENT" if att.status == "missing" else "attachment"
                digest_part = f" `{att.sha256}`" if att.sha256 else ""
                lines.append(f"  - {tag} `{att.name}` (`{att.path}`){digest_part}")
            if version.attachments:
                lines.append("")
    return "\n".join(lines).rstrip() + "\n"


def build_report(sources: list[dict[str, str]], messages: list[MergedMessage]) -> dict[str, Any]:
    return {
        "sources": sources,
        "message_count": len(messages),
        "conflict_count": sum(1 for m in messages if m.conflicts),
        "missing_attachment_count": sum(
            1 for m in messages for v in m.versions for a in v.attachments if a.status == "missing"
        ),
        "missing_timezone_count": sum(1 for m in messages for v in m.versions if v.tz_missing),
        "messages": [
            {
                "message_id": m.message_id,
                "conflicts": list(m.conflicts),
                "provenance": [{"export": name, "sha256": digest} for name, digest in m.provenance],
                "versions": [asdict(v) for v in m.versions],
            }
            for m in messages
        ],
    }


def write_output(markdown: str, output: Path | None, weavon_bin: str) -> None:
    if output is None:
        print(markdown, end="")
        return
    suffix = output.suffix.lower()
    if suffix in (".md", ".markdown", ".txt"):
        output.write_text(markdown, encoding="utf-8")
        return
    with tempfile.TemporaryDirectory(prefix="weavon-chat-merge-") as tmp:
        src = Path(tmp) / "merged.md"
        src.write_text(markdown, encoding="utf-8")
        cmd = [weavon_bin, "--sandbox", str(src), "-s", "-o", str(output)]
        subprocess.run(cmd, check=True, stdin=subprocess.DEVNULL)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Merge chat exports by stable message ID while keeping conflicts and provenance.")
    parser.add_argument("exports", nargs="+", type=Path)
    parser.add_argument("-o", "--output", type=Path)
    parser.add_argument("--json-report", type=Path)
    parser.add_argument("--attachments-dir", type=Path)
    parser.add_argument("--title", default="Merged chat record")
    parser.add_argument("--weavon", default=os.environ.get("WEAVON_BIN", "weavon"))
    args = parser.parse_args(argv)
    try:
        sources, messages = merge_exports(args.exports, args.attachments_dir)
        markdown = render_markdown(sources, messages, args.title)
        write_output(markdown, args.output, args.weavon)
        if args.json_report:
            args.json_report.write_text(json.dumps(build_report(sources, messages), indent=2) + "\n", encoding="utf-8")
    except (OSError, ValueError, KeyError, json.JSONDecodeError, subprocess.CalledProcessError) as exc:
        parser.error(str(exc))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
