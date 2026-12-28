from __future__ import annotations

import base64
import email
import email.policy
import json
import tempfile
import unittest
from pathlib import Path

from support import RECIPES, live, recipe, weavon, weavon_bin

import email_html

PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="
)

ISSUE_MD = """---
title: Weekly Dispatch
subtitle: Issue 14 notes
---

## Highlights

Read the [release notes](https://example.org/release) and check `weavon --version`.

- First bullet point
- Second bullet point

> Quoted engineering update.

| Metric | Value |
| --- | --- |
| Binary | Zero bytes added |

![Chart dot](dot.png)
"""


class EmailHtmlTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="weavon-email-html-")
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def test_embed_decodes_local_image_paths_before_checking_the_folder(self) -> None:
        folder = self.root / "issue"
        folder.mkdir()
        (folder / "a b.png").write_bytes(PNG)
        html, images = email_html.embed_local_images('<img src="a%20b.png">', folder)
        self.assertEqual(html, '<img src="cid:img1@weavon.local">')
        self.assertEqual(images[0]["data"], PNG)

        outside = self.root / "outside.png"
        outside.write_bytes(PNG)
        (folder / "linked image.png").symlink_to(outside)
        for src in ("%2e%2e%2foutside.png", "linked%20image.png"):
            with self.subTest(src=src), self.assertRaisesRegex(ValueError, "escapes"):
                email_html.embed_local_images(f'<img src="{src}">', folder)

    @live
    def test_live_lua_writer_and_eml_package_pass_client_matrix(self) -> None:
        issue = self.root / "issue.md"
        img = self.root / "dot.png"
        issue.write_text(ISSUE_MD, encoding="utf-8")
        img.write_bytes(PNG)

        direct_html = self.root / "issue.html"
        weavon(str(issue), "-t", str(RECIPES / "email-html.lua"), "-o", str(direct_html))
        html_text = direct_html.read_text(encoding="utf-8")
        self.assertIn("<!--[if mso]>", html_text)
        self.assertIn('role="presentation"', html_text)
        self.assertIn("Weekly Dispatch", html_text)
        self.assertIn('src="dot.png"', html_text)

        eml_out = self.root / "issue.eml"
        report_out = self.root / "report.json"
        result = recipe(
            "email_html.py",
            str(issue),
            "--from",
            "editor@example.org",
            "--to",
            "reader@example.org",
            "--subject",
            "Issue 14",
            "--report",
            str(report_out),
            "--weavon",
            weavon_bin(),
            "-o",
            str(eml_out),
        )
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        report = json.loads(report_out.read_text(encoding="utf-8"))
        self.assertTrue(report["matrix_passed"], report["matrix"])
        self.assertEqual(report["matrix"], {"outlook": [], "gmail": [], "apple_mail": []})
        self.assertFalse(report["gmail_clipped"])
        self.assertEqual(report["image_count"], 1)
        self.assertEqual(report["image_bytes"], len(PNG))
        self.assertEqual(report["eml_bytes"], eml_out.stat().st_size)

        parsed = email.message_from_bytes(eml_out.read_bytes(), policy=email.policy.default)
        self.assertEqual(parsed["Subject"], "Issue 14")
        plain = parsed.get_body(preferencelist=("plain",))
        html_part = parsed.get_body(preferencelist=("html",))
        self.assertIsNotNone(plain)
        self.assertIsNotNone(html_part)
        self.assertIn("First bullet point", plain.get_content())
        self.assertIn("cid:img1@weavon.local", html_part.get_content())
        related = [p for p in parsed.walk() if p.get("Content-ID") == "<img1@weavon.local>"]
        self.assertEqual(len(related), 1)
        self.assertEqual(related[0].get_payload(decode=True), PNG)

    def test_matrix_catches_outlook_gmail_and_apple_mail_violations(self) -> None:
        bad_html = (
            '<html><body><div style="display:flex"><script>alert(1)</script>'
            '<img src="cid:missing@local"></div>' + ("x" * 103_000) + "</body></html>"
        )
        bad_eml = b"From: a@example.org\r\nTo: b@example.org\r\nContent-Type: text/html\r\n\r\n<p>only html</p>"
        matrix = email_html.check_email_matrix(bad_html, bad_eml)
        self.assertTrue(any("MSO" in item for item in matrix["outlook"]))
        self.assertTrue(any("flex" in item for item in matrix["outlook"]))
        self.assertTrue(any("disallowed active tag" in item for item in matrix["gmail"]))
        self.assertTrue(any("102 KB" in item for item in matrix["gmail"]))
        self.assertTrue(any("unresolved cid" in item for item in matrix["gmail"]))
        self.assertTrue(any("text/plain" in item for item in matrix["apple_mail"]))
        self.assertTrue(any("viewport" in item for item in matrix["apple_mail"]))


if __name__ == "__main__":
    unittest.main()
