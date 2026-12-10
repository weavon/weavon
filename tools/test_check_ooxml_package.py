#!/usr/bin/env python3
from __future__ import annotations

import contextlib
import io
import sys
import tempfile
import tracemalloc
import unittest
from unittest import mock
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_ooxml_package  # noqa: E402

TYPES = (
    '<?xml version="1.0" encoding="UTF-8"?>'
    '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
    '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
    '<Default Extension="xml" ContentType="application/xml"/>'
    '<Default Extension="png" ContentType="image/png"/>'
    '<Override PartName="/word/document.xml" '
    'ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
    "{extra}</Types>"
)
RELS = (
    '<?xml version="1.0" encoding="UTF-8"?>'
    '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>'
)
ROOT_RELS = RELS.format(
    rels='<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/'
    'relationships/officeDocument" Target="word/document.xml"/>'
)
IMAGE_REL = (
    '<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/'
    'relationships/image" Target="media/image1.png"/>'
)
LINK_REL = (
    '<Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/'
    'relationships/hyperlink" Target="https://example.org/" TargetMode="External"/>'
)
DOCUMENT = '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>'


def package(parts: dict[str, str | bytes | None]) -> dict[str, str | bytes]:
    base: dict[str, str | bytes | None] = {
        "[Content_Types].xml": TYPES.format(extra=""),
        "_rels/.rels": ROOT_RELS,
        "word/document.xml": DOCUMENT,
        "word/_rels/document.xml.rels": RELS.format(rels=IMAGE_REL + LINK_REL),
        "word/media/image1.png": b"\x89PNG not checked",
    }
    base.update(parts)
    return {name: data for name, data in base.items() if data is not None}


class CheckTest(unittest.TestCase):
    def setUp(self) -> None:
        self.folder = Path(tempfile.mkdtemp())

    def tearDown(self) -> None:
        for path in self.folder.iterdir():
            path.unlink()
        self.folder.rmdir()

    def write(self, name: str, parts: dict[str, str | bytes]) -> Path:
        path = self.folder / name
        with zipfile.ZipFile(path, "w") as archive:
            for part, data in parts.items():
                archive.writestr(part, data)
        return path

    def faults(self, parts: dict[str, str | bytes]) -> list[str]:
        return check_ooxml_package.check(self.write("one.docx", parts))

    def test_a_complete_package_passes(self) -> None:
        self.assertEqual(self.faults(package({})), [])

    def test_a_relationship_to_a_missing_part_fails(self) -> None:
        faults = self.faults(package({"word/media/image1.png": None}))
        self.assertEqual(len(faults), 1)
        self.assertIn("rId5 points to /word/media/image1.png, which is not a part", faults[0])

    def test_a_content_type_for_a_missing_part_fails(self) -> None:
        extra = '<Override PartName="/word/comments.xml" ContentType="application/xml"/>'
        faults = self.faults(package({"[Content_Types].xml": TYPES.format(extra=extra)}))
        self.assertEqual(faults, ["[Content_Types].xml: content type for /word/comments.xml, which is not a part"])

    def test_a_part_with_no_content_type_fails(self) -> None:
        faults = self.faults(package({"word/media/image2.gif": b"GIF89a"}))
        self.assertEqual(faults, ["word/media/image2.gif: no content type"])

    def test_a_part_that_is_not_well_formed_xml_fails(self) -> None:
        faults = self.faults(package({"word/document.xml": "<w:document><w:body></w:document>"}))
        self.assertEqual(len(faults), 1)
        self.assertTrue(faults[0].startswith("word/document.xml: not well-formed XML"), faults[0])

    def test_a_table_cell_that_does_not_end_with_a_paragraph_fails(self) -> None:
        w = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'
        cell = "<w:tc><w:p/></w:tc>"
        bare = "<w:tc><w:tcPr/></w:tc>"
        nested = "<w:tc><w:p/><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl></w:tc>"
        document = f"<w:document {w}><w:body><w:tbl><w:tr>{cell}{bare}{nested}</w:tr></w:tbl></w:body></w:document>"
        faults = self.faults(package({"word/document.xml": document}))
        self.assertEqual(faults, ["word/document.xml: 2 table cells do not end with a paragraph"])

    def test_a_table_cell_may_end_with_range_marks_after_its_last_paragraph(self) -> None:
        w = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'
        marks = '<w:p/><w:bookmarkEnd w:id="0"/><w:commentRangeEnd w:id="1"/><w:proofErr/>'
        content = "<w:sdt><w:sdtContent><w:p/></w:sdtContent></w:sdt>"
        cells = f"<w:tc>{marks}</w:tc><w:tc>{content}</w:tc>"
        document = f"<w:document {w}><w:body><w:tbl><w:tr>{cells}</w:tr></w:tbl></w:body></w:document>"
        self.assertEqual(self.faults(package({"word/document.xml": document})), [])

    def test_a_percent_encoded_target_resolves(self) -> None:
        rel = IMAGE_REL.replace("media/image1.png", "media/my%20pic.png")
        parts = package(
            {
                "word/_rels/document.xml.rels": RELS.format(rels=rel),
                "word/media/image1.png": None,
                "word/media/my pic.png": b"\x89PNG",
            }
        )
        self.assertEqual(self.faults(parts), [])

    def test_two_entries_with_one_name_fail(self) -> None:
        path = self.write("one.docx", package({}))
        with self.assertWarns(UserWarning), zipfile.ZipFile(path, "a") as archive:
            archive.writestr("word/document.xml", DOCUMENT)
        self.assertEqual(check_ooxml_package.check(path), ["word/document.xml: 2 ZIP entries have this name"])

    def test_a_package_needs_its_root_relationships_and_main_part(self) -> None:
        self.assertEqual(
            self.faults(package({"_rels/.rels": None})),
            ["_rels/.rels is missing, so the package has no main part"],
        )
        self.assertEqual(
            self.faults(package({"_rels/.rels": RELS.format(rels="")})),
            ["_rels/.rels: no officeDocument relationship, so the package has no main part"],
        )

    def test_a_part_with_no_extension_does_not_take_a_default_content_type(self) -> None:
        self.assertEqual(self.faults(package({"word/media/png": b"x"})), ["word/media/png: no content type"])

    def test_upper_case_xml_and_rels_parts_are_checked(self) -> None:
        extra = '<Default Extension="XML" ContentType="application/xml"/>'
        faults = self.faults(
            package(
                {
                    "[Content_Types].xml": TYPES.format(extra=extra),
                    "word/broken.XML": "<a>",
                    "word/_rels/document.xml.rels": None,
                    "word/_rels/document.xml.RELS": RELS.format(rels=IMAGE_REL.replace("image1", "gone")),
                }
            )
        )
        self.assertEqual(len(faults), 2, faults)
        self.assertTrue(faults[0].startswith("word/_rels/document.xml.RELS: relationship rId5"), faults[0])
        self.assertTrue(faults[1].startswith("word/broken.XML: not well-formed XML"), faults[1])

    def test_a_part_name_outside_the_package_fails(self) -> None:
        extra = '<Override PartName="/escape.xml" ContentType="application/xml"/>'
        faults = self.faults(package({"[Content_Types].xml": TYPES.format(extra=extra), "../escape.xml": "<a/>"}))
        self.assertIn("../escape.xml: not a valid part name", faults)

    def test_content_types_and_relationship_ids_follow_the_rules(self) -> None:
        extra = '<Override PartName="word/media/image1.png" ContentType=""/>'
        faults = self.faults(
            package(
                {
                    "[Content_Types].xml": TYPES.format(extra=extra),
                    "word/_rels/document.xml.rels": RELS.format(rels=IMAGE_REL + IMAGE_REL),
                }
            )
        )
        self.assertEqual(
            faults,
            [
                "[Content_Types].xml: the override for word/media/image1.png has no content type",
                "[Content_Types].xml: the part name word/media/image1.png does not start with /",
                "word/_rels/document.xml.rels: relationship id rId5 is used 2 times",
            ],
        )

    def test_an_unreadable_entry_is_a_fault(self) -> None:
        path = self.write("one.docx", package({}))
        with zipfile.ZipFile(path) as archive:
            info = archive.getinfo("word/document.xml")
        data = bytearray(path.read_bytes())
        data[info.header_offset + 30 + len(info.filename) + len(info.extra)] ^= 0xFF
        path.write_bytes(bytes(data))
        faults = check_ooxml_package.check(path)
        self.assertEqual(len(faults), 1, faults)
        self.assertTrue(faults[0].startswith("word/document.xml: cannot read the entry"), faults[0])

        encrypted = self.write("two.docx", package({}))
        data = bytearray(encrypted.read_bytes())
        data[6] |= 1
        data[data.index(b"PK\x01\x02") + 8] |= 1
        encrypted.write_bytes(bytes(data))
        self.assertIn("[Content_Types].xml: the entry is encrypted", check_ooxml_package.check(encrypted))

    def test_a_local_header_that_differs_from_the_central_directory_fails(self) -> None:
        path = self.write("one.docx", package({}))
        with zipfile.ZipFile(path) as archive:
            info = archive.getinfo("word/document.xml")
        data = bytearray(path.read_bytes())
        data[info.header_offset + 14] ^= 0xFF
        path.write_bytes(bytes(data))
        self.assertEqual(
            check_ooxml_package.check(path),
            ["word/document.xml: the local header does not match the central directory"],
        )

    def test_two_entries_whose_names_differ_only_in_case_fail(self) -> None:
        parts = package({"word/DOCUMENT.XML": DOCUMENT})
        self.assertEqual(self.faults(parts), ["word/DOCUMENT.XML: 2 ZIP entries have this name"])

    def test_the_cell_check_keeps_no_finished_element(self) -> None:
        w = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'
        table = "<w:tbl><w:tr><w:tc><w:p/></w:tc><w:tc><w:tcPr/></w:tc></w:tr></w:tbl>"
        filler = "<a/>" * 200_000
        data = f"<w:document {w}><w:body>{filler}{table}</w:body></w:document>".encode()
        tracemalloc.start()
        try:
            self.assertEqual(check_ooxml_package.open_cells(data), 1)
            peak = tracemalloc.get_traced_memory()[1]
        finally:
            tracemalloc.stop()
        self.assertLess(peak, 4 << 20)

    def test_an_entry_over_the_size_or_ratio_limit_is_not_read(self) -> None:
        path = self.folder / "bomb.docx"
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
            for part, data in package({}).items():
                archive.writestr(part, data)
            archive.writestr("word/big.xml", b" " * (8 << 20))
        faults = check_ooxml_package.check(path)
        self.assertTrue(any(f.startswith("word/big.xml: compression ratio") for f in faults), faults)
        with mock.patch.object(check_ooxml_package, "MAX_PART", 1 << 20):
            faults = check_ooxml_package.check(path)
        self.assertTrue(any(f.startswith("word/big.xml: 8388608 bytes, above") for f in faults), faults)

    def test_the_count_line_and_exit_code_name_each_failed_package(self) -> None:
        self.write("good.docx", package({}))
        self.write("bad.docx", package({"word/media/image1.png": None}))
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = check_ooxml_package.main([str(self.folder)])
        self.assertEqual(code, 1)
        lines = out.getvalue().splitlines()
        self.assertEqual(lines[-1], "check_ooxml_package: 1 of 2 packages pass")
        self.assertTrue(lines[0].startswith(str(self.folder / "bad.docx")), lines[0])


if __name__ == "__main__":
    unittest.main()
