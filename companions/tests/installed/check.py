"""Replay synthetic service fixtures against two pinned installations on macOS."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import statistics
import struct
import subprocess
import sys

PEERS = {
    "press": {"pdf.brotli", "invoice.xml", "pdf.brotli.decode", "invoice.validate",
              "xlsx.calculate", "current.consolidate", "report.rollover", "update.rollover",
              "chart.extract", "extract.chart"},
    "proof": {"pdf.glyphs"},
}
PREFIX = struct.Struct("<IQ")


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def frames(data):
    while data:
        header, body = PREFIX.unpack_from(data)
        start = PREFIX.size + header
        end = start + body
        require(0 < header <= 4096 and end <= len(data), "invalid frame size")
        yield json.loads(data[PREFIX.size:start]), data[start:end]
        data = data[end:]


def frame(header):
    wire = json.dumps(header, separators=(",", ":")).encode()
    return PREFIX.pack(len(wire), 0) + wire


def invoke(peer, path, digest, config, data, expected_status=0):
    require(path.is_absolute() and path == path.resolve(strict=True), "use installed absolute paths")
    require(hashlib.sha256(path.read_bytes()).hexdigest() == digest, "installation digest mismatch")
    env = {f"WEAVON_{peer.upper()}_CONFIG": config, "LC_ALL": "C"}
    result = subprocess.run(["/usr/bin/time", "-l", str(path)], input=data, env=env,
                            cwd=path.parent, capture_output=True, timeout=35)
    require(result.returncode == expected_status, result.stderr)
    rss = re.search(rb"(\d+)\s+maximum resident set size", result.stderr)
    require(rss is not None and int(rss[1]) > 0, "missing macOS RSS")
    return result.stdout, int(rss[1])


def exercise(peer, path, digest, directory):
    samples = []
    advertised = set()
    for op in sorted(PEERS[peer]):
        config = (directory / (op + ".config")).read_text()
        data = (directory / (op + ".input")).read_bytes()
        expected = (directory / (op + ".output")).read_bytes()
        (hello, _), (job, _) = frames(data)
        (ready, _), (done, body) = frames(expected)
        require(hello["t"] == "hello" and job["op"] == op and ready["name"] == peer
                and op in ready["ops"] and done["t"] == "done" and done["id"] == job["id"]
                and 0 < len(body) <= job["max_out"], op)
        advertised.update(ready["ops"])
        values = []
        for _ in range(5):
            out, rss = invoke(peer, path, digest, config, data)
            require(out == expected, f"{op} response differs")
            values.append(rss)
        samples.extend(values)
        print(op, "response bytes", len(body), "RSS bytes", *values)
        bad_hello = frame(dict(hello, protocol="unsupported"))
        out, _ = invoke(peer, path, digest, config, bad_hello, 2)
        require(not out, "replied to an invalid handshake")
        disabled = frame(hello) + frame(dict(job, op="unlisted"))
        out, _ = invoke(peer, path, digest, config, disabled)
        (_, _), (fail, body) = frames(out)
        require(fail["t"] == "fail" and fail["code"] == "unsupported" and not body, op)
    require(advertised == PEERS[peer], f"unverified operations {advertised ^ PEERS[peer]}")
    print(peer, path.stat().st_size, "installed bytes", len(samples), "runs, RSS min/median/max",
          min(samples), statistics.median(samples), max(samples))


def main():
    require(sys.platform == "darwin", "RSS units in this check are Darwin bytes")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixtures", type=Path)
    for name in PEERS:
        parser.add_argument("--" + name, nargs=2, required=True, metavar=("ABSOLUTE_PATH", "SHA256"))
    args = parser.parse_args()
    for name in PEERS:
        program, pin = getattr(args, name)
        exercise(name, Path(program), pin, args.fixtures)


if __name__ == "__main__":
    main()
