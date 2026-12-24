#!/usr/bin/env python3
"""Writes src/cp932.bin from the Unicode mapping table of code page 932.

Usage: python3 -I cp932_table.py CP932.TXT ../src/cp932.bin

CP932.TXT is
https://www.unicode.org/Public/MAPPINGS/VENDORS/MICSFT/WINDOWS/CP932.TXT.
The output has 188 little-endian 16-bit values for each lead byte 0x81 to
0x9F and 0xE0 to 0xFC. The value 0 is a code with no character.
"""

import struct
import sys

LEADS = [*range(0x81, 0xA0), *range(0xE0, 0xFD)]
TRAILS = [*range(0x40, 0x7F), *range(0x80, 0xFD)]


def main():
    source, target = sys.argv[1:]
    characters = {}
    with open(source, encoding="ascii") as lines:
        for line in lines:
            fields = line.partition("#")[0].split()
            if len(fields) == 2:
                characters[int(fields[0], 16)] = int(fields[1], 16)
    values = [characters.get(lead << 8 | trail, 0) for lead in LEADS for trail in TRAILS]
    with open(target, "wb") as table:
        table.write(struct.pack(f"<{len(values)}H", *values))


if __name__ == "__main__":
    main()
