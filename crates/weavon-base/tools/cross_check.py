"""Compare the digests and the Deflate codec of `weavon-base` with the Python standard library.

Run it in the workspace. `CARGO_TARGET_DIR` selects the target directory, as for Cargo.
"""

import hashlib
import math
import random
import struct
import subprocess
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools"))
from paths import cargo_binary  # noqa: E402


def compare(actual, expected):
    if actual != expected:
        raise AssertionError((len(actual), len(expected), actual[:64], expected[:64]))


def send(proc, mode, data):
    proc.stdin.write(mode + struct.pack("<I", len(data)) + data)
    proc.stdin.flush()


def hashes(proc):
    for size in range(261):
        data = bytes((i * 103 + size) % 256 for i in range(size))
        send(proc, b"h", data)
        compare(proc.stdout.read(32), hashlib.sha256(data).digest())
        compare(proc.stdout.read(64), hashlib.sha512(data).digest())
    print("hashlib matched 261 lengths per algorithm, one-shot and streamed.")


def codec(proc, mode, data):
    send(proc, mode, data)
    (size,) = struct.unpack("<I", proc.stdout.read(4))
    result = proc.stdout.read(size)
    if len(result) != size:
        raise ValueError("Incomplete response")
    return result


def check_deep_tree(raw):
    bits = int.from_bytes(raw[:700], "little")

    def read(n):
        nonlocal bits
        v = bits & ((1 << n) - 1)
        bits >>= n
        return v

    read(1)
    if read(2) != 2:
        raise AssertionError("Expected dynamic block")
    n = 257 + read(5)
    d = 1 + read(5)
    c = 4 + read(4)
    codes = [0] * 19
    for i in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15][:c]:
        codes[i] = read(3)
    decode = {}
    value = 0
    for width in range(1, 8):
        value *= 2
        for symbol, length in enumerate(codes):
            if length == width:
                decode[width, value] = symbol
                value += 1
    seq = []
    seen = set()
    while len(seq) < n + d:
        value = 0
        for width in range(1, 8):
            value = 2 * value + read(1)
            if (width, value) in decode:
                break
        symbol = decode[width, value]
        seen.add(symbol)
        if symbol < 16:
            seq.append(symbol)
        elif symbol == 16:
            seq.extend([seq[-1]] * (3 + read(2)))
        elif symbol == 17:
            seq.extend([0] * (3 + read(3)))
        else:
            seq.extend([0] * (11 + read(7)))
    if (
        len(seq) != n + d
        or max(seq) != 15
        or max(codes) != 7
        or not {16, 17, 18} <= seen
    ):
        raise AssertionError((max(seq), max(codes), seen))
    for tree, limit in [(seq[:n], 15), (seq[n:], 15), (codes, 7)]:
        if sum(1 << (limit - k) for k in tree if k) != 1 << limit:
            raise AssertionError("Incomplete Huffman tree")


def compression(proc):
    rng = random.Random(431)
    cases = [
        b"",
        b"x",
        b"aaaa",
        bytes(range(256)),
        bytes(range(256)) * 1000,
        b"word " * 50000,
        bytes(18000000),
    ]
    prefix = rng.randbytes(258)
    structured = [b"<a>word</a>" * 7000, b'{"a":true}' * 7000, b"weave " * 12000]
    skew = random.Random(83)
    stress = bytearray()
    for _ in range(11000):
        stress.append(skew.randrange(185) + 64)
        stress.append(min(63, int(skew.expovariate(math.log(1.8)))))
    stress = bytes(stress)
    cases.append(stress)
    cases.extend(structured)
    cases.extend(
        [
            prefix + bytes(32768 - len(prefix)) + prefix,
            b"x" * 65535 + rng.randbytes(16000) + b"y" * 65535,
        ]
    )
    for n in [127, 258, 259, 1024, 32768, 65534, 65535, 65536, 102399]:
        cases.extend([rng.randbytes(n), bytes(rng.randrange(8) for _ in range(n))])
    for window, decode in [(-15, b"r"), (15, b"z")]:
        blocks = [0, 0, 0]
        encoded = 0
        adaptive = [0, 0, 0]
        for data in cases:
            for level, strategy in [
                (0, 0),
                (6, zlib.Z_FIXED),
                (9, 0),
                (6, zlib.Z_HUFFMAN_ONLY),
            ]:
                obj = zlib.compressobj(level, zlib.DEFLATED, window, 8, strategy)
                packet = obj.compress(data) + obj.flush()
                blocks[(packet[0 if window < 0 else 2] >> 1) & 3] += 1
                compare(codec(proc, decode, packet), data)
            for mode in [b"s", b"f"] if window < 0 else [b"S", b"F"]:
                packet = codec(proc, mode, data)
                compare(zlib.decompress(packet, window), data)
                compare(codec(proc, decode, packet), data)
                if mode.lower() == b"f":
                    kind = (packet[0 if window < 0 else 2] >> 1) & 3
                    adaptive[kind] += 1
                    if data == stress:
                        check_deep_tree(packet if window < 0 else packet[2:])
                        print(
                            f"{window} depths 15 and 7, repeat codes 16, 17 and 18, complete trees."
                        )
                    if data in structured:
                        obj = zlib.compressobj(
                            9, zlib.DEFLATED, window, 8, zlib.Z_FIXED
                        )
                        fixed = obj.compress(data) + obj.flush()
                        if kind != 2 or len(packet) * 2 >= len(fixed):
                            raise AssertionError((kind, len(packet), len(fixed)))
                        print(f"{window} adaptive={len(packet)} fixed={len(fixed)}")
                encoded += 1
        if not all(blocks) or not all(adaptive):
            raise AssertionError("The corpus missed a block type")
        print(
            f"{decode!r} matched Python. First blocks by type {blocks}. Rust streams {encoded}. Adaptive {adaptive}."
        )


if __name__ == "__main__":
    try:
        compare(b"bad", b"good")
    except AssertionError:
        pass
    else:
        raise RuntimeError("The comparison missed a difference.")
    build = "cargo build --release -p weavon-base --features deflate --example cross_check"
    subprocess.run(build.split(), cwd=ROOT, check=True)
    driver = cargo_binary("cross_check", "release", example=True)
    with subprocess.Popen(
        [driver], stdin=subprocess.PIPE, stdout=subprocess.PIPE
    ) as process:
        hashes(process)
        compression(process)
        process.stdin.close()
        if process.wait() != 0:
            raise RuntimeError("The Rust driver failed.")
