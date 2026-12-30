"""Read a PNG from stdin and compare decoded RGBA with a raw premultiplied frame."""
import struct
import sys
import zlib


def decode(image):
    assert image[:8] == b"\x89PNG\r\n\x1a\n"
    pos = 8
    payload = bytearray()
    chunks = []
    while pos < len(image):
        n, tag = struct.unpack_from(">I4s", image, pos)
        body = image[pos + 8:pos + 8 + n]
        crc, = struct.unpack_from(">I", image, pos + 8 + n)
        assert zlib.crc32(tag + body) == crc
        chunks.append(tag)
        if tag == b"IHDR":
            width, height, bits, color, compression, method, interlace = struct.unpack(">IIBBBBB", body)
            assert (bits, color, compression, method, interlace) == (8, 6, 0, 0, 0)
        elif tag == b"IDAT":
            payload.extend(body)
        pos += 12 + n
    assert chunks == [b"IHDR", b"IDAT", b"IEND"] and pos == len(image)
    raw = zlib.decompress(payload)
    stride = width * 4
    assert len(raw) == height * (stride + 1)
    prev = bytes(stride)
    output = bytearray()
    filters = set()
    for start in range(0, len(raw), stride + 1):
        kind = raw[start]
        filters.add(kind)
        row = bytearray(raw[start + 1:start + 1 + stride])
        assert 0 <= kind <= 4
        if kind == 2:
            row = bytearray((a + b) & 255 for a, b in zip(row, prev))
        elif kind:
            for i in range(stride):
                a = row[i - 4] if i >= 4 else 0
                b = prev[i]
                c = prev[i - 4] if i >= 4 else 0
                if kind == 4:
                    p = a + b - c
                    prediction = min((a, b, c), key=lambda v: abs(p - v))
                else:
                    prediction = (0, a, b, (a + b) // 2)[kind]
                row[i] = (row[i] + prediction) & 255
        output.extend(row)
        prev = row
    return output, filters, (payload[2] >> 1) & 3


if __name__ == "__main__":
    n, = struct.unpack(">I", sys.stdin.buffer.read(4))
    expected = sys.stdin.buffer.read(n)
    image = sys.stdin.buffer.read()
    pixels, filters, block = decode(image)
    assert len(pixels) == n
    for i in range(0, n, 4):
        a = pixels[i + 3]
        for j in range(i, i + 3):
            pixels[j] = (pixels[j] * a + 127) // 255
    assert pixels == expected
    assert filters == set(range(5)) and block == 2
    print("PNG bytes", len(image), "RGBA bytes", n, "filters", sorted(filters), "first block", block)
