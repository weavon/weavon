use super::*;

type Cells = Vec<(locator::Cell, String)>;

/// Returns the name of each worksheet and its cells that show text, in row
/// order. The text of a cell is the text that the reader gives.
///
/// A cell outside the rows and columns of [`locator::Cell`] has no address,
/// so the result does not hold it.
///
/// # Errors
///
/// Returns an error for an invalid XLSX archive, and for XML or text over
/// the limits of `context`, or after its deadline.
pub fn sheet_cells(bytes: &[u8], context: &Context) -> weavon_core::Result<Vec<(String, Cells)>> {
    sheet_cells_inner(bytes, context).map_err(Into::into)
}

fn sheet_cells_inner(bytes: &[u8], context: &Context) -> Result<Vec<(String, Cells)>> {
    let mut book = Book::open(bytes, context)?;
    let mut sheets = Vec::new();
    for SheetRef { name, rel_id, .. } in std::mem::take(&mut book.sheets) {
        context.check_deadline()?;
        let path = book.sheet_path(rel_id.as_deref())?;
        let xml = book.package.xml(&path)?;
        let mut cells = Vec::new();
        if let Some(data) = xml.root.child(&book.ns, "sheetData") {
            for ((row, col), cell) in occupied_cells(data, &book.ns) {
                let place = u32::try_from(row)
                    .ok()
                    .and_then(locator::RowNo::new)
                    .zip(u16::try_from(col).ok().and_then(locator::ColNo::new));
                let text = weavon_core::shared::stringify(&book.cell_inlines(cell)?);
                let text = text.trim();
                if let Some((row, col)) = place.filter(|_| !text.is_empty()) {
                    cells.push((locator::Cell { col, row }, text.to_owned()));
                }
            }
        }
        sheets.push((name, cells));
    }
    Ok(sheets)
}

pub(super) struct SheetRef {
    pub(super) name: String,
    pub(super) rel_id: Option<String>,
    pub(super) hidden: bool,
}

pub(super) struct Book<'a> {
    pub(super) package: Package<'a>,
    workbook: String,
    pub(super) ns: String,
    date1904: bool,
    pub(super) native: bool,
    strings: Vec<SharedText>,
    styles: Vec<Font>,
    rels: RelIndex,
    pub(super) sheets: Vec<SheetRef>,
    pub(super) remaining_text: u64,
    pub(super) scene: Option<SceneFill>,
}

impl<'a> Book<'a> {
    pub(super) fn open(bytes: &'a [u8], context: &Context) -> Result<Self> {
        let mut package = Package::open(bytes, context, "XLSX")?;
        let root = package.relationships("")?;
        let workbook = match root.iter().find(|rel| rel_kind(rel, "officeDocument")) {
            Some(rel) => target(&package, "", rel)?,
            None => "xl/workbook.xml".into(),
        };
        let doc = package.xml(&workbook)?;
        let ns = doc.root.name.ns.as_deref().unwrap_or_default();
        let date1904 = doc
            .root
            .child(ns, "workbookPr")
            .and_then(|pr| pr.attr_unqualified("date1904"))
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let rels = package.relationships(&workbook)?;
        let mut strings = Vec::new();
        let mut styles = Vec::new();
        let capture = context.capture_scene();
        let (mut strings_part, mut styles_part, mut theme) = (None, None, None);
        for rel in &rels {
            if rel_kind(rel, "sharedStrings") {
                let path = target(&package, &workbook, rel)?;
                let xml = package.xml(&path)?;
                strings = xml
                    .root
                    .children_ns(ns, "si")
                    .map(|element| {
                        SharedText::from_item(element, ns, context.compat_mode().is_native())
                    })
                    .collect();
                strings_part = capture.then_some(xml);
            } else if rel_kind(rel, "styles") {
                let path = target(&package, &workbook, rel)?;
                let xml = package.xml(&path)?;
                styles = font_styles(&xml.root, ns);
                styles_part = capture.then_some(xml);
            } else if capture && rel_kind(rel, "theme") {
                theme = target(&package, &workbook, rel)
                    .and_then(|path| package.xml(&path))
                    .ok();
            }
        }
        let scene = capture.then(|| {
            let parts = Parts {
                workbook: &doc.root,
                strings: strings_part.as_ref().map(|part| &part.root),
                styles: styles_part,
                theme: theme.as_ref().map(|part| &part.root),
                ns,
                date1904,
            };
            SceneFill::new(parts, context.conversion_limits().max_xml_memory)
        });
        let sheets = doc
            .root
            .child(ns, "sheets")
            .into_iter()
            .flat_map(|sheets| sheets.children_ns(ns, "sheet"))
            .map(|sheet| SheetRef {
                name: sheet
                    .attr_unqualified("name")
                    .unwrap_or_default()
                    .to_owned(),
                rel_id: rel_attr(sheet, "id").map(str::to_owned),
                hidden: matches!(
                    sheet.attr_unqualified("state"),
                    Some("hidden" | "veryHidden")
                ),
            })
            .collect();
        let remaining_text = context
            .limits
            .max_input_size
            .min(package.xml_budget.limits.max_dom_bytes as u64)
            .min((bytes.len() as u64).saturating_mul(256));
        Ok(Book {
            ns: ns.to_owned(),
            date1904,
            native: context.compat_mode().is_native(),
            strings,
            styles,
            rels: rel_index(rels),
            sheets,
            scene: scene.and_then(std::result::Result::ok),
            remaining_text,
            workbook,
            package,
        })
    }

    pub(super) fn sheet_path(&self, id: Option<&str>) -> Result<String> {
        let rel = id
            .and_then(|id| self.rels.get(id))
            .ok_or_else(|| self.package.error("Missing sheet relationship"))?;
        target(&self.package, &self.workbook, rel)
    }

    pub(super) fn font(&self, cell: &XmlElement) -> Option<Font> {
        index(cell, "s").and_then(|id| self.styles.get(id)).copied()
    }

    pub(super) fn cell_inlines(&mut self, cell: &XmlElement) -> Result<Vec<Inline>> {
        let value = cell
            .child(&self.ns, "v")
            .map(XmlElement::text)
            .unwrap_or_default();
        Ok(match cell.attr_unqualified("t") {
            Some("inlineStr") => inline_string(
                &self.package,
                cell,
                &self.ns,
                &mut self.remaining_text,
                self.native,
            )?,
            Some("b") => bool_inlines(&value),
            None | Some("n") => {
                let num_fmt = self.font(cell).map_or(NumFmtKind::General, |s| s.num_fmt);
                if let Some(number) = read_double(&value) {
                    if let Some(formatted) =
                        format_excel_styled_number(number, num_fmt, self.date1904, self.native)
                    {
                        text_inlines(&formatted)
                    } else {
                        vec![Inline::Str(weavon_core::shared::text_owned(
                            format_excel_general(number),
                        ))]
                    }
                } else {
                    text_inlines(&value)
                }
            }
            _ => read_value(
                &self.package,
                cell,
                &value,
                &self.strings,
                &mut self.remaining_text,
                true,
                self.native,
            )?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{S, build_workbook};
    use super::*;

    #[test]
    fn each_cell_with_text_keeps_its_place() {
        let sheet = format!(
            r#"<worksheet xmlns="{S}"><dimension ref="A1:A1"/><sheetData>
<row r="9"><c r="AB9" t="b"><v>1</v></c><c r="C9"><v>2.50</v></c><c r="D9"/></row>
<row r="3"><c r="C3" t="str"><v> First  line </v></c><c r="C3" t="str"><v>Last one</v></c><c r="D3" t="str"><v> </v></c></row>
<row r="1048577"><c r="A1048577"><v>1</v></c></row><row r="4"><c r="XFE4"><v>1</v></c><c r="XFD4"><v>7</v></c></row>
</sheetData></worksheet>"#
        );
        let sheets = sheet_cells(&build_workbook(&sheet), &Context::pure()).unwrap();
        let [(name, cells)] = sheets.as_slice() else {
            panic!("the workbook has one sheet");
        };
        let shown: Vec<String> = cells
            .iter()
            .map(|(cell, text)| format!("{},{} {text}", cell.row.get(), cell.col.get()))
            .collect();
        assert_eq!(name, "Sheet1");
        assert_eq!(shown, ["3,3 Last one", "4,16384 7", "9,3 2.5", "9,28 TRUE"]);
    }
}
