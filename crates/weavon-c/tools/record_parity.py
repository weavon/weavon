#!/usr/bin/env python3
"""Record the expected results of the cross-interface parity tests."""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

PARITY = Path(__file__).resolve().parent.parent / "tests" / "parity"
FIXTURE_ADDRESSES = {"notes.md": "b2", "page.html": "b2", "table.csv": "b1", "report.docx": "b2"}
ADDRESSES = {
    "contract.md": [
        "h4", "h4.2", "h4.10", "b4", "b5",
        "h4.1", "h9", "b99", "p1", "p1/b1", "Summary/A1:B2", "#", "other.md#b1",
    ],
    "numbered.docx": ["h1", "h1.2", "b1", "h4.2", "p1"],
    "deck.pptx": ["p1", "p2", "p3", "p3/b2", "h4.2", "p4", "p3/b9", "b1", "Summary/A1:B2"],
    "report.pdf": ["p1", "p2", "p1/b1", "h4.2", "p3", "p1/b99", "b1", "Summary/A1:B2"],
    "book.xlsx": [
        "Summary/A1:B2", "Summary/A2:B3", "Q1%23A%25C/A1:B2",
        "Summary/D9:E9", "Empty/A1:A1", "Nope/A1:A1", "b1", "p1", "h4.2",
    ],
}
ADDRESSES["book.ods"] = ADDRESSES["book.xlsx"]
CHUNK_OPTIONS = {"max_tokens": 40, "overlap_tokens": 8}
ENVELOPE_KEYS = ("schema", "schema_version", "untrusted")
VERSION = re.compile(r"^weavon-[^/]+/")


class Mcp:
    def __init__(self, weavon: str) -> None:
        self.process = subprocess.Popen(
            [weavon, "mcp"],
            cwd=PARITY,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            encoding="utf-8",
        )
        self.next_id = 0
        self.request("initialize", {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "record_parity", "version": "1"},
        })
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message: dict) -> None:
        assert self.process.stdin is not None
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()

    def request(self, method: str, params: dict) -> dict:
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        assert self.process.stdout is not None
        for line in self.process.stdout:
            reply = json.loads(line)
            if reply.get("id") == self.next_id:
                if "error" in reply:
                    raise RuntimeError(f"{method}: {reply['error']}")
                return reply["result"]
        raise RuntimeError(f"weavon mcp stopped before the reply to {method}")

    def tool(self, name: str, arguments: dict, refusal: bool = False) -> dict:
        result = self.request("tools/call", {"name": name, "arguments": arguments})
        content = result["structuredContent"]
        if refusal and result.get("isError"):
            return {"error": content["diagnostics"][0]["message"]}
        if result.get("isError"):
            raise RuntimeError(f"{name} {arguments}: {content}")
        if content.get("untrusted") is not True or result["_meta"].get("untrusted") is not True:
            raise RuntimeError(f"{name} did not mark the document as untrusted")
        if name == "inspect":
            for item in content["parts"] + content["outline"]:
                item.pop("location", None)
        if name == "check":
            for finding in content["findings"]:
                if finding.pop("untrusted") is not True or finding.pop("revision") != content["revision"]:
                    raise RuntimeError("A finding has no trust marker or names another revision")
                finding.pop("help")
        return {key: value for key, value in content.items() if key not in ENVELOPE_KEYS}

    def close(self) -> None:
        assert self.process.stdin is not None
        self.process.stdin.close()
        self.process.wait(timeout=30)


def without_version(value):
    if isinstance(value, dict):
        return {
            key: VERSION.sub("weavon-VERSION/", item) if key == "analysis_id" else without_version(item)
            for key, item in value.items()
        }
    if isinstance(value, list):
        return [without_version(item) for item in value]
    return value


def chunks(weavon: str, fixture: str) -> list:
    argv = [
        weavon, "chunk",
        "--max-tokens", str(CHUNK_OPTIONS["max_tokens"]),
        "--overlap", str(CHUNK_OPTIONS["overlap_tokens"]),
        fixture,
    ]
    output = subprocess.run(argv, cwd=PARITY, check=True, capture_output=True, text=True).stdout
    return [json.loads(line) for line in output.splitlines() if line]


def record(weavon: str) -> dict[str, str]:
    mcp = Mcp(weavon)
    files = {}
    try:
        for fixture, address in FIXTURE_ADDRESSES.items():
            expected = {
                "source": fixture,
                "address": address,
                "chunk_options": CHUNK_OPTIONS,
                "inspect": mcp.tool("inspect", {"path": fixture}),
                "extract": mcp.tool("read", {"path": fixture}),
                "extract_address": mcp.tool("read", {"path": fixture, "address": address}),
                "check": mcp.tool("check", {"path": fixture, "checks": "lint"}),
                "chunks": chunks(weavon, fixture),
            }
            text = json.dumps(without_version(expected), indent=2, ensure_ascii=False) + "\n"
            files[f"{fixture}.json"] = text
        addresses = {
            fixture: {
                "inspect": mcp.tool("inspect", {"path": f"addresses/{fixture}"}),
                "read": {
                    address: mcp.tool("read", {"path": f"addresses/{fixture}", "address": address}, refusal=True)
                    for address in addresses
                },
            }
            for fixture, addresses in ADDRESSES.items()
        }
        files["addresses.json"] = json.dumps(without_version(addresses), indent=2, ensure_ascii=False) + "\n"
    finally:
        mcp.close()
    return files


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--weavon", default="weavon", help="the weavon program")
    parser.add_argument("--check", action="store_true", help="compare and change no file")
    args = parser.parse_args()
    expected_dir = PARITY / "expected"
    differ = []
    for name, text in record(args.weavon).items():
        path = expected_dir / name
        if args.check:
            if not path.is_file() or path.read_text(encoding="utf-8") != text:
                differ.append(name)
        else:
            expected_dir.mkdir(exist_ok=True)
            path.write_text(text, encoding="utf-8")
    for name in differ:
        print(f"record_parity: {name} differs from the Rust program", file=sys.stderr)
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
