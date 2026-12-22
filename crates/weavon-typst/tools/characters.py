"""Writes `data/characters.txt`, the TeX of each character, from the Pandoc oracle.

Usage: python3 crates/weavon-typst/tools/characters.py

`WEAVON_ORACLE_PANDOC` names the Pandoc program. The script reads a Typst
equation that holds each character between two letters.

A line of the output has a character and its TeX. A space after the character
shows that Pandoc writes a space on each side of the TeX. A character with no
line is its own TeX and has no spaces.
"""

import os
import pathlib
import re
import subprocess
import tempfile

DATA = pathlib.Path(__file__).resolve().parent.parent / "data" / "characters.txt"
RANGES = [(0x21, 0x7E), (0xA1, 0x2AF), (0x370, 0x3FF), (0x2010, 0x2BFF)]
SCRIPT = """
for line in io.lines(arg[1]) do
  pandoc.read(line, "typst"):walk { Math = function(m) io.write(m.text, "\\0") end }
end
"""


def main():
    chars = [chr(code) for first, last in RANGES for code in range(first, last + 1)]
    with tempfile.TemporaryDirectory() as folder:
        script, source = pathlib.Path(folder, "read.lua"), pathlib.Path(folder, "in.txt")
        script.write_text(SCRIPT, encoding="utf-8")
        source.write_text("".join(f"$a \\u{{{ord(char):x}}} b$\n" for char in chars), encoding="utf-8")
        result = subprocess.run(
            [os.environ["WEAVON_ORACLE_PANDOC"], "lua", script, source],
            capture_output=True,
            check=True,
            stdin=subprocess.DEVNULL,
            timeout=300,
        )
    out = result.stdout.decode("utf-8").split("\0")[:-1]
    if len(out) != len(chars):
        raise SystemExit(f"{len(out)} equations for {len(chars)}")
    lines = []
    for char, equation in zip(chars, out):
        tex = equation[1:-1]
        space = " " if tex.startswith(" ") else ""
        tex = re.sub(r"^\{(.+)\}$", r"\1", tex.strip())
        if space or tex and tex != char:
            lines.append(f"{char}{space}{tex}\n")
    DATA.write_text("".join(lines), encoding="utf-8")


if __name__ == "__main__":
    main()
