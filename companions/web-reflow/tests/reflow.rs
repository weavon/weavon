#![forbid(unsafe_code)]
use weavon_base::Fuel;
use weavon_office_io::session;
use weavon_opc_kernel::opc::Package;
use weavon_web_reflow::{Editor, Error, Result, recover};

const CONTRACT: &[u8] = include_bytes!("../samples/agreement.pdf");

#[test]
fn edit_table_and_reopen_exports() -> Result<()> {
    let mut ed = Editor::open(&recover(CONTRACT)?)?;
    let id = (0..ed.row_count())
        .find(|&i| ed.text(i, 0) == Some("Weekday"))
        .ok_or(Error::Data)?;
    assert_eq!(ed.text(id, 1), Some("120"));
    ed.edit(id, 1, "144")?;
    ed.edit(id, 0, "Café & harbour")?;
    ed.edit(id, 3, "")?;
    ed.edit(id, 3, "12,240.00")?;
    ed.verify()?;
    let mut f = Fuel::new(128 << 20, 200_000_000, 96);
    let word = ed.docx()?;
    let package = Package::open(&*word, &mut session(&mut f)).map_err(|_| Error::Docx)?;
    let part = package.part("word/document.xml").ok_or(Error::Docx)?;
    let part = part.read(&mut session(&mut f)).map_err(|_| Error::Docx)?;
    let xml = part.xml_text(&mut f).map_err(|_| Error::Docx)?;
    for s in ["Café &amp; harbour", "144", "12,240.00"] {
        assert!(xml.contains(s), "{s}");
    }
    let pdf = ed.pdf()?;
    weavon_pdf_decompile::cos::Objects::parse(&pdf, &mut f).map_err(|_| Error::Pdf)?;
    let text = String::from_utf8(ed.view(id)?).map_err(|_| Error::Data)?;
    for s in ["Café & harbour", "144", "12,240.00"] {
        assert!(text.contains(s))
    }
    Ok(())
}

#[test]
fn incremental_solution_agrees_after_page_changes() -> Result<()> {
    let mut ed = Editor::open(&recover(include_bytes!("../samples/resume.pdf"))?)?;
    let old = ed.text(1, 0).ok_or(Error::Data)?.to_owned();
    let page = ed.view(1)?;
    for i in 1..=24 {
        ed.edit(1, 0, &"Coastal ferry routes. ".repeat(3 * i))?;
        ed.verify()?;
    }
    ed.edit(1, 0, &old)?;
    ed.verify()?;
    let after = String::from_utf8(ed.view(1)?).map_err(|_| Error::Data)?;
    assert_eq!(
        after
            .replace("\"revision\":25", "\"revision\":0")
            .as_bytes(),
        page
    );
    let same = ed.view(1)?;
    for invalid in ["x".repeat(65537), "x".repeat(6000), "bad\nline".into()] {
        assert!(ed.edit(1, 0, &invalid).is_err());
        assert_eq!(ed.view(1)?, same);
    }
    Ok(())
}

#[test]
fn rejects_empty_scanned_and_incomplete_documents() -> Result<()> {
    assert_eq!(
        recover(include_bytes!("../samples/blank.pdf")),
        Err(Error::Scan)
    );
    assert!(recover(b"%PDF-1.6\n").is_err());
    let packed = recover(CONTRACT)?;
    for end in [0, 8, 33, packed.len() - 1] {
        assert!(Editor::open(&packed[..end]).is_err())
    }
    Ok(())
}

fn view(ed: &Editor, row: usize) -> Result<String> {
    String::from_utf8(ed.view(row)?).map_err(|_| Error::Data)
}
fn rows(ed: &Editor) -> Vec<&str> {
    (0..ed.row_count()).filter_map(|i| ed.text(i, 0)).collect()
}

#[test]
fn paper_reads_as_text_with_its_formulas() -> Result<()> {
    let ed = Editor::open(&recover(include_bytes!("../samples/paper.pdf"))?)?;
    let text = view(&ed, 0)?;
    assert!(
        text.starts_with("{\"page\":1,\"pages\":8,"),
        "{}",
        &text[..60]
    );
    assert!(text.contains("\"columns\":2"));
    assert!(text.contains("\"lost\":0"));
    let rows = rows(&ed);
    for formula in [
        "V = µ₀²f² ∑ᵢ₌₁²(1 − cos ϕᵢ/f) + ϵµ₀²f² (1 − cos (ϕ₁ + ϕ₂)/f),  (1)",
        "V₄ = −µ₀²/(24f²) [ϕ₁⁴ + ϕ₂⁴ + ϵ(ϕ₁ + ϕ₂)⁴].  (2)",
        "iċ₁ = −(∆E/2)c₁ + Kc₂ + UN₁c₁,  (5a)",
        "J ≡ Ṅ₂ = −KN√(1 − (∆N̂)²)sin∆φ.  (8)",
        "h/K = √(1 − (∆N̂)²)cos∆φ + (Λ/4)(∆N̂)².  (12)",
        "(1 − p₀)cos² ϑ₀ > 2/|Λ|.  (13)",
        "Ṁ = −∑_±(Reω_±)Γ_±N_±,  (17a)",
    ] {
        assert!(rows.contains(&formula), "{formula}");
    }
    let squares = rows.iter().filter(|t| t.contains('□')).collect::<Vec<_>>();
    assert_eq!(squares.len(), 1, "{squares:?}");
    assert!(squares[0].starts_with("□_gϕᵢ + µ₀²f sin ϕᵢ/f"));
    let opening = rows
        .iter()
        .find(|t| t.starts_with("Introduction."))
        .ok_or(Error::Data)?;
    assert!(opening.contains("amplify a massive bosonic field"));
    assert!(!opening.contains("bosonic species through"));
    for joined in [
        "Experimental and Theoretical Physics Letters 14, 180 (1971).",
        "M. Bošković and N. Savić, Perturbing Gravitational Atoms",
        "occupation fraction of 0.500070 in this approximation",
        "occupation-dependent",
        "mass-squared matrix",
    ] {
        assert!(rows.iter().any(|t| t.contains(joined)), "{joined}");
    }
    ed.verify()
}

#[test]
fn a_paragraph_keeps_the_sentence_after_a_line_end() -> Result<()> {
    let ed = Editor::open(&recover(CONTRACT)?)?;
    let found = rows(&ed);
    assert!(found.contains(
        &"West Quay will operate the morning ferry for the port authority for twelve weeks. Each \
          fee covers a return crossing, including embarkation and landing."
    ));
    assert!(found.contains(&"Signed for West Quay"));
    assert!(found.contains(&"Mara Chen, Operations Director"));
    Ok(())
}

/// A page whose font names one of three painted glyphs and has no name for
/// another. `stream` writes the object table as a stream, as PDF 1.5 allows.
fn partial(stream: bool) -> Vec<u8> {
    let map = "/CIDInit /ProcSet findresource begin\nbegincmap\n1 begincodespacerange\n<00> <FF>\n\
               endcodespacerange\n1 beginbfchar\n<41> <0041>\nendbfchar\nendcmap\nend";
    let content = "BT /F1 24 Tf 72 700 Td <41424341> Tj ET";
    let widths = ["600"; 256].join(" ");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .into(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Shapes /FirstChar 0 /LastChar 255 \
             /Widths [{widths}] /ToUnicode 6 0 R \
             /Encoding << /Type /Encoding /Differences [65 /A /summationdisplay /shape17] >> >>"
        ),
        format!("<< /Length {} >>\nstream\n{map}\nendstream", map.len()),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut places = vec![0];
    for (i, body) in objects.drain(..).enumerate() {
        places.push(out.len());
        out.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).bytes());
    }
    let start = out.len();
    if stream {
        places.push(start);
        let table = places
            .iter()
            .enumerate()
            .flat_map(|(i, at)| {
                let [_, _, _, _, a, b, c, d] = (*at as u64).to_be_bytes();
                [u8::from(i > 0), a, b, c, d]
            })
            .collect::<Vec<_>>();
        out.extend(
            format!(
                "7 0 obj\n<< /Type /XRef /Size 8 /W [1 4 0] /Root 1 0 R /Length {} >>\nstream\n",
                table.len()
            )
            .bytes(),
        );
        out.extend(table);
        out.extend(b"\nendstream\nendobj\n");
    } else {
        out.extend(b"xref\n0 7\n0000000000 65535 f \n");
        for at in &places[1..] {
            out.extend(format!("{at:010} 00000 n \n").bytes());
        }
        out.extend(b"trailer\n<< /Size 7 /Root 1 0 R >>\n");
    }
    out.extend(format!("startxref\n{start}\n%%EOF\n").bytes());
    out
}

#[test]
fn a_named_glyph_is_read_and_an_unknown_glyph_is_counted() -> Result<()> {
    for stream in [false, true] {
        let ed = Editor::open(&recover(&partial(stream))?)?;
        assert_eq!(rows(&ed), ["A∑□A"], "stream {stream}");
        let text = view(&ed, 0)?;
        assert!(text.contains("\"info\":[1, 0, 1, 0, 1, 1]"), "{text}");
    }
    Ok(())
}

/// The glyph codes and characters of the last font, one line for each entry.
fn codes(pdf: &str) -> Vec<(u32, u32)> {
    let map = pdf.rsplit("begincmap").next().unwrap_or("");
    let mut out = Vec::new();
    for line in map.lines() {
        let n = line
            .split(' ')
            .filter_map(|w| w.strip_prefix('<')?.strip_suffix('>'))
            .filter_map(|w| u32::from_str_radix(w, 16).ok())
            .collect::<Vec<_>>();
        match n[..] {
            [code, c] if c != 0xffff => out.push((code, c)),
            [first, last, c] => out.extend((first..=last).zip(c..)),
            _ => {}
        }
    }
    out
}

#[test]
fn letters_from_right_to_left_are_joined_and_ordered() -> Result<()> {
    let mut ed = Editor::open(&recover(CONTRACT)?)?;
    ed.edit(1, 0, "שלום 42")?;
    ed.edit(2, 0, "ببب")?;
    ed.edit(10, 0, "The word שלום is short")?;
    let text = view(&ed, 1)?;
    assert!(text.contains("\"flow\":[2],\"cells\":[[\"שלום 42\"]]"));
    assert!(text.contains("\"flow\":[1],\"cells\":[[\"The word שלום is short\"]]"));
    let pdf = ed.pdf()?;
    let raw = String::from_utf8_lossy(&pdf);
    let map = codes(&raw);
    for order in ["42 םולש", " םולש is s"] {
        let code = |c: char| map.iter().find(|p| p.1 == u32::from(c)).map(|p| p.0);
        let painted = order
            .chars()
            .map(|c| Some(format!("{:04X}", code(c)?)))
            .collect::<Option<String>>()
            .ok_or(Error::Pdf)?;
        assert!(raw.contains(&painted), "{order}");
    }
    let arabic = map.iter().filter(|p| p.1 == 0x628).collect::<Vec<_>>();
    assert_eq!(arabic.len(), 3, "the three forms of one letter: {arabic:?}");
    Ok(())
}

#[test]
fn east_asian_text_uses_a_font_for_its_language() -> Result<()> {
    let mut ed = Editor::open(&recover(CONTRACT)?)?;
    ed.edit(0, 0, "渡船服务协议")?;
    ed.edit(2, 0, "日本語のテスト。")?;
    ed.edit(9, 0, "서비스 계약 書")?;
    let pdf = String::from_utf8_lossy(&ed.pdf()?).into_owned();
    for (font, text) in [
        ("STSong-Light-UniGB-UTF16-H", "[<6E218239670D52A1534F8BAE>]"),
        (
            "HeiseiKakuGo-W5-UniJIS-UTF16-H",
            "[<65E5672C8A9E306E30C630B930C83002>]",
        ),
        ("HYGoThic-Medium-UniKS-UTF16-H", "<66F8>]"),
    ] {
        assert!(pdf.contains(font), "{font}");
        assert!(pdf.contains(text), "{text}");
    }
    assert!(view(&ed, 0)?.contains("\"lost\":0"));
    ed.edit(0, 0, "ไทย")?;
    assert!(view(&ed, 0)?.contains("\"lost\":3"));
    ed.edit(0, 0, "Thai")?;
    assert!(view(&ed, 0)?.contains("\"lost\":0"));
    Ok(())
}

#[test]
fn a_packed_editor_opens_again_and_refuses_other_columns() -> Result<()> {
    let mut ed = Editor::open(&recover(include_bytes!("../samples/paper.pdf"))?)?;
    for (row, n) in [(7, 9), (40, 14), (90, 5)] {
        ed.edit(row, 0, &"The cloud grows. ".repeat(n))?;
    }
    let mut packed = ed.pack()?;
    let again = Editor::open(&packed)?;
    assert_eq!(rows(&again), rows(&ed));
    assert_eq!(again.pdf()?, ed.pdf()?);
    if let Some(last) = packed.iter_mut().rev().nth(3) {
        *last ^= 1;
    }
    assert_eq!(Editor::open(&packed).err(), Some(Error::Layout));
    Ok(())
}

#[test]
fn a_table_with_rows_of_different_width_is_refused() -> Result<()> {
    let table = |widths: [u32; 2]| {
        let mut out = Vec::new();
        for n in [1, 1, 1, 1, 0, 0, 0, 2] {
            out.extend(u32::to_le_bytes(n));
        }
        for n in widths {
            for v in [0, 10, 10, 1, n, 0].into_iter().chain((0..n).map(|_| 0)) {
                out.extend(v.to_le_bytes());
            }
        }
        out
    };
    assert!(Editor::open(&table([3, 3])).is_ok());
    assert_eq!(Editor::open(&table([3, 2])).err(), Some(Error::Data));
    Ok(())
}
