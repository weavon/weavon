#!/usr/bin/env python3
import pathlib
import zipfile

CONTAINER = (
    '<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles>'
    '<rootfile full-path="OPS/content.opf"/></rootfiles></container>'
)
OPF = (
    '<package xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">'
    "<metadata><dc:title>Book</dc:title><dc:creator>A</dc:creator><dc:creator>B</dc:creator></metadata>"
    '<manifest><item id="one" href="text/one.xhtml" media-type="application/xhtml+xml"/>'
    '<item id="two" href="two.xhtml" media-type="application/xhtml+xml"/>'
    '<item id="cover" href="images/cover.png" media-type="image/png" properties="cover-image"/></manifest>'
    '<spine><itemref idref="one"/><itemref idref="two"/></spine></package>'
)
BOOK = {
    "mimetype": "application/epub+zip",
    "META-INF/container.xml": CONTAINER,
    "OPS/content.opf": OPF,
    "OPS/text/one.xhtml": '<p id="local"><a href="#local">one</a> <a href="../two.xhtml#other">two</a> '
    '<img src="../images/cover.png" alt="image" /></p>',
    "OPS/two.xhtml": '<h1 id="other">Two</h1>',
    "OPS/images/cover.png": "PNG",
}


def write_zip(path, files, compression):
    with zipfile.ZipFile(path, "w") as archive:
        for name, text in files.items():
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = compression
            archive.writestr(info, text)


def main():
    out = pathlib.Path(__file__).resolve().parent / "seeds" / "epub_read"
    out.mkdir(parents=True, exist_ok=True)
    for suffix, compression in (("stored", zipfile.ZIP_STORED), ("deflated", zipfile.ZIP_DEFLATED)):
        write_zip(out / f"book-{suffix}.epub", BOOK, compression)


if __name__ == "__main__":
    main()
