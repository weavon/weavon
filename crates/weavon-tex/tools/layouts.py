"""Random TeX programs that build boxes, paragraphs, formulas and pages."""

import random

WORDS = (
    "a difficult office affine fluffy AVAST Table quality obstacle dogs bobbin cats son sun station "
    "qa qb qc qdd qeg well-known and--or then,go stop. yes; no: (ok) of the is it"
).split()

GLUES = (
    "leftskip rightskip parfillskip parskip lineskip baselineskip spaceskip xspaceskip topskip "
    "splittopskip"
).split()
SIZES = (
    "parindent mathsurround lineskiplimit maxdepth splitmaxdepth boxmaxdepth emergencystretch "
    "overfullrule hangindent"
).split()
PENALTIES = (
    "hyphenpenalty exhyphenpenalty clubpenalty widowpenalty brokenpenalty interlinepenalty "
    "linepenalty displaywidowpenalty predisplaypenalty postdisplaypenalty floatingpenalty"
).split()


class Layouts:
    def __init__(self, seed):
        self.random = random.Random(seed)
        self.inserts = self.chance(30)

    def pick(self, *choices):
        choice = self.random.choice(choices)
        return choice() if callable(choice) else choice

    def chance(self, percent):
        return self.random.randrange(100) < percent

    def many(self, item, low, high):
        return "".join(item() for _ in range(self.random.randint(low, high)))

    def size(self, low=-9, high=40):
        return f"{self.random.randint(low, high)}.{self.random.randint(0, 9)}pt"

    def glue(self):
        text = self.size()
        if self.chance(50):
            text += " plus" + self.pick(self.size, "1fil", "2fill", "1filll", "-1fil")
        if self.chance(40):
            text += " minus" + self.pick(self.size, "1fil", "3fill")
        return text + " "

    def words(self, low=1, high=6):
        return " ".join(self.random.choice(WORDS) for _ in range(self.random.randint(low, high)))

    def text_part(self):
        """A part of a discretionary, which can also have a box, a kern or a rule at an end."""
        ends = ("", "", "", "\\kern0pt ", f"\\kern{self.size(-2, 5)} ", "\\hbox{}", "\\copy1 ")
        rule = "\\vrule width0pt "
        return self.pick(*ends) + self.words(0, 1) + self.pick(*ends, rule, f"\\hbox{{{self.words()}}}")

    def rule(self, command):
        text = command
        for part in ("width", "height", "depth"):
            if self.chance(40):
                text += f" {part}{self.size(0, 20)}"
        return text + "\\relax "

    def leaders(self, kind, depth):
        command = self.pick("\\leaders", "\\cleaders", "\\xleaders")
        filled = self.rule(f"\\{kind}rule") if self.chance(50) else self.box(depth)
        return f"{command}{filled}\\{'h' if kind == 'v' else 'v'}skip{self.glue()}"

    def spec(self):
        return self.pick("", "", "", f"to{self.size(0, 80)}", f"spread{self.size()}")

    def box(self, depth):
        number = self.random.randint(1, 3)
        return self.pick(
            lambda: f"\\hbox{self.spec()}{{{self.horizontal(depth - 1)}}}",
            lambda: f"\\hbox{self.spec()}{{{self.horizontal(depth - 1)}}}",
            lambda: f"\\vbox{self.spec()}{{\\hsize{self.size(20, 90)} {self.vertical(depth - 1)}}}",
            lambda: f"\\vtop{self.spec()}{{\\hsize{self.size(20, 90)} {self.vertical(depth - 1)}}}",
            f"\\box{number} ",
            f"\\copy{number} ",
            "\\lastbox",
            lambda: f"\\vsplit{number} to{self.size(0, 50)} ",
        )

    def anywhere(self, depth):
        number = self.random.randint(1, 3)
        return self.pick(
            lambda: f"\\setbox{number}{self.box(depth)}",
            lambda: f"\\setbox{number}{self.box(depth)}",
            lambda: f"\\{self.pick('wd', 'ht', 'dp')}{number}{self.size()} ",
            lambda: f"\\penalty{self.pick(-10000, -500, -1, 0, 7, 200, 10000)} ",
            lambda: f"\\kern{self.size(-5, 9)} ",
            lambda: f"\\mark{{{self.random.randint(0, 99)}}}",
            lambda: f"\\marks2{{{self.random.randint(0, 99)}}}",
            lambda: f"\\special{{{self.words(1, 1)}}}",
            lambda: self.pick("\\unskip ", "\\unkern ", "\\unpenalty "),
            lambda: f"\\say{{\\the\\last{self.pick('skip', 'kern', 'penalty', 'nodetype')}}}",
            lambda: f"\\say{{\\the\\wd{number},\\the\\ht{number},\\the\\dp{number}}}",
            lambda: f"{{{self.horizontal(depth - 1)}}}",
            self.parameter,
            lambda: self.insert(depth),
        )

    def insert(self, depth):
        if not self.inserts:
            return "\\relax "
        number = self.pick(100, 101)
        return f"\\insert{number}{{\\hsize{self.size(30, 90)} {self.vertical(depth - 1)}}}"

    def parameter(self):
        number = lambda *values: str(self.random.choice(values))
        lines = lambda: f"{self.size(0, 9)} {self.size(30, 90)} "
        list_of = lambda name: f"\\{name}penalties 2 {number(0, 9)} {number(10, 300)} "
        return self.pick(
            lambda: f"\\{self.pick(*GLUES)}{self.glue()}",
            lambda: f"\\{self.pick(*SIZES)}{self.size(-3, 20)} ",
            lambda: f"\\hsize{self.size(20, 160)} ",
            lambda: f"\\hangafter{number(-3, -1, 0, 1, 2)} ",
            lambda: f"\\looseness{number(-2, -1, 1, 2)} ",
            lambda: f"\\pretolerance{number(-1, 0, 100, 10000)} ",
            lambda: f"\\tolerance{number(0, 1, 200, 2000, 9999, 10000)} ",
            lambda: f"\\{self.pick(*PENALTIES)}{number(-10000, -50, 0, 10, 150, 10000)} ",
            lambda: f"\\{self.pick('adjdemerits', 'doublehyphendemerits', 'finalhyphendemerits')}"
            f"{number(0, 5000, 100000)} ",
            lambda: f"\\{self.pick('lefthyphenmin', 'righthyphenmin')}{number(0, 1, 2, 3)} ",
            lambda: f"\\uchyph{number(0, 1)} ",
            lambda: f"\\lastlinefit{number(0, 300, 1000)} ",
            lambda: f"\\savingvdiscards{number(0, 1)} ",
            lambda: f"\\parshape 2 {lines()}{lines()}",
            lambda: list_of(self.pick("interline", "club", "widow", "displaywidow")),
            lambda: self.pick("\\it ", "\\rm ", "\\frenchspacing "),
        )

    def horizontal(self, depth):
        def part():
            if self.chance(45) or depth <= 0:
                return self.words() + self.pick("", " ", " ", "\\/", "\\ ", "\\-", "~")
            return self.pick(
                lambda: f"\\hskip{self.glue()}",
                lambda: self.pick("\\hfil ", "\\hfill ", "\\hss ", "\\hfilneg "),
                lambda: self.rule("\\vrule"),
                lambda: f"\\{self.pick('raise', 'lower')}{self.size()}{self.box(depth)}",
                lambda: self.box(depth),
                lambda: f"\\{self.pick('unhbox', 'unhcopy')}{self.random.randint(1, 3)} ",
                lambda: f"\\vadjust{{{self.vertical(depth - 1)}}}",
                lambda: "\\discretionary" + "".join(f"{{{self.text_part()}}}" for _ in range(3)),
                lambda: f"\\accent94 {self.pick('a', 'A', 'e', chr(92) + 'it o')}",
                lambda: self.leaders("v", depth),
                lambda: f"${self.formula(depth)}$",
                lambda: f"${self.formula(depth)}$",
                lambda: self.anywhere(depth),
                lambda: self.anywhere(depth),
                lambda: f"\\valign{self.spec()}{{{self.table(depth, True)}}}",
                "\\noboundary ",
                "\\setlanguage1 ",
            )

        return self.many(part, 0, 6)

    def vertical(self, depth):
        def part():
            return self.pick(
                lambda: self.paragraph(depth),
                lambda: self.paragraph(depth),
                lambda: f"\\hbox{{{self.horizontal(depth - 1)}}}",
                lambda: f"\\vskip{self.glue()}",
                lambda: self.pick("\\vfil ", "\\vfill ", "\\vss "),
                lambda: self.rule("\\hrule"),
                lambda: f"\\{self.pick('moveleft', 'moveright')}{self.size()}{self.box(depth)}",
                lambda: self.box(depth),
                lambda: f"\\{self.pick('unvbox', 'unvcopy')}{self.random.randint(1, 3)} ",
                lambda: self.leaders("h", depth),
                lambda: self.anywhere(depth),
                lambda: self.anywhere(depth),
                lambda: f"\\halign{self.spec()}{{{self.table(depth, False)}}}",
                "\\nointerlineskip ",
                "\\prevdepth3pt ",
            )

        if depth <= 0:
            return f"\\hbox{{{self.words()}}}"
        return self.many(part, 0, 5)

    def paragraph(self, depth):
        text = self.pick("", "\\noindent ", "\\indent ")
        for _ in range(self.random.randint(1, 4)):
            text += self.horizontal(depth - 1) + self.words(3, 15) + " "
            if depth > 0 and self.chance(15):
                number = self.pick("", "", f"\\eqno {self.formula(0)}", f"\\leqno {self.formula(0)}")
                text += f"$${self.formula(depth)}{number}$$"
            elif depth > 0 and self.chance(4):
                text += f"$$\\halign{{{self.table(depth, False)}}}$$"
        return text + "\\par "

    def table(self, depth, vertical):
        columns = self.random.randint(1, 3)
        fill = "\\vfil" if vertical else "\\hfil"
        cell = self.vertical if vertical else self.horizontal
        template = "&".join(
            self.pick(f"{fill}#", f"#{fill}", f"{fill}#{fill}", "#") for _ in range(columns)
        )
        if self.chance(20):
            template = "&" + template
        rows = ""
        for _ in range(self.random.randint(1, 4)):
            row = [
                self.pick("", "", "", "\\omit ") + cell(depth - 2)
                for _ in range(self.random.randint(1, columns))
            ]
            rows += row[0]
            rows += "".join(self.pick("&", "&", "&", "\\span ") + text for text in row[1:]) + "\\cr "
            if self.chance(20):
                rows += f"\\noalign{{{self.anywhere(0)}}}"
        tabskip = f"\\tabskip{self.glue()}" if self.chance(40) else ""
        return f"{tabskip}{template}\\cr {rows}"

    def nucleus(self, depth):
        if depth <= 0 or self.chance(50):
            return self.pick(
                *"abcxyzABf12+-*=<,()[]", "\\sum ", "\\int ", "fi ", '\\mathchar"0141 ',
                '\\mathchar"0241 ', "\\char65 ",
            )
        inner = lambda: self.formula(depth - 1)
        command = self.pick("ord", "op", "bin", "rel", "open", "close", "punct", "inner")
        return self.pick(
            lambda: f"{{{inner()}}}",
            lambda: f"\\math{command}{{{inner()}}}",
            lambda: f"\\mathop{{{inner()}}}\\{self.pick('limits', 'nolimits', 'displaylimits')} ",
            lambda: f"\\{self.pick('hat', 'widehat')}{{{inner()}}}",
            lambda: f"\\{self.pick('overline', 'underline', 'sqrt')}{{{inner()}}}",
            lambda: f"\\left{self.delimiter()}{inner()}\\right{self.delimiter()}",
            lambda: f"\\left{self.delimiter()}{inner()}\\middle{self.delimiter()}{inner()}"
            f"\\right{self.delimiter()}",
            lambda: f"{{{inner()}{self.fraction()}{inner()}}}",
            lambda: f"{{{inner()}{self.fraction()}{inner()}}}",
            lambda: "\\mathchoice" + "".join(f"{{{inner()}}}" for _ in range(4)),
            lambda: f"\\vcenter{{{self.vertical(depth - 1)}}}",
            lambda: self.box(depth - 1),
            lambda: f"\\mskip{self.random.randint(-3, 20)}mu plus1mu ",
            lambda: f"\\mkern{self.random.randint(-3, 20)}mu ",
            "\\nonscript\\mskip9mu ",
            lambda: f"\\{self.pick('display', 'text', 'script', 'scriptscript')}style ",
            lambda: f"\\hskip{self.glue()}",
            lambda: self.rule("\\vrule"),
            lambda: f"\\penalty{self.random.randint(-99, 99)} ",
            "\\discretionary{-}{}{}",
        )

    def formula(self, depth):
        def atom():
            text = self.nucleus(depth)
            for sign in self.pick("", "", "", "^", "_", "^_", "_^"):
                script = self.formula(depth - 1) if depth > 0 else self.pick(*"ab2")
                text += f"{sign}{{{script}}}"
            return text

        return self.many(atom, 1, 5)

    def delimiter(self):
        return self.pick("(", ")", "[", "]", "|", ".")

    def fraction(self):
        return self.pick(
            "\\over ",
            "\\atop ",
            lambda: f"\\above{self.size(0, 3)} ",
            lambda: f"\\overwithdelims{self.delimiter()}{self.delimiter()}",
            lambda: f"\\abovewithdelims{self.delimiter()}{self.delimiter()}{self.size(0, 3)} ",
        )

    def margins(self):
        codes = "".join(
            f"\\{self.pick('lpcode', 'rpcode')}\\{self.pick('rm', 'it')}`{character}="
            f"{self.random.randint(-300, 1000)} "
            for character in "aAbdfghloqstTvwy-.,;:()"
            if self.chance(70)
        )
        return f"{codes}\\pdfprotrudechars={self.pick(1, 2)} "

    def program(self):
        lines = [
            "\\input fonts.inc \\input random.inc ",
            f"\\hsize={self.size(60, 200)} \\vsize={self.size(60, 300)} ",
            self.margins() if self.chance(40) else "",
        ]
        for _ in range(self.random.randint(1, 4)):
            lines.append(self.many(self.parameter, 0, 5))
            lines.append(
                self.pick(
                    lambda: f"\\S{{{self.box(3)}}}",
                    lambda: f"\\shipout{self.box(3)}",
                    lambda: self.vertical(3),
                )
                + "%"
            )
        return "\n".join([*lines, "\\end", ""])
