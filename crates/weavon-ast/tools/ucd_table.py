#!/usr/bin/env python3
"""Writes ascii.bin and runs.bin from two UnicodeData.txt files.

Usage: ucd_table.py UnicodeData-16.0.0.txt UnicodeData-15.1.0.txt crates/weavon-ast-core/src/ucd

Get the files from https://www.unicode.org/Public/16.0.0/ucd/UnicodeData.txt
and https://www.unicode.org/Public/15.1.0/ucd/UnicodeData.txt.
Pandoc 3.14 uses the Unicode 15.1 tables of GHC, so the table keeps both
versions. A run is the distance from the start of the run before, its
category in Unicode 16.0.0, and its category in Unicode 15.1.0. One byte is
the whole run or its kind:

    0..150    distance 1 to 5 and category: 5 * category + distance - 1
    150..180  distance 6 to 35 and category Cn
    180..210  category, then the distance
    210..240  category, then the byte of the 15.1.0 category, the distance
    240..256  1 to 16 times: Lu at distance 1, then Ll at distance 1

A distance after a byte has 7 bits in each byte, lowest bits first. The top
bit of a byte tells that one more byte follows.

A run lasts until the start of the next row. The category numbers follow
the order of the Haskell type `GeneralCategory`.
"""
import sys
from pathlib import Path

CATEGORIES = [
    "Lu", "Ll", "Lt", "Lm", "Lo", "Mn", "Mc", "Me", "Nd", "Nl", "No",
    "Pc", "Pd", "Ps", "Pe", "Pi", "Pf", "Po", "Sm", "Sc", "Sk", "So",
    "Zs", "Zl", "Zp", "Cc", "Cf", "Cs", "Co", "Cn",
]
MAX = 0x110000


def categories(path):
    """Returns a list with the category number of each code point."""
    table = [CATEGORIES.index("Cn")] * MAX
    first = None
    for line in open(path, encoding="utf-8"):
        fields = line.split(";")
        code, name, category = int(fields[0], 16), fields[1], fields[2]
        if name.endswith(", First>"):
            first = code
            continue
        start = first if name.endswith(", Last>") else code
        first = None
        number = CATEGORIES.index(category)
        for point in range(start, code + 1):
            table[point] = number
    return table


def distance(value):
    """Returns the bytes of a distance after a byte."""
    out = []
    while value > 0x7F:
        out.append(value & 0x7F | 0x80)
        value >>= 7
    return out + [value]


def pack(runs):
    """Returns the bytes of runs `(distance, category, old category)`."""
    pair = [(1, 0, 0), (1, 1, 1)]
    out, index = [], 0
    while index < len(runs):
        pairs = 0
        while pairs < 16 and runs[index + 2 * pairs:index + 2 * pairs + 2] == pair:
            pairs += 1
        if pairs:
            out.append(239 + pairs)
            index += 2 * pairs
            continue
        step, new, old = runs[index]
        index += 1
        if new != old:
            out += [210 + new, old] + distance(step)
        elif 1 <= step <= 5:
            out.append(5 * new + step - 1)
        elif new == 29 and 6 <= step <= 35:
            out.append(144 + step)
        else:
            out += [180 + new] + distance(step)
    return out


def write(folder, runs):
    ascii_categories = []
    for (_, category, _), (step, _, _) in zip(runs, runs[1:]):
        ascii_categories += [category] * step
        if len(ascii_categories) >= 128:
            break
    Path(folder, "ascii.bin").write_bytes(bytes(ascii_categories[:128]))
    Path(folder, "runs.bin").write_bytes(bytes(pack(runs)))
    print(f"RUN_COUNT of ucd.rs: {len(runs)}")


def main():
    new, old = categories(sys.argv[1]), categories(sys.argv[2])
    runs = []
    previous, start = None, 0
    for point in range(MAX):
        pair = (new[point], old[point])
        if pair != previous:
            runs.append((point - start, *pair))
            previous, start = pair, point
    write(sys.argv[3], runs)


if __name__ == "__main__":
    main()
