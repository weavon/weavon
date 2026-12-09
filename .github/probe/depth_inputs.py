"""Writes deeply nested inputs for the Windows stack probe. Temporary."""
import pathlib, sys

out = pathlib.Path(sys.argv[1])
out.mkdir(exist_ok=True)
nestings = {
    "latex-brace": ("latex", "{", "}"),
    "latex-emph": ("latex", "\\emph{", "}"),
    "latex-quote": ("latex", "\\begin{quote}", "\\end{quote}"),
    "markdown-blockquote": ("markdown", "> ", ""),
    "markdown-link": ("markdown", "[", "](u)"),
    "html-div": ("html", "<div>", "</div>"),
    "html-em": ("html", "<em>", "</em>"),
}
for name, (fmt, open_, close) in nestings.items():
    for levels in (16_384, 16_385, 100_000):
        (out / f"{name}-{levels}.{fmt}").write_text(f"{open_ * levels}x{close * levels}\n")
