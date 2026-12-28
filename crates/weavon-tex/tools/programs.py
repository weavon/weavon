import random


class Programs:
    MACROS = ["\\a", "\\b", "\\c", "\\d", "\\e"]
    COUNTS = ["\\count1", "\\count2", "\\i"]
    DIMENS = ["\\dimen1", "\\dimen2", "\\j"]
    SKIPS = ["\\skip1", "\\skip2", "\\k"]
    LISTS = ["\\toks1", "\\toks2", "\\l"]

    def __init__(self, seed):
        self.random = random.Random(seed)

    def pick(self, *choices):
        choice = self.random.choice(choices)
        return choice() if callable(choice) else choice

    def chance(self, percent):
        return self.random.randrange(100) < percent

    def many(self, item, low, high):
        return "".join(item() for _ in range(self.random.randint(low, high)))

    def number(self, depth=2):
        def expression():
            operator = self.pick("+", "-", "*", "/")
            return f"\\numexpr{self.number(depth - 1)}{operator}{self.number(depth - 1)}\\relax"

        simple = [
            lambda: f"{self.random.randint(-20, 300)} ",
            lambda: f"{self.random.randint(0, 9)}",
            lambda: f'"{self.random.randint(0, 255):X} ',
            lambda: f"'{self.random.randint(0, 63):o} ",
            lambda: self.pick("`a", "`\\a", "`\\b ", "`1", "-`\\{"),
            lambda: self.pick(*self.COUNTS) + self.pick("", " "),
            lambda: f"-{self.pick(*self.COUNTS)}",
            lambda: self.pick("\\n", "\\m", "\\the\\n"),
        ]
        rare = [
            lambda: self.pick(*self.DIMENS),
            lambda: self.pick(*self.SKIPS),
            lambda: self.pick("2147483647 ", "99999999999 ", "x", ""),
            lambda: self.pick(*self.MACROS),
            lambda: self.pick("\\catcode`a", "\\lccode`B ", "\\currentgrouplevel", "\\inputlineno"),
            lambda: self.pick("\\ifnum1<2 5\\else6\\fi ", "\\ifodd3 1\\fi2 "),
        ]
        if depth > 0 and self.chance(15):
            return self.pick(expression, lambda: f"\\number{self.number(depth - 1)} ")
        return self.pick(*(rare if self.chance(20) else simple))

    def size(self, depth=2):
        unit = self.pick("pt", "in", "sp", "cm", "bp", "mm", "pc", "dd", "cc", "nd", "nc", " pt ", "PT", "em", "ex", "px")
        if self.chance(5):
            unit = self.pick("", "xx", "fil", "mu", "truept", "p")
        if depth > 0 and self.chance(10):
            operator = self.pick("+", "-")
            return f"\\dimexpr{self.size(depth - 1)}{operator}{self.size(depth - 1)}\\relax"
        return self.pick(
            lambda: f"{self.random.randint(-50, 400)}{unit}",
            lambda: f"{self.random.randint(0, 99)}.{self.random.randint(0, 99999)}{unit}",
            lambda: f"-.{self.random.randint(0, 999)}{unit}",
            lambda: self.pick(*self.DIMENS),
            lambda: f"{self.random.randint(0, 9)}.5{self.pick(*self.DIMENS)}",
            lambda: self.pick(*self.SKIPS),
            lambda: self.pick(*self.COUNTS) + unit,
        )

    def glue(self):
        text = self.size()
        if self.chance(50):
            text += " plus " + self.pick(self.size, "1fil", "2.5 fill", "-1filll")
        if self.chance(40):
            text += " minus " + self.pick(self.size, "1fil", "3fill")
        return text

    def expression(self, kind, depth=2):
        leaves = {
            "num": (self.number, "2147483647 ", "-2147483647 ", "0 "),
            "dim": (self.size, "16383pt", "-16383pt", "0pt", "1sp"),
            "glue": (
                self.glue, "0pt plus 0fil", "1pt plus 0fill minus 0fil", "1pt plus 0.00002fil",
                "0pt plus 1fil", "16383pt plus 16383fill", *self.SKIPS,
            ),
            "mu": ("\\muskip1", "1mu plus 0fil", "0mu minus 2fill", "1.5mu plus 1mu"),
        }

        def factor(kind):
            if depth > 0 and self.chance(30):
                return f"({self.expression(kind, depth - 1)})"
            return self.pick(*leaves[kind])

        text = factor(kind)
        for _ in range(self.random.randint(0, 3)):
            if self.chance(50):
                text += self.pick("*", "/") + factor("num")
            else:
                text += self.pick("+", "-") + factor(kind)
        return text

    def calculation(self):
        num = f"\\numexpr{self.expression('num')}\\relax"
        dim = f"\\dimexpr{self.expression('dim')}\\relax"
        glue = f"\\glueexpr{self.expression('glue')}\\relax"
        mu = f"\\muexpr{self.expression('mu')}\\relax"
        glues = self.pick(glue, f"\\mutoglue{mu}", *self.SKIPS)
        part = self.pick("\\gluestretchorder", "\\glueshrinkorder", "\\gluestretch", "\\glueshrink")
        operation = self.pick("\\multiply", "\\divide")
        return self.pick(
            f"\\say{{\\the{self.pick(num, dim, glue, mu)}}}",
            f"\\say{{\\the{part}{glues}}}",
            f"{self.pick(*self.COUNTS)}={num}",
            f"{self.pick(*self.DIMENS)}={dim}",
            f"{self.pick(*self.SKIPS)}={self.pick('', '-')}{glues}",
            f"\\muskip1={self.pick(mu, f'{chr(92)}gluetomu{glue}')}",
            f"\\advance{self.pick(*self.SKIPS)}{glues}",
            f"{operation}{self.pick(*self.COUNTS, *self.DIMENS, *self.SKIPS)}{num}",
        )

    def register(self):
        return self.pick(*self.COUNTS, *self.DIMENS, *self.SKIPS, *self.LISTS)

    def test(self):
        token = lambda: self.pick(*self.MACROS, "\\relax", "a", "b", "\\undefined", "\\s", "\\t")
        relation = self.pick("<", ">", "=")
        return self.pick(
            lambda: f"\\ifnum{self.number()}{relation}{self.number()}",
            lambda: f"\\ifdim{self.size()}{relation}{self.size()}",
            lambda: f"\\ifodd{self.number()}",
            lambda: f"\\ifx{token()}{token()}",
            lambda: f"\\expandafter\\ifx\\noexpand{token()}{token()}",
            lambda: f"\\if{self.pick('a', 'b')}{self.pick('a', 'b', *self.MACROS)}",
            lambda: f"\\ifcat{self.pick('a', '1')}{self.pick('b', '2', *self.MACROS)}",
            lambda: f"\\if\\noexpand{token()}\\noexpand{token()}",
            lambda: f"\\ifcat\\noexpand{token()}\\noexpand{token()}",
            lambda: f"\\ifdefined{token()}",
            lambda: f"\\ifcsname {self.pick('a', 'zz', 'relax')}\\endcsname",
            "\\iftrue",
            "\\iffalse",
            lambda: self.pick("\\ifvmode", "\\ifhmode", "\\ifmmode", "\\ifinner", "\\ifvoid1", "\\ifhbox2"),
        )

    def branch(self, body):
        if self.chance(20):
            cases = "\\or ".join(body() for _ in range(self.random.randint(1, 4)))
            other = f"\\else {body()}" if self.chance(50) else ""
            return f"\\ifcase{self.number()} {cases}{other}\\fi "
        unless = "\\unless" if self.chance(15) else ""
        other = f"\\else {body()}" if self.chance(60) else ""
        return f"{unless}{self.test()} {body()}{other}\\fi "

    def broken(self):
        return self.pick(
            "\\fi", "\\else ", "\\or ", "}", "{", "#", "##", "#1", "\\endcsname", "\\par ",
            "\\undefined", "\\relax", "^^41", "\\ifnum1", "\\unless", "\\csname", "\\o",
        )

    def text(self, depth=3):
        less = lambda: self.many(lambda: self.text(depth - 1), 0, 3)
        if self.chance(3):
            return self.broken()
        if depth == 0 or self.chance(45):
            return self.pick(
                *"abcx12.,=", " ", "\\relax ", "\\s", "\\t ", *self.MACROS, *self.MACROS,
                lambda: f"\\string{self.pick(*self.MACROS, 'a', '{', '}', ' x')} ",
            )
        return self.pick(
            lambda: f"{{{less()}}}",
            lambda: f"\\the{self.register()} ",
            lambda: f"\\number{self.number()}",
            lambda: f"\\romannumeral{self.random.randint(-3, 2030)} ",
            lambda: f"\\expandafter{self.text(0)}{self.pick(*self.MACROS)}",
            lambda: "\\expandafter" * self.pick(2, 3, 3, 7) + self.text(0) + self.text(0) + less(),
            lambda: f"\\noexpand{self.pick(*self.MACROS, 'a', chr(92) + 's')}",
            lambda: f"\\csname {self.pick('a', 'b', 'c', 'zz', 'x' + chr(92) + 's')}\\endcsname ",
            lambda: f"\\unexpanded{{{less()}}}",
            lambda: f"\\detokenize{{{less()}}}",
            lambda: f"\\expanded{{{less()}}}",
            lambda: f"\\meaning{self.pick(*self.MACROS, *self.COUNTS, 'a', chr(92) + 's')} ",
            lambda: f"\\pdfstrcmp{{{less()}}}{{{less()}}}",
            lambda: self.branch(less),
        )

    def body(self, parameters):
        parts = []
        for _ in range(self.random.randint(0, 4)):
            parts.append(self.text(2))
            if parameters and self.chance(50):
                parts.append(f"#{self.random.randint(1, parameters)}")
        return "".join(parts)

    def definition(self):
        parameters = self.random.randint(0, 3)
        text = self.pick("", "", "", ".", "x", "\\s")
        for number in range(1, parameters + 1):
            text += f"#{number}" + self.pick("", "", "", ".", "ab", "=", "\\t", " ")
        if self.chance(5):
            text += "#"
        command = self.pick("\\def", "\\def", "\\edef", "\\gdef", "\\xdef")
        prefix = self.pick("", "", "", "\\long", "\\protected", "\\global", "\\outer")
        return f"{prefix}{command}{self.pick(*self.MACROS)}{text}{{{self.body(parameters)}}}"

    def assignment(self):
        name = self.pick(*self.MACROS)
        operation = self.pick("\\advance", "\\multiply", "\\divide")
        equals = self.pick("", "=", " = ")
        return self.pick(
            lambda: f"{self.pick(*self.COUNTS)}{equals}{self.number()}",
            lambda: f"{self.pick(*self.DIMENS)}{equals}{self.size()}",
            lambda: f"{self.pick(*self.SKIPS)}{equals}{self.glue()}",
            lambda: f"{self.pick(*self.LISTS)}{equals}{{{self.many(self.text, 0, 3)}}}",
            lambda: f"{self.pick(*self.LISTS)}{equals}{self.pick(*self.LISTS)}",
            lambda: f"\\advance{self.pick(*self.COUNTS)} by {self.number()}",
            lambda: f"\\advance{self.pick(*self.DIMENS)} {self.size()}",
            lambda: f"\\advance{self.pick(*self.SKIPS)} by{self.glue()}",
            lambda: f"{operation}{self.register()} by {self.random.randint(-9, 9)} ",
            lambda: f"\\let{name}{equals}{self.pick(*self.MACROS, 'a', chr(92) + 'relax')}",
            lambda: f"\\expandafter\\let\\expandafter{name}\\noexpand{self.pick(*self.MACROS)}",
            lambda: f"\\futurelet{name}{self.pick(*self.MACROS)}{self.pick(*self.MACROS, 'x')}",
            lambda: f"\\chardef\\n{equals}{self.number()}",
            lambda: f"\\countdef\\i={self.random.randint(1, 9)} ",
            lambda: f"\\uppercase{{\\def{name}{{{self.many(self.text, 0, 2)}}}}}",
            lambda: f"\\catcode`*={self.pick('11', '12', '13', '6', '14')} ",
        )

    def layout(self):
        return self.pick(
            "\\par ", "\\indent ", "\\noindent ", "\\hskip1pt ", "\\hfil ", "\\vskip1pt ", "\\vfil ",
            "\\hrule ", "\\vrule ", "\\kern1pt ", "\\penalty0 ", "\\mkern1mu ", "$", "$$", "\\char65 ",
            "\\raise1pt\\hbox{x}", "\\moveleft1pt\\hbox{x}", "\\copy1 ", "\\eqno ", "\\cr ", "\\-",
            "\\vadjust{x}", "\\setlanguage1 ", "\\beginL ", "\\ ", "\\everypar{x}", "\\everyhbox{\\a}",
            "\\discretionary{a}{\\b}{c}", "\\left(", "\\middle.", "\\right.", "^", "\\mathord ", "\\radical1 ",
            "\\mathchoice{a}{b}{\\c}{d}", "\\leaders\\hrule\\hfil ", "\\setbox2\\box1 ", "\\setbox2\\copy1 ",
        )

    def statement(self, depth=2):
        inner = lambda: self.many(lambda: self.statement(depth - 1), 0, 3)
        if self.chance(2):
            return self.broken()
        if depth > 0 and self.chance(25):
            return self.pick(
                lambda: f"{{{inner()}}}",
                lambda: f"\\begingroup {inner()}\\endgroup ",
                lambda: self.branch(inner),
                lambda: f"\\setbox1{self.pick(chr(92) + 'hbox', chr(92) + 'vbox')}{{{inner()}}}",
                lambda: f"${inner()}$",
                lambda: f"\\scantokens{{{inner()}}}",
            )
        return self.pick(
            self.definition,
            self.definition,
            self.assignment,
            self.assignment,
            lambda: self.pick("\\global", "\\relax ") + self.assignment(),
            lambda: f"\\say{{{self.many(self.text, 1, 4)}}}",
            lambda: f"\\say{{{self.many(self.text, 1, 4)}}}",
            lambda: f"\\mean{self.pick(*self.MACROS)}",
            lambda: f"\\aftergroup{self.pick(*self.MACROS, 'x')}",
            lambda: f"\\afterassignment{self.pick(*self.MACROS)}{self.assignment()}",
            lambda: self.many(self.text, 1, 2),
            self.layout,
            self.calculation,
        )

    def program(self):
        lines = [
            "\\input setup.inc \\catcode`\\$=3 \\hsize=100pt \\vsize=9999pt \\delcode`(=1 \\delcode`.=0",
            "\\def\\s{S}\\def\\t#1{<#1>}\\chardef\\n=7 \\mathchardef\\m=300 ",
            "\\countdef\\i=5 \\dimendef\\j=5 \\skipdef\\k=5 \\toksdef\\l=5 ",
        ]
        lines += [f"\\def{name}{{}}" for name in self.MACROS]
        for _ in range(self.random.randint(3, 12)):
            lines.append(self.statement() + self.pick("", "%", "\\relax"))
        lines += [f"\\mean{name}" for name in self.MACROS]
        registers = self.COUNTS + self.DIMENS + self.SKIPS + self.LISTS
        lines += [f"\\say{{\\the{name}}}" for name in registers]
        orders = "\\the\\gluestretchorder{0}\\the\\glueshrinkorder{0}"
        lines += [f"\\say{{{orders.format(name)}}}" for name in self.SKIPS]
        lines += ["\\say{\\the\\currentgrouplevel,\\the\\currentiflevel}", "\\end", ""]
        return "\n".join(lines)
