//! Checks the typed parts of a document in the PDF mode, which a program needs
//! to write a PDF file.

use std::io;

use weavon_core::{Host, Timestamp};
use weavon_tex::{
    Anchor, Annotation, Area, Color, Config, DisplayItem, DisplayPage, Document, Engine,
    FormatError, Graphic, Halt, ImageKind, Paint, PdfObject, Place, Point, Problem, Scaled, Target,
};

const SETUP: &str =
    r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 \pdfoutput=1 \pdfhorigin=0pt \pdfvorigin=0pt ";

struct FileHost;

impl Host for FileHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        match path {
            "font.tfm" => Ok(include_bytes!("cases/wvtext.tfm").into()),
            "pictures/pages.pdf" => Ok(include_bytes!("pdf/pages.pdf").into()),
            "photo.jpg" => Ok(include_bytes!("pdf/photo.jpg").into()),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn current_time(&mut self) -> Timestamp {
        Timestamp::default()
    }
}

fn run(program: &str) -> Result<(Vec<DisplayPage>, Document), Halt> {
    let mut host = FileHost;
    let mut engine = Engine::new(&mut host, Config::default())?;
    engine.push_text("test", format!("{SETUP}{program}\\end"))?;
    let pages: Vec<_> = engine.display_pages().collect::<Result<_, _>>()?;
    let problems = engine.diagnostics().iter().map(|found| found.problem);
    assert_eq!(problems.collect::<Vec<Problem>>(), [], "{program}");
    Ok((pages, engine.document().clone()))
}

fn pt(size: i32) -> Scaled {
    Scaled(size << 16)
}

fn point(x: i32, y: i32) -> Point {
    Point { x: pt(x), y: pt(y) }
}

#[test]
fn the_texts_of_the_document_stay_as_the_program_wrote_them() -> Result<(), Halt> {
    let (_, document) = run(r"\def\x{Two}
        \pdfinfo{/Title (One \x)}\pdfinfo{/Subject <FEFF00E9>}
        \pdfcatalog{/PageMode /UseNone}\pdfnames{/JavaScript 1 0 R}
        \pdftrailer{/Own 1}\pdftrailerid{seed}
        \pdfmapfile{one.map}\pdfmapline{+cmr10 CMR10}")?;
    assert_eq!(document.info_text("Title").as_deref(), Some("One Two"));
    assert_eq!(document.info_text("Subject").as_deref(), Some("é"));
    assert_eq!(document.info_text("Author"), None);
    assert_eq!(document.catalog, "/PageMode /UseNone\n");
    assert_eq!(document.names, "/JavaScript 1 0 R\n");
    assert_eq!(document.trailer, "/Own 1\n");
    assert_eq!(document.trailer_id.as_deref(), Some("seed"));
    assert_eq!(document.map_files, ["one.map".into()]);
    assert_eq!(document.map_lines, ["+cmr10 CMR10".into()]);
    Ok(())
}

#[test]
fn a_document_has_only_the_objects_that_it_uses() -> Result<(), Halt> {
    let (_, document) = run(r"\pdfobj{<</Unused true>>}
        \pdfobj stream attr{/A 1}{data}\count1=\pdflastobj
        \immediate\pdfobj{(now)}\count2=\pdflastobj
        \pdfobj file{own.icc}\count3=\pdflastobj
        \pdfobj reserveobjnum \count4=\pdflastobj
        \immediate\pdfobj useobjnum\count4 {[1 2]}
        \pdfpageattr{/One \number\count1 \space0 R}
        \shipout\hbox{\pdfrefobj\count1 \pdfrefobj\count3 }")?;
    let objects: Vec<_> = document.objects.values().cloned().collect();
    let object = |contents: &str, stream: Option<&str>, is_file| PdfObject {
        contents: contents.into(),
        stream: stream.map(Into::into),
        is_file,
    };
    assert_eq!(
        objects,
        [
            object("data", Some("/A 1"), false),
            object("(now)", None, false),
            object("own.icc", None, true),
            object("[1 2]", None, false),
        ]
    );
    Ok(())
}

#[test]
fn a_page_has_its_entries_its_resources_and_its_annotations() -> Result<(), Halt> {
    let (pages, _) = run(r"\pdfpagewidth=100pt \pdfpageheight=50pt
        \pdfpageattr{/Rotate 90}\pdfpageresources{/ExtGState <</a 1 0 R>>}
        \shipout\hbox{\kern5pt\pdfannot width 3pt height 2pt depth 1pt{/Subtype /Text}\vrule height 9pt}")?;
    let page = &pages[0];
    assert_eq!(&*page.attributes, "/Rotate 90");
    assert_eq!(&*page.resources, "/ExtGState <</a 1 0 R>>");
    let paper = page.paper.expect("a PDF page has a size");
    assert_eq!((paper.width, paper.height), (pt(100), pt(50)));
    let inch = Scaled(4_736_287);
    assert_eq!(
        page.annotations,
        [Annotation {
            area: Area {
                at: Point {
                    x: pt(5) - inch,
                    y: pt(10) - inch,
                },
                width: pt(3),
                height: pt(3),
            },
            entries: "/Subtype /Text".into(),
        }]
    );
    Ok(())
}

#[test]
fn an_image_has_its_file_its_page_and_the_part_to_show() -> Result<(), Halt> {
    let (pages, _) = run(
        r"\pdfximage width 20pt attr{/Own 1} page 2 {pictures/pages.pdf}
        \pdfximage{photo.jpg}
        \shipout\hbox{\pdfrefximage1 \pdfrefximage1 \pdfrefximage2 }",
    )?;
    let images: Vec<_> = pages[0]
        .items
        .iter()
        .map(|item| match item {
            DisplayItem::Image { image, width, .. } => (image, *width),
            other => panic!("{other:?} is not an image"),
        })
        .collect();
    let [(one, width), (two, _), (photo, _)] = images[..] else {
        panic!("the page has three images");
    };
    assert!(std::rc::Rc::ptr_eq(one, two));
    assert_eq!(width, pt(20));
    assert_eq!(&*one.path, "pictures/pages.pdf");
    assert_eq!((one.kind, one.page, one.pages), (ImageKind::Pdf, 2, 3));
    assert_eq!(one.bounds, [0.0, 0.0, 10.5, 20.25]);
    assert_eq!((one.rotation, &*one.attributes), (270, "/Own 1"));
    assert_eq!((photo.kind, photo.page), (ImageKind::Jpeg, 1));
    Ok(())
}

#[test]
fn a_form_is_one_part_that_a_page_uses_many_times() -> Result<(), Halt> {
    let (pages, _) = run(r"\setbox1\hbox{\vrule width 4pt height 3pt depth 2pt}
        \pdfxform attr{/Own 1} resources{/Font <<>>} 1
        \shipout\hbox{\pdfrefxform\pdflastxform\pdfrefxform\pdflastxform}
        \shipout\hbox{\pdfrefxform\pdflastxform}")?;
    let forms: Vec<_> = pages
        .iter()
        .flat_map(|page| &page.items)
        .map(|item| match item {
            DisplayItem::Form { form, .. } => form,
            other => panic!("{other:?} is not a form"),
        })
        .collect();
    assert_eq!(forms.len(), 3);
    assert!(forms.iter().all(|form| std::rc::Rc::ptr_eq(form, forms[0])));
    let form = forms[0];
    assert_eq!((form.width, form.height, form.depth), (pt(4), pt(3), pt(2)));
    assert_eq!(
        (&*form.attributes, &*form.resources),
        ("/Own 1", "/Font <<>>")
    );
    assert_eq!(
        form.items,
        [DisplayItem::Graphic(Graphic::Rule {
            at: point(0, 2),
            width: pt(4),
            height: pt(5),
        })]
    );
    Ok(())
}

fn fills(program: &str) -> Result<Vec<Paint>, Halt> {
    let (pages, _) = run(program)?;
    let mut fills = Vec::new();
    for item in &pages[0].items {
        if let DisplayItem::Graphic(Graphic::Drawing(drawing)) = item {
            fills.extend(drawing.fill.as_ref().map(|fill| fill.paint.clone()));
        }
    }
    Ok(fills)
}

#[test]
fn a_literal_can_fill_with_a_resource_of_the_page() -> Result<(), Halt> {
    let paints = fills(
        r"\shipout\hbox{\pdfliteral{/Pattern cs /One scn 0 0 1 1 re f 1 0 0 rg 0 0 1 1 re f}}",
    )?;
    assert!(matches!(&paints[0], Paint::Resource(name) if &**name == "One"));
    assert!(matches!(&paints[1], Paint::Ink(ink) if ink.color == Color::Rgb([1.0, 0.0, 0.0])));
    Ok(())
}

#[test]
fn the_pgf_driver_keeps_the_color_of_the_color_stack() -> Result<(), Halt> {
    let square = "0 0 65536 65536 re f";
    let paints = fills(&format!(
        r"\shipout\hbox{{\pdfcolorstack0 push{{1 0 0 rg}}\special{{weavon:pgf:{square} reset {square}}}\special{{color rgb 0 1 0}}\special{{weavon:pgf:{square}}}}}"
    ))?;
    let is_red = |paint: &Paint| matches!(paint, Paint::Ink(ink) if ink.color == Color::Rgb([1.0, 0.0, 0.0]));
    assert_eq!(paints.len(), 3);
    assert!(paints.iter().all(is_red), "{paints:?}");
    Ok(())
}

#[test]
fn a_link_has_the_target_that_the_program_gives() -> Result<(), Halt> {
    let target = |action: &str| {
        let program =
            format!(r"\shipout\hbox{{\pdfstartlink width 1pt height 1pt {action}\pdfendlink}}");
        run(&program).map(|(pages, _)| pages[0].links[0].target.clone())
    };
    let name = |name: &str| Place::Anchor(Anchor::Name(name.into()));
    let page = |number, view: &str| Place::Page {
        number,
        view: view.into(),
    };
    let file = |path: &str, place, new_window| Target::File {
        path: path.into(),
        place,
        new_window,
    };
    for (action, expected) in [
        ("goto name{a}", Target::Destination(name("a"))),
        (
            "goto num 5",
            Target::Destination(Place::Anchor(Anchor::Number(5))),
        ),
        ("goto page 3{/Fit}", Target::Destination(page(3, "/Fit"))),
        (
            "goto file{b.pdf} name{a} newwindow",
            file("b.pdf", Some(name("a")), Some(true)),
        ),
        (
            "goto file{b.pdf} page 2{/FitB}",
            file("b.pdf", Some(page(2, "/FitB")), None),
        ),
        (
            "thread num 2",
            Target::Thread {
                file: None,
                thread: Anchor::Number(2),
            },
        ),
        (
            "user{/Subtype /Link /A <</S/URI/URI(https://example.org)>>}",
            Target::Uri("https://example.org".into()),
        ),
        (
            "user{/Subtype /Link /A <</S/GoToR/F(c.pdf)/D(d)/NewWindow false>>}",
            file("c.pdf", Some(name("d")), Some(false)),
        ),
        (
            "user{/Subtype /Link /A <</S/Launch/F(c.txt)>>}",
            file("c.txt", None, None),
        ),
        (
            "user{/Subtype /Link /A <</S/Named/N/NextPage>>}",
            Target::Action("/Subtype /Link /A <</S/Named/N/NextPage>>".into()),
        ),
    ] {
        assert_eq!(target(action)?, expected, "{action}");
    }
    Ok(())
}

#[test]
fn a_name_and_a_title_keep_each_parenthesis() -> Result<(), Halt> {
    let mut texts = Vec::new();
    for text in ["a)b", "a(b", ")(", "a(b)c", r"a\)b", r"\(\051", r"a\"] {
        let source = text.replace('\\', r"\b ");
        let (pages, document) = run(&format!(
            r"\lccode`|=`\\ \lowercase{{\def\b{{|}}}}\pdfoutline goto name{{{source}}}{{{source}}}\shipout\hbox{{\pdfdest name{{{source}}} fit}}"
        ))?;
        let outline = &document.outlines[0];
        let name = pages[0].destinations[0].name.clone();
        assert_eq!(name, Anchor::Name(outline.title.clone()), "{text}");
        let target = Target::Destination(Place::Anchor(name));
        assert_eq!(outline.target, target, "{text}");
        texts.push(outline.title.to_string());
    }
    assert_eq!(texts, ["a)b", "a(b", ")(", "a(b)c", "a)b", "()", r"a\"]);
    Ok(())
}

fn format_after(program: &str) -> Result<Vec<u8>, FormatError> {
    let mut host = FileHost;
    let mut engine = Engine::new(&mut host, Config::default())?;
    engine.push_text("test", format!("{SETUP}{program}\\dump"))?;
    engine.run_text()?;
    engine.save_format()
}

fn messages_after(format: &[u8], program: &str) -> Result<(String, Vec<Problem>), FormatError> {
    let mut host = FileHost;
    let mut engine = Engine::load_format(&mut host, Config::default(), format)?;
    engine.push_text("test", format!("{program}\\end"))?;
    engine.run_text()?;
    let problems = engine.diagnostics().iter().map(|found| found.problem);
    Ok((engine.messages().concat(), problems.collect()))
}

#[test]
fn a_format_keeps_the_pdf_mode_and_refuses_the_parts_of_a_pdf_file() -> Result<(), FormatError> {
    let format = format_after(r"\pdfcompresslevel=3 ")?;
    let program = r"\immediate\write16{\number\pdfcompresslevel,\number\pdfoutput}";
    let expected = ("3,1".to_owned(), vec![]);
    assert_eq!(messages_after(&format, program)?, expected);

    for program in [
        r"\pdfobj{x}",
        r"\pdfmapline{=font CMR10}",
        r"\pdfinfo{x}",
        r"\pdfoutline goto name{x}{x}",
        r"\count1=\pdfcolorstackinit{}",
        r"\count1=\pdfpageref1 ",
        r"\shipout\hbox{}",
        r"\shipout\hbox{\pdfcolorstack0 push{1 g}}",
        r"\shipout\hbox{\pdfcolorstack0 set{1 g}}",
        r"\shipout\hbox{\pdfdest name{x} fit}",
        r"\shipout\hbox{\pdfrunninglinkoff}",
        r"\shipout\hbox{\pdfstartlink goto name{x}}",
    ] {
        let format = format_after(program);
        assert_eq!(format, Err(FormatError::NotComplete), "{program}");
    }
    Ok(())
}

#[test]
fn a_format_continues_the_random_numbers() -> Result<(), FormatError> {
    let numbers =
        r"\immediate\write16{\number\pdfrandomseed,\pdfuniformdeviate1000000,\pdfnormaldeviate}";
    let start = r"\pdfsetrandomseed 42 \edef\x{\pdfuniformdeviate 9}";
    let mut host = FileHost;
    let mut engine = Engine::new(&mut host, Config::default())?;
    engine.push_text("test", format!("{SETUP}{start}{numbers}\\end"))?;
    engine.run_text()?;
    let expected = engine.messages().concat();
    assert!(expected.starts_with("42,"), "{expected}");
    let found = messages_after(&format_after(start)?, numbers)?;
    assert_eq!(found, (expected, vec![]));
    Ok(())
}

#[test]
fn a_format_keeps_the_kind_of_the_pages_of_a_run() -> Result<(), FormatError> {
    let program = r"\pdfoutput=1 \shipout\hbox{}";
    let (_, problems) = messages_after(&format_after(r"\pdfoutput=0 ")?, program)?;
    assert_eq!(problems, []);
    let format = format_after(r"\pdfoutput=0 \shipout\hbox{}")?;
    let (_, problems) = messages_after(&format, program)?;
    assert_eq!(problems, [Problem::LatePdfOutput]);
    Ok(())
}
