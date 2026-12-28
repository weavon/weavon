#!/usr/bin/env python3
"""Compiles the collation tailorings of weavon-citeproc.

Reads `tools/collation_rules.txt` and `src/collate/ducet.bin`, and writes
`src/collate/tailorings.tsv`. Run it from the crate folder after a change of
the rules:

    python3 tools/collation_tailorings.py

The rules use the syntax of the CLDR collation files (UTS 35, part 5). A
tailored sequence gets the weights of the sequence before it and one more
element, thus no root weight changes. `[before N]` counts back from the weight
of the reset position instead. The Rust code adds the upper case forms.
"""

import re
from pathlib import Path

CRATE = Path(__file__).resolve().parent.parent
# The first weight of a new element. Only U+FFFD and U+2F979 have a higher root weight.
FIRST_NEW = (0xFFC0, 0xFF00, 0x40)
VARIABLE = 0x80
OVERLAYS = (0x335, 0x336, 0x337, 0x338)
TOKEN = re.compile(r"(&|<{1,3}\*?|=)(\[[^\]]*\])?([^&<=\s]*)")
LEVELS = {"<": 0, "<<": 1, "<<<": 2}


class Root:
    """The weights, decompositions and mark classes of `ducet.bin`."""

    def __init__(self, data):
        self.data, self.at = data, 8
        self.weights = {}
        for _ in range(self.number(4)):
            sequence = self.sequence()
            self.weights[sequence] = [
                (self.number(2), self.number(2), self.number(1))
                for _ in range(self.number(1))
            ]
        self.parts = {self.number(3): self.sequence() for _ in range(self.number(4))}
        self.classes = {self.number(3): self.number(1) for _ in range(self.number(4))}

    def number(self, size):
        value = int.from_bytes(self.data[self.at : self.at + size], "little")
        self.at += size
        return value

    def sequence(self):
        return tuple(self.number(3) for _ in range(self.number(1)))

    def decompose(self, cp):
        if cp not in self.parts:
            return [cp]
        return [x for part in self.parts[cp] for x in self.decompose(part)]

    def nfd(self, text):
        out = [x for c in text for x in self.decompose(ord(c))]
        start = 0
        while start < len(out):
            end = start
            while end < len(out) and self.classes.get(out[end]):
                end += 1
            out[start:end] = sorted(out[start:end], key=self.classes.get)
            start = end + 1
        return tuple(out)


class Tailoring:
    def __init__(self, root, rules):
        self.root, self.entries = root, {}
        # French accents compare from the end, thus the new element goes first.
        self.backwards = rules.startswith("[backwards 2]")
        tokens = []
        for op, option, text in TOKEN.findall(rules.removeprefix("[backwards 2]")):
            items = text if op.endswith("*") else [text]
            tokens += [(op.rstrip("*"), option, item) for item in items]
        for index, token in enumerate(tokens):
            self.apply(token, tokens[index:])

    def elements(self, sequence):
        out = []
        while sequence:
            for size in range(len(sequence), 0, -1):
                found = self.entries.get(sequence[:size]) or self.root.weights.get(sequence[:size])
                if found:
                    break
            else:
                raise ValueError(f"no weights for {sequence}")
            out += found
            sequence = sequence[size:]
        return out

    def apply(self, token, rest):
        op, option, text = token
        if op == "&":
            self.current = self.elements(self.root.nfd(text))
            self.before = int(option[len("[before ")]) - 1 if option else None
            self.chain = set()
            return
        text, _, expansion = text.partition("/")
        if op != "=":
            self.advance(LEVELS[op], rest)
        stored = self.current + self.elements(self.root.nfd(expansion))
        if self.backwards and op != "=" and len(stored) == 2 and not stored[0][0]:
            stored.reverse()
        sequence = self.root.nfd(text)
        self.entries[sequence] = stored
        if len(sequence) == 1:
            self.add_overlay(sequence, stored)

    def advance(self, level, rest):
        while len(self.current) > 1 and not any(self.current[-1][: level + 1]):
            self.current = self.current[:-1]
        last = list(self.current[-1])
        kept = self.current[:-1]
        if level in self.chain:
            last[level] += 1
        elif self.before == level:
            for op, _, _ in rest:
                if op == "&" or LEVELS.get(op, 9) < level:
                    break
                last[level] -= LEVELS.get(op) == level
            if level < 2:
                last[2] = 2 | last[2] & VARIABLE
            if level < 1:
                last[1] = 0x20
        else:
            kept = self.current
            variable = last[2] & VARIABLE
            last = [FIRST_NEW[i] if i == level else 0 for i in range(3)]
            last[2] |= variable
        self.current = [*kept, tuple(last)]
        self.chain = {x for x in self.chain if x < level} | {level}
        self.before = None

    def add_overlay(self, sequence, stored):
        """`d` and a stroke mark sort as `đ`, whose root weights are theirs."""
        for base in range(ord("a"), ord("z") + 1):
            for mark in OVERLAYS:
                parts = self.root.weights[(base,)] + self.root.weights[(mark,)]
                if self.root.weights.get(sequence) == parts:
                    self.entries.setdefault((base, mark), stored)


def main():
    root = Root((CRATE / "src/collate/ducet.bin").read_bytes())
    lines = []
    for line in (CRATE / "tools/collation_rules.txt").read_text("utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        tags, rules = line.split("\t")
        fields = [tags]
        for sequence, weights in Tailoring(root, rules).entries.items():
            cps = " ".join(f"{cp:X}" for cp in sequence)
            fields.append(cps + "=" + " ".join("%X.%X.%X" % element for element in weights))
        lines.append("\t".join(fields))
    (CRATE / "src/collate/tailorings.tsv").write_text("\n".join(lines) + "\n", "utf-8")


if __name__ == "__main__":
    main()
