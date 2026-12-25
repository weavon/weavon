"""Finds the parts of a character of a virtual font.

A TeX engine names the character of a virtual font, and a driver replaces it
with characters of other fonts and with rules. `parts` does that replacement, so
a tool can compare the output of an engine with the output of a driver.
The program needs `kpsewhich` to find the VF and TFM files.
"""

import functools
import subprocess
from dataclasses import dataclass, field
from pathlib import Path

SCALE = 1 << 20
LEVELS = 8


def signed(data):
    return int.from_bytes(data, "big", signed=True)


@functools.cache
def find(name):
    found = subprocess.run(["kpsewhich", name], capture_output=True, text=True, check=False)
    path = found.stdout.strip()
    return Path(path).read_bytes() if path else None


@functools.cache
def widths(name):
    """The width of each code, as a part of the size of the font."""
    data = find(f"{name}.tfm")
    if data is None:
        return {}
    words = [int.from_bytes(data[at : at + 2], "big") for at in range(0, 24, 2)]
    first, last, header = words[2], words[3], words[1]
    chars = 24 + 4 * header
    table = chars + 4 * (last - first + 1)
    return {
        code: signed(data[at : at + 4]) / SCALE
        for code in range(first, last + 1)
        for at in [table + 4 * data[chars + 4 * (code - first)]]
    }


@dataclass
class VirtualFont:
    fonts: dict = field(default_factory=dict)
    packets: dict = field(default_factory=dict)
    default: int | None = None


@functools.cache
def virtual_font(name):
    data = find(f"{name}.vf")
    if data is None:
        return None
    font = VirtualFont()
    at = 3 + data[2] + 8
    while at < len(data) and data[at] != 248:
        opcode = data[at]
        at += 1
        if 243 <= opcode <= 246:
            size = opcode - 242
            number = int.from_bytes(data[at : at + size], "big")
            at += size
            scale = signed(data[at + 4 : at + 8]) / SCALE
            length = data[at + 12] + data[at + 13]
            at += 14
            font.fonts[number] = (data[at : at + length].decode("latin-1"), scale)
            font.default = number if font.default is None else font.default
            at += length
            continue
        if opcode == 242:
            length, code = signed(data[at : at + 4]), signed(data[at + 4 : at + 8])
            at += 12
        else:
            length, code = opcode, data[at]
            at += 4
        font.packets[code] = data[at : at + length]
        at += length
    return font


def parts(name, size, code, level=0):
    """The glyphs `(x, y)` and the rules `(x, y, width, height)` of a character.

    The numbers have the unit of `size`, and `y` increases down the page.
    """
    font = virtual_font(name)
    if font is None or level == LEVELS:
        return [(0, 0)], []
    return run_packet(font, font.packets.get(code, b""), size, level)


def run_packet(font, packet, size, level):
    glyphs, rules, saved = [], [], []
    x = y = w = down = right = z = 0
    number, at = font.default, 0

    def operand(length):
        nonlocal at
        at += length
        return signed(packet[at - length : at]) / SCALE * size

    while at < len(packet):
        opcode = packet[at]
        at += 1
        if opcode < 132 or 133 <= opcode <= 136:
            code = opcode
            if opcode >= 128:
                length = (opcode - 128) % 5 + 1
                code = int.from_bytes(packet[at : at + length], "big")
                at += length
            name, scale = font.fonts[number]
            inner = parts(name, scale * size, code, level + 1)
            glyphs += [(x + dx, y + dy) for dx, dy in inner[0]]
            rules += [(x + dx, y + dy, wide, high) for dx, dy, wide, high in inner[1]]
            x += widths(name).get(code, 0) * scale * size if opcode < 132 else 0
        elif opcode in (132, 137):
            height, width = operand(4), operand(4)
            if height > 0 and width > 0:
                rules.append((x, y, width, height))
            x += width if opcode == 132 else 0
        elif opcode == 141:
            saved.append((x, y, w, down, right, z))
        elif opcode == 142:
            x, y, w, down, right, z = saved.pop()
        elif 143 <= opcode <= 146:
            x += operand(opcode - 142)
        elif 147 <= opcode <= 151:
            w = operand(opcode - 147) if opcode > 147 else w
            x += w
        elif 152 <= opcode <= 156:
            right = operand(opcode - 152) if opcode > 152 else right
            x += right
        elif 157 <= opcode <= 160:
            y += operand(opcode - 156)
        elif 161 <= opcode <= 165:
            down = operand(opcode - 161) if opcode > 161 else down
            y += down
        elif 166 <= opcode <= 170:
            z = operand(opcode - 166) if opcode > 166 else z
            y += z
        elif 171 <= opcode <= 234:
            number = opcode - 171
        elif 235 <= opcode <= 238:
            length = opcode - 234
            number = int.from_bytes(packet[at : at + length], "big")
            at += length
        elif 239 <= opcode <= 242:
            length = opcode - 238
            at += length + int.from_bytes(packet[at : at + length], "big")
    return glyphs, rules
