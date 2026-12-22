"""Reads the outlines of a Type 1 font as SVG paths, as the format of Adobe
describes them."""

import re


def decrypt(data, key, skip):
    plain = bytearray()
    for byte in data:
        plain.append(byte ^ (key >> 8))
        key = ((byte + key) * 52845 + 22719) & 0xFFFF
    return bytes(plain[skip:])


def parts(data):
    """Splits a file in the PFB form into its segments."""
    at, found = 0, []
    while data[at + 1] != 3:
        size = int.from_bytes(data[at + 2 : at + 6], "little")
        found.append(data[at + 6 : at + 6 + size])
        at += 6 + size
    return found


class Font:
    def __init__(self, data):
        text, secret = parts(data)[:2]
        private = decrypt(secret, 55665, 4)
        skip = re.search(rb"/lenIV (\d+)", private)
        skip = int(skip[1]) if skip else 4
        self.encoding = {
            int(code): name.decode()
            for code, name in re.findall(rb"dup\s+(\d+)\s*/(\S+)\s+put", text)
        }
        self.subrs, self.glyphs = {}, {}
        pattern = re.compile(rb"(?:dup (\d+)|/(\S+)) (\d+) (?:RD|-\|) ")
        at = 0
        while found := pattern.search(private, at):
            at = found.end() + int(found[3])
            code = decrypt(private[found.end() : at], 4330, skip)
            if found[1]:
                self.subrs[int(found[1])] = code
            else:
                self.glyphs[found[2].decode()] = code

    def path(self, code):
        """Returns the outline of the character `code` in units of the font."""
        pen = Pen(self)
        pen.run(self.glyphs.get(self.encoding.get(code, ".notdef"), b""))
        return "".join(pen.path)


class Pen:
    def __init__(self, font):
        self.font, self.path = font, []
        self.stack, self.sent = [], []
        self.x = self.y = 0
        self.flex = None

    def move(self, dx, dy):
        self.x, self.y = self.x + dx, self.y + dy
        if self.flex is not None:
            self.flex.append((self.x, self.y))
        else:
            self.path.append(f"M{self.x} {self.y}")

    def line(self, dx, dy):
        self.x, self.y = self.x + dx, self.y + dy
        self.path.append(f"L{self.x} {self.y}")

    def curve(self, *steps):
        points = []
        for dx, dy in zip(steps[::2], steps[1::2]):
            self.x, self.y = self.x + dx, self.y + dy
            points.append(f"{self.x} {self.y}")
        self.path.append("C" + " ".join(points))

    def other(self):
        kind, count = self.stack.pop(), self.stack.pop()
        values = [self.stack.pop() for _ in range(count)]
        if kind == 1:
            self.flex = []
        elif kind == 0:
            points = [f"{x} {y}" for x, y in self.flex[1:]]
            self.path += ["C" + " ".join(points[:3]), "C" + " ".join(points[3:])]
            self.flex = None
            values = [self.x, self.y]
        elif kind == 3:
            values = [3]
        self.sent = values if kind != 2 else []

    def run(self, code):
        """Runs a charstring. Returns whether the glyph is complete."""
        at, stack = 0, self.stack
        while at < len(code):
            byte = code[at]
            at += 1
            if byte >= 32:
                if byte <= 246:
                    stack.append(byte - 139)
                elif byte < 255:
                    sign, start = (1, 247) if byte <= 250 else (-1, 251)
                    stack.append(sign * ((byte - start) * 256 + code[at] + 108))
                    at += 1
                else:
                    stack.append(int.from_bytes(code[at : at + 4], "big", signed=True))
                    at += 4
                continue
            if byte == 12:
                byte = 100 + code[at]
                at += 1
            if byte == 10:
                if self.run(self.font.subrs.get(stack.pop(), b"")):
                    return True
                continue
            if byte == 11:
                return False
            if byte == 14:
                return True
            if byte == 112:
                divisor = stack.pop()
                stack.append(stack.pop() / divisor)
                continue
            if byte == 116:
                self.other()
                continue
            if byte == 117:
                stack.append(self.sent.pop(0) if self.sent else 0)
                continue
            self.draw(byte, stack[:])
            stack.clear()
        return False

    def draw(self, byte, values):
        if byte == 13:
            self.x = values[0]
        elif byte == 107:
            self.x, self.y = values[:2]
        elif byte == 21:
            self.move(*values[-2:])
        elif byte == 22:
            self.move(values[-1], 0)
        elif byte == 4:
            self.move(0, values[-1])
        elif byte == 5:
            self.line(*values[-2:])
        elif byte == 6:
            self.line(values[-1], 0)
        elif byte == 7:
            self.line(0, values[-1])
        elif byte == 8:
            self.curve(*values[-6:])
        elif byte == 30:
            dy, x2, y2, dx = values[-4:]
            self.curve(0, dy, x2, y2, dx, 0)
        elif byte == 31:
            dx, x2, y2, dy = values[-4:]
            self.curve(dx, 0, x2, y2, 0, dy)
        elif byte == 9:
            self.path.append("Z")
