#!/usr/bin/env python3

from __future__ import annotations

import argparse
import email
import email.policy
import json
import mimetypes
import os
import re
import subprocess
from email.message import EmailMessage
from pathlib import Path
from typing import Any
from urllib.parse import unquote

RECIPES = Path(__file__).resolve().parent
GMAIL_CLIP_BYTES = 102_400
IMG_SRC_RE = re.compile(r"""(<img\b[^>]*\bsrc=)(["'])([^"']+)\2""", re.IGNORECASE)
DISALLOWED_TAG_RE = re.compile(r"<\s*(script|form|iframe|object|embed)\b", re.IGNORECASE)
EXTERNAL_CSS_RE = re.compile(r"<link\b[^>]*rel=[\"']?stylesheet", re.IGNORECASE)
MODERN_LAYOUT_RE = re.compile(r"display\s*:\s*(flex|inline-flex|grid|inline-grid)\b", re.IGNORECASE)
FIXED_POS_RE = re.compile(r"position\s*:\s*(fixed|sticky)\b", re.IGNORECASE)
CID_REF_RE = re.compile(r"""src=["']cid:([^"']+)["']""", re.IGNORECASE)


def render_parts(source: Path, weavon_bin: str) -> tuple[str, str]:
    html_out = subprocess.check_output(
        [weavon_bin, str(source), "-t", str(RECIPES / "email-html.lua")],
        stdin=subprocess.DEVNULL,
    ).decode("utf-8")
    plain_out = subprocess.check_output(
        [weavon_bin, "--sandbox", str(source), "-t", "plain", "--wrap=none"],
        stdin=subprocess.DEVNULL,
    ).decode("utf-8")
    return html_out, plain_out


def embed_local_images(html_text: str, base_dir: Path) -> tuple[str, list[dict[str, Any]]]:
    embedded: list[dict[str, Any]] = []
    seen: dict[Path, str] = {}
    root = base_dir.resolve()

    def swap(match: re.Match[str]) -> str:
        prefix, quote, raw_src = match.groups()
        lower = raw_src.lower()
        if lower.startswith(("http://", "https://", "cid:", "data:")):
            return match.group(0)
        candidate = (root / unquote(raw_src, errors="strict")).resolve()
        if not candidate.is_relative_to(root):
            raise ValueError(f"Image path {raw_src!r} escapes the input folder.")
        if not candidate.is_file():
            raise ValueError(f"Image file not found: {raw_src}")
        cid = seen.get(candidate)
        if cid is None:
            cid = f"img{len(embedded) + 1}@weavon.local"
            seen[candidate] = cid
            mime, _ = mimetypes.guess_type(candidate.name)
            maintype, _, subtype = (mime or "application/octet-stream").partition("/")
            data = candidate.read_bytes()
            embedded.append({
                "cid": cid,
                "filename": candidate.name,
                "maintype": maintype,
                "subtype": subtype or "octet-stream",
                "bytes": len(data),
                "data": data,
            })
        return f"{prefix}{quote}cid:{cid}{quote}"

    rewritten = IMG_SRC_RE.sub(swap, html_text)
    return rewritten, embedded


def build_eml(
    html_text: str,
    plain_text: str,
    embedded: list[dict[str, Any]],
    sender: str,
    recipient: str,
    subject: str,
) -> bytes:
    msg = EmailMessage()
    msg["From"] = sender
    msg["To"] = recipient
    msg["Subject"] = subject
    msg.set_content(plain_text, charset="utf-8")
    msg.add_alternative(html_text, subtype="html", charset="utf-8")
    if embedded:
        html_part = msg.get_body(preferencelist=("html",))
        assert html_part is not None
        for item in embedded:
            html_part.add_related(
                item["data"],
                maintype=item["maintype"],
                subtype=item["subtype"],
                cid=f"<{item['cid']}>",
                filename=item["filename"],
                disposition="inline",
            )
    return msg.as_bytes(policy=email.policy.SMTP)


def check_email_matrix(html_text: str, eml_bytes: bytes) -> dict[str, list[str]]:
    parsed = email.message_from_bytes(eml_bytes, policy=email.policy.default)
    plain_part = parsed.get_body(preferencelist=("plain",))
    html_part = parsed.get_body(preferencelist=("html",))
    cids_present: set[str] = set()
    image_mime_ok = True
    for part in parsed.walk():
        cid = part.get("Content-ID")
        if cid:
            cids_present.add(cid.strip().strip("<>"))
            if part.get_content_maintype() != "image":
                image_mime_ok = False
    cid_refs = set(CID_REF_RE.findall(html_text))

    outlook: list[str] = []
    if "<!--[if mso]>" not in html_text:
        outlook.append("missing MSO conditional wrapper")
    if 'role="presentation"' not in html_text or 'cellpadding="0"' not in html_text:
        outlook.append("layout table missing presentation or zero cellpadding")
    if MODERN_LAYOUT_RE.search(html_text):
        outlook.append("uses CSS flex or grid")
    if FIXED_POS_RE.search(html_text):
        outlook.append("uses CSS fixed or sticky positioning")
    if "<p " in html_text and "style=" not in html_text:
        outlook.append("paragraphs missing inline styles")

    gmail: list[str] = []
    if DISALLOWED_TAG_RE.search(html_text):
        gmail.append("contains disallowed active tag (script, form, iframe, object, or embed)")
    if EXTERNAL_CSS_RE.search(html_text):
        gmail.append("contains external stylesheet link")
    if len(html_text.encode("utf-8")) > GMAIL_CLIP_BYTES:
        gmail.append(f"HTML exceeds Gmail 102 KB clip limit ({len(html_text.encode('utf-8'))} bytes)")
    missing_cids = sorted(cid_refs - cids_present)
    if missing_cids:
        gmail.append(f"unresolved cid references: {', '.join(missing_cids)}")

    apple_mail: list[str] = []
    if plain_part is None or not plain_part.get_content().strip():
        apple_mail.append("missing non-empty text/plain alternative")
    if html_part is None or not html_part.get_content().strip():
        apple_mail.append("missing non-empty text/html alternative")
    if 'charset="utf-8"' not in html_text.lower():
        apple_mail.append("missing UTF-8 meta charset")
    if 'name="viewport"' not in html_text.lower():
        apple_mail.append("missing viewport meta tag")
    if not image_mime_ok:
        apple_mail.append("Content-ID part does not carry an image MIME type")

    return {"outlook": outlook, "gmail": gmail, "apple_mail": apple_mail}


def package_email(
    source: Path,
    output: Path,
    sender: str,
    recipient: str,
    subject: str,
    weavon_bin: str,
) -> dict[str, Any]:
    html_raw, plain_text = render_parts(source, weavon_bin)
    html_cid, embedded = embed_local_images(html_raw, source.parent)
    eml_bytes = build_eml(html_cid, plain_text, embedded, sender, recipient, subject)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(eml_bytes)
    html_bytes = len(html_cid.encode("utf-8"))
    plain_bytes = len(plain_text.encode("utf-8"))
    image_bytes = sum(item["bytes"] for item in embedded)
    matrix = check_email_matrix(html_cid, eml_bytes)
    return {
        "output": str(output),
        "html_bytes": html_bytes,
        "plain_bytes": plain_bytes,
        "image_count": len(embedded),
        "image_bytes": image_bytes,
        "eml_bytes": len(eml_bytes),
        "gmail_clip_limit_bytes": GMAIL_CLIP_BYTES,
        "gmail_clipped": html_bytes > GMAIL_CLIP_BYTES,
        "cids": [item["cid"] for item in embedded],
        "matrix": matrix,
        "matrix_passed": all(not failures for failures in matrix.values()),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Package a document as an email-client-safe .eml with inline CSS and Content-ID images.")
    parser.add_argument("input", type=Path)
    parser.add_argument("-o", "--output", type=Path, required=True)
    parser.add_argument("--from", dest="sender", default="news@example.org")
    parser.add_argument("--to", dest="recipient", default="reader@example.org")
    parser.add_argument("--subject", default="Weavon Issue")
    parser.add_argument("--report", type=Path)
    parser.add_argument("--weavon", default=os.environ.get("WEAVON_BIN", "weavon"))
    args = parser.parse_args(argv)
    try:
        report = package_email(args.input, args.output, args.sender, args.recipient, args.subject, args.weavon)
        if args.report:
            args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print(
            f"Wrote {args.output.name} html {report['html_bytes']} B, "
            f"plain {report['plain_bytes']} B, images {report['image_count']} ({report['image_bytes']} B), "
            f"total {report['eml_bytes']} B."
        )
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as exc:
        parser.error(str(exc))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
