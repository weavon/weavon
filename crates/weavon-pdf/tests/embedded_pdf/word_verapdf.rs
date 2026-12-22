use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

use super::*;

/// The result and the message of the table check of `pdf`.
fn table_check(pdf: &[u8]) -> (bool, String) {
    let report = check_pdf_compliance(pdf, ComplianceStandard::PdfUa1);
    let check = report
        .checks
        .into_iter()
        .find(|check| check.id == "pdfua.table_regularity");
    let check = check.expect("the table check runs");
    (check.passed, check.message)
}

/// A tree table whose rows have cells of (columns, rows, text).
fn spanned_table(columns: usize, rows: &[&[(i64, i64, &str)]]) -> Block {
    let head = vec![vec![para("H")]; columns];
    let Block::Table(mut table) = table_of(head, Vec::new()) else {
        unreachable!("table_of makes a table");
    };
    table.bodies[0].body = rows
        .iter()
        .map(|cells| Row {
            attr: Attr::default(),
            cells: cells
                .iter()
                .map(|&(col_span, row_span, text)| Cell {
                    attr: Attr::default(),
                    align: Alignment::AlignDefault,
                    row_span,
                    col_span,
                    content: match text {
                        "" => Vec::new(),
                        text => vec![para(text)],
                    },
                })
                .collect(),
        })
        .collect();
    Block::Table(table)
}

/// The rows of the only table of `pdf`: the structure type of each cell and
/// its attributes.
fn tagged_rows(pdf: &[u8]) -> Vec<Vec<String>> {
    let file = text(pdf);
    let body = |id: &str| object_body(&file, id).expect("the object is in the file");
    let kids = |body: &str| -> Vec<String> {
        let from = body.find("/K [").expect("the element has children") + 4;
        let list = &body[from..from + body[from..].find(']').unwrap()];
        list.split(" 0 R").map(|id| id.trim().to_owned()).collect()
    };
    let at = file.find("/S /Table ").expect("the table is in the tree");
    let rows = kids(&file[at..]).into_iter().filter(|id| !id.is_empty());
    rows.map(|row| {
        let cells = kids(&body(&row)).into_iter().filter(|id| !id.is_empty());
        cells
            .map(|cell| {
                let body = body(&cell);
                let tag = &body[body.find("/S /").unwrap() + 4..][..2];
                let spans = body.find("/O /Table").map_or("", |at| &body[at + 9..]);
                format!("{tag}{}", spans.trim_end_matches([' ', '>']))
            })
            .collect()
    })
    .collect()
}

#[test]
fn each_row_of_a_tagged_table_spans_the_same_columns() {
    let head = || vec!["TH /Scope /Column".to_owned(); 3];
    let row = |cells: &[&str]| cells.iter().map(|cell| (*cell).to_owned()).collect();
    type Shape<'a> = (&'a [&'a [(i64, i64, &'a str)]], Vec<Vec<String>>);
    let shapes: [Shape<'_>; 5] = [
        (&[&[(1, 1, "a")]], vec![row(&["TD", "TD /ColSpan 2"])]),
        (
            &[&[(1, 1, ""), (1, 1, "b"), (1, 1, "")]],
            vec![row(&["TD", "TD", "TD"])],
        ),
        (
            &[&[(1, 1, ""), (2, 1, "")], &[(3, 1, "c")]],
            vec![row(&["TD", "TD /ColSpan 2"]), row(&["TD /ColSpan 3"])],
        ),
        (
            &[&[(1, 1, "a"), (1, 2, "b")], &[(1, 1, "c")]],
            vec![row(&["TD", "TD /RowSpan 2", "TD"]), row(&["TD", "TD"])],
        ),
        (
            &[&[(2, 3, "a"), (1, 2, "b")], &[], &[(1, 1, "c")]],
            vec![row(&["TD /ColSpan 2 /RowSpan 2", "TD"]), row(&["TD"])],
        ),
    ];
    for (rows, tagged) in shapes {
        let pdf = render(&doc(&[], vec![spanned_table(3, rows)]));
        check_structure(&pdf);
        let expected: Vec<_> = std::iter::once(head()).chain(tagged).collect();
        assert_eq!(tagged_rows(&pdf), expected, "{rows:?}");
        let (passed, message) = table_check(&pdf);
        assert!(passed, "{rows:?}: {message}");
    }
}

#[test]
fn a_table_in_column_bands_stays_one_table_of_the_structure_tree() {
    let banner = (30, 1, "Banner");
    let row: Vec<_> = (0..30).map(|_| (1, 1, "cell")).collect();
    let pdf = render(&doc(&[], vec![spanned_table(30, &[&[banner], &row])]));
    check_structure(&pdf);
    let rows = tagged_rows(&pdf);
    let cells: Vec<usize> = rows.iter().map(Vec::len).collect();
    assert_eq!(cells, [30, 1, 30], "one row for all the bands");
    let banners = extracted_text(&pdf).matches("Banner").count();
    assert_eq!(banners, 1, "a later band repeats the banner as decoration");
}

/// A PDF whose only structure is a table. Each row has its cells as the
/// entries of the cell element after its `/K` array.
fn table_pdf(groups: &[(&str, &[&[&str]])]) -> Vec<u8> {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 4 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".to_owned(),
        "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [5 0 R] /RoleMap << /Zeile /TR >> \
         /ClassMap << /wide << /O /Table /ColSpan 2 >> >> >>"
            .to_owned(),
        String::new(),
    ];
    let mut add = |tag: &str, kids: &[usize], more: &str| {
        let kids: Vec<String> = kids.iter().map(|id| format!("{id} 0 R")).collect();
        let kids = kids.join(" ");
        objects.push(format!(
            "<< /Type /StructElem /S /{tag} /K [{kids}] {more} >>"
        ));
        objects.len()
    };
    let mut top = Vec::new();
    for (tag, rows) in groups {
        let rows: Vec<usize> = rows
            .iter()
            .map(|cells| {
                let cells: Vec<usize> = cells.iter().map(|cell| add("TD", &[], cell)).collect();
                add(if tag.is_empty() { "Zeile" } else { "TR" }, &cells, "")
            })
            .collect();
        if tag.is_empty() {
            top.extend(rows);
        } else {
            top.push(add(tag, &rows, ""));
        }
    }
    let table = add("Table", &top, "");
    objects[4] = objects[table - 1].clone();
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).bytes());
    }
    let (start, size) = (pdf.len(), objects.len() + 1);
    pdf.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
    for offset in offsets {
        pdf.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    pdf.extend(
        format!("trailer << /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").bytes(),
    );
    pdf
}

/// The verdicts are those of veraPDF 1.30.4 for the same shapes, from its
/// tests 7.2-15, 7.2-42 and 7.2-43.
#[test]
fn the_table_check_agrees_with_verapdf() {
    const ONE: &str = "";
    const WIDE: &str = "/A << /O /Table /ColSpan 2 >>";
    const TALL: &str = "/A << /O /Table /RowSpan 2 >>";
    const TALLER: &str = "/A [<< /O /Layout >> 0 << /O /Table /RowSpan 3 >> 0]";
    type Rows<'a> = &'a [&'a [&'a str]];
    let regular: [Rows<'_>; 6] = [
        &[&[ONE, ONE], &[ONE, ONE]],
        &[&[ONE, ONE], &[WIDE]],
        &[&[ONE, ONE], &["/C /wide"]],
        &[&[TALL, ONE], &[ONE]],
        &[&[ONE, TALL, ONE], &[ONE, ONE]],
        &[&[TALL, TALL]],
    ];
    for rows in regular {
        let (passed, message) = table_check(&table_pdf(&[("", rows)]));
        assert!(passed, "{rows:?}: {message}");
    }
    let irregular: [(Rows<'_>, &str); 10] = [
        (&[&[ONE, ONE], &[ONE]], "row 2 spans 1 column(s) and not 2"),
        (&[&[ONE], &[ONE, ONE]], "row 2 spans 2 column(s) and not 1"),
        (&[&[ONE, ONE], &[]], "row 2 spans 0 column(s) and not 2"),
        (&[&[TALL, TALL], &[]], "row 2 spans 0 column(s) and not 2"),
        (
            &[&[ONE, ONE], &["/A << /ColSpan 2 >>"]],
            "row 2 spans 1 column(s) and not 2",
        ),
        (
            &[&[ONE, ONE], &["/A << /O /Table /ColSpan 2.0 >>"]],
            "row 2 spans 1 column(s) and not 2",
        ),
        (
            &[&[ONE, ONE], &["/A << /O /Table /ColSpan -2 >>", ONE]],
            "row 2 spans 1 column(s) and not 2",
        ),
        (
            &[&[ONE, ONE, TALL], &[ONE]],
            "row 2 spans 2 column(s) and not 3",
        ),
        (
            &[&[ONE, TALL, ONE], &[WIDE]],
            "row 2 has cells that intersect",
        ),
        (
            &[&[TALLER, ONE], &[ONE]],
            "has a cell that spans rows after the last row",
        ),
    ];
    for (rows, issue) in irregular {
        let (passed, message) = table_check(&table_pdf(&[("", rows)]));
        assert!(!passed && message.contains(issue), "{rows:?}: {message}");
    }
    let head: Rows<'_> = &[&[TALL, ONE]];
    let groups = |body| table_check(&table_pdf(&[("THead", head), ("TBody", body)])).0;
    assert!(groups(&[&[ONE]]), "a cell can span rows of the next group");
    assert!(!groups(&[&[ONE, ONE]]));
}
