"""Build the lookup tables from the Unicode 17.0.0 UCD. See LICENSE-UNICODE."""
from hashlib import sha256
from pathlib import Path
import struct
import sys

source = Path(sys.argv[1])
output = Path(__file__).resolve().parents[1] / "src/unicode"


def rows(name, digest):
    data = (source / (name + ".txt")).read_bytes()
    if sha256(data).hexdigest() != digest:
        raise ValueError(name)
    for line in data.decode().splitlines():
        body = line.partition("#")[0].strip()
        if body:
            yield [field.strip() for field in body.split(";")]


def save(name, records):
    with (output / (name + ".bin")).open("wb") as dest:
        for record in records:
            dest.write(struct.pack(">" + "I" * len(record), *record))


excluded = set()
for code, key, *_ in rows("DerivedNormalizationProps", "71fd6a206a2c0cdd41feb6b7f656aa31091db45e9cedc926985d718397f9e488"):
    if key == "Full_Composition_Exclusion":
        ends = code.split("..")
        excluded.update(range(int(ends[0], 16), int(ends[-1], 16) + 1))

compat = []
decomp = {}
presentation = []
for row in rows("UnicodeData", "2e1efc1dcb59c575eedf5ccae60f95229f706ee6d031835247d843c11d96470c"):
    c, parts = int(row[0], 16), row[5]
    if parts.startswith("<"):
        tag, *mapped = parts.split()
        if tag in ("<initial>", "<medial>", "<final>", "<isolated>") or (tag == "<compat>" and "LIGATURE" in row[1]):
            if len(mapped) <= 4:
                presentation.append((c, *[int(x, 16) for x in mapped], *[0] * (4-len(mapped))))
        if compat and c == compat[-1][1] + 1:
            compat[-1][1] = c
        else:
            compat.append([c, c])
    elif parts:
        decomp[c] = [int(x, 16) for x in parts.split()]


def depth(c):
    return 1 + max((depth(k) for k in decomp.get(c, [])), default=0)


save("compat", compat)
save("presentation", presentation)
save("decompose", [(c, v[0], v[1] if len(v) > 1 else 0) for c, v in decomp.items()])
save("compose", [(c, *decomp[c]) for c in sorted(decomp, key=depth)
                 if c not in excluded and len(decomp[c]) == 2])
save("mirror", [(int(a, 16), int(b, 16)) for a, b in
                rows("BidiMirroring", "a2f16fb873ab4fcdf3221cb1a8a85a134ddd6ed03603181823ff5206af3741ce")])
