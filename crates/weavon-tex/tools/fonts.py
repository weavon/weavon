#!/usr/bin/env python3
"""Makes the TeX font metrics of `tests/cases`, which have no real font.

    tools/fonts.py          write tests/cases/*.tfm
    tools/fonts.py check    compare tests/cases/*.tfm

`wvtext` has the ligatures, the kerns and the boundary characters that a text
font can have. `wvsymbol` and `wvextend` have the parameters, the lists of
larger characters and the extensible characters that a formula needs.
"""

import struct
import sys
from pathlib import Path

CASES = Path(__file__).resolve().parent.parent / "tests" / "cases"

PLAIN, PROGRAM, LARGER, EXTENSIBLE = range(4)

# The ligature commands of a TFM file, by their name in a property list.
OPS = {
    "LIG": 0, "LIG/": 1, "/LIG": 2, "/LIG/": 3, "LIG/>": 5, "/LIG>": 6, "/LIG/>": 7, "/LIG/>>": 11,
}
LEFT_BOUNDARY = "left boundary"


def fix(value):
    return round(value * (1 << 20))


class Font:
    def __init__(self, name, parameters, boundary=None):
        self.name = name
        self.parameters = parameters
        self.boundary = boundary
        self.chars = {}
        self.programs = {}
        self.larger = {}
        self.recipes = {}

    def char(self, code, width, height=0.0, depth=0.0, italic=0.0):
        self.chars[code] = (width, height, depth, italic)

    def data(self):
        columns = [sorted({char[at] for char in self.chars.values()} | {0.0}) for at in range(4)]
        for column, most in zip(columns, (256, 16, 16, 64)):
            column.sort(key=lambda value: (value != 0.0, value))
            assert len(column) <= most, self.name
        kerns = []
        program = []
        starts = {}
        if self.boundary is not None:
            program.append((255, self.boundary, 0, 0))
        for owner, steps in self.programs.items():
            starts[owner] = len(program)
            for at, (following, command, value) in enumerate(steps):
                skip = 128 if at + 1 == len(steps) else 0
                if command == "KRN":
                    if value not in kerns:
                        kerns.append(value)
                    index = kerns.index(value)
                    program.append((skip, following, 128 + index // 256, index % 256))
                else:
                    program.append((skip, following, OPS[command], value))
        if LEFT_BOUNDARY in starts:
            program.append((255, 0, *divmod(starts[LEFT_BOUNDARY], 256)))
        recipes = list(self.recipes)
        first, last = min(self.chars), max(self.chars)
        info = bytearray()
        for code in range(first, last + 1):
            if code not in self.chars:
                info += bytes(4)
                continue
            width, height, depth, italic = (
                column.index(value) for column, value in zip(columns, self.chars[code])
            )
            # The width index 0 is the sign of a character that is not present.
            assert width > 0
            tag, rest = PLAIN, 0
            if code in starts:
                tag, rest = PROGRAM, starts[code]
            elif code in self.larger:
                tag, rest = LARGER, self.larger[code]
            elif code in self.recipes:
                tag, rest = EXTENSIBLE, recipes.index(code)
            info += bytes([width, height << 4 | depth, italic << 2 | tag, rest])
        header = struct.pack(">Ii", 0, fix(10.0))
        body = b"".join(
            [
                header,
                bytes(info),
                *(struct.pack(f">{len(column)}i", *map(fix, column)) for column in columns),
                b"".join(map(bytes, program)),
                struct.pack(f">{len(kerns)}i", *map(fix, kerns)),
                b"".join(bytes(self.recipes[code]) for code in recipes),
                struct.pack(f">{len(self.parameters)}i", *map(fix, self.parameters)),
            ]
        )
        counts = [
            6 + len(body) // 4, len(header) // 4, first, last, *map(len, columns),
            len(program), len(kerns), len(recipes), len(self.parameters),
        ]
        return struct.pack(">12H", *counts) + body


def text_font():
    font = Font("wvtext", [0.0, 0.33333, 0.16666, 0.11111, 0.43055, 1.00002, 0.11111], boundary=1)
    for code in range(33, 126):
        letter = chr(code)
        width = 0.27778 + ((7 * code) % 19) * 0.02778
        height, depth, italic = 0.69444, 0.0, 0.0
        if letter in "acemnorsuvwxz":
            height = 0.43055
        elif letter in "gpqy":
            height, depth = 0.43055, 0.19444
        elif letter in ".,;-":
            height, depth = 0.10556, 0.19444 if letter in ",;" else 0.0
        elif letter in "()[]/|":
            height, depth = 0.75, 0.25
        elif letter in "+=<>":
            height, depth = 0.58333, 0.08333
        if letter in "fTVW":
            italic = 0.07778 if letter == "f" else 0.13889
        font.char(code, width, height, depth, italic)
    for code, width in ((11, 0.58334), (12, 0.55556), (13, 0.55556), (14, 0.83334), (15, 0.83334)):
        font.char(code, width, 0.69444, 0.0, 0.07778 if code == 11 else 0.0)
    for code, width in ((2, 0.4), (3, 0.45), (4, 0.6), (5, 0.35), (6, 0.52)):
        font.char(code, width, 0.43055)
    # An accent and the sign that a ligature of two hyphens makes.
    font.char(94, 0.5, 0.69444)
    font.char(123, 0.5, 0.43055)
    font.char(124, 1.0, 0.43055)
    pair = lambda left, *steps: font.programs.__setitem__(
        ord(left) if isinstance(left, str) and len(left) == 1 else left,
        [(ord(after) if isinstance(after, str) else after, *step) for after, *step in steps],
    )
    pair("f", ("f", "LIG", 11), ("i", "LIG", 12), ("l", "LIG", 13), ("'", "KRN", 0.07778))
    pair(11, ("i", "LIG", 14), ("l", "LIG", 15), ("'", "KRN", 0.07778))
    pair("-", ("-", "LIG", 123))
    pair(123, ("-", "LIG", 124))
    pair("A", ("V", "KRN", -0.11111), ("T", "KRN", -0.08333), ("^", "KRN", 0.02778))
    pair("V", ("A", "KRN", -0.11111), ("a", "KRN", -0.08333), ("o", "KRN", -0.08333))
    pair("o", ("w", "KRN", -0.02778), ("x", "KRN", 0.02778), (1, "KRN", 0.01))
    pair("a", ("w", "KRN", -0.02778), ("j", "KRN", 0.05555), ("^", "KRN", 0.02778))
    # One pair for each command, and the two boundaries of a word.
    pair(
        "q", ("a", "LIG", 2), ("b", "LIG/", 2), ("c", "/LIG", 2), ("d", "/LIG/", 2), ("e", "LIG/>", 2),
        ("f", "/LIG>", 2), ("g", "/LIG/>", 2), ("h", "/LIG/>>", 2),
    )
    pair(2, ("b", "KRN", 0.2), ("d", "LIG", 3), ("e", "LIG", 4), ("g", "LIG", 5))
    pair("s", (1, "LIG", 6))
    pair("n", (1, "/LIG", 3))
    pair("t", (1, "KRN", 0.03))
    pair(LEFT_BOUNDARY, ("b", "LIG", 5), ("c", "KRN", 0.07), ("d", "/LIG", 4))
    return font


def symbol_font():
    parameters = [
        0.25, 0.0, 0.0, 0.0, 0.43055, 1.00002, 0.0, 0.67651, 0.39373, 0.44373, 0.68594, 0.34484,
        0.41289, 0.36289, 0.28889, 0.15, 0.24722, 0.38611, 0.05, 2.39, 1.01, 0.25,
    ]
    font = Font("wvsymbol", parameters)
    for code in range(0, 128):
        width = 0.3 + ((5 * code) % 13) * 0.05
        font.char(code, width, 0.58333, 0.08333, 0.05 if code % 9 == 4 else 0.0)
    for code in range(0x62, 0x70):
        font.char(code, 0.44445, 0.75, 0.25)
    font.char(0x70, 0.83334, 0.04, 0.96)
    # The skew of the accent over a letter.
    font.programs[ord("A")] = [(48, "KRN", 0.19445)]
    font.programs[ord("B")] = [(48, "KRN", 0.03), (ord("C"), "KRN", 0.1)]
    font.larger[0x28] = 0x29
    font.larger[0x29] = 0x2A
    font.char(0x29, 0.6, 0.85, 0.35)
    font.char(0x2A, 0.7, 1.15, 0.65)
    return font


def extension_font():
    parameters = [
        0.0, 0.0, 0.0, 0.0, 0.43055, 1.00002, 0.0, 0.04, 0.11111, 0.16667, 0.2, 0.6, 0.1,
    ]
    font = Font("wvextend", parameters)
    for start in (0, 8, 16, 24):
        for step, size in enumerate((1.2, 1.8, 2.4, 3.0)):
            font.char(start + step, 0.45 + 0.05 * step, 0.04, size - 0.04)
            font.larger[start + step] = start + step + 1
        top, repeated, bottom, middle = range(start + 4, start + 8)
        for code, depth in ((top, 1.8), (repeated, 0.6), (bottom, 1.8), (middle, 1.8)):
            font.char(code, 0.875, 0.04 if code != repeated else 0.0, depth)
        del font.larger[start + 3]
        font.larger[start + 3] = top
        font.recipes[top] = {
            0: (top, 0, bottom, repeated),
            8: (top, middle, bottom, repeated),
            16: (0, 0, 0, repeated),
            24: (top, 0, 0, repeated),
        }[start]
    # Two operators with a size for a display.
    font.char(0x50, 1.05556, 0.0, 1.00001)
    font.char(0x52, 0.47222, 0.0, 1.11111, 0.19445)
    font.char(0x58, 1.44445, 0.1, 1.5)
    font.char(0x5A, 0.55556, 0.0, 2.22222, 0.44445)
    font.larger[0x50] = 0x58
    font.larger[0x52] = 0x5A
    # An accent that grows with its letters.
    for code, width in ((0x62, 0.55556), (0x63, 1.00001), (0x64, 1.44445)):
        font.char(code, width, 0.75)
    font.larger[0x62] = 0x63
    font.larger[0x63] = 0x64
    return font


def main():
    different = 0
    for font in (text_font(), symbol_font(), extension_font()):
        path = CASES / f"{font.name}.tfm"
        if sys.argv[1:] != ["check"]:
            path.write_bytes(font.data())
        elif path.read_bytes() != font.data():
            print(f"{path.name} is different from the result of this tool")
            different = 1
    return different


if __name__ == "__main__":
    sys.exit(main())
