#!/usr/bin/env python3
"""Writes and checks the encrypted PDF files of the PDF decryption tests.

The files use the standard security handler of ISO 32000-1, 7.6.3, and
ISO 32000-2, 7.6.4. Revisions 2 and 3 use RC4 with 40 and 128 bit keys,
revision 4 uses AES-128, and revisions 5 and 6 use AES-256.

The script takes MD5 and SHA-2 from hashlib and AES from the openssl
command, so it shares no code with the Rust reader. A fixed seed makes
the output the same on each run.

`write` writes the files to tests/fixtures/encrypted. `check` opens each
file with Poppler (pdfinfo and pdftotext) and compares the text with the
text that the tests expect.

Usage:
    python3 crates/weavon-pdf/tools/encrypted_fixtures.py write
    python3 crates/weavon-pdf/tools/encrypted_fixtures.py check
"""

import hashlib
import pathlib
import random
import subprocess
import sys
import zlib
from collections import namedtuple

OUT = pathlib.Path(__file__).resolve().parent.parent / "tests" / "fixtures" / "encrypted"
PAD = bytes.fromhex("28bf4e5e4e758a4164004e56fffa01082e2e00b6d0683e802f0ca9fe6453697a")
FILE_ID = bytes.fromhex("5765617669f6e2c4a1b3d5e7f9081a2b")
PRINT = 1 << 2
COPY = 1 << 4
ALL = -4
RESTRICTED = ALL & ~(PRINT | COPY)


def openssl(args, data):
    return subprocess.run(
        ["openssl", "enc", *args], input=data, capture_output=True, check=True
    ).stdout


def aes_cbc(key, iv, data, pad=True):
    args = [f"-aes-{len(key) * 8}-cbc", "-K", key.hex(), "-iv", iv.hex(), "-nosalt"]
    return openssl(args if pad else [*args, "-nopad"], data)


def aes_ecb(key, data):
    return openssl([f"-aes-{len(key) * 8}-ecb", "-K", key.hex(), "-nosalt", "-nopad"], data)


def rc4(key, data):
    state = list(range(256))
    j = 0
    for i in range(256):
        j = (j + state[i] + key[i % len(key)]) % 256
        state[i], state[j] = state[j], state[i]
    i = j = 0
    out = bytearray()
    for byte in data:
        i = (i + 1) % 256
        j = (j + state[i]) % 256
        state[i], state[j] = state[j], state[i]
        out.append(byte ^ state[(state[i] + state[j]) % 256])
    return bytes(out)


def md5(*parts):
    return hashlib.md5(b"".join(parts)).digest()


def padded(password):
    return (password + PAD)[:32]


def xor(key, value):
    return bytes(byte ^ value for byte in key)


class Legacy:
    """Revisions 2 to 4 (ISO 32000-1, Algorithm 1 in 7.6.2, and Algorithms 2
    to 5 in 7.6.3.3 and 7.6.3.4)."""

    def __init__(self, revision, length, user, owner, permissions, encrypt_metadata=True):
        self.revision = revision
        p = permissions.to_bytes(4, "little", signed=True)
        digest = md5(padded(owner or user))
        if revision >= 3:
            for _ in range(50):
                digest = md5(digest)
        owner_key = digest[:length]
        o = rc4(owner_key, padded(user))
        if revision >= 3:
            for value in range(1, 20):
                o = rc4(xor(owner_key, value), o)
        marker = b"\xff\xff\xff\xff" if revision >= 4 and not encrypt_metadata else b""
        digest = md5(padded(user), o, p, FILE_ID, marker)
        if revision >= 3:
            for _ in range(50):
                digest = md5(digest[:length])
        self.key = digest[:length]
        if revision == 2:
            u = rc4(self.key, PAD)
        else:
            u = rc4(self.key, md5(PAD, FILE_ID))
            for value in range(1, 20):
                u = rc4(xor(self.key, value), u)
            u += bytes(16)
        self.o, self.u = o, u

    def object_key(self, number, aes):
        salt = b"sAlT" if aes else b""
        digest = md5(self.key, number.to_bytes(4, "little")[:3], b"\x00\x00", salt)
        return digest[: min(len(self.key) + 5, 16)]


def hash_2b(password, salt, user, revision):
    """Returns the hash of revision 5 (SHA-256) or of revision 6 (ISO 32000-2,
    7.6.4.3.4, Algorithm 2.B), and True when the revision 6 loop stops on a
    last byte equal to the round count minus 32.

    Only in that case does a count of finished rounds give a different hash
    from a count that starts at zero.
    """
    k = hashlib.sha256(password + salt + user).digest()
    if revision == 5:
        return k, False
    rounds = 0
    while True:
        e = aes_cbc(k[:16], k[16:32], (password + k + user) * 64, pad=False)
        k = (hashlib.sha256, hashlib.sha384, hashlib.sha512)[int.from_bytes(e[:16], "big") % 3](e).digest()
        rounds += 1
        if rounds >= 64 and e[-1] <= rounds - 32:
            return k[:32], e[-1] == rounds - 32


class Modern:
    """Revisions 5 and 6 (ISO 32000-2, 7.6.4.4, Algorithms 8 to 10)."""

    def __init__(self, revision, user, owner, permissions, rng, boundary=False):
        self.revision = revision
        self.key = rng.randbytes(32)
        while True:
            user_salt = rng.randbytes(8)
            check, at_boundary = hash_2b(user, user_salt, b"", revision)
            if at_boundary or not boundary:
                break
        key_salt = rng.randbytes(8)
        self.u = check + user_salt + key_salt
        self.ue = aes_cbc(hash_2b(user, key_salt, b"", revision)[0], bytes(16), self.key, pad=False)
        owner_salt, owner_key_salt = rng.randbytes(8), rng.randbytes(8)
        self.o = hash_2b(owner, owner_salt, self.u, revision)[0] + owner_salt + owner_key_salt
        self.oe = aes_cbc(hash_2b(owner, owner_key_salt, self.u, revision)[0], bytes(16), self.key, pad=False)
        perms = permissions.to_bytes(4, "little", signed=True) + b"\xff\xff\xff\xffTadb" + rng.randbytes(4)
        self.perms = aes_ecb(self.key, perms)

    def object_key(self, number, aes):
        return self.key


def hexstring(data):
    return b"<" + data.hex().encode() + b">"


class Builder:
    def __init__(self, handler, aes, rng):
        self.handler, self.aes, self.rng = handler, aes, rng
        self.objects = {}

    def encrypt(self, number, data):
        key = self.handler.object_key(number, self.aes)
        if not self.aes:
            return rc4(key, data)
        iv = self.rng.randbytes(16)
        return iv + aes_cbc(key, iv, data)

    def string(self, number, text):
        return hexstring(self.encrypt(number, text))

    def stream(self, number, entries, data, encrypt=True):
        if encrypt:
            data = self.encrypt(number, data)
        body = b"<< " + entries + b" /Length " + str(len(data)).encode() + b" >>\nstream\n"
        self.objects[number] = body + data + b"\nendstream"

    def dict(self, number, body):
        self.objects[number] = body

    def write(self, trailer):
        out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
        offsets = {}
        for number in sorted(self.objects):
            offsets[number] = len(out)
            out += b"%d 0 obj\n" % number + self.objects[number] + b"\nendobj\n"
        size = max(self.objects) + 1
        start = len(out)
        out += b"xref\n0 %d\n0000000000 65535 f \n" % size
        for number in range(1, size):
            if number in offsets:
                out += b"%010d 00000 n \n" % offsets[number]
            else:
                out += b"0000000000 65535 f \n"
        out += b"trailer\n<< /Size %d " % size + trailer + b" >>\nstartxref\n%d\n%%%%EOF\n" % start
        return bytes(out)


def content(lines):
    out = b"BT /F1 12 Tf 72 720 Td 16 TL"
    for line in lines:
        out += b" (" + line.encode() + b") '"
    return out + b" ET"


def encrypt_dict(handler, version, length, permissions, method=None, encrypt_metadata=True):
    out = b"<< /Filter /Standard /V %d /R %d /P %d" % (version, handler.revision, permissions)
    if version == 2 or version == 4:
        out += b" /Length %d" % (length * 8)
    if method:
        out += b" /CF << /StdCF << /CFM /" + method + b" /AuthEvent /DocOpen /Length %d >> >>" % (
            32 if version == 5 else 16
        )
        out += b" /StmF /StdCF /StrF /StdCF"
    if not encrypt_metadata:
        out += b" /EncryptMetadata false"
    out += b" /O " + hexstring(handler.o) + b" /U " + hexstring(handler.u)
    if version == 5:
        out += b" /OE " + hexstring(handler.oe) + b" /UE " + hexstring(handler.ue)
        out += b" /Perms " + hexstring(handler.perms)
    return out + b" >>"


FONT = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"


def with_xref_table(handler, version, length, permissions, method, title, lines, rng):
    aes = method in (b"AESV2", b"AESV3")
    pdf = Builder(handler, aes, rng)
    pdf.dict(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    pdf.dict(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    pdf.dict(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
        b"/Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
    )
    pdf.dict(4, FONT)
    pdf.stream(5, b"", content(lines))
    pdf.dict(6, b"<< /Title " + pdf.string(6, title.encode()) + b" /Producer " + pdf.string(6, b"Weavon fixture") + b" >>")
    pdf.dict(7, encrypt_dict(handler, version, length, permissions, method))
    ids = hexstring(FILE_ID) + hexstring(FILE_ID)
    return pdf.write(b"/Root 1 0 R /Info 6 0 R /Encrypt 7 0 R /ID [" + ids + b"]")


XMP = b'<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><dc:title>Clear metadata</dc:title></x:xmpmeta><?xpacket end="r"?>'


def with_object_stream(handler, permissions, title, rng):
    pdf = Builder(handler, True, rng)
    inner = {
        1: b"<< /Type /Catalog /Pages 2 0 R /Metadata 7 0 R >>",
        2: b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        3: b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
        b"/Resources << /Font << /F1 4 0 R >> >> /Contents [5 0 R 8 0 R 9 0 R] >>",
        4: FONT,
        6: b"<< /Title (" + title.encode() + b") /Producer (Weavon fixture) >>",
    }
    head = b""
    body = b""
    for number, text in inner.items():
        head += b"%d %d " % (number, len(body))
        body += text + b"\n"
    pdf.stream(10, b"/Type /ObjStm /N %d /First %d" % (len(inner), len(head)), head + body)
    pdf.stream(5, b"", content(["Weavon reads the AES-128 text in an object stream."]))
    pdf.stream(7, b"/Type /Metadata /Subtype /XML", XMP, encrypt=False)
    identity = b"BT /F1 12 Tf 72 600 Td (The identity crypt filter keeps this text clear.) Tj ET"
    pdf.stream(8, b"/Filter /Crypt /DecodeParms << /Name /Identity >>", identity, encrypt=False)
    named = zlib.compress(b"BT /F1 12 Tf 72 560 Td (The named crypt filter runs before Flate.) Tj ET")
    pdf.stream(9, b"/Filter [/Crypt /FlateDecode] /DecodeParms [<< /Name /StdCF >> null]", named)
    pdf.dict(11, encrypt_dict(handler, 4, 16, permissions, b"AESV2", encrypt_metadata=False))
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = {}
    for number in sorted(pdf.objects):
        offsets[number] = len(out)
        out += b"%d 0 obj\n" % number + pdf.objects[number] + b"\nendobj\n"
    xref = 12
    offsets[xref] = len(out)
    rows = b""
    for number in range(xref + 1):
        if number in inner:
            rows += b"\x02" + (10).to_bytes(4, "big") + list(inner).index(number).to_bytes(2, "big")
        elif number in offsets:
            rows += b"\x01" + offsets[number].to_bytes(4, "big") + b"\x00\x00"
        else:
            rows += b"\x00" + bytes(4) + b"\xff\xff"
    ids = hexstring(FILE_ID) + hexstring(FILE_ID)
    out += (
        b"%d 0 obj\n<< /Type /XRef /Size %d /W [1 4 2] /Root 1 0 R /Info 6 0 R /Encrypt 11 0 R /ID ["
        % (xref, xref + 1)
        + ids
        + b"] /Length %d >>\nstream\n" % len(rows)
        + rows
        + b"\nendstream\nendobj\n"
    )
    out += b"startxref\n%d\n%%%%EOF\n" % offsets[xref]
    return bytes(out)


def bad_padding(handler, permissions, rng):
    pdf = Builder(handler, True, rng)
    pdf.dict(1, b"<< /Type /Catalog /Pages 2 0 R >>")
    pdf.dict(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    pdf.dict(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
        b"/Resources << /Font << /F1 4 0 R >> >> /Contents [5 0 R 8 0 R 9 0 R 10 0 R 12 0 R] >>",
    )
    pdf.dict(4, FONT)
    pdf.stream(5, b"", content(["The valid stream survives."]))

    def raw_block(number, plain):
        iv = rng.randbytes(16)
        return iv + aes_cbc(handler.object_key(number, True), iv, plain, pad=False)

    pdf.stream(8, b"", rng.randbytes(15), encrypt=False)
    pdf.stream(9, b"", rng.randbytes(16), encrypt=False)
    pdf.stream(10, b"", raw_block(10, b"BT ET % zero pa\x00"), encrypt=False)
    pdf.stream(12, b"", raw_block(12, b"BT ET % pad 3\x02\x03\x03"), encrypt=False)
    pdf.dict(6, b"<< /Title " + hexstring(raw_block(6, b"Bad title pad\x00\x00\x00")) + b" >>")
    pdf.dict(7, encrypt_dict(handler, 4, 16, permissions, b"AESV2"))
    ids = hexstring(FILE_ID) + hexstring(FILE_ID)
    return pdf.write(b"/Root 1 0 R /Info 6 0 R /Encrypt 7 0 R /ID [" + ids + b"]")


R6_USER = "pässwörd"

Fixture = namedtuple("Fixture", "user owner lines algorithm")

FIXTURES = {
    "owner-only-rc4-128.pdf": Fixture("", "owner-secret", ["Weavon opens the owner only file."], "RC4"),
    "rc4-40.pdf": Fixture("user40", "owner40", ["Weavon reads the RC4 40 bit text."], "RC4"),
    "rc4-128.pdf": Fixture("user128", "owner128", ["Weavon reads the RC4 128 bit text."], "RC4"),
    "aes-128.pdf": Fixture(
        "aes128",
        "owner-aes128",
        [
            "Weavon reads the AES-128 text in an object stream.",
            "The identity crypt filter keeps this text clear.",
            "The named crypt filter runs before Flate.",
        ],
        "AES",
    ),
    "aes-256-r5.pdf": Fixture("r5-user", "r5-owner", ["Weavon reads the AES-256 revision 5 text."], "AES-256"),
    "aes-256-r6.pdf": Fixture(R6_USER, "owner-r6", ["Weavon reads the AES-256 revision 6 text."], "AES-256"),
    "aes-128-bad-padding.pdf": Fixture("", "owner-bad", ["The valid stream survives."], "AES"),
}


def build():
    rng = random.Random(26)

    def lines(name):
        return FIXTURES[name].lines

    files = {}
    handler = Legacy(3, 16, b"", b"owner-secret", RESTRICTED)
    files["owner-only-rc4-128.pdf"] = with_xref_table(
        handler, 2, 16, RESTRICTED, None, "Owner only", lines("owner-only-rc4-128.pdf"), rng
    )
    handler = Legacy(2, 5, b"user40", b"owner40", ALL)
    files["rc4-40.pdf"] = with_xref_table(handler, 1, 5, ALL, None, "RC4 40", lines("rc4-40.pdf"), rng)
    handler = Legacy(3, 16, b"user128", b"owner128", ALL)
    files["rc4-128.pdf"] = with_xref_table(handler, 2, 16, ALL, None, "RC4 128", lines("rc4-128.pdf"), rng)
    handler = Legacy(4, 16, b"aes128", b"owner-aes128", ALL, encrypt_metadata=False)
    files["aes-128.pdf"] = with_object_stream(handler, ALL, "AES 128", rng)
    handler = Modern(5, b"r5-user", b"r5-owner", ALL, rng)
    files["aes-256-r5.pdf"] = with_xref_table(
        handler, 5, 32, ALL, b"AESV3", "AES 256 R5", lines("aes-256-r5.pdf"), rng
    )
    handler = Modern(6, R6_USER.encode(), b"owner-r6", ALL, rng, boundary=True)
    files["aes-256-r6.pdf"] = with_xref_table(
        handler, 5, 32, ALL, b"AESV3", "AES 256 R6", lines("aes-256-r6.pdf"), rng
    )
    handler = Legacy(4, 16, b"", b"owner-bad", ALL)
    files["aes-128-bad-padding.pdf"] = bad_padding(handler, ALL, rng)
    return files


def words(text):
    return " ".join(text.split())


def check():
    """Poppler 26.08 does not decrypt a stream with a `/Crypt` filter that
    names a crypt filter, so the check leaves out the line of that stream."""
    failures = 0
    for name, (user, owner, lines, algorithm) in FIXTURES.items():
        lines = [line for line in lines if "named crypt filter" not in line]
        path = OUT / name
        info = subprocess.run(["pdfinfo", "-upw", user, str(path)], capture_output=True, text=True)
        encrypted = next((line for line in info.stdout.splitlines() if line.startswith("Encrypted:")), "")
        ok = f"algorithm:{algorithm})" in encrypted
        for flag, password in (("-upw", user), ("-opw", owner)):
            run = subprocess.run(["pdftotext", flag, password, str(path), "-"], capture_output=True, text=True)
            ok = ok and run.returncode == 0 and all(words(line) in words(run.stdout) for line in lines)
        if user:
            bare = subprocess.run(["pdftotext", str(path), "-"], capture_output=True, text=True)
            ok = ok and bare.returncode != 0
        print(f"{'ok' if ok else 'FAIL'} {name}: {encrypted}")
        failures += not ok
    return failures


def main():
    if sys.argv[1:] == ["write"]:
        OUT.mkdir(parents=True, exist_ok=True)
        for name, data in build().items():
            (OUT / name).write_bytes(data)
            print(f"wrote {name} ({len(data)} bytes)")
        return 0
    if sys.argv[1:] == ["check"]:
        return 1 if check() else 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
