"""Writes the pages of a PDF file as the text of a case in `tests/pdf`.

A line has the name of a part, its numbers and its details. The numbers have
three decimal digits, and the test permits a small difference.
"""

from pathlib import Path

from pdf_file import Painter, Pdf, Ref, color_text, number_text

# Entries that `pdftex` writes itself.
OWN_ENTRIES = {
    "info": ("/Producer", "/Creator", "/CreationDate", "/ModDate", "/Trapped", "/PTEX.Fullbanner"),
    "catalog": ("/Type", "/Pages", "/Outlines", "/Names", "/Threads", "/OpenAction"),
    "page": ("/Type", "/Contents", "/Resources", "/MediaBox", "/Parent", "/Annots", "/B"),
}


def value_text(value):
    """A value in the language of PDF, with one space between two parts."""
    if isinstance(value, dict):
        return f"<< {entries_text(value)} >>"
    if isinstance(value, list):
        return f"[ {' '.join(map(value_text, value))} ]"
    if isinstance(value, bytes):
        text = string_text(value)
        for special in "\\()":
            text = text.replace(special, f"\\{special}")
        return f"({text})"
    if isinstance(value, float):
        return number_text(value)
    return str(value)


def entries_text(entries):
    return " ".join(f"{name} {value_text(value)}" for name, value in entries.items())


def string_text(value):
    if value.startswith(b"\xfe\xff"):
        return value[2:].decode("utf-16-be")
    return value.decode("latin-1")


def ordered(area):
    """Returns the lower left and the upper right corner of a rectangle."""
    return (*map(min, area[:2], area[2:]), *map(max, area[:2], area[2:]))


class CaseText:
    def __init__(self, path):
        self.pdf = Pdf(Path(path).read_bytes())
        self.pages = list(self.pdf.pages())
        self.lines = []

    def add(self, kind, numbers, *details):
        words = [kind, *map(number_text, numbers), *filter(None, details)]
        self.lines.append(" ".join(words))

    def place(self, target):
        """The text of an explicit destination, which is an array."""
        target = self.pdf.get(target)
        page, view, *numbers = target["/D"] if isinstance(target, dict) else target
        # The first page of a different file has the number 0.
        page = self.pdf.page_numbers[page] if isinstance(page, Ref) else page + 1
        numbers = ordered(numbers) if view == "/FitR" else numbers
        words = ["null" if isinstance(number, bool) else number_text(number) for number in numbers]
        return " ".join([str(int(page)), view[1:], *words])

    def target(self, entries):
        action = self.pdf.get(entries.get("/A"))
        if action is None:
            place = entries.get("/Dest")
            return "no target" if place is None else f"to {self.anchor(place)}"
        kind = action["/S"]
        if kind == "/URI":
            return f"uri {string_text(action['/URI'])}"
        file = self.pdf.get(action.get("/F"))
        file = file["/F"] if isinstance(file, dict) else file
        path = "" if file is None else string_text(file) + " "
        window = {None: "", True: " new", False: " same"}[action.get("/NewWindow")]
        if kind in ("/GoTo", "/GoToR"):
            return f"{'file ' if path else 'to '}{path}{self.anchor(action['/D'])}{window}"
        if kind == "/Thread":
            return f"thread {path}{self.anchor(action['/D'])}"
        return f"action {entries_text(action)}"

    def anchor(self, value):
        if isinstance(value, bytes):
            return f"name {string_text(value)}"
        if isinstance(value, float):
            return f"number {number_text(value)}"
        value = self.pdf.get(value)
        return f"page {self.place(value)}" if isinstance(value, (list, dict)) else str(value)

    def border(self, entries):
        *_, width = (self.pdf.get(entries.get("/Border")) or [0, 0, 1.0])[:3]
        if not width:
            return ""
        return f"border {number_text(width)} {color_text(entries.get('/C') or (0,))}"

    def add_page(self, page):
        self.add("page", self.pdf.get(page["/MediaBox"])[2:])
        own = {key: value for key, value in page.items() if key not in OWN_ENTRIES["page"]}
        if own:
            self.add("entries", (), entries_text(own))
        painter = Painter(self.pdf)
        contents, body = page.get("/Contents"), b""
        if contents is not None:
            body = self.pdf.stream(contents)[1]
        painter.paint(body, page["/Resources"], (1, 0, 0, 1, 0, 0))
        for kind, numbers, details in painter.parts:
            if kind == "paths" and details[:2] == ("f", "mlllh"):
                kind, details = "rules", details[3:]
                numbers = ordered((*numbers[:2], *numbers[4:6]))
            elif kind == "paths":
                details = (details[1], details[0], *details[2:])
            self.add(kind.removesuffix("s"), numbers, *details)
        links = []
        for annotation in self.pdf.get(page.get("/Annots")) or []:
            annotation = self.pdf.get(annotation)
            area = ordered(self.pdf.get(annotation["/Rect"]))
            if annotation.get("/Subtype") == "/Link":
                details = f"{self.target(annotation)} {self.border(annotation)}".strip()
                links.append((details, -round(area[1]), *map(round, area[::2]), area))
            else:
                self.add("annotation", area, annotation.get("/Subtype", ""))
        for details, *_, area in sorted(links):
            self.add("link", area, details)

    def add_names(self, node):
        node = self.pdf.get(node) or {}
        names = self.pdf.get(node.get("/Names")) or []
        for name, target in zip(names[::2], names[1::2], strict=True):
            self.add("destination", (), string_text(name), self.place(target))
        for kid in self.pdf.get(node.get("/Kids")) or []:
            self.add_names(kid)

    def add_outlines(self, entry, level=0):
        while entry:
            state = {True: "open", False: "closed"}[entry.get("/Count", 1) >= 0]
            title = string_text(self.pdf.get(entry["/Title"]))
            self.add("outline", (), str(level), state, title, self.target(entry))
            self.add_outlines(self.pdf.get(entry.get("/First")), level + 1)
            entry = self.pdf.get(entry.get("/Next"))

    def add_document(self):
        root = self.pdf.root
        names = self.pdf.get(root.get("/Names")) or {}
        self.add_names(names.get("/Dests"))
        outlines = self.pdf.get(root.get("/Outlines")) or {}
        self.add_outlines(self.pdf.get(outlines.get("/First")))
        if "/OpenAction" in root:
            self.add("open", (), self.target({"/A": root["/OpenAction"]}))
        for kind, entries in (("info", self.pdf.info), ("catalog", root)):
            own = {key: value for key, value in entries.items() if key not in OWN_ENTRIES[kind]}
            if own:
                self.add(kind, (), entries_text(own))


def case_lines(path):
    text = CaseText(path)
    for page in text.pages:
        text.add_page(page)
    text.add_document()
    return text.lines
