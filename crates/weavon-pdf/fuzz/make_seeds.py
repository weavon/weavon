#!/usr/bin/env python3
import pathlib
import zlib

CONTENT = (
    b"BT /F1 12 Tf 72 720 Td (Hello world) Tj ET\n"
    b"BT /F2 18 Tf 72 690 Td [(Bold) -250 (title)] TJ ET\n"
    b"BT /F1 10 Tf 72 660 Td <48656c6c6f> Tj T* (Next line) ' ET\n"
)


def stream(dictionary, data):
    return b"<< %s /Length %d >>\nstream\n" % (dictionary, len(data)) + data + b"\nendstream"


def classic_pdf(objects, trailer):
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for index, body in enumerate(objects):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % (index + 1) + body + b"\nendobj\n"
    start = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    for offset in offsets:
        out += b"%010d 00000 n \n" % offset
    out += b"trailer\n<< /Size %d %s >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, trailer, start)
    return bytes(out)


def page_pdf(content_stream):
    return classic_pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            b"/Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> /Contents 4 0 R >>",
            content_stream,
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
        ],
        b"/Root 1 0 R",
    )


def main():
    out = pathlib.Path(__file__).resolve().parent / "seeds" / "pdf_read"
    out.mkdir(parents=True, exist_ok=True)
    (out / "page-plain.pdf").write_bytes(page_pdf(stream(b"", CONTENT)))
    (out / "page-flate.pdf").write_bytes(page_pdf(stream(b"/Filter /FlateDecode", zlib.compress(CONTENT))))


if __name__ == "__main__":
    main()
