"""Reads the pages of a PDF file and the parts that they paint.

The reader knows the PDF files of `pdftex` only. A place is in points of PDF, and
the point (0, 0) is the lower left corner of the page.
"""

import re
import zlib
from dataclasses import dataclass, replace

TOKEN = re.compile(
    rb"[\0\t\n\f\r ]+|%[^\r\n]*|(<<|>>|[\[\]{}])|(/[^\0\t\n\f\r ()<>\[\]{}/%]*)"
    rb"|\(|<([0-9A-Fa-f\s]*)>|([^\0\t\n\f\r ()<>\[\]{}/%]+)"
)
ESCAPES = {ord("n"): 10, ord("r"): 13, ord("t"): 9, ord("b"): 8, ord("f"): 12}


class Word(bytes):
    """An operator, or a word such as `R`."""


class Ref(int):
    """The number of an object."""


def string_at(data, at):
    out, depth = bytearray(), 1
    while depth:
        byte = data[at]
        at += 1
        if byte == 92:
            digits = re.compile(rb"[0-7]{1,3}").match(data, at)
            if digits:
                out.append(int(digits[0], 8) & 255)
                at = digits.end()
            elif data[at] in b"\r\n":
                at += 1
            else:
                out.append(ESCAPES.get(data[at], data[at]))
                at += 1
            continue
        depth += (byte == 40) - (byte == 41)
        if depth:
            out.append(byte)
    return bytes(out), at


def tokens(data, at=0):
    while at < len(data):
        found = TOKEN.match(data, at)
        if not found:
            at += 1
            continue
        if found[0] == b"(":
            text, at = string_at(data, found.end())
            yield text, at
            continue
        at = found.end()
        if found[1]:
            yield Word(found[1]), at
        elif found[2]:
            yield found[2].decode("latin-1"), at
        elif found[3] is not None:
            digits = re.sub(rb"\s", b"", found[3])
            yield bytes.fromhex((digits + b"0" * (len(digits) % 2)).decode()), at
        elif found[4]:
            try:
                yield float(found[4]), at
            except ValueError:
                yield Word(found[4]), at


def close(stack, is_dictionary):
    items = stack.pop()
    pairs = zip(items[::2], items[1::2], strict=False)
    stack[-1].append(dict(pairs) if is_dictionary else items)


def push(stack, token):
    """Adds a token. Returns an operator."""
    if isinstance(token, Word):
        if token in (b"<<", b"["):
            stack.append([])
        elif token in (b">>", b"]") and len(stack) > 1:
            close(stack, token == b">>")
        elif token == b"R":
            _, number = stack[-1].pop(), stack[-1].pop()
            stack[-1].append(Ref(int(number)))
        elif token in (b"true", b"false", b"null"):
            stack[-1].append(token == b"true")
        else:
            return token
    else:
        stack[-1].append(token)
    return None


def value_at(data, at=0):
    stack = [[]]
    for token, end in tokens(data, at):
        if push(stack, token) or len(stack) == 1 and isinstance(stack[0][0], (dict, list)):
            return stack[0][0] if stack[0] else None, end
    return (stack[0][0] if stack[0] else None), len(data)


class Pdf:
    def __init__(self, data):
        self.data, self.objects = data, {}
        for found in re.finditer(rb"(?<![0-9])(\d+) 0 obj\b", data):
            self.objects[int(found[1])] = found.end()
        for number, place in list(self.objects.items()):
            head = data[place : place + 200].split(b"stream")[0].split(b"endobj")[0]
            if b"/ObjStm" in head:
                entries, body = self.stream(Ref(number))
                first = int(entries["/First"])
                numbers = [int(word) for word in body[:first].split()]
                for own, start in zip(numbers[::2], numbers[1::2], strict=True):
                    self.objects[own] = (body, first + start)
        self.root, self.info = (
            self.get(Ref(int(re.findall(name + rb" (\d+) 0 R", data)[-1])))
            for name in (rb"/Root", rb"/Info")
        )
        self.page_numbers = {}

    def get(self, value):
        while isinstance(value, Ref):
            place = self.objects.get(value)
            if place is None:
                return None
            source = place if isinstance(place, tuple) else (self.data, place)
            value = value_at(*source)[0]
        return value

    def stream(self, reference):
        entries, end = value_at(self.data, self.objects[reference])
        start = self.data.index(b"stream", end - 6) + 6
        start += 2 if self.data[start] == 13 else 1
        body = self.data[start : start + int(self.get(entries["/Length"]))]
        if entries.get("/Filter") in ("/FlateDecode", ["/FlateDecode"]):
            body = zlib.decompress(body)
        return entries, body

    def pages(self, reference=None, inherited=None):
        reference = self.root["/Pages"] if reference is None else reference
        node = self.get(reference)
        keys = ("/MediaBox", "/Resources")
        own = {**(inherited or {}), **{key: node[key] for key in keys if key in node}}
        if "/Kids" not in node:
            self.page_numbers[reference] = len(self.page_numbers) + 1
            yield {**own, **node}
            return
        for kid in self.get(node["/Kids"]):
            yield from self.pages(kid, own)


def number_text(number):
    text = f"{number:.3f}".rstrip("0").rstrip(".")
    return "0" if text == "-0" else text


def color_text(color, opacity=1.0):
    text = ",".join(map(number_text, color))
    return text if opacity == 1.0 else f"{text}/{number_text(opacity)}"


def product(outer, inner):
    """The map `inner` and then the map `outer`."""
    a, b, c, d, e, f = outer
    a2, b2, c2, d2, e2, f2 = inner
    return (
        a * a2 + c * b2,
        b * a2 + d * b2,
        a * c2 + c * d2,
        b * c2 + d * d2,
        a * e2 + c * f2 + e,
        b * e2 + d * f2 + f,
    )


def box(matrix, x, y, width, height):
    """The rectangle with parallel sides around a changed rectangle."""
    corners = [
        product(matrix, (1, 0, 0, 1, x + dx, y + dy))[4:]
        for dx in (0, width)
        for dy in (0, height)
    ]
    xs, ys = zip(*corners, strict=True)
    return min(xs), min(ys), max(xs), max(ys)


@dataclass
class State:
    ctm: tuple
    fill: tuple = (0.0,)
    stroke: tuple = (0.0,)
    fill_opacity: float = 1.0
    stroke_opacity: float = 1.0
    width: float = 1.0
    font: dict | None = None
    size: float = 0.0
    scale: float = 1.0
    rise: float = 0.0
    space: float = 0.0


# How pdfTeX writes a rule after `q` and `cm`. Other lines and rectangles come
# from literals.
RULES = ([b"d", b"J", b"w", b"m", b"l", b"S"], [b"re", b"f"])
FILLS = (b"f", b"f*", b"B", b"B*")
STROKES = (b"S", b"B", b"B*")


class Painter:
    """Finds the places of the parts of one page.

    `parts` has the parts in painting order, as `(kind, numbers, details)`.
    """

    def __init__(self, pdf):
        self.pdf, self.fonts, self.parts = pdf, {}, []

    def places(self, kind):
        return [numbers for part, numbers, _ in self.parts if part == kind]

    def font(self, reference):
        if reference not in self.fonts:
            font = self.pdf.get(reference)
            widths = self.pdf.get(font.get("/Widths")) or []
            unit = font["/FontMatrix"][0] if font["/Subtype"] == "/Type3" else 0.001
            first = int(font.get("/FirstChar", 0))
            self.fonts[reference] = {
                first + index: self.pdf.get(width) * unit for index, width in enumerate(widths)
            }
        return self.fonts[reference]

    def paint(self, body, resources, ctm):
        self.resources = self.pdf.get(resources) or {}
        state, saved, stack = State(ctm), [], [[]]
        path, clip, since_save = [], None, []
        matrix = line = (1, 0, 0, 1, 0, 0)
        for token, _ in tokens(body):
            operator = push(stack, token)
            if operator is None:
                continue
            operands, stack = stack[-1], [[]]
            since_save.append(operator)
            if operator == b"q":
                saved.append(replace(state))
                since_save = []
            elif operator == b"Q" and saved:
                state = saved.pop()
            elif operator == b"cm":
                state.ctm = product(state.ctm, operands[-6:])
            elif operator in (b"m", b"l", b"c", b"h"):
                points = zip(operands[::2], operands[1::2], strict=True)
                path.append((operator, *points))
            elif operator == b"re":
                x, y, width, height = operands[-4:]
                corners = ((x, y), (x + width, y), (x + width, y + height), (x, y + height))
                path += [(b"l" if at else b"m", point) for at, point in enumerate(corners)]
                path.append((b"h",))
            elif operator in (b"W", b"W*"):
                clip = operator
            elif operator in (b"n", *FILLS, *STROKES):
                if since_save[since_save[:1] == [b"cm"] :] in RULES:
                    self.add_rule(state, path)
                elif operator != b"n" and path:
                    self.add_path(operator, state, path)
                if clip and path:
                    self.add_path(clip, state, path)
                path, clip = [], None
            elif operator in (b"g", b"rg", b"k"):
                state.fill = tuple(operands)
            elif operator in (b"G", b"RG", b"K"):
                state.stroke = tuple(operands)
            elif operator == b"w":
                state.width = operands[0]
            elif operator == b"BT":
                matrix = line = (1, 0, 0, 1, 0, 0)
            elif operator == b"Tf":
                fonts = self.pdf.get(self.resources["/Font"])
                state.font, state.size = self.font(fonts[operands[0]]), operands[1]
            elif operator in (b"Td", b"TD"):
                matrix = line = product(line, (1, 0, 0, 1, *operands))
            elif operator == b"Tm":
                matrix = line = tuple(operands)
            elif operator == b"Tz":
                state.scale = operands[0] / 100
            elif operator == b"Ts":
                state.rise = operands[0]
            elif operator == b"Tc":
                state.space = operands[0]
            elif operator in (b"Tj", b"TJ"):
                matrix = self.show(state, matrix, operands[0] if operator == b"TJ" else operands)
            elif operator == b"Do":
                objects = self.pdf.get(self.resources["/XObject"])
                self.paint_object(objects[operands[0]], state.ctm)
            elif operator == b"gs" and (values := self.graphics_state(operands[0])):
                state.fill_opacity = values.get("/ca", state.fill_opacity)
                state.stroke_opacity = values.get("/CA", state.stroke_opacity)
            elif operator not in (b"ET", b"d", b"J", b"j", b"M"):
                words = " ".join(str(value) for value in operands)
                name = f"{words} {operator.decode()}".strip()
                self.parts.append(("literal", product(state.ctm, (1, 0, 0, 1, 0, 0))[4:], (name,)))

    def graphics_state(self, name):
        states = self.pdf.get(self.resources.get("/ExtGState")) or {}
        values = self.pdf.get(states.get(name)) or {}
        return {key: value for key, value in values.items() if key in ("/ca", "/CA")}

    def add_rule(self, state, path):
        (x1, y1), (x2, y2) = path[0][1], path[2 if len(path) > 2 else 1][1]
        if len(path) == 2:
            half = state.width / 2
            across = (0, half) if y1 == y2 else (half, 0)
            x1, y1, x2, y2 = x1 - across[0], y1 - across[1], x2 + across[0], y2 + across[1]
        area = box(state.ctm, x1, y1, x2 - x1, y2 - y1)
        self.parts.append(("rules", area, (color_text(state.fill, state.fill_opacity),)))

    def add_path(self, operator, state, path):
        points = [
            product(state.ctm, (1, 0, 0, 1, *point))[4:] for _, *points in path for point in points
        ]
        details = [operator.decode(), "".join(part[0].decode() for part in path)]
        if operator in FILLS:
            details += ["fill", color_text(state.fill, state.fill_opacity)]
        numbers = [number for point in points for number in point]
        if operator in STROKES:
            details += ["stroke", color_text(state.stroke, state.stroke_opacity)]
            a, b, c, d, *_ = state.ctm
            numbers.append(state.width * abs(a * d - b * c) ** 0.5)
        self.parts.append(("paths", tuple(numbers), tuple(details)))

    def show(self, state, matrix, parts):
        size, scale = state.size, state.scale
        color = color_text(state.fill, state.fill_opacity)
        for part in parts:
            if isinstance(part, float):
                matrix = product(matrix, (1, 0, 0, 1, -part / 1000 * size * scale, 0))
                continue
            for code in part:
                place = product(state.ctm, product(matrix, (1, 0, 0, 1, 0, state.rise)))[4:]
                self.parts.append(("glyphs", place, (color,)))
                advance = (state.font.get(code, 0) * size + state.space) * scale
                matrix = product(matrix, (1, 0, 0, 1, advance, 0))
        return matrix

    def paint_object(self, reference, ctm):
        entries, body = self.pdf.stream(reference)
        if entries["/Subtype"] == "/Image":
            self.parts.append(("images", box(ctm, 0, 0, 1, 1), ()))
            return
        ctm = product(ctm, tuple(self.pdf.get(entries.get("/Matrix")) or (1, 0, 0, 1, 0, 0)))
        if "/PTEX.FileName" in entries:
            left, bottom, right, top = self.pdf.get(entries["/BBox"])
            area = box(ctm, left, bottom, right - left, top - bottom)
            self.parts.append(("images", area, ()))
        else:
            outer = self.resources
            self.paint(body, entries.get("/Resources"), ctm)
            self.resources = outer
