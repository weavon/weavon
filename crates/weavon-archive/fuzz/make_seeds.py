#!/usr/bin/env python3
import pathlib
import zipfile

RELS = "http://schemas.openxmlformats.org/package/2006/relationships"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
ROOT_RELS = (
    f'<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/officeDocument" '
    f'Target="word/document.xml"/><Relationship Id="rId2" Type="{R}/hyperlink" '
    'Target="https://example.org/a%20b" TargetMode="External"/></Relationships>'
)

ARCHIVES = {
    "package": {
        "_rels/.rels": ROOT_RELS,
        "word/document.xml": "<document><body>Text</body></document>",
        "media/": "",
        "media/image.png": "PNG",
    },
    "one-entry": {"mimetype": "application/epub+zip"},
}

NO_HTML_ENTITIES = b"\x00"
HTML_ENTITIES = b"\x01"

XML = {
    "relationships": NO_HTML_ENTITIES + ROOT_RELS.encode(),
    "entities": NO_HTML_ENTITIES
    + b'<?xml version="1.0"?><!DOCTYPE d [<!ENTITY e "one &amp; two">]>'
    + b'<d xmlns:a="urn:a" a:k="v">&e;<![CDATA[<x>]]><?pi data?><!-- c --></d>',
    "html-entities": HTML_ENTITIES + b"<p>caf&eacute; &#x263A; &#65;</p>",
}


def write_zip(path, files, compression):
    with zipfile.ZipFile(path, "w") as archive:
        for name, text in files.items():
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = compression
            archive.writestr(info, text)


def main():
    seeds = pathlib.Path(__file__).resolve().parent / "seeds"
    (seeds / "zip_read").mkdir(parents=True, exist_ok=True)
    (seeds / "xml_parse").mkdir(parents=True, exist_ok=True)
    for name, files in ARCHIVES.items():
        for suffix, compression in (("stored", zipfile.ZIP_STORED), ("deflated", zipfile.ZIP_DEFLATED)):
            write_zip(seeds / "zip_read" / f"{name}-{suffix}.zip", files, compression)
    for name, data in XML.items():
        (seeds / "xml_parse" / f"{name}.xml").write_bytes(data)


if __name__ == "__main__":
    main()
