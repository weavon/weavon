"""Tests of weavon.compat, the pypandoc replacement, against the real libweavon_c library.

    WEAVON_LIB_PATH=.../libweavon_c.dylib python3 -m unittest discover -s bindings/python/tests -v
"""

from __future__ import annotations

import os
import re
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import weavon  # noqa: E402
from weavon import CompatMode, WeavonError  # noqa: E402
from weavon import compat as pypandoc  # noqa: E402
from weavon.compat import CompatError  # noqa: E402


class CompatTestCase(unittest.TestCase):
    def setUp(self) -> None:
        self._dir = tempfile.TemporaryDirectory()
        self.dir = Path(self._dir.name)

    def tearDown(self) -> None:
        self._dir.cleanup()

    def write(self, name: str, text: str) -> Path:
        path = self.dir / name
        path.write_text(text, encoding="utf-8")
        return path


class ImportTest(unittest.TestCase):
    def test_compat_is_an_attribute_of_the_package(self) -> None:
        self.assertIs(weavon.compat, pypandoc)
        self.assertIn("compat", weavon.__all__)

    def test_pandoc_version_matches_the_compat_mode(self) -> None:
        self.assertEqual(pypandoc.get_pandoc_version(), "3.15")
        self.assertEqual(CompatMode["PANDOC_" + pypandoc.get_pandoc_version().replace(".", "_")], CompatMode.PANDOC)
        self.assertEqual(CompatMode.PANDOC_3_14, CompatMode.PANDOC)
        self.assertEqual(CompatMode.PANDOC_3_13, CompatMode.PANDOC)

    def test_errors_are_runtime_errors_like_pypandoc(self) -> None:
        self.assertTrue(issubclass(CompatError, RuntimeError))
        self.assertTrue(issubclass(CompatError, WeavonError))

    def test_get_pandoc_formats_and_path(self) -> None:
        inputs, outputs = pypandoc.get_pandoc_formats()
        self.assertIn("markdown", inputs)
        self.assertIn("html", inputs)
        self.assertIn("docx", inputs)
        self.assertNotIn("pdf", inputs)
        self.assertIn("html", outputs)
        self.assertIn("docx", outputs)
        self.assertIn("latex", outputs)
        self.assertEqual(inputs, sorted(inputs))
        self.assertEqual(outputs, sorted(outputs))

        path = pypandoc.get_pandoc_path()
        self.assertIsInstance(path, str)
        self.assertTrue(len(path) > 0)
        self.assertTrue(Path(path).exists(), path)


class ConvertTextTest(CompatTestCase):
    def test_reference_doc_supplies_styles_but_not_body_text(self) -> None:
        source = self.dir / "source.docx"
        reference = self.dir / "my=styles.docx"
        output = self.dir / "result.docx"
        pypandoc.convert_text("Old body", "docx", format="md", outputfile=source)
        with zipfile.ZipFile(source) as old, zipfile.ZipFile(reference, "w") as new:
            for name in old.namelist():
                data = old.read(name)
                if name == "word/styles.xml":
                    data = data.replace(
                        b"</w:styles>",
                        b'<w:style w:type="paragraph" w:styleId="FieldReport">'
                        b'<w:name w:val="Field Report"/></w:style></w:styles>',
                    )
                new.writestr(name, data)
        for args in ([f"--reference-doc={reference}"], ["--reference-doc", str(reference)]):
            with self.subTest(args=args):
                pypandoc.convert_text("New body", "docx", format="md", extra_args=args, outputfile=output)
                with zipfile.ZipFile(output) as result:
                    self.assertIn(b"FieldReport", result.read("word/styles.xml"))
                    self.assertIn(b"New body", result.read("word/document.xml"))
                    self.assertNotIn(b"Old body", result.read("word/document.xml"))

    def test_reference_doc_requires_a_readable_file(self) -> None:
        for args in (["--reference-doc"], ["--reference-doc="], [f"--reference-doc={self.dir / 'missing'}"]):
            with self.subTest(args=args), self.assertRaisesRegex(CompatError, "reference-doc"):
                pypandoc.convert_text("Body", "docx", format="md", extra_args=args, outputfile=self.dir / "out.docx")


    def test_markdown_to_html_matches_pandoc_mode(self) -> None:
        html = pypandoc.convert_text("# Hello\n\nSome *text*.", "html", format="markdown")
        # Both weavon.convert and pypandoc end a text fragment with a final newline.
        body = weavon.convert("# Hello\n\nSome *text*.", "html", "markdown", mode=CompatMode.PANDOC_3_13)
        self.assertTrue(html.endswith("\n"))
        self.assertEqual(html, body)
        self.assertIn('<h1 id="hello">Hello</h1>', html)
        self.assertIn("<em>text</em>", html)

    def test_each_text_output_ends_with_one_newline_like_pandoc(self) -> None:
        self.assertEqual(pypandoc.convert_text("", "html"), "\n")
        self.assertEqual(pypandoc.convert_text("a\n\nb", "rst"), "a\n\nb\n")

    def test_no_format_reads_markdown(self) -> None:
        self.assertIn("<strong>b</strong>", pypandoc.convert_text("**b**", "html"))

    def test_positional_arguments_follow_pypandoc(self) -> None:
        self.assertIn("<em>a</em>", pypandoc.convert_text("*a*", "html", "md", [], "utf-8"))

    def test_short_format_names_and_extensions(self) -> None:
        self.assertEqual(pypandoc.convert_text('"q"', "rst", format="md+smart"), "“q”\n")
        self.assertIn("\\section", pypandoc.convert_text("# A", "tex", format="md"))

    def test_bytes_in_another_encoding(self) -> None:
        html = pypandoc.convert_text("caf\xe9".encode("latin-1"), "html", format="markdown", encoding="latin-1")
        self.assertEqual(html, "<p>café</p>\n")

    def test_binary_output_needs_an_outputfile(self) -> None:
        with self.assertRaises(RuntimeError) as ctx:
            pypandoc.convert_text("# A", "docx", format="markdown")
        self.assertIn("outputfile", str(ctx.exception))

    def test_docx_outputfile_is_written_and_the_result_is_empty(self) -> None:
        out = self.dir / "a.docx"
        result = pypandoc.convert_text("# A\n\nBody text.", "docx", format="markdown", outputfile=out)
        self.assertEqual(result, "")
        with zipfile.ZipFile(out) as archive:
            self.assertIn("Body text.", archive.read("word/document.xml").decode("utf-8"))

    def test_text_outputfile(self) -> None:
        out = self.dir / "a.html"
        self.assertEqual(pypandoc.convert_text("*a*", "html", format="md", outputfile=str(out)), "")
        self.assertEqual(out.read_text(encoding="utf-8"), "<p><em>a</em></p>\n")

    def test_pdf_uses_the_built_in_engine(self) -> None:
        out = self.dir / "a.pdf"
        pypandoc.convert_text("# A", "pdf", format="markdown", outputfile=out, extra_args=["--pdf-engine=embedded"])
        self.assertTrue(out.read_bytes().startswith(b"%PDF-"))
        pypandoc.convert_text("# A", "pdf", format="markdown", outputfile=out, extra_args=["--pdf-engine", "embedded"])
        self.assertTrue(out.read_bytes().startswith(b"%PDF-"))

    def test_other_pdf_engines_are_refused(self) -> None:
        with self.assertRaises(CompatError) as ctx:
            pypandoc.convert_text("# A", "pdf", outputfile=self.dir / "a.pdf", extra_args=["--pdf-engine=xelatex"])
        self.assertIn("xelatex", str(ctx.exception))
        self.assertFalse((self.dir / "a.pdf").exists())

    def test_standalone_and_common_extra_args_work(self) -> None:
        html = pypandoc.convert_text("# A\n\n## B\n\nBody.", "html", extra_args=["--standalone"])
        self.assertIn("<!DOCTYPE html>", html)
        self.assertIn("pandoc 3.15", html)

        tex = pypandoc.convert_text("# A\n\nBody.", "latex", extra_args=["-s"])
        self.assertIn("\\documentclass", tex)

        toc_html = pypandoc.convert_text("# One\n\n## Two\n\nBody.", "html", extra_args=["-s", "--toc"])
        self.assertIn('id="TOC"', toc_html)

        toc_long = pypandoc.convert_text(
            "# One\n\n## Two\n\nBody.", "html", extra_args=["-s", "--table-of-contents"]
        )
        self.assertIn('id="TOC"', toc_long)

        mathml = pypandoc.convert_text("$x^2$", "html", extra_args=["--mathml"])
        self.assertIn("<math", mathml)
        mathjax = pypandoc.convert_text("$x^2$", "html", extra_args=["-s", "--mathjax"])
        self.assertIn("mathjax", mathjax.lower())
        katex = pypandoc.convert_text("$x^2$", "html", extra_args=["-s", "--katex"])
        self.assertIn("katex", katex.lower())
        math_svg = pypandoc.convert_text("$x^2$", "html", extra_args=["--math-svg"])
        self.assertIn("<svg", math_svg)

        out = self.dir / "a.docx"
        pypandoc.convert_text("# A", "docx", extra_args=["-s"], outputfile=out)
        self.assertTrue(zipfile.is_zipfile(out))

    def test_unsupported_options_raise_a_clear_error(self) -> None:
        for args in (["-o", "x.html"], ["--extract-media=x"], ["--metadata-file", "x"], ["--self-contained"], ["x.md"]):
            with self.subTest(args=args), self.assertRaises(CompatError) as ctx:
                pypandoc.convert_text("# A", "html", extra_args=args)
            self.assertIn(args[0], str(ctx.exception))
            self.assertIn("--pdf-engine=embedded", str(ctx.exception))

    def test_extra_args_must_be_a_list(self) -> None:
        with self.assertRaises(CompatError):
            pypandoc.convert_text("# A", "html", extra_args="--toc")

    def test_a_wrong_option_value_names_the_option(self) -> None:
        for args in (["--toc-depth=x"], ["--columns"], ["--markdown-headings=big"], ["--standalone=maybe"], ["-M"]):
            with self.subTest(args=args), self.assertRaisesRegex(CompatError, "--"):
                pypandoc.convert_text("# A", "html", extra_args=args)

    def test_filter_programs_are_refused(self) -> None:
        for call in ({"filters": ["pandoc-crossref"]}, {"extra_args": ["-F", "pandoc-crossref"]},
                     {"filters": "pandoc-crossref next.lua"}):
            with self.subTest(call=call), self.assertRaisesRegex(CompatError, "filter program 'pandoc-crossref'"):
                pypandoc.convert_text("# A", "html", **call)

    @unittest.skipIf(weavon.backend() == "native", "the native extension has these options, I-SETUP-04")
    def test_an_option_that_needs_the_native_extension_says_so(self) -> None:
        for args in (["-M", "title=x"], ["--wrap=none"], ["--citeproc"]):
            with self.subTest(args=args), self.assertRaisesRegex(CompatError, "requires the native"):
                pypandoc.convert_text("# A", "html", extra_args=args)

    def test_engine_errors_become_compat_errors(self) -> None:
        with self.assertRaises(CompatError) as ctx:
            pypandoc.convert_text("x", "nosuch", format="markdown")
        self.assertIn("nosuch", str(ctx.exception))
        self.assertIsNotNone(ctx.exception.status)
        with self.assertRaises(RuntimeError):
            pypandoc.convert_text("x", "html", format="nosuch")


@unittest.skipUnless(weavon.backend() == "native", "requires native extension, I-SETUP-04")
class NativeOptionsTest(CompatTestCase):
    def convert(self, source: str, *args: str, to: str = "html") -> str:
        return pypandoc.convert_text(source, to, format="markdown", extra_args=list(args))

    def test_metadata_and_variables(self) -> None:
        template = self.write("page.html", "$title$|$for(tag)$$tag$;$endfor$|$if(draft)$draft$endif$|$body$\n")
        page = f"--template={template}"
        for args in (["-M", "title=T"], ["-Mtitle:T"], ["--metadata=title:T"], ["-V", "title=T"]):
            with self.subTest(args=args):
                self.assertEqual(self.convert("a", page, *args), "T|||<p>a</p>\n")
        self.assertEqual(self.convert("a", page, "-V", "tag=1", "-V", "tag=2", "-M", "draft"), "|1;2;|draft|<p>a</p>\n")
        self.assertEqual(self.convert("a", page, "-M", "draft=false"), "|||<p>a</p>\n")

    def test_a_template_reads_its_partials(self) -> None:
        self.write("page.html", "$head()$\n$body$\n")
        self.write("head.html", "HEAD $title$\n")
        for name in ("page.html", "page"):
            with self.subTest(name=name):
                html = self.convert("a", "--template", str(self.dir / name), "-M", "title=T")
                self.assertEqual(html, "HEAD T<p>a</p>\n")

    def test_a_template_reads_the_partials_that_it_names(self) -> None:
        (self.dir / "sub").mkdir()
        self.write("page.html", "$head()$|${ sub/foot() }|$for(tag)$$tag:item()[, ]$$endfor$|$body$\n")
        self.write("head.html", "$sub/foot.html()$ $title$\n")
        self.write("sub/foot.html", "$last()$\n")
        self.write("last.html", "LAST\n")
        self.write("item.html", "<$it$>\n")
        page = f"--template={self.dir / 'page.html'}"
        html = self.convert("a", page, "-M", "title=T", "-M", "tag=x")
        self.assertEqual(html, "LAST T|LAST|<x>|<p>a</p>\n")

    def test_a_template_gives_no_other_file_of_its_folder_to_the_document(self) -> None:
        self.write("page.html", "$body$\n")
        self.write("refs.bib", "@book{doe99, author={Doe, Jane}, title={A Book}, year={1999}}\n")
        self.write("part.tex", "harbour")
        source = "---\nbibliography: refs.bib\n---\n\n[@doe99]\n"
        folder = Path.cwd()
        os.chdir(self.dir)
        try:
            for template in ("page.html", str(self.dir / "page.html")):
                with self.subTest(template=template):
                    with self.assertRaisesRegex(CompatError, "refs.bib"):
                        self.convert(source, "--template", template, "--citeproc")
                    text = pypandoc.convert_text(
                        "\\input{part}", "html", format="latex", extra_args=["--template", template]
                    )
                    self.assertNotIn("harbour", text)
        finally:
            os.chdir(folder)

    def test_files_and_styles_of_the_page(self) -> None:
        head = self.write("head.txt", "<!-- head -->\n")
        html = self.convert("a", "-s", "-H", str(head), "-B", str(head), "-A", str(head), "-c", "x.css", "--css=y.css")
        self.assertEqual(html.count("<!-- head -->"), 3)
        self.assertLess(html.index('href="x.css"'), html.index('href="y.css"'))

    def test_citations(self) -> None:
        refs = self.write("refs.bib", "@book{doe99, author={Doe, Jane}, title={A Book}, year={1999}}\n")
        source = "[@doe99]"
        html = self.convert(source, "--citeproc", f"--bibliography={refs}")
        self.assertIn("(Doe 1999)", html)
        self.assertEqual(self.convert(source, "-C", "-M", f"bibliography={refs}"), html)
        paper = self.write("paper.md", "---\nbibliography: refs.bib\n---\n\n[@doe99]\n")
        self.assertEqual(pypandoc.convert_file(paper, "html", extra_args=["-C"]), html)
        self.assertIn("\\citep{doe99}", self.convert(source, "--natbib", to="latex"))

    def test_filters_run_in_the_order_of_the_command_line(self) -> None:
        refs = self.write("refs.bib", "@book{doe99, author={Doe, Jane}, title={A Book}, year={1999}}\n")
        upper = self.write("upper.lua", "function Str(s) return pandoc.Str(s.text:upper()) end\n")
        cite = ("--citeproc", f"--bibliography={refs}")
        self.assertIn("(DOE 1999)", self.convert("[@doe99]", *cite, "-L", str(upper)))
        self.assertIn("(Doe 1999)", self.convert("[@doe99]", f"--lua-filter={upper}", *cite))

        def add_block(doc: weavon.Document) -> None:
            doc.blocks.append(weavon.Block("Para", [weavon.Inline("Str", "added")]))

        html = pypandoc.convert_text("a", "html", format="md", filters=[add_block, str(upper)])
        self.assertEqual(html, "<p>A</p>\n<p>ADDED</p>\n")

    def test_a_lua_filter_can_have_each_file_name(self) -> None:
        script = "function Str(s) return pandoc.Str(s.text:upper()) end\n"
        (self.dir / "my filters").mkdir()
        plain = self.write("upper", script)
        spaced = str(self.write("my filters/up.lua", script))
        for args in ([f"--lua-filter={plain}"], ["-L", str(plain)], [f"-L{plain}"], ["--lua-filter", spaced]):
            with self.subTest(args=args):
                self.assertEqual(self.convert("a", *args), "<p>A</p>\n")
        second = self.write("second 読.lua", "function Str(s) return pandoc.Str(s.text .. 'b') end\n")
        for filters in (f"{spaced} {second}", f'"{spaced}" "{second}"', [spaced, second]):
            with self.subTest(filters=filters):
                self.assertEqual(pypandoc.convert_text("a", "html", format="md", filters=filters), "<p>Ab</p>\n")
        for filters in (spaced, Path(spaced), [spaced], f"{self.write('one.lua', script)} {self.write('two.lua', script)}"):
            with self.subTest(filters=filters):
                self.assertEqual(pypandoc.convert_text("a", "html", format="md", filters=filters), "<p>A</p>\n")
        with self.assertRaisesRegex(CompatError, "does not run the filter program"):
            self.convert("a", f"--filter={spaced}")

    def test_short_options_in_one_argument(self) -> None:
        source = "# One\n\na\n"
        for bundle, args in (
            ("-sN", ["-s", "-N"]),
            ("-Ns", ["-s", "-N"]),
            ("-NC", ["-N", "--citeproc"]),
            ("-Ntrue", ["-N"]),
            ("-Nfalse", []),
            ("-NMlang=de", ["-N", "-M", "lang=de"]),
        ):
            with self.subTest(bundle=bundle):
                self.assertEqual(self.convert(source, "-Mtitle=T", bundle), self.convert(source, "-Mtitle=T", *args))
        self.assertEqual(self.convert(source, "-sNM", "title=T"), self.convert(source, "-s", "-N", "-M", "title=T"))
        for bundle in ("-Nx", "-N=true"):
            with self.subTest(bundle=bundle), self.assertRaises(CompatError):
                self.convert(source, bundle)

    def test_layout_options_change_the_output(self) -> None:
        source = "# One\n\n## Two\n\n" + "word " * 30 + "`x`\n\n~~~ python\nprint(1)\n~~~\n"
        plain = self.convert(source)
        for args in (
            ["--wrap=none"], ["--columns", "20"], ["-N"], ["--shift-heading-level-by=1"], ["--id-prefix=p-"],
            ["--section-divs"], ["--no-highlight"], ["--syntax-highlighting=none"], ["--indented-code-classes=x", "-N"],
        ):
            with self.subTest(args=args):
                self.assertNotEqual(self.convert(source, *args), plain)

    def test_a_document_reads_only_the_permitted_folders(self) -> None:
        folder = self.dir / "doc"
        (folder / "sub").mkdir(parents=True)
        shared = self.dir / "shared"
        shared.mkdir()
        (self.dir / "secret.tex").write_text("SECRET", encoding="utf-8")
        (shared / "part.tex").write_text("SHARED", encoding="utf-8")
        (folder / "sub" / "own.tex").write_text("OWN", encoding="utf-8")
        paper = folder / "paper.tex"
        paper.write_text("\\input{sub/own} \\input{part} \\input{../secret}", encoding="utf-8")
        text = pypandoc.convert_file(paper, "plain", extra_args=[f"--resource-path={shared}"])
        self.assertEqual(text.split(), ["OWN", "SHARED"])
        self.assertEqual(pypandoc.convert_file(paper, "plain").split(), ["OWN"])


class ConvertFileTest(CompatTestCase):
    def test_extension_selects_the_input_format(self) -> None:
        rst = self.write("a.rst", "Title\n=====\n\nBody.\n")
        self.assertIn('<h1 id="title">Title</h1>', pypandoc.convert_file(rst, "html"))
        org = self.write("b.org", "* Heading\n")
        self.assertIn("Heading</h1>", pypandoc.convert_file(str(org), "html"))

    def test_unknown_extension_reads_markdown(self) -> None:
        path = self.write("notes.txt", "*a*\n")
        self.assertEqual(pypandoc.convert_file(path, "html"), "<p><em>a</em></p>\n")

    def test_format_argument_wins_over_the_extension(self) -> None:
        path = self.write("page.txt", "<p><b>x</b></p>")
        self.assertEqual(pypandoc.convert_file(path, "markdown", format="html"), "**x**\n")

    def test_several_files_are_one_document(self) -> None:
        first = self.write("1.md", "# One")
        second = self.write("2.md", "# Two")
        html = pypandoc.convert_file([first, second], "html")
        self.assertIn('<h1 id="one">One</h1>', html)
        self.assertIn('<h1 id="two">Two</h1>', html)

    def test_files_with_different_formats_need_a_format(self) -> None:
        with self.assertRaises(CompatError):
            pypandoc.convert_file([self.write("a.md", "a"), self.write("b.rst", "b")], "html")

    def test_missing_file(self) -> None:
        with self.assertRaises(CompatError) as ctx:
            pypandoc.convert_file(self.dir / "nope.md", "html")
        self.assertIn("nope.md", str(ctx.exception))

    def test_docx_input_round_trip(self) -> None:
        docx = self.dir / "a.docx"
        pypandoc.convert_text("# Title\n\nBody text.", "docx", format="markdown", outputfile=docx)
        markdown = pypandoc.convert_file(docx, "markdown")
        self.assertIn("Body text.", markdown)
        self.assertIn("Title", markdown)

    def test_outputfile(self) -> None:
        out = self.dir / "out.html"
        self.assertEqual(pypandoc.convert_file(self.write("a.md", "# A"), "html", outputfile=out), "")
        self.assertIn('<h1 id="a">A</h1>', out.read_text(encoding="utf-8"))

    def test_convert_file_embeds_local_images_in_docx_and_pdf(self) -> None:
        import base64

        png_bytes = base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
        )
        sub = self.dir / "docdir"
        img_dir = sub / "img"
        img_dir.mkdir(parents=True)
        (img_dir / "dot.png").write_bytes(png_bytes)
        src = sub / "notes.md"
        src.write_text("# Report\n\n![A dot](img/dot.png)\n", encoding="utf-8")

        out_docx = self.dir / "report.docx"
        pypandoc.convert_file(src, "docx", outputfile=out_docx)
        with zipfile.ZipFile(out_docx) as archive:
            media = [name for name in archive.namelist() if name.startswith("word/media/")]
            self.assertTrue(media, f"expected embedded image in DOCX, entries={archive.namelist()}")

        out_pdf = self.dir / "report.pdf"
        pypandoc.convert_file(src, "pdf", outputfile=out_pdf)
        pdf_bytes = out_pdf.read_bytes()
        self.assertTrue(pdf_bytes.startswith(b"%PDF-1.7"))
        self.assertIn(b"/Subtype /Image", pdf_bytes)

    def test_convert_file_rejects_escaping_and_absolute_image_paths(self) -> None:
        import base64
        import os

        png_bytes = base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
        )
        secret_png = self.dir / "secret.png"
        secret_png.write_bytes(png_bytes)

        cwd_dir = self.dir / "cwddir"
        cwd_dir.mkdir()
        (cwd_dir / "cwd_only.png").write_bytes(png_bytes)

        sub = self.dir / "docdir"
        sub.mkdir()
        escape_link = sub / "escape.png"
        escape_link.symlink_to(secret_png)
        escape_dir = sub / "escape_dir"
        escape_dir.symlink_to(self.dir)

        adversarial_urls = [
            "../secret.png",
            "%2e%2e/secret.png",
            "sub/../../secret.png",
            str(secret_png.resolve()),
            "/etc/passwd",
            "file:///etc/passwd",
            secret_png.resolve().as_uri(),
            "escape.png",
            "escape_dir/secret.png",
            "cwd_only.png",
        ]

        # Direct resolver checks: every escaping/absolute/file:/CWD path must be rejected.
        for url in adversarial_urls:
            self.assertIsNone(
                pypandoc._resolve_local_image(url, [sub.resolve()]),
                f"resolver must reject {url!r}",
            )

        # End-to-end convert_file check with CWD set to cwd_dir so CWD fallback would leak cwd_only.png.
        md_lines = ["# Adversarial"] + [f"![img{i}]({u})" for i, u in enumerate(adversarial_urls)]
        src = sub / "doc.md"
        src.write_text("\n\n".join(md_lines) + "\n", encoding="utf-8")

        out_docx = self.dir / "adversarial.docx"
        orig_cwd = os.getcwd()
        try:
            os.chdir(cwd_dir)
            pypandoc.convert_file(src, "docx", outputfile=out_docx)
        finally:
            os.chdir(orig_cwd)

        with zipfile.ZipFile(out_docx) as archive:
            media = [name for name in archive.namelist() if name.startswith("word/media/")]
            self.assertEqual(media, [], f"unexpected embedded media in DOCX: {media}")
            doc_xml = archive.read("word/document.xml").decode("utf-8")
            self.assertNotIn("root:x:", doc_xml)

    def test_convert_file_rejects_in_root_symlinks_and_symlink_loops(self) -> None:
        import base64
        from unittest import mock

        png_bytes = base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
        )
        sub = self.dir / "docdir"
        img_dir = sub / "img"
        img_dir.mkdir(parents=True)
        real_png = img_dir / "real.png"
        real_png.write_bytes(png_bytes)

        # In-root file symlink and in-root directory symlink must both be rejected.
        in_root_file_link = sub / "link.png"
        in_root_file_link.symlink_to(real_png)
        in_root_dir_link = sub / "linked_img"
        in_root_dir_link.symlink_to(img_dir)

        # Symlink loop must be rejected cleanly without raising RuntimeError.
        loop_a = sub / "loop_a.png"
        loop_b = sub / "loop_b.png"
        loop_a.symlink_to(loop_b)
        loop_b.symlink_to(loop_a)

        for url in ("link.png", "linked_img/real.png", "loop_a.png"):
            self.assertIsNone(
                pypandoc._resolve_local_image(url, [sub.resolve()]),
                f"resolver must reject symlink path {url!r}",
            )

        # Simulated RuntimeError from Path.resolve() (Python < 3.13 symlink loops) is caught cleanly.
        with mock.patch.object(Path, "resolve", side_effect=RuntimeError("Symlink loop")):
            self.assertIsNone(pypandoc._resolve_local_image("img/real.png", [sub]))

        src = sub / "symlinks.md"
        src.write_text(
            "# Symlinks\n\n![f](link.png)\n\n![d](linked_img/real.png)\n\n![l](loop_a.png)\n",
            encoding="utf-8",
        )
        out_docx = self.dir / "symlinks.docx"
        pypandoc.convert_file(src, "docx", outputfile=out_docx)
        with zipfile.ZipFile(out_docx) as archive:
            media = [name for name in archive.namelist() if name.startswith("word/media/")]
            self.assertEqual(media, [], f"symlinked media must not be embedded: {media}")

    def test_the_extension_table_is_the_table_of_the_command_line(self) -> None:
        source = Path(__file__).resolve().parents[3] / "crates/weavon/src/formats.rs"
        text = source.read_text(encoding="utf-8").split('const EXTENSION_FORMATS: &str = "')[1].split('";')[0]
        entries = re.sub(r"\\\n\s*", "", text).split(" ")
        rows = {f".{ext}": name or ext for ext, _, name in (entry.partition("=") for entry in entries)}
        self.assertEqual(pypandoc._EXTENSION_FORMATS, rows)

    def test_a_format_with_no_reader_is_refused_by_name(self) -> None:
        # Each message is the error of `pandoc FILE` for the same file name.
        cases = [
            ("scan.pdf", "Unknown input format 'pdf'\nPandoc can convert to PDF, but not from PDF."),
            (
                "old.doc",
                "Unknown input format 'doc'\nPandoc can convert from DOCX, but not from DOC.\n"
                "Try using Word to save your DOC file as DOCX, and convert that with pandoc.",
            ),
            ("files.zip", "Unknown input format 'zip'"),
        ]
        for name, message in cases:
            with self.subTest(name=name):
                path = self.dir / name
                path.write_bytes(b"\xd0\xcf\x11\xe0\xff")
                with self.assertRaises(CompatError) as raised:
                    pypandoc.convert_file(path, "html")
                self.assertEqual(str(raised.exception), message)

    def test_the_extension_picks_the_reader(self) -> None:
        cases = [
            ("page.1", ".B bold\n", "<strong>bold</strong>"),
            ("page.9", ".B bold\n", "<strong>bold</strong>"),
            ("notes.txt", "*a*\n", "<em>a</em>"),
            ("notes.text", "*a*\n", "<em>a</em>"),
            ("list.mdwn", "*a*\n", "<em>a</em>"),
        ]
        for name, text, expected in cases:
            with self.subTest(name=name):
                self.assertIn(expected, pypandoc.convert_file(self.write(name, text), "html"))


if __name__ == "__main__":
    unittest.main()
