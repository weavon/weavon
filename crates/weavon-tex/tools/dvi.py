"""Reads the positions of the characters, rules and specials of a DVI file."""

import re
import struct

# A font of the CJK package has the last 8 bits of a code point as its codes and
# the other bits at the end of its name.
CJK_FONT = re.compile("(?:gbsn|gkai|bsmi|bkai)u([0-9a-f]{2,4})")


def widths(data, size):
    """The widths of the characters of a TFM file at a size, as TeX rounds them."""
    counts = struct.unpack(">12H", data[:24])
    header, first, last, wide = counts[1:5]
    info = 24 + 4 * header
    table = info + 4 * (last - first + 1)
    alpha = 16
    while size >= 0x800000:
        size //= 2
        alpha *= 2
    beta, alpha = 256 // alpha, alpha * size

    def scaled(at):
        a, b, c, d = data[at : at + 4]
        value = (((d * size) // 256 + c * size) // 256 + b * size) // beta
        return value - alpha if a == 255 else value

    sizes = [scaled(table + 4 * index) for index in range(wide)]
    return {code: sizes[data[info + 4 * (code - first)]] for code in range(first, last + 1)}


def pages(data, metrics):
    """Gives the text of each page. `metrics` gives the TFM file of a name."""
    at = 0
    fonts, cached = {}, {}
    font = None
    state, stack = [0] * 6, []
    text, line = [], None

    def number(size, signed=True):
        nonlocal at
        at += size
        return int.from_bytes(data[at - size : at], "big", signed=signed)

    def glyph(code, moves):
        nonlocal line
        name, size = fonts[font]
        shown = code
        if cjk := CJK_FONT.fullmatch(name):
            name, shown = "unicode", f"{int(cjk[1], 16) << 8 | code:x}"
        start = (name, size, state[1])
        if start != line:
            text.append(f"{state[1]} {name} {size}:")
        line = start
        text[-1] += f" {shown}@{state[0]}"
        if moves:
            state[0] += cached[font].get(code, 0)

    def rule(moves):
        nonlocal line
        height, width = number(4), number(4)
        line = None
        if height > 0 and width > 0:
            text.append(f"{state[1]} rule {state[0]} {width} {height}")
        if moves:
            state[0] += width

    result = []
    while at < len(data):
        code = number(1, False)
        if code < 128:
            glyph(code, True)
        elif code < 132:
            glyph(number(code - 127, False), True)
        elif code == 132 or code == 137:
            rule(code == 132)
        elif code < 137:
            glyph(number(code - 132, False), False)
        elif code == 139:
            counts = [number(4) for _ in range(10)]
            number(4)
            state, stack, line = [0] * 6, [], None
            text = [f"page {counts} mag {magnification}"]
        elif code == 140:
            result.append("\n".join(text) + "\n")
        elif code == 141:
            stack.append(list(state))
        elif code == 142:
            state = stack.pop()
        elif 143 <= code <= 156:
            if code <= 146:
                state[0] += number(code - 142)
            else:
                kind, size = divmod(code - 147, 5)
                if size:
                    state[2 + kind] = number(size)
                state[0] += state[2 + kind]
        elif 157 <= code <= 170:
            if code <= 160:
                state[1] += number(code - 156)
            else:
                kind, size = divmod(code - 161, 5)
                if size:
                    state[4 + kind] = number(size)
                state[1] += state[4 + kind]
        elif 171 <= code <= 234:
            font = code - 171
        elif code <= 238:
            font = number(code - 234, False)
        elif code <= 242:
            length = number(code - 238, False)
            at += length
            special = data[at - length : at].decode("latin-1")
            if not special.startswith(("color ", "weavon:")):
                line = None
                text.append(f"{state[1]} special {state[0]} {special}")
        elif code <= 246:
            index = number(code - 242, False)
            number(4)
            size, _ = number(4), number(4)
            length = number(1, False) + number(1, False)
            at += length
            name = data[at - length : at].decode("latin-1")
            fonts[index] = (name, size)
            cached[index] = widths(metrics(name), size)
        elif code == 247:
            number(1), number(4), number(4)
            magnification = number(4)
            length = number(1, False)
            at += length
        elif code == 248:
            break
    return result
