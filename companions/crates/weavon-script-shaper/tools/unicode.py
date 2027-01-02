"""Generate read-only range maps from the Unicode 18.0 character database."""
from pathlib import Path
from bisect import bisect_right
import struct
import sys
from itertools import groupby

root = Path(sys.argv[1])
output = Path(__file__).resolve().parents[1] / "src" / "unicode"
output.mkdir(exist_ok=True)
code = ['use super::*;']


def rows(name, missing=False):
    text = (root / (name + ".txt")).read_text()
    if "18.0" not in text[:500]:
        raise ValueError(name)
    for line in text.splitlines():
        if missing:
            if not line.startswith("# @missing:"):
                continue
            line = line.split(":", 1)[1]
        line = line.split("#")[0].strip()
        if line:
            yield [field.strip() for field in line.split(";")]


def mapping(name, default, transform=lambda s: s, missing=None):
    values = [default] * 0x110000
    for use in ([True, False] if missing else [False]):
        for points, value, *_ in rows(name, use):
            span = points.split("..")
            a, b = int(span[0], 16), int(span[-1], 16)
            v = missing[value] if use else transform(value)
            if v is not None:
                values[a:b+1] = [v] * (b-a+1)
    return values


def emit(name, values, ty=None, literal=str):
    keys = sorted(set(values))
    if ty is None:
        ty = name.title()
        code.append('#[derive(Debug,Clone,Copy,Eq,PartialEq)] pub(crate) enum '+ty+'{'+','.join(keys)+'}')
        literal = lambda k: ty+'::'+k
    assert len(keys) < 2048
    indexes = {k: i for i, k in enumerate(keys)}
    start = 0
    starts = []
    records = bytearray()
    for value, group in groupby(values):
        starts.append(start)
        records.extend(struct.pack("<I", (start << 11) | indexes[value]))
        start += sum(1 for _ in group)
    pages = [bisect_right(starts, page << 8) - 1 for page in range(257)]
    (output / (name+".bin")).write_bytes(struct.pack("<257H", *pages) + records)
    code.append('pub(crate) fn '+name+'(c:char)->'+ty+' { const VALUES:&['+ty.replace("'static ","")+'] = &['+','.join(map(literal,keys))+']; VALUES[lookup(include_bytes!("'+name+'.bin"),c)] }')


emit("bidi", mapping("extracted/DerivedBidiClass", "L", str.title, {
    "Left_To_Right":"L", "Right_To_Left":"R", "Arabic_Letter":"Al", "European_Terminator":"Et"}))
emit("ccc", mapping("extracted/DerivedCombiningClass", 0, int), "u8")
emit("modifier",mapping("PropList",False,lambda v:True if v=="Modifier_Combining_Mark" else None),"bool",lambda v:str(v).lower())
emit("joining", mapping("extracted/DerivedJoiningType", "U"))
emit("line", mapping("LineBreak", "Xx", str.title))
emit("category", mapping("extracted/DerivedGeneralCategory", "Cn"))
emit("east", mapping("EastAsianWidth", False, lambda v:v in ("F","W","H")), "bool", lambda v:str(v).lower())
emit("pict", mapping("emoji/emoji-data", False, lambda v:True if v=="Extended_Pictographic" else None), "bool", lambda v:str(v).lower())
emit("indic", mapping("IndicSyllabicCategory", "Other", lambda v:v.title().replace("_","")))
emit("placement", mapping("IndicPositionalCategory", "Na", lambda v:v.title().replace("_","")))
letters = mapping("extracted/DerivedGeneralCategory", "Cn")
ignorable = [v and letters[i] != "Lo" for i, v in enumerate(
    mapping("DerivedCoreProperties", False, lambda v:True if v=="Default_Ignorable_Code_Point" else None))]
emit("ignorable", ignorable, "bool", lambda v:str(v).lower())
aliases = {s[2]:s[1].lower() for s in rows("PropertyValueAliases") if s[0] == "sc"}
emit("script", mapping("Scripts","zzzz",aliases.get), "Tag", lambda k:'*b"'+k+'"')
emit("extensions", mapping("ScriptExtensions","",str.lower), "&'static [Tag]", lambda v:'&['+','.join('*b"'+k+'"' for k in v.split())+']')
for name, file in [("bracket","BidiBrackets"),("mirror","BidiMirroring")]:
    pairs = {int(row[0],16):int(row[1],16) * (-1 if row[-1]=='c' else 1) for row in rows(file)}
    emit(name,[pairs.get(i,0) for i in range(0x110000)],"i32")
(output/"data.rs").write_text("\n".join(code)+"\n")


excluded = mapping("DerivedNormalizationProps", False, lambda v:True if v=="Full_Composition_Exclusion" else None)
pairs = []
inverses = []
for line in (root / "UnicodeData.txt").read_text().splitlines():
    fields = line.split(";")
    key = int(fields[0], 16)
    mapping_text = fields[5]
    if mapping_text and not mapping_text.startswith("<"):
        points = [int(code,16) for code in mapping_text.split()]
        if len(points)==1:
            points.append(0)
        first, second = points
        pairs.append((key, first, second))
        if second and not excluded[key]:
            inverses.append((first, second, key))
for file, records in [("decompose",pairs), ("compose",inverses)]:
    with (output / (file+".bin")).open("wb") as dest:
        for triple in sorted(records):
            dest.write(struct.pack("<III", *triple))
