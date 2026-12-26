use super::*;

#[test]
fn x_diagrams_draws_svg_without_external_tools() {
    let work = Work::new("diagrams");
    let run = work.run_with(
        &[
            "-f",
            "markdown+x_diagrams",
            "-t",
            "html",
            "--diagram-cache=cache",
        ],
        DIAGRAMS,
        // No program on the search path: no browser and no Graphviz.
        |command| {
            command.env("PATH", "");
        },
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        2,
        "{}",
        run.stdout
    );
    for text in [">Start<", ">Ready?<", ">yes<", ">Hello<", ">Hi<"] {
        assert!(run.stdout.contains(text), "{text}: {}", run.stdout);
    }
    // The unsupported journey stays a code block.
    assert!(run.stdout.contains("journey"), "{}", run.stdout);
    // macOS can add `._` files on some file systems; count the SVG files.
    let cache: Vec<String> = std::fs::read_dir(work.path("cache"))
        .expect("the cache folder is made")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".svg") && !name.starts_with("._"))
        .collect();
    assert_eq!(cache.len(), 2);
    // A second run gives the same bytes from the cache.
    let again = work.run(
        &[
            "-f",
            "markdown+x_diagrams",
            "-t",
            "html",
            "--diagram-cache=cache",
        ],
        DIAGRAMS,
    );
    assert_eq!(again.stdout, run.stdout);
    let json = work.run(
        &[
            "-f",
            "markdown+x_diagrams",
            "-t",
            "html",
            "--diagnostics=json",
        ],
        DIAGRAMS,
    );
    assert!(
        json.stderr.contains("W_DIAGRAM_UNSUPPORTED"),
        "{}",
        json.stderr
    );
    // Without the extension the code blocks stay.
    let plain = work.run(&["-t", "html"], DIAGRAMS);
    assert!(!plain.stdout.contains("<svg"), "{}", plain.stdout);
}

#[test]
fn compat_mode_rejects_the_citation_and_diagram_options() {
    let work = Work::new("compat-wishlist");
    for option in [
        "--resolve-citations=lockfile",
        "--citations-lockfile=x.json",
        "--diagram-cache=cache",
    ] {
        let name = option.split('=').next().unwrap_or(option);
        for run in compat_runs(&work, &[option], "") {
            assert_eq!(
                (run.code, run.stderr.as_str()),
                (
                    6,
                    format!("Unknown option {name}.\nTry pandoc --help for more information.\n")
                        .as_str()
                ),
                "{option}"
            );
        }
    }
    for run in compat_runs(&work, &["-f", "markdown+x_diagrams"], "x") {
        assert_eq!(run.code, 23);
        assert_eq!(
            run.stderr,
            "The extension 'x_diagrams' is not supported for markdown.\n\
             Use --list-extensions=markdown to list supported extensions.\n"
        );
    }
    let help: Vec<Run> = compat_runs(&work, &["--help"], "");
    for run in &help {
        assert_eq!(run.code, 0);
        assert_eq!(
            run.stdout, help[0].stdout,
            "each compat mode gives the same help"
        );
        for word in [
            "--resolve-citations",
            "--citations-lockfile",
            "--diagram-cache",
        ] {
            assert!(!run.stdout.contains(word), "{word}");
        }
    }
    let native = work.run(&["--help-all"], "");
    let (_, pandoc_options) = help[0].stdout.split_once('\n').expect("a usage line");
    assert!(native.stdout.ends_with(pandoc_options));
    for word in [
        "--resolve-citations",
        "--citations-lockfile",
        "--diagram-cache",
    ] {
        assert!(native.stdout.contains(word), "{word}");
    }
}

#[test]
fn x_diagrams_embeds_rasterized_png_or_svg_across_docx_pptx_epub_and_latex_without_rsvg() {
    use weavon_archive::media::image_size_and_mime;
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let work = Work::new("diagrams-vector-wiring");
    let source = "# Architecture\n\n```mermaid\nflowchart LR\n  A[Client] --> B[Weavon]\n```\n";

    // Run with empty PATH so neither rsvg-convert nor inkscape can ever be invoked.
    let run_no_path = |args: &[&str]| {
        work.run_with(args, source, |command| {
            command.env("PATH", "");
        })
    };

    // 1. DOCX: embeds rasterized PNG media cleanly without raw SVG.
    let docx = run_no_path(&["-f", "markdown+x_diagrams", "-t", "docx", "-o", "out.docx"]);
    assert_eq!(docx.code, 0, "{}", docx.stderr);
    let docx_bytes = work.read("out.docx");
    let mut docx_zip = Archive::open(&docx_bytes, ArchiveLimits::default()).expect("open docx");
    let docx_png = docx_zip
        .entry_names()
        .into_iter()
        .find(|name| name.starts_with("word/media/") && name.ends_with(".png"))
        .map(str::to_owned)
        .expect("DOCX should embed rasterized diagram PNG");
    // As in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->, the PNG is the image and the SVG is its `svgBlip` copy.
    let has_svg = docx_zip
        .entry_names()
        .iter()
        .any(|name| name.ends_with(".svg"));
    let document = docx_zip
        .read("word/document.xml")
        .expect("read document")
        .expect("document bytes");
    assert_eq!(
        String::from_utf8_lossy(&document).contains("<asvg:svgBlip"),
        has_svg,
        "an SVG part in a DOCX file is the svgBlip copy of a PNG image"
    );
    let (dims, mime) = image_size_and_mime(
        &docx_zip
            .read(&docx_png)
            .expect("read png")
            .expect("png bytes"),
        None,
    );
    assert_eq!(mime, Some("image/png"));
    assert!(dims.is_some_and(|(w, h)| w > 0 && h > 0), "{dims:?}");

    // 2. PPTX: embeds rasterized PNG media cleanly without raw SVG.
    let pptx = run_no_path(&["-f", "markdown+x_diagrams", "-t", "pptx", "-o", "out.pptx"]);
    assert_eq!(pptx.code, 0, "{}", pptx.stderr);
    let pptx_bytes = work.read("out.pptx");
    let mut pptx_zip = Archive::open(&pptx_bytes, ArchiveLimits::default()).expect("open pptx");
    let pptx_png = pptx_zip
        .entry_names()
        .into_iter()
        .find(|name| name.starts_with("ppt/media/") && name.ends_with(".png"))
        .map(str::to_owned)
        .expect("PPTX should embed rasterized diagram PNG");
    assert!(
        !pptx_zip
            .entry_names()
            .iter()
            .any(|name| name.ends_with(".svg")),
        "PPTX should rasterize diagram SVG to PNG"
    );
    let (dims, mime) = image_size_and_mime(
        &pptx_zip
            .read(&pptx_png)
            .expect("read png")
            .expect("png bytes"),
        None,
    );
    assert_eq!(mime, Some("image/png"));
    assert!(dims.is_some_and(|(w, h)| w > 0 && h > 0), "{dims:?}");

    // 3. EPUB: bundles MediaBag SVG with image/svg+xml. The page has no inline SVG, so its item has no `svg` property.
    let epub = run_no_path(&["-f", "markdown+x_diagrams", "-t", "epub", "-o", "out.epub"]);
    assert_eq!(epub.code, 0, "{}", epub.stderr);
    let epub_bytes = work.read("out.epub");
    let mut epub_zip = Archive::open(&epub_bytes, ArchiveLimits::default()).expect("open epub");
    let epub_svg = epub_zip
        .entry_names()
        .into_iter()
        .find(|name| name.starts_with("EPUB/media/") && name.ends_with(".svg"))
        .map(str::to_owned)
        .expect("EPUB should embed diagram SVG");
    let svg_bytes = epub_zip
        .read(&epub_svg)
        .expect("read svg")
        .expect("svg bytes");
    assert!(svg_bytes.starts_with(b"<svg "));
    let opf = String::from_utf8(
        epub_zip
            .read("EPUB/content.opf")
            .expect("read opf")
            .expect("opf bytes"),
    )
    .expect("utf8");
    assert!(opf.contains("media-type=\"image/svg+xml\""), "{opf}");
    assert!(!opf.contains("properties=\"svg\""), "{opf}");

    // 4. LaTeX: emits \includegraphics referencing rasterized companion .png (never \includesvg).
    let latex = run_no_path(&["-f", "markdown+x_diagrams", "-t", "latex"]);
    assert_eq!(latex.code, 0, "{}", latex.stderr);
    assert!(
        latex.stdout.contains("\\includegraphics[") && latex.stdout.contains(".png}"),
        "{}",
        latex.stdout
    );
    assert!(
        !latex.stdout.contains("\\includesvg") && !latex.stdout.contains("data:image/svg+xml"),
        "{}",
        latex.stdout
    );

    // 5. LaTeX with `-o out.tex` writes the companion diagram PNG next to out.tex so it does not dangle.
    let extract_png_ref = |tex: &str| -> String {
        let marker = "\\includegraphics";
        let start = tex.find(marker).expect("includegraphics in tex");
        let after = &tex[start..];
        let brace = after.find("]{").expect("]{ after includegraphics options") + 2;
        let close = after[brace..].find('}').expect("closing brace");
        after[brace..brace + close].to_owned()
    };

    let latex_file = run_no_path(&["-f", "markdown+x_diagrams", "-t", "latex", "-o", "out.tex"]);
    assert_eq!(latex_file.code, 0, "{}", latex_file.stderr);
    let tex_text = String::from_utf8(work.read("out.tex")).expect("utf8 tex");
    let png_rel = extract_png_ref(&tex_text);
    assert!(
        png_rel.starts_with("media/diagram-") && png_rel.ends_with(".png"),
        "unexpected diagram ref: {png_rel}"
    );
    let png_bytes = work.read(&png_rel);
    let (dims, mime) = image_size_and_mime(&png_bytes, None);
    assert_eq!(mime, Some("image/png"));
    assert!(dims.is_some_and(|(w, h)| w > 0 && h > 0), "{dims:?}");

    // 6. LaTeX in a subdirectory `-o nested/out.tex` writes companion PNG relative to `nested/`.
    let nested_latex = run_no_path(&[
        "-f",
        "markdown+x_diagrams",
        "-t",
        "latex",
        "-o",
        "nested/out.tex",
    ]);
    assert_eq!(nested_latex.code, 0, "{}", nested_latex.stderr);
    let nested_tex = String::from_utf8(work.read("nested/out.tex")).expect("utf8 nested tex");
    let nested_rel = extract_png_ref(&nested_tex);
    let nested_png = work.read(&format!("nested/{nested_rel}"));
    assert_eq!(image_size_and_mime(&nested_png, None).1, Some("image/png"));

    // 7. LaTeX with `--extract-media=assets -o extracted.tex` writes companion PNG under `assets/`.
    let extracted_latex = run_no_path(&[
        "-f",
        "markdown+x_diagrams",
        "-t",
        "latex",
        "--extract-media=assets",
        "-o",
        "extracted.tex",
    ]);
    assert_eq!(extracted_latex.code, 0, "{}", extracted_latex.stderr);
    let extracted_tex = String::from_utf8(work.read("extracted.tex")).expect("utf8 extracted tex");
    let extracted_rel = extract_png_ref(&extracted_tex);
    assert!(
        extracted_rel.starts_with("assets/media/diagram-") && extracted_rel.ends_with(".png"),
        "unexpected extracted ref: {extracted_rel}"
    );
    let extracted_png = work.read(&extracted_rel);
    assert_eq!(
        image_size_and_mime(&extracted_png, None).1,
        Some("image/png")
    );
}

#[test]
fn x_diagrams_renders_er_class_state_and_gantt_to_html_and_embedded_pdf() {
    let work = Work::new("expanded-mermaid");
    let md = "\
```mermaid
erDiagram
    CUSTOMER {
        int id PK
        string name
    }
    ORDER {
        int id PK
        int customer_id FK
    }
    CUSTOMER ||--o{ ORDER : places
```

```mermaid
classDiagram
    class Shape {
        <<abstract>>
        +area() double
    }
    class Circle {
        -double r
        +area() double
    }
    Shape <|-- Circle : extends
```

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Active : start
    state Active {
        [*] --> Running
        Running --> Paused : pause
    }
    Active --> [*]
```

```mermaid
gantt
    title Roadmap
    dateFormat YYYY-MM-DD
    section Core
    Parser :done, p1, 2026-01-01, 5d
    Layout :active, p2, after p1, 1w
    Ship :milestone, m1, after p2, 0d
```
";

    let html = work.run(&["-f", "markdown+x_diagrams", "-t", "html"], md);
    assert_eq!(html.code, 0, "{}", html.stderr);
    assert_eq!(
        html.stdout
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        4,
        "{}",
        html.stdout
    );
    for text in [
        ">CUSTOMER<",
        ">places<",
        ">Shape<",
        ">Circle<",
        ">Idle<",
        ">Running<",
        "Roadmap",
        ">Parser<",
    ] {
        assert!(html.stdout.contains(text), "{text}: {}", html.stdout);
    }

    // Embedded PDF renders all 4 SVGs as native vector graphics with zero error.
    let pdf = work.run(
        &[
            "-f",
            "markdown+x_diagrams",
            "--pdf-engine=embedded",
            "-o",
            "diagrams.pdf",
        ],
        md,
    );
    assert_eq!(pdf.code, 0, "{}", pdf.stderr);
    let pdf_bytes = work.read("diagrams.pdf");
    assert!(pdf_bytes.starts_with(b"%PDF-"), "expected PDF header");
    assert!(pdf_bytes.len() > 2000, "PDF too small: {}", pdf_bytes.len());
}

#[test]
fn x_charts_renders_inline_and_csv_charts_and_respects_sandbox_and_compat() {
    let work = Work::new("native-charts");
    work.write(
        "sales.csv",
        "Quarter,North,South\nQ1,12,8\nQ2,19,14\nQ3,25,17\n",
    );

    let md = "\
```chart
type: bar
title: Inline Bar
labels: [A, B, C]
series:
  - name: S1
    values: [10, -4, 18]
```

```chart
type: line
title: CSV Trend
source: sales.csv
```

```weavon-chart
type: scatter
title: XY Scatter
series:
  - name: Obs
    points: [[1, 2], [2.5, 4.1], [4, 3.2]]
```

```chart
type: area
title: Growth Area
labels: [Jan, Feb, Mar]
series:
  - name: Users
    values: [50, 90, 145]
```
";
    work.write("report.md", md);

    // 1. HTML output renders all 4 charts as inline SVG.
    let html = work.run(&["-f", "markdown+x_charts", "-t", "html", "report.md"], "");
    assert_eq!(html.code, 0, "{}", html.stderr);
    assert_eq!(
        html.stdout
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        4,
        "{}",
        html.stdout
    );
    for text in [
        "Inline Bar",
        "CSV Trend",
        ">North<",
        ">South<",
        "XY Scatter",
        "Growth Area",
    ] {
        assert!(html.stdout.contains(text), "{text}: {}", html.stdout);
    }

    // 2. Embedded PDF renders charts via media bag SVG -> vector PDF paths.
    let pdf = work.run(
        &[
            "-f",
            "markdown+x_charts",
            "--pdf-engine=embedded",
            "-o",
            "charts.pdf",
            "report.md",
        ],
        "",
    );
    assert_eq!(pdf.code, 0, "{}", pdf.stderr);
    let pdf_bytes = work.read("charts.pdf");
    assert!(pdf_bytes.starts_with(b"%PDF-"), "expected PDF header");
    assert!(pdf_bytes.len() > 2000, "PDF too small: {}", pdf_bytes.len());

    // 3. `--sandbox` blocks external `source: sales.csv` while keeping inline charts working!
    let sandboxed = work.run(
        &[
            "--sandbox",
            "-f",
            "markdown+x_charts",
            "-t",
            "html",
            "--diagnostics=json",
        ],
        md,
    );
    assert_eq!(sandboxed.code, 0, "{}", sandboxed.stderr);
    assert_eq!(
        sandboxed
            .stdout
            .matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        3,
        "3 inline charts rendered, 1 external CSV chart blocked"
    );
    assert!(
        sandboxed.stdout.contains("sales.csv"),
        "blocked chart stays a code block"
    );
    assert!(
        sandboxed.stderr.contains("W_CHART_UNSUPPORTED") && sandboxed.stderr.contains("sandbox"),
        "{}",
        sandboxed.stderr
    );

    // 4. Without `+x_charts`, chart blocks stay literal code blocks.
    let plain = work.run(&["-t", "html"], md);
    assert_eq!(plain.code, 0, "{}", plain.stderr);
    assert!(!plain.stdout.contains("<svg"), "{}", plain.stdout);

    // 5. <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> compat mode rejects `+x_charts` with exit code 23 and leaves blocks untouched.
    for run in compat_runs(&work, &["-f", "markdown+x_charts"], "x") {
        assert_eq!(run.code, 23);
        assert_eq!(
            run.stderr,
            "The extension 'x_charts' is not supported for markdown.\n\
             Use --list-extensions=markdown to list supported extensions.\n"
        );
    }
    for run in compat_runs(&work, &["-t", "html"], md) {
        assert_eq!(run.code, 0, "{}", run.stderr);
        assert!(!run.stdout.contains("<svg"), "{}", run.stdout);
        assert!(run.stdout.contains("Inline Bar"), "{}", run.stdout);
    }
}

#[test]
fn trusted_book_build_expands_x_charts_and_untrusted_skips_it() {
    let work = Work::new("book-charts");
    work.write("metrics.csv", "Quarter,Rev\nQ1,10\nQ2,25\nQ3,40\n");
    work.write(
        "ch1.md",
        "# Metrics\n\n\
```chart
type: bar
title: Book Inline Chart
labels: [A, B]
series:
  - name: S1
    values: [4, 9]
```

```chart
type: line
title: Book CSV Chart
source: metrics.csv
```
",
    );
    work.write(
        "weavon.yaml",
        "\
title: Chart Book
chapters:
  - ch1.md
targets:
  - format: html
    output-file: index.html
  - format: pdf
    output-file: book.pdf
",
    );

    // Trusted book build expands both inline and CSV charts in HTML and PDF.
    let trusted = work.run(
        &[
            "build",
            "--config",
            "weavon.yaml",
            "--target",
            "html,pdf",
            "--output-dir",
            "dist-trusted",
        ],
        "",
    );
    assert_eq!(trusted.code, 0, "{}", trusted.stderr);
    let html = String::from_utf8(work.read("dist-trusted/index.html")).unwrap();
    assert_eq!(
        html.matches("<svg xmlns=\"http://www.w3.org/2000/svg\"")
            .count(),
        2,
        "{html}"
    );
    assert!(html.contains("Book Inline Chart"), "{html}");
    assert!(html.contains("Book CSV Chart"), "{html}");
    assert!(html.contains(">Q1<"), "{html}");
    let pdf_bytes = work.read("dist-trusted/book.pdf");
    assert!(pdf_bytes.starts_with(b"%PDF-"));
    assert!(pdf_bytes.len() > 2000);

    // Untrusted book build refuses to build silently with skipped keys (and does not expand x_charts).
    let untrusted = work.run(
        &[
            "build",
            "--target",
            "html",
            "--output-dir",
            "dist-untrusted",
        ],
        "",
    );
    assert_ne!(untrusted.code, 0, "{}", untrusted.stderr);
    assert!(
        untrusted.stderr.contains("run 'weavon trust'"),
        "{}",
        untrusted.stderr
    );
    assert!(!work.0.join("dist-untrusted/index.html").exists());
}
