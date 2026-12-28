#!/usr/bin/env python3
"""Writes the Chinese character orders `src/collate/han/*.txt` from CLDR 38.1.

Run it from the crate folder with `common/collation/zh.xml` of
https://unicode.org/Public/cldr/38.1/core.zip:

    python3 -I tools/collation_han.py ZH_XML

The orders pinyin, stroke and zhuyin use the short lists, without the rare
characters of the long lists.
"""

import re
import sys
from pathlib import Path

ORDERS = {
    "big5han": "type=\"big5han\"",
    "gb2312": "type=\"gb2312han\"",
    "pinyin": "type='pinyin' alt='short'",
    "stroke": "type='stroke' alt='short'",
    "zhuyin": "type='zhuyin' alt='short'",
}
WIDTH = 80


def characters(rules):
    out = []
    for line in rules.splitlines():
        _, star, listed = line.partition("<*")
        listed = re.sub(r"\s+#.*$", "", listed).strip()
        if star:
            out += listed
    # A later rule moves a character that an earlier rule holds.
    return list(dict.fromkeys(reversed(out)))[::-1]


def main():
    source = Path(sys.argv[1]).read_text("utf-8")
    folder = Path(__file__).resolve().parent.parent / "src/collate/han"
    for name, attributes in ORDERS.items():
        rules = source.partition(f"<collation {attributes}>")[2].partition("</collation>")[0]
        text = "".join(characters(rules))
        lines = [text[at : at + WIDTH] for at in range(0, len(text), WIDTH)]
        (folder / f"{name}.txt").write_text("\n".join(lines) + "\n", "utf-8")
        print(name, len(text))


if __name__ == "__main__":
    main()
