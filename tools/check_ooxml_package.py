#!/usr/bin/env python3
"""Check the package structure of OOXML files (DOCX, PPTX, XLSX).

usage: python3 -I tools/check_ooxml_package.py FILE_OR_FOLDER...

A folder gives each *.docx, *.pptx and *.xlsx file below it. A package fails
when one of these is true:

- two ZIP entries have one name, or an entry name is not a valid part name
- an entry is encrypted, its local header differs from the central
  directory, its CRC-32 is wrong, or it is above the size or compression
  ratio limit
- `_rels/.rels` is missing or has no officeDocument relationship
- an internal relationship points to a part that is not in the package, or
  two relationships of one part have one id
- [Content_Types].xml names a part that is not in the package, an override
  has no leading slash, or a content type is empty
- a part has no content type
- an XML part or a relationship part is not well-formed XML
- a WordprocessingML table cell (`w:tc`) does not end with a paragraph
- the children of `w:pPr`, `w:rPr`, `w:sectPr`, `w:tblPr` or `w:tcPr` are
  not in the order of ECMA-376 Part 1, or `w:pPr`, `w:rPr`, `w:tblPr` or
  `w:tcPr` is not the first child of its element
- a table has no `w:tblGrid` or no row, a row has no cell, or `w:sectPr` is
  not the last child of `w:body`
- an insertion or a deletion in a paragraph holds an element other than a
  run or a run-level element, for example a hyperlink
- a revision has no `w:id` or no `w:author`
- an `r:id`, `r:embed` or `r:link` names no relationship of its part, or a
  footnote, endnote or comment reference names an id that its part does not
  define

The tool reads no entry above 64 MiB and no entry above 1 MiB with a
compression ratio above 1000, as `weavon` does. It prints each fault, then
the count line, and exits with 1 when a package fails.
"""

from __future__ import annotations

import io
import posixpath
import struct
import sys
import zipfile
import zlib
from collections import Counter
from pathlib import Path
from urllib.parse import unquote
from xml.etree import ElementTree

CONTENT_TYPES = "[Content_Types].xml"
ROOT_RELS = "_rels/.rels"
CT = "{http://schemas.openxmlformats.org/package/2006/content-types}"
REL = "{http://schemas.openxmlformats.org/package/2006/relationships}"
W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
MAIN_PART_TYPES = (
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument",
)
SUFFIXES = (".docx", ".pptx", ".xlsx")

MAX_PART = 64 << 20
MAX_RATIO = 1000
RATIO_CHECK_MIN = 1 << 20

# Elements that mark a range and may follow the last paragraph of a cell.
RANGE_MARKS = frozenset(
    f"{W}{name}"
    for name in (
        "bookmarkStart",
        "bookmarkEnd",
        "commentRangeStart",
        "commentRangeEnd",
        "moveFromRangeStart",
        "moveFromRangeEnd",
        "moveToRangeStart",
        "moveToRangeEnd",
        "permStart",
        "permEnd",
        "proofErr",
        "customXmlInsRangeStart",
        "customXmlInsRangeEnd",
        "customXmlDelRangeStart",
        "customXmlDelRangeEnd",
        "customXmlMoveFromRangeStart",
        "customXmlMoveFromRangeEnd",
        "customXmlMoveToRangeStart",
        "customXmlMoveToRangeEnd",
    )
)
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
REFERENCE_ATTRIBUTES = frozenset(f"{R}{name}" for name in ("id", "embed", "link"))


def sequence(*names: str) -> dict[str, int]:
    return {f"{W}{name}": rank for rank, name in enumerate(names)}


# The sequences of ECMA-376 Part 1 (CT_PPr, CT_RPr, CT_ParaRPr, CT_SectPr,
# CT_TblPr, CT_TcPr).
RUN_PROPERTIES = (
    "rStyle", "rFonts", "b", "bCs", "i", "iCs", "caps", "smallCaps", "strike", "dstrike", "outline",
    "shadow", "emboss", "imprint", "noProof", "snapToGrid", "vanish", "webHidden", "color", "spacing",
    "w", "kern", "position", "sz", "szCs", "highlight", "u", "effect", "bdr", "shd", "fitText",
    "vertAlign", "rtl", "cs", "em", "lang", "eastAsianLayout", "specVanish", "oMath",
)
ORDERS = {
    f"{W}pPr": sequence(
        "pStyle", "keepNext", "keepLines", "pageBreakBefore", "framePr", "widowControl", "numPr",
        "suppressLineNumbers", "pBdr", "shd", "tabs", "suppressAutoHyphens", "kinsoku", "wordWrap",
        "overflowPunct", "topLinePunct", "autoSpaceDE", "autoSpaceDN", "bidi", "adjustRightInd",
        "snapToGrid", "spacing", "ind", "contextualSpacing", "mirrorIndents", "suppressOverlap", "jc",
        "textDirection", "textAlignment", "textboxTightWrap", "outlineLvl", "divId", "cnfStyle",
        "rPr", "sectPr", "pPrChange",
    ),
    f"{W}rPr": sequence(*RUN_PROPERTIES, "rPrChange"),
    f"{W}sectPr": {
        f"{W}headerReference": 0,
        f"{W}footerReference": 0,
        **{tag: rank + 1 for tag, rank in sequence(
            "footnotePr", "endnotePr", "type", "pgSz", "pgMar", "paperSrc", "pgBorders", "lnNumType",
            "pgNumType", "cols", "formProt", "vAlign", "noEndnote", "titlePg", "textDirection", "bidi",
            "rtlGutter", "docGrid", "printerSettings", "sectPrChange",
        ).items()},
    },
    f"{W}tblPr": sequence(
        "tblStyle", "tblpPr", "tblOverlap", "bidiVisual", "tblStyleRowBandSize", "tblStyleColBandSize",
        "tblW", "jc", "tblCellSpacing", "tblInd", "tblBorders", "shd", "tblLayout", "tblCellMar",
        "tblLook", "tblCaption", "tblDescription", "tblPrChange",
    ),
    f"{W}tcPr": sequence(
        "cnfStyle", "tcW", "gridSpan", "hMerge", "vMerge", "tcBorders", "shd", "noWrap", "tcMar",
        "textDirection", "tcFitText", "vAlign", "hideMark", "headers", "cellIns", "cellDel",
        "cellMerge", "tcPrChange",
    ),
    f"{W}settings": sequence(
        "writeProtection", "view", "zoom", "removePersonalInformation", "removeDateAndTime",
        "doNotDisplayPageBoundaries", "displayBackgroundShape", "printPostScriptOverText",
        "printFractionalCharacterWidth", "printFormsData", "embedTrueTypeFonts",
        "embedSystemFonts", "saveSubsetFonts", "saveFormsData", "mirrorMargins",
        "alignBordersAndEdges", "bordersDoNotSurroundHeader", "bordersDoNotSurroundFooter",
        "gutterAtTop", "hideSpellingErrors", "hideGrammaticalErrors", "activeWritingStyle",
        "proofState", "formsDesign", "attachedTemplate", "linkStyles", "stylePaneFormatFilter",
        "stylePaneSortMethod", "documentType", "mailMerge", "revisionView", "trackRevisions",
        "doNotTrackMoves", "doNotTrackFormatting", "documentProtection", "autoFormatOverride",
        "styleLockTheme", "styleLockStyles", "defaultTabStop", "autoHyphenation",
        "consecutiveHyphenLimit", "hyphenationZone", "doNotHyphenateCaps", "showEnvelope",
        "summaryLength", "clickAndTypeStyle", "defaultTableStyle", "evenAndOddHeaders",
        "bookFoldRevPrinting", "bookFoldPrinting", "bookFoldPrintingSheets",
        "drawingGridHorizontalSpacing", "drawingGridVerticalSpacing",
        "displayHorizontalDrawingGridEvery", "displayVerticalDrawingGridEvery",
        "doNotUseMarginsForDrawingGridOrigin", "drawingGridHorizontalOrigin",
        "drawingGridVerticalOrigin", "doNotShadeFormData", "noPunctuationKerning",
        "characterSpacingControl", "printTwoOnOne", "strictFirstAndLastChars",
        "noLineBreaksAfter", "noLineBreaksBefore", "savePreviewPicture",
        "doNotValidateAgainstSchema", "saveInvalidXml", "ignoreMixedContent",
        "alwaysShowPlaceholderText", "doNotDemarcateInvalidXml", "saveXmlDataOnly",
        "useXSLTWhenSaving", "saveThroughXslt", "showXMLTags", "alwaysMergeEmptyNamespace",
        "updateFields", "hdrShapeDefaults", "footnotePr", "endnotePr", "compat",
    ),
}
MARK_PROPERTIES = sequence("ins", "del", "moveFrom", "moveTo", *RUN_PROPERTIES, "rPrChange")
FIRST_CHILD = {f"{W}p": f"{W}pPr", f"{W}r": f"{W}rPr", f"{W}tc": f"{W}tcPr", f"{W}tbl": f"{W}tblPr"}
RUN_CHANGES = frozenset(f"{W}{name}" for name in ("ins", "del", "moveFrom", "moveTo"))
# CT_RunTrackChange holds EG_ContentRunContent and EG_RunLevelElements.
RUN_CHANGE_CHILDREN = RANGE_MARKS | {
    f"{W}{name}"
    for name in ("customXml", "smartTag", "sdt", "dir", "bdo", "r", "ins", "del", "moveFrom", "moveTo")
}
# In a property element (`w:rPr`, `w:trPr`), ECMA-376 Part 1 makes a change
# mark (`w:ins`, `w:del`, `w:moveFrom`, `w:moveTo`) empty (CT_TrackChange).
PARAGRAPH_CONTENT = frozenset(
    f"{W}{name}"
    for name in ("p", "hyperlink", "smartTag", "customXml", "sdtContent", "fldSimple", "dir", "bdo", "ins", "del")
)
REVISIONS = RUN_CHANGES | {
    f"{W}{name}"
    for name in (
        "pPrChange", "rPrChange", "sectPrChange", "tblPrChange", "tcPrChange", "trPrChange",
        "cellIns", "cellDel",
    )
}
NOTE_REFERENCES = {
    f"{W}footnoteReference": "footnote",
    f"{W}endnoteReference": "endnote",
    f"{W}commentReference": "comment",
}
NOTES = {f"{W}footnote": "footnote", f"{W}endnote": "endnote", f"{W}comment": "comment"}


def short(tag: str) -> str:
    return tag.replace(W, "w:")


class PartCheck:
    def __init__(self) -> None:
        self.faults: Counter[str] = Counter()
        self.relationships: set[str] = set()
        self.note_refs: set[tuple[str, str]] = set()
        self.note_ids: set[tuple[str, str]] = set()


class Element:
    def __init__(self, tag: str, parent: str | None) -> None:
        self.tag = tag
        self.parent = parent
        self.rank = -1
        self.last = ""
        self.children = 0
        self.kinds: set[str] = set()


def check_part_content(data: bytes) -> PartCheck:
    out = PartCheck()
    stack: list[tuple[ElementTree.Element, Element]] = []
    for event, element in ElementTree.iterparse(io.BytesIO(data), events=("start", "end")):
        tag = element.tag
        if event == "end":
            _, done = stack.pop()
            element.clear()
            if stack:
                del stack[-1][0][-1]
            if done.tag == f"{W}tbl":
                for need in ("tblGrid", "tr"):
                    if f"{W}{need}" not in done.kinds:
                        out.faults[f"w:tbl has no w:{need}"] += 1
            elif done.tag == f"{W}tr" and not done.kinds & {f"{W}tc", f"{W}sdt", f"{W}customXml"}:
                out.faults["w:tr has no w:tc"] += 1
            continue
        parent = stack[-1][1] if stack else None
        for name, value in element.attrib.items():
            if name in REFERENCE_ATTRIBUTES:
                out.relationships.add(value)
        if tag in NOTE_REFERENCES:
            out.note_refs.add((NOTE_REFERENCES[tag], element.get(f"{W}id", "")))
        if tag in NOTES and parent is not None and parent.parent is None:
            out.note_ids.add((NOTES[tag], element.get(f"{W}id", "")))
        if tag in REVISIONS:
            for need in ("id", "author"):
                if not element.get(f"{W}{need}"):
                    out.faults[f"{short(tag)} has no w:{need}"] += 1
        if parent is not None and tag.startswith(W):
            child_faults(parent, tag, out.faults)
        stack.append((element, Element(tag, parent.tag if parent else None)))
    return out


def child_faults(parent: Element, tag: str, faults: Counter[str]) -> None:
    order = ORDERS.get(parent.tag)
    if parent.tag == f"{W}rPr" and parent.parent == f"{W}pPr":
        order = MARK_PROPERTIES
    rank = order.get(tag) if order else None
    if rank is not None:
        if rank < parent.rank:
            faults[f"{short(tag)} after {parent.last} in {short(parent.tag)}"] += 1
        parent.rank, parent.last = rank, short(tag)
    if FIRST_CHILD.get(parent.tag) == tag and parent.children:
        faults[f"{short(tag)} is not the first child of {short(parent.tag)}"] += 1
    if (
        parent.tag in RUN_CHANGES
        and parent.parent in PARAGRAPH_CONTENT
        and tag not in RUN_CHANGE_CHILDREN
    ):
        faults[f"{short(tag)} in {short(parent.tag)}"] += 1
    if parent.tag == f"{W}body" and f"{W}sectPr" in parent.kinds and tag not in RANGE_MARKS:
        faults["w:sectPr is not the last child of w:body"] += 1
    parent.children += 1
    parent.kinds.add(tag)


READ_ERRORS = (zipfile.BadZipFile, zlib.error, EOFError, OSError, RuntimeError, NotImplementedError, ValueError)


class Unreadable(Exception):
    pass


LOCAL_HEADER = struct.Struct("<4s2xHH4xIII")
SIZE_IN_ZIP64_FIELD = 0xFFFFFFFF


def local_header_matches(package: zipfile.ZipFile, info: zipfile.ZipInfo) -> bool:
    """Returns True when the local header has the method, the CRC-32 and the
    sizes of the central directory. With a data descriptor (flag bit 3), the
    local CRC-32 and sizes may be zero."""
    assert package.fp is not None
    package.fp.seek(info.header_offset)
    raw = package.fp.read(LOCAL_HEADER.size)
    if len(raw) < LOCAL_HEADER.size:
        return False
    signature, flags, method, crc, compressed, size = LOCAL_HEADER.unpack(raw)
    if signature != b"PK\x03\x04" or method != info.compress_type:
        return False
    if flags & 8 and crc == compressed == size == 0:
        return True
    sizes = [(compressed, info.compress_size), (size, info.file_size)]
    return crc == info.CRC and all(local in (central, SIZE_IN_ZIP64_FIELD) for local, central in sizes)


def key(part_name: str) -> str:
    """Returns the form in which the check compares two names of one part. It
    removes the leading slash, decodes percent escapes and ignores case."""
    return unquote(part_name.lstrip("/")).lower()


def valid_part_name(name: str) -> bool:
    segments = name.split("/")
    return not name.startswith("/") and "\\" not in name and all(s not in ("", ".", "..") for s in segments)


def resolve(rels_part: str, target: str) -> str | None:
    """Returns the part name that `target` names, or None when the target
    leaves the package."""
    if target.startswith("/"):
        joined = target.lstrip("/")
    else:
        source = posixpath.dirname(posixpath.dirname(rels_part))
        joined = posixpath.join(source, target)
    resolved = posixpath.normpath(joined)
    return None if resolved == ".." or resolved.startswith("../") else resolved


def read(package: zipfile.ZipFile, info: zipfile.ZipInfo, keep: bool = True) -> bytes:
    """Returns the bytes of the entry, or b"" when `keep` is false. Each
    entry is read to its end, so that the CRC-32 check runs."""
    if info.flag_bits & 1:
        raise Unreadable("the entry is encrypted")
    if info.file_size > MAX_PART:
        raise Unreadable(f"{info.file_size} bytes, above the limit of {MAX_PART} bytes")
    if info.file_size > RATIO_CHECK_MIN and info.file_size > MAX_RATIO * max(info.compress_size, 1):
        ratio = info.file_size // max(info.compress_size, 1)
        raise Unreadable(f"compression ratio {ratio}, above the limit of {MAX_RATIO}")
    chunks: list[bytes] = []
    total = 0
    try:
        if not local_header_matches(package, info):
            raise Unreadable("the local header does not match the central directory")
        with package.open(info) as entry:
            while chunk := entry.read(1 << 20):
                total += len(chunk)
                if total > MAX_PART:
                    raise Unreadable(f"more than the limit of {MAX_PART} bytes")
                if keep:
                    chunks.append(chunk)
    except READ_ERRORS as error:
        raise Unreadable(f"cannot read the entry ({error})") from error
    return b"".join(chunks)


class Open:
    """An element that is not finished. `ends` tells if its last child that
    is not a range mark ends with a paragraph. `content` is the same answer
    for the first `w:sdtContent` child of a `w:sdt`."""

    def __init__(self, tag: str) -> None:
        self.tag = tag
        self.ends = False
        self.content: bool | None = None


def open_cells(data: bytes) -> int:
    """Returns the count of table cells that do not end with a paragraph. The
    parser drops each element when it ends, so memory follows the depth of
    the tree and not its size."""
    count = 0
    stack: list[tuple[ElementTree.Element, Open]] = []
    for event, element in ElementTree.iterparse(io.BytesIO(data), events=("start", "end")):
        if event == "start":
            stack.append((element, Open(element.tag)))
            continue
        _, done = stack.pop()
        if done.tag == f"{W}tc" and not done.ends:
            count += 1
        element.clear()
        if not stack:
            continue
        parent, state = stack[-1]
        del parent[-1]
        if done.tag in RANGE_MARKS:
            continue
        if done.tag == f"{W}p":
            state.ends = True
        elif done.tag == f"{W}sdt":
            state.ends = bool(done.content)
        else:
            state.ends = done.tag == f"{W}customXml" and done.ends
        if done.tag == f"{W}sdtContent" and state.tag == f"{W}sdt" and state.content is None:
            state.content = done.ends
    return count


def content_types(tree: ElementTree.Element) -> tuple[dict[str, str], dict[str, str], list[str]]:
    faults: list[str] = []
    defaults: dict[str, str] = {}
    for default in tree.iter(f"{CT}Default"):
        extension = default.get("Extension", "")
        if not default.get("ContentType"):
            faults.append(f"{CONTENT_TYPES}: the default for extension {extension} has no content type")
        defaults[extension.lower()] = default.get("ContentType", "")
    overrides: dict[str, str] = {}
    for override in tree.iter(f"{CT}Override"):
        name = override.get("PartName", "")
        if not override.get("ContentType"):
            faults.append(f"{CONTENT_TYPES}: the override for {name} has no content type")
        if not name.startswith("/"):
            faults.append(f"{CONTENT_TYPES}: the part name {name} does not start with /")
        overrides[key(name)] = name
    return defaults, overrides, faults


def check(path: Path) -> list[str]:
    try:
        package = zipfile.ZipFile(path)
    except (zipfile.BadZipFile, OSError) as error:
        return [f"not a ZIP package: {error}"]
    with package:
        return check_package(package)


def check_package(package: zipfile.ZipFile) -> list[str]:
    infos = [info for info in package.infolist() if not info.is_dir()]
    counts = Counter(key(info.filename) for info in infos)
    entries = {info.filename: info for info in infos}
    parts = {key(name) for name in entries}
    faults: list[str] = []

    defaults: dict[str, str] = {}
    overrides: dict[str, str] = {}
    if CONTENT_TYPES in entries:
        try:
            tree = ElementTree.fromstring(read(package, entries[CONTENT_TYPES]))
        except Unreadable as error:
            return [f"{CONTENT_TYPES}: {error}"]
        except ElementTree.ParseError as error:
            return [f"{CONTENT_TYPES}: not well-formed XML ({error})"]
        defaults, overrides, faults = content_types(tree)
        for name_key, name in sorted(overrides.items()):
            if name_key not in parts:
                faults.append(f"{CONTENT_TYPES}: content type for {name}, which is not a part")
    else:
        faults.append(f"{CONTENT_TYPES} is missing")

    main_part = False
    reported: set[str] = set()
    checks: dict[str, PartCheck] = {}
    relationship_ids: dict[str, set[str]] = {}
    for name in sorted(entries):
        if counts[key(name)] > 1:
            if key(name) not in reported:
                reported.add(key(name))
                faults.append(f"{name}: {counts[key(name)]} ZIP entries have this name")
            continue
        if not valid_part_name(name):
            faults.append(f"{name}: not a valid part name")
            continue
        if name == CONTENT_TYPES:
            continue
        basename = posixpath.basename(name)
        extension = basename.rpartition(".")[2].lower() if "." in basename else None
        if key(name) not in overrides and extension not in defaults:
            faults.append(f"{name}: no content type")
        lower = name.lower()
        xml = lower.endswith((".xml", ".rels"))
        try:
            data = read(package, entries[name], keep=xml)
            if not xml:
                continue
            if lower.endswith(".rels"):
                tree = ElementTree.fromstring(data)
                faults += relationship_faults(name, tree, parts)
                source = posixpath.join(posixpath.dirname(posixpath.dirname(name)), posixpath.basename(name)[:-5])
                relationship_ids[source] = {r.get("Id", "") for r in tree.iter(f"{REL}Relationship")}
                if name == ROOT_RELS:
                    main_part = any(
                        r.get("Type") in MAIN_PART_TYPES for r in tree.iter(f"{REL}Relationship")
                    )
            else:
                if cells := open_cells(data):
                    faults.append(f"{name}: {cells} table cells do not end with a paragraph")
                checks[name] = check_part_content(data)
                for fault, count in sorted(checks[name].faults.items()):
                    faults.append(f"{name}: {fault}" + (f" ({count} times)" if count > 1 else ""))
        except Unreadable as error:
            faults.append(f"{name}: {error}")
        except ElementTree.ParseError as error:
            faults.append(f"{name}: not well-formed XML ({error})")

    note_ids = {note for part in checks.values() for note in part.note_ids}
    for name, part in sorted(checks.items()):
        for missing in sorted(part.relationships - relationship_ids.get(name, set())):
            faults.append(f"{name}: relationship {missing} is not in the relationships of the part")
        for kind, id_ in sorted(part.note_refs - note_ids):
            faults.append(f"{name}: a {kind} reference names {kind} {id_}, which is not defined")

    if ROOT_RELS not in entries:
        faults.append(f"{ROOT_RELS} is missing, so the package has no main part")
    elif not main_part and counts[ROOT_RELS] == 1:
        faults.append(f"{ROOT_RELS}: no officeDocument relationship, so the package has no main part")
    return faults


def relationship_faults(name: str, tree: ElementTree.Element, parts: set[str]) -> list[str]:
    faults: list[str] = []
    relationships = list(tree.iter(f"{REL}Relationship"))
    for id_, count in sorted(Counter(r.get("Id") for r in relationships).items(), key=str):
        if count > 1:
            faults.append(f"{name}: relationship id {id_} is used {count} times")
    for relationship in relationships:
        if relationship.get("TargetMode") == "External":
            continue
        target = resolve(name, relationship.get("Target", ""))
        if target is None or key(target) not in parts:
            faults.append(
                f"{name}: relationship {relationship.get('Id')} points to "
                f"/{target or relationship.get('Target')}, which is not a part"
            )
    return faults


def packages(arguments: list[str]) -> list[Path]:
    found: list[Path] = []
    for argument in arguments:
        path = Path(argument)
        if path.is_dir():
            found += sorted(p for p in path.rglob("*") if p.suffix.lower() in SUFFIXES)
        else:
            found.append(path)
    return found


def main(arguments: list[str]) -> int:
    if not arguments:
        print(__doc__.strip().splitlines()[2], file=sys.stderr)
        return 2
    found = packages(arguments)
    failed = 0
    for path in found:
        faults = check(path)
        if faults:
            failed += 1
            for fault in faults:
                print(f"{path}: {fault}")
    print(f"check_ooxml_package: {len(found) - failed} of {len(found)} packages pass")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
