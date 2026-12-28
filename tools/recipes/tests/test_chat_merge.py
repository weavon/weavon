from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

from support import live, recipe, weavon, weavon_bin


class ChatMergeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="weavon-chat-merge-")
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def test_chat_merge_conflicts_keeps_all_ten_planted_conflicts(self) -> None:
        export_a = {"messages": []}
        export_b = {"messages": []}
        for i in range(1, 11):
            ts = f"2026-12-20T10:{i:02d}:00Z"
            export_a["messages"].append({
                "id": f"msg-{i:02d}",
                "sender": "alice",
                "timestamp": ts,
                "text": f"Export A version of message {i}",
            })
            export_b["messages"].append({
                "id": f"msg-{i:02d}",
                "sender": "alice" if i <= 8 else "bob",
                "timestamp": ts if i != 7 else f"2026-12-20T10:{i:02d}:30Z",
                "text": f"Export B altered message {i}",
            })
        export_a["messages"].append({
            "id": "msg-shared",
            "sender": "carol",
            "timestamp": "2026-12-20T11:00:00Z",
            "text": "Identical copy in both exports.",
        })
        export_b["messages"].append({
            "id": "msg-shared",
            "sender": "carol",
            "timestamp": "2026-12-20T11:00:00Z",
            "text": "Identical copy in both exports.",
        })
        file_a = self.root / "export_a.json"
        file_b = self.root / "export_b.json"
        out_md = self.root / "merged.md"
        report_path = self.root / "report.json"
        file_a.write_text(json.dumps(export_a), encoding="utf-8")
        file_b.write_text(json.dumps(export_b), encoding="utf-8")

        result = recipe(
            "chat_merge.py",
            str(file_a),
            str(file_b),
            "-o",
            str(out_md),
            "--json-report",
            str(report_path),
        )
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        report = json.loads(report_path.read_text(encoding="utf-8"))
        self.assertEqual(report["message_count"], 11)
        self.assertEqual(report["conflict_count"], 10)

        by_id = {row["message_id"]: row for row in report["messages"]}
        for i in range(1, 11):
            row = by_id[f"msg-{i:02d}"]
            self.assertEqual(len(row["versions"]), 2)
            self.assertIn("text", row["conflicts"])
        self.assertIn("timestamp", by_id["msg-07"]["conflicts"])
        self.assertIn("sender", by_id["msg-09"]["conflicts"])
        self.assertEqual(by_id["msg-shared"]["conflicts"], [])
        self.assertEqual(len(by_id["msg-shared"]["versions"]), 1)
        self.assertEqual(len(by_id["msg-shared"]["provenance"]), 2)

        md_text = out_md.read_text(encoding="utf-8")
        self.assertIn("Conflicts kept 10.", md_text)
        for i in range(1, 11):
            self.assertIn(f"Export A version of message {i}", md_text)
            self.assertIn(f"Export B altered message {i}", md_text)

    def test_missing_attachments_and_missing_timezone_are_flagged(self) -> None:
        files_dir = self.root / "attachments"
        files_dir.mkdir()
        (files_dir / "present.txt").write_text("ok", encoding="utf-8")
        payload = {
            "messages": [
                {
                    "id": "m1",
                    "sender": "dana",
                    "timestamp": "2026-12-20T08:30:00",
                    "text": "See attached files.",
                    "attachments": [
                        {"name": "present.txt", "path": "present.txt"},
                        {"name": "lost.pdf", "path": "lost.pdf"},
                        {"name": "dropped.png", "path": "dropped.png", "missing": True},
                    ],
                }
            ]
        }
        src = self.root / "chat.json"
        out_md = self.root / "out.md"
        rep = self.root / "report.json"
        src.write_text(json.dumps(payload), encoding="utf-8")

        result = recipe(
            "chat_merge.py",
            str(src),
            "--attachments-dir",
            str(files_dir),
            "-o",
            str(out_md),
            "--json-report",
            str(rep),
        )
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        report = json.loads(rep.read_text(encoding="utf-8"))
        self.assertEqual(report["missing_attachment_count"], 2)
        self.assertEqual(report["missing_timezone_count"], 1)
        md = out_md.read_text(encoding="utf-8")
        self.assertIn("MISSING ATTACHMENT `lost.pdf`", md)
        self.assertIn("MISSING ATTACHMENT `dropped.png`", md)
        self.assertIn("(missing time zone)", md)

    def test_chatgpt_and_claude_export_shapes_merge_cleanly(self) -> None:
        chatgpt = {
            "mapping": {
                "n1": {
                    "parent": None,
                    "message": {
                        "id": "turn-1",
                        "author": {"role": "user"},
                        "create_time": 1700000000,
                        "content": {"parts": ["Hello from ChatGPT"]},
                    },
                }
            }
        }
        claude = {
            "chat_messages": [
                {
                    "id": "turn-2",
                    "sender": "assistant",
                    "created_at": "2026-12-20T12:00:00Z",
                    "text": "Reply from Claude",
                }
            ]
        }
        a = self.root / "chatgpt.json"
        b = self.root / "claude.json"
        rep = self.root / "rep.json"
        a.write_text(json.dumps(chatgpt), encoding="utf-8")
        b.write_text(json.dumps(claude), encoding="utf-8")

        result = recipe("chat_merge.py", str(a), str(b), "--json-report", str(rep))
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        report = json.loads(rep.read_text(encoding="utf-8"))
        self.assertEqual(report["message_count"], 2)
        texts = [m["versions"][0]["text"] for m in report["messages"]]
        self.assertEqual(texts, ["Hello from ChatGPT", "Reply from Claude"])

    @live
    def test_live_renders_html_and_composes_with_weavon_build(self) -> None:
        a = self.root / "a.json"
        b = self.root / "b.json"
        a.write_text(json.dumps({"messages": [{"id": "k1", "sender": "alice", "timestamp": "2026-12-20T09:00:00Z", "text": "Original text"}]}), encoding="utf-8")
        b.write_text(json.dumps({"messages": [{"id": "k1", "sender": "alice", "timestamp": "2026-12-20T09:00:00Z", "text": "Edited text"}]}), encoding="utf-8")
        html_out = self.root / "merged.html"
        result = recipe("chat_merge.py", str(a), str(b), "--weavon", weavon_bin(), "-o", str(html_out))
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        html = " ".join(html_out.read_text(encoding="utf-8").split())
        self.assertIn("Original text", html)
        self.assertIn("Edited text", html)
        self.assertIn("conflict in text", html)

        cover = self.root / "cover.md"
        cover.write_text("# Evidence bundle\n\nTwo chat exports follow.\n", encoding="utf-8")
        merged_md = self.root / "merged.md"
        self.assertEqual(recipe("chat_merge.py", str(a), str(b), "-o", str(merged_md)).returncode, 0)
        dossier = self.root / "dossier.html"
        weavon("build", str(cover), str(merged_md), "-s", "-o", str(dossier))
        built = dossier.read_text(encoding="utf-8")
        self.assertIn("Evidence bundle", built)
        self.assertIn("Edited text", built)


if __name__ == "__main__":
    unittest.main()
