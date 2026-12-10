#!/usr/bin/env python3
import pathlib
import zipfile

OFFICE = "urn:oasis:names:tc:opendocument:xmlns:office:1.0"
STYLE = "urn:oasis:names:tc:opendocument:xmlns:style:1.0"
TEXT = "urn:oasis:names:tc:opendocument:xmlns:text:1.0"
TABLE = "urn:oasis:names:tc:opendocument:xmlns:table:1.0"
DRAW = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
FO = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
XLINK = "http://www.w3.org/1999/xlink"
NAMESPACES = (
    f'xmlns:office="{OFFICE}" xmlns:style="{STYLE}" xmlns:text="{TEXT}" '
    f'xmlns:table="{TABLE}" xmlns:draw="{DRAW}" xmlns:fo="{FO}" xmlns:xlink="{XLINK}"'
)

STYLES = (
    '<style:style style:name="Hidden" style:family="paragraph"><style:text-properties text:display="none"/></style:style>'
    '<style:style style:name="Quote" style:family="paragraph"><style:paragraph-properties fo:margin-left="6mm"/></style:style>'
    '<style:style style:name="NestedQuote" style:family="paragraph" style:parent-style-name="Quote"/>'
)
BODY = (
    '<text:p text:style-name="NestedQuote">Quote<text:s text:c="2"/>end</text:p>'
    '<text:h text:outline-level="2">Head</text:h>'
    '<text:list><text:list-item text:start-value="3"><text:p>Item</text:p></text:list-item></text:list>'
    "<table:table><table:table-row>"
    '<table:table-cell table:number-columns-spanned="2"><text:p>Cell</text:p></table:table-cell>'
    "</table:table-row></table:table>"
    '<text:p><draw:frame><draw:image xlink:href="Pictures/a%20b.gif"/></draw:frame></text:p>'
)

ODT = {
    "mimetype": "application/vnd.oasis.opendocument.text",
    "content.xml": f"<office:document-content {NAMESPACES}><office:automatic-styles>{STYLES}"
    f"</office:automatic-styles><office:body><office:text>{BODY}</office:text></office:body>"
    "</office:document-content>",
    "styles.xml": f"<office:document-styles {NAMESPACES}><office:styles/></office:document-styles>",
    "Pictures/a b.gif": "GIF89a",
}

FODT = (
    f"<office:document {NAMESPACES}><office:styles>{STYLES}</office:styles>"
    f"<office:body><office:text>{BODY}</office:text></office:body></office:document>"
)


def write_zip(path, files, compression):
    with zipfile.ZipFile(path, "w") as archive:
        for name, text in files.items():
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = compression
            archive.writestr(info, text)


def main():
    seeds = pathlib.Path(__file__).resolve().parent / "seeds"
    (seeds / "odt_read").mkdir(parents=True, exist_ok=True)
    (seeds / "fodt_read").mkdir(parents=True, exist_ok=True)
    for suffix, compression in (("stored", zipfile.ZIP_STORED), ("deflated", zipfile.ZIP_DEFLATED)):
        write_zip(seeds / "odt_read" / f"document-{suffix}.odt", ODT, compression)
    (seeds / "fodt_read" / "document.fodt").write_text(FODT)


if __name__ == "__main__":
    main()
