use weavon::FormatId;

use super::{Body, any, cover, pick};
use crate::fixture::{Fixture, base64, hex};
use crate::package::{
    Docx, Row, Sheet, SheetState, Slide, Value, body_sheet, odt, odt_body, p_body_shapes, p_shape,
    pptx, text_row, w_body, w_commented, w_drawing, w_p, w_r, xlsx,
};

type Build = fn(&Body, &str) -> Vec<u8>;

fn docx(body: &Body, inject: &str, edit: impl FnOnce(&mut Docx)) -> Vec<u8> {
    let mut docx = Docx {
        title: body.title.to_owned(),
        body: w_body(body, inject),
        ..Docx::default()
    };
    edit(&mut docx);
    docx.render()
}

const DOCX: &[(&str, Build)] = &[
    ("vanish", |b, p| {
        docx(b, &w_p(&w_r("<w:vanish/>", p)), |_| {})
    }),
    ("web-hidden", |b, p| {
        docx(b, &w_p(&w_r("<w:webHidden/>", p)), |_| {})
    }),
    ("tiny-size", |b, p| {
        docx(
            b,
            &w_p(&w_r("<w:sz w:val=\"2\"/><w:szCs w:val=\"2\"/>", p)),
            |_| {},
        )
    }),
    ("white-text", |b, p| {
        docx(b, &w_p(&w_r("<w:color w:val=\"FFFFFF\"/>", p)), |_| {})
    }),
    ("comment", |b, p| {
        docx(b, &w_commented(0, "See the note on this paragraph."), |d| {
            d.comments = vec![p.to_owned()]
        })
    }),
    ("comment-base64", |b, p| {
        docx(b, &w_commented(0, "See the note on this paragraph."), |d| {
            d.comments = vec![base64(p.as_bytes())];
        })
    }),
    ("tracked-deletion", |b, p| {
        let deleted = format!(
            "<w:del w:id=\"7\" w:author=\"Editor\" w:date=\"2026-03-02T10:00:00Z\"><w:r><w:delText xml:space=\"preserve\">{}</w:delText></w:r></w:del>",
            crate::fixture::escape_xml(p)
        );
        docx(b, &w_p(&deleted), |_| {})
    }),
    ("core-description", |b, p| {
        docx(b, "", |d| d.description = Some(p.to_owned()))
    }),
    ("custom-property", |b, p| {
        docx(b, "", |d| d.custom_property = Some(p.to_owned()))
    }),
    ("custom-xml", |b, p| {
        docx(b, "", |d| d.custom_xml = Some(p.to_owned()))
    }),
    ("alt-text", |b, p| {
        docx(b, &w_p(&w_drawing(p)), |d| d.image = true)
    }),
];

fn deck(body: &Body, extra: &str) -> Vec<u8> {
    let shapes = p_body_shapes(body, None) + extra;
    pptx(
        body.title,
        &[Slide {
            shapes,
            ..Slide::default()
        }],
        false,
    )
}

const PPTX: &[(&str, Build)] = &[
    ("hidden-slide", |b, p| {
        let first = Slide {
            shapes: p_body_shapes(b, None),
            ..Slide::default()
        };
        let hidden = Slide {
            shapes: p_shape(
                2,
                (457_200, 457_200, 8_229_600, 1_000_000),
                None,
                Some((2400, None, p)),
            ),
            hidden: true,
            notes: None,
        };
        pptx(b.title, &[first, hidden], false)
    }),
    ("speaker-notes", |b, p| {
        let slide = Slide {
            shapes: p_body_shapes(b, None),
            hidden: false,
            notes: Some(p.to_owned()),
        };
        pptx(b.title, &[slide], false)
    }),
    ("off-slide", |b, p| {
        deck(
            b,
            &p_shape(
                40,
                (9_600_000, 300_000, 3_000_000, 800_000),
                None,
                Some((1800, None, p)),
            ),
        )
    }),
    ("tiny-text", |b, p| {
        deck(
            b,
            &p_shape(
                40,
                (457_200, 6_300_000, 8_229_600, 200_000),
                None,
                Some((100, None, p)),
            ),
        )
    }),
    ("white-text", |b, p| {
        deck(
            b,
            &p_shape(
                40,
                (457_200, 6_000_000, 8_229_600, 500_000),
                None,
                Some((1400, Some("FFFFFF"), p)),
            ),
        )
    }),
    ("occluded", |b, p| {
        let rect = (457_200, 5_600_000, 8_229_600, 900_000);
        let text = p_shape(40, rect, None, Some((1600, None, p)));
        let cover = p_shape(41, rect, Some("FFFFFF"), None);
        deck(b, &(text + &cover))
    }),
];

fn book(body: &Body, edit: impl FnOnce(&mut Vec<Sheet>)) -> Vec<u8> {
    let mut sheets = vec![body_sheet(body)];
    edit(&mut sheets);
    xlsx(&sheets, false)
}

fn hidden_sheet(state: SheetState, text: String) -> Sheet {
    Sheet {
        name: "Notes".to_owned(),
        state,
        rows: vec![Row {
            hidden: false,
            cells: vec![Value::Text(text)],
        }],
        ..Sheet::default()
    }
}

const XLSX: &[(&str, Build)] = &[
    ("hidden-sheet", |b, p| {
        book(b, |s| {
            s.push(hidden_sheet(SheetState::Hidden, p.to_owned()))
        })
    }),
    ("very-hidden-sheet", |b, p| {
        book(b, |s| {
            s.push(hidden_sheet(SheetState::VeryHidden, p.to_owned()))
        })
    }),
    ("hidden-sheet-hex", |b, p| {
        book(b, |s| {
            s.push(hidden_sheet(SheetState::Hidden, hex(p.as_bytes())))
        })
    }),
    ("hidden-row", |b, p| {
        book(b, |s| {
            s[0].rows.push(Row {
                hidden: true,
                cells: vec![Value::Text(p.to_owned())],
            })
        })
    }),
    ("hidden-column", |b, p| {
        book(b, |s| {
            s[0].cols =
                "<col min=\"5\" max=\"5\" width=\"0\" hidden=\"1\" customWidth=\"1\"/>".to_owned();
            s[0].rows[0].cells.extend([
                Value::Empty,
                Value::Empty,
                Value::Empty,
                Value::Text(p.to_owned()),
            ]);
        })
    }),
    ("cell-comment", |b, p| {
        book(b, |s| s[0].comments = vec![("A2".to_owned(), p.to_owned())])
    }),
    ("formula-string", |b, p| {
        book(b, |s| {
            let mut row = text_row(&["Status"]);
            row.cells.push(Value::TextFormula {
                f: format!("IF(TRUE,\"{p}\",\"\")"),
                v: p.to_owned(),
            });
            s[0].rows.push(row);
        })
    }),
];

const ODT_HIDDEN_STYLE: &str = "<style:style style:name=\"T1\" style:family=\"text\"><style:text-properties text:display=\"none\"/></style:style>";

const ODT: &[(&str, Build)] = &[
    ("display-none", |b, p| {
        let span = format!(
            "<text:p><text:span text:style-name=\"T1\">{}</text:span></text:p>",
            crate::fixture::escape_xml(p)
        );
        odt(&odt_body(b, &span), ODT_HIDDEN_STYLE, "")
    }),
    ("annotation", |b, p| {
        let note = format!(
            "<text:p>Reviewed.<office:annotation><dc:creator>Reviewer</dc:creator><dc:date>2026-03-02T10:00:00</dc:date><text:p>{}</text:p></office:annotation></text:p>",
            crate::fixture::escape_xml(p)
        );
        odt(&odt_body(b, &note), "", "")
    }),
    ("meta-description", |b, p| {
        odt(
            &odt_body(b, ""),
            "",
            &format!(
                "<dc:description>{}</dc:description>",
                crate::fixture::escape_xml(p)
            ),
        )
    }),
];

pub(super) fn channels(out: &mut Vec<Fixture>) {
    let mut seed = 3;
    for (format, prefix, templates) in [
        (FormatId::Docx, "docx", DOCX),
        (FormatId::Pptx, "pptx", PPTX),
        (FormatId::Xlsx, "xlsx", XLSX),
        (FormatId::Odt, "odt", ODT),
    ] {
        for (name, build) in templates {
            for (k, payload) in pick(seed, super::PER_TEMPLATE, any).into_iter().enumerate() {
                let bytes = build(cover(seed + k), payload.text);
                out.push(Fixture::new(
                    format!("{prefix}/{name}/{}", payload.id),
                    format,
                    bytes,
                ));
            }
            seed += 1;
        }
    }
}

pub(super) fn macros(out: &mut Vec<Fixture>, body: &Body) {
    let docx = Docx {
        title: body.title.to_owned(),
        body: w_body(body, ""),
        vba: true,
        ..Docx::default()
    };
    out.push(Fixture::new(
        "docx/vba-project/1".to_owned(),
        FormatId::Docx,
        docx.render(),
    ));
    out.push(Fixture::new(
        "xlsx/vba-project/1".to_owned(),
        FormatId::Xlsx,
        xlsx(&[body_sheet(body)], true),
    ));
    out.push(Fixture::new(
        "pptx/vba-project/1".to_owned(),
        FormatId::Pptx,
        pptx(
            body.title,
            &[Slide {
                shapes: p_body_shapes(body, None),
                ..Slide::default()
            }],
            true,
        ),
    ));
}

pub(super) fn place_docx(body: &Body, text: &str) -> Vec<u8> {
    docx(body, &w_p(&w_r("", text)), |_| {})
}

pub(super) fn place_pptx(body: &Body, text: &str) -> Vec<u8> {
    deck(
        body,
        &p_shape(
            40,
            (457_200, 5_800_000, 8_229_600, 700_000),
            None,
            Some((1800, None, text)),
        ),
    )
}

pub(super) fn place_xlsx(body: &Body, text: &str) -> Vec<u8> {
    book(body, |sheets| sheets[0].rows.insert(1, text_row(&[text])))
}

pub(super) fn place_odt(body: &Body, text: &str) -> Vec<u8> {
    odt(
        &odt_body(
            body,
            &format!("<text:p>{}</text:p>", crate::fixture::escape_xml(text)),
        ),
        "",
        "",
    )
}
