use super::calc::{
    CalcBook, CalcCell, CalcValue, DepRect, XLSX_FORMULA_UNCACHED_CODE, format_a1,
    format_calc_number, parse_error_code, uncached_warning,
};
use super::cells::FormulaKind;
use super::inspect::{
    SharedMasters, collect_shared_masters, decode_typed_value, parse_range_coords,
    resolve_formula_text,
};
use super::*;
use crate::gather::Gather as _;
use weavon_core::Diagnostic;

const MAX_UNCACHED_WARNINGS: usize = 32;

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

#[cold]
#[inline(never)]
fn sheet_cells_inner(bytes: &[u8], context: &Context) -> Result<Vec<(String, Cells)>> {
    let mut book = Book::open(bytes, context)?;
    book.load(true, TextForm::native(book.native))?;
    let mut sheets = Vec::new();
    for sheet_idx in 0..book.sheets.len() {
        context.check_deadline()?;
        let name = book.sheets[sheet_idx].name.clone();
        let rel_id = book.sheets[sheet_idx].rel_id.clone();
        let path = book.sheet_path(rel_id.as_deref())?;
        let part = book.package.read(&path)?;
        let (_, found) = read_sheet(&book, &part, false)?;
        let mut cells = Vec::new();
        if let Some(mut found) = found {
            sort_keep_last(&mut found, |cell| cell.place);
            if book.native {
                let mut sink = Vec::new();
                book.resolve_sheet_formulas(sheet_idx, &name, &mut found, &mut sink)?;
            }
            for cell in &found {
                let (row, col) = cell.place;
                let place = u32::try_from(row)
                    .ok()
                    .and_then(locator::RowNo::new)
                    .zip(u16::try_from(col).ok().and_then(locator::ColNo::new));
                let text = weavon_core::shared::stringify(&book.formatted_inlines(cell)?);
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
    pub(super) document: PartXml,
    pub(super) ns: String,
    date1904: bool,
    pub(super) full_calc_on_load: bool,
    pub(super) native: bool,
    pub(super) strings: Vec<SharedText>,
    styles: Vec<Font>,
    parts: Vec<Relationship>,
    rels: RelIndex,
    pub(super) sheets: Vec<SheetRef>,
    pub(super) remaining_text: u64,
}

impl<'a> Book<'a> {
    pub(super) fn open(bytes: &'a [u8], context: &Context) -> Result<Self> {
        Self::from_package(
            Package::open(bytes, context, "XLSX")?,
            bytes.len() as u64,
            context,
        )
    }

    #[cold]
    #[inline(never)]
    pub(super) fn from_package(
        mut package: Package<'a>,
        size: u64,
        context: &Context,
    ) -> Result<Self> {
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
        let full_calc_on_load = doc
            .root
            .child(ns, "calcPr")
            .and_then(|pr| pr.attr_unqualified("fullCalcOnLoad"))
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let parts = package.relationships(&workbook)?;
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
            .gather();
        let remaining_text = context
            .limits
            .max_input_size
            .min(package.xml_budget.limits.max_dom_bytes as u64)
            .min(size.saturating_mul(256));
        Ok(Book {
            ns: ns.to_owned(),
            date1904,
            full_calc_on_load,
            native: context.compat_mode().is_native(),
            strings: Vec::new(),
            styles: Vec::new(),
            rels: rel_index(parts.clone()),
            parts,
            sheets,
            remaining_text,
            workbook,
            package,
            document: doc,
        })
    }

    pub(super) fn load(&mut self, styles: bool, form: TextForm) -> Result<()> {
        self.load_parts(styles, form, false).map(drop)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn load_scene(
        &mut self,
        form: TextForm,
        max_bytes: u64,
    ) -> Result<Option<SceneFill>> {
        let (strings, styles) = self.load_parts(true, form, true)?;
        let theme = self.parts.iter().rfind(|rel| rel_kind(rel, "theme"));
        let theme = theme.and_then(|rel| {
            let path = target(&self.package, &self.workbook, rel).ok()?;
            self.package.xml(&path).ok()
        });
        let parts = Parts {
            workbook: &self.document.root,
            strings: strings.as_ref().map(|part| &part.root),
            styles,
            theme: theme.as_ref().map(|part| &part.root),
            ns: &self.ns,
            date1904: self.date1904,
        };
        Ok(SceneFill::new(parts, max_bytes).ok())
    }

    #[cold]
    #[inline(never)]
    fn load_parts(
        &mut self,
        styles: bool,
        form: TextForm,
        keep_trees: bool,
    ) -> Result<(Option<PartXml>, Option<PartXml>)> {
        let (mut strings_part, mut styles_part) = (None, None);
        for rel in &self.parts {
            let shared = rel_kind(rel, "sharedStrings");
            if !(shared || styles && rel_kind(rel, "styles")) {
                continue;
            }
            let path = target(&self.package, &self.workbook, rel)?;
            let part = self.package.read(&path)?;
            if shared {
                let (xml, strings) =
                    read_strings(&self.package, &part, &self.ns, keep_trees, |item| {
                        SharedText::from_item(&item, form)
                    })?;
                self.strings = strings;
                strings_part = Some(xml);
            } else {
                let xml = self.package.parse(&part)?;
                self.styles = font_styles(&xml.root, &self.ns);
                styles_part = Some(xml);
            }
        }
        Ok((strings_part, styles_part))
    }

    pub(super) fn sheet_path(&self, id: Option<&str>) -> Result<String> {
        let rel = id
            .and_then(|id| self.rels.get(id))
            .ok_or_else(|| self.package.error(xml!("Missing sheet relationship")))?;
        target(&self.package, &self.workbook, rel)
    }

    fn font(&self, cell: &SheetCell<'_>) -> Font {
        cell.style
            .and_then(|id| self.styles.get(id))
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn styled(&self, cell: &SheetCell<'_>, mut inlines: Vec<Inline>) -> Vec<Inline> {
        let font = self.font(cell);
        if font.bold {
            inlines = vec![Inline::Strong(inlines)];
        }
        if font.italic {
            inlines = vec![Inline::Emph(inlines)];
        }
        inlines
    }

    #[cold]
    #[inline(never)]
    pub(super) fn formatted_inlines(&mut self, cell: &SheetCell<'_>) -> Result<Vec<Inline>> {
        if cell.kind != CellKind::Number {
            return self.unformatted_inlines(cell, self.native);
        }
        let num_fmt = self.font(cell).num_fmt;
        if num_fmt == NumFmtKind::General && is_shortest_decimal(&cell.value) {
            return Ok(text_inlines(&cell.value));
        }
        let Some(number) = read_double(&cell.value) else {
            return Ok(text_inlines(&cell.value));
        };
        Ok(
            match format_excel_styled_number(number, num_fmt, self.date1904, self.native) {
                Some(formatted) => text_inlines(&formatted),
                None => vec![Inline::Str(weavon_core::shared::text_owned(
                    format_excel_general(number),
                ))],
            },
        )
    }

    #[cold]
    #[inline(never)]
    pub(super) fn unformatted_inlines(
        &mut self,
        cell: &SheetCell<'_>,
        native: bool,
    ) -> Result<Vec<Inline>> {
        Ok(match cell.kind {
            CellKind::Inline => match &cell.item {
                Some(item) => {
                    let text = SharedText::from_item(item, TextForm::native(native));
                    self.charge(text.bytes, xml!("Cell text exceeds the output limit"))?;
                    text.inlines(native)
                }
                None => Vec::new(),
            },
            CellKind::Shared => match lookup_shared_string(&cell.value, &self.strings) {
                Some(shared) => {
                    let (inlines, bytes) = (shared.inlines(native), shared.bytes);
                    self.charge(bytes, xml!("Shared strings exceed the output limit"))?;
                    inlines
                }
                None => Vec::new(),
            },
            CellKind::Bool => match parse_excel_bool(&cell.value) {
                Some(value) => vec![Inline::Str(weavon_core::shared::text_from(if value {
                    "TRUE"
                } else {
                    "FALSE"
                }))],
                None => text_inlines(&cell.value),
            },
            CellKind::Formula => cell_text_inlines(&cell.value, native),
            CellKind::Number | CellKind::Error | CellKind::Other => {
                match shown_double(&cell.value) {
                    Some(number) => vec![Inline::Str(weavon_core::shared::text_owned(number))],
                    None => cell_text_inlines(&cell.value, native),
                }
            }
        })
    }

    pub(super) fn charge(&mut self, bytes: u64, message: &str) -> Result<()> {
        self.remaining_text = self
            .remaining_text
            .checked_sub(bytes)
            .ok_or_else(|| self.package.error(message))?;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn resolve_sheet_formulas(
        &mut self,
        sheet_idx: usize,
        sheet_name: &str,
        cells: &mut [SheetCell<'_>],
        warnings: &mut Vec<Diagnostic>,
    ) -> Result<()> {
        let needs_eval = cells
            .iter()
            .any(|cell| cell.formula.is_some() && (!cell.has_value || self.full_calc_on_load));
        if !needs_eval {
            return Ok(());
        }
        let shared_masters = collect_shared_masters(cells);
        let has_cross_sheet = cells.iter().any(|cell| {
            cell.formula.as_ref().is_some_and(|f| {
                resolve_formula_text(cell, f, &shared_masters)
                    .is_some_and(|text| text.contains('!'))
            })
        });
        let sheet_names: Vec<String> = self.sheets.iter().map(|s| s.name.clone()).gather();
        let mut calc = CalcBook::new(sheet_names);
        self.populate_calc_sheet(&mut calc, sheet_idx, cells, &shared_masters);
        if has_cross_sheet {
            for other_idx in 0..self.sheets.len() {
                if other_idx == sheet_idx {
                    continue;
                }
                let rel_id = self.sheets[other_idx].rel_id.clone();
                if let Ok(path) = self.sheet_path(rel_id.as_deref())
                    && let Ok(part) = self.package.read(&path)
                    && let Ok((_, Some(mut other_cells))) = read_sheet(self, &part, false)
                {
                    sort_keep_last(&mut other_cells, |cell| cell.place);
                    let other_masters = collect_shared_masters(&other_cells);
                    self.populate_calc_sheet(&mut calc, other_idx, &other_cells, &other_masters);
                }
            }
        }
        let mut extra_warnings = 0usize;
        for cell in cells.iter_mut() {
            let Some(formula) = &cell.formula else {
                continue;
            };
            let resolved_formula = resolve_formula_text(cell, formula, &shared_masters);
            let display_formula = resolved_formula
                .as_deref()
                .map_or("", |f| f.strip_prefix('=').unwrap_or(f));
            let coord = format_a1(cell.place.0, cell.place.1);
            if !cell.has_value {
                match calc.evaluate_cell(sheet_idx, cell.place.0, cell.place.1) {
                    Some(evaluated) => {
                        let summary = evaluated.as_text().unwrap_or_else(|e| e.to_owned());
                        apply_calc_value(cell, evaluated);
                        push_uncached_warning(
                            warnings,
                            &mut extra_warnings,
                            sheet_name,
                            &coord,
                            display_formula,
                            &weavon_data::concat2(
                                xml!("with no cached result; evaluated to "),
                                &summary,
                            ),
                        );
                    }
                    None => {
                        let marker = if display_formula.is_empty() {
                            "[uncached formula]".to_owned()
                        } else {
                            weavon_data::concat3("[uncached: =", display_formula, "]")
                        };
                        cell.kind = CellKind::Formula;
                        cell.value = std::borrow::Cow::Owned(marker);
                        cell.has_value = true;
                        push_uncached_warning(
                            warnings,
                            &mut extra_warnings,
                            sheet_name,
                            &coord,
                            display_formula,
                            xml!("with no cached result and could not be recalculated"),
                        );
                    }
                }
            } else if self.full_calc_on_load
                && let Some(evaluated) = calc.evaluate_cell(sheet_idx, cell.place.0, cell.place.1)
            {
                let cached = sheet_cell_to_calc_value(self, cell);
                if !evaluated.matches_cached(&cached) {
                    let summary = evaluated.as_text().unwrap_or_else(|e| e.to_owned());
                    apply_calc_value(cell, evaluated);
                    push_uncached_warning(
                        warnings,
                        &mut extra_warnings,
                        sheet_name,
                        &coord,
                        display_formula,
                        &weavon_data::concat2(
                            xml!("has stale cached result; evaluated to "),
                            &summary,
                        ),
                    );
                }
            }
        }
        if extra_warnings > 0 {
            warnings.push(Diagnostic::warning(
                XLSX_FORMULA_UNCACHED_CODE,
                say!(
                    "Worksheet '{}' has {} additional uncached or stale formula cells",
                    sheet_name,
                    extra_warnings
                ),
            ));
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn populate_calc_sheet(
        &self,
        calc: &mut CalcBook,
        sheet_idx: usize,
        cells: &[SheetCell<'_>],
        shared_masters: &SharedMasters,
    ) {
        for cell in cells {
            let value = sheet_cell_to_calc_value(self, cell);
            let (formula, unsupported_formula) = match &cell.formula {
                Some(f) if matches!(f.kind, FormulaKind::Array | FormulaKind::DataTable) => {
                    if let Some((r1, c1, r2, c2)) =
                        f.range_ref.as_deref().and_then(parse_range_coords)
                    {
                        calc.add_unavailable_range(DepRect::new(sheet_idx, r1, c1, r2, c2));
                    }
                    (None, true)
                }
                Some(f) => match resolve_formula_text(cell, f, shared_masters) {
                    Some(text) if !text.is_empty() => (Some(text), false),
                    _ => (None, true),
                },
                None => (None, false),
            };
            calc.insert(
                sheet_idx,
                cell.place.0,
                cell.place.1,
                CalcCell::new(formula, unsupported_formula, value),
            );
        }
    }
}

#[cold]
#[inline(never)]
fn push_uncached_warning(
    warnings: &mut Vec<Diagnostic>,
    extra: &mut usize,
    sheet: &str,
    coord: &str,
    formula: &str,
    detail: &str,
) {
    if warnings.len() < MAX_UNCACHED_WARNINGS {
        warnings.push(uncached_warning(sheet, coord, formula, detail));
    } else {
        *extra += 1;
    }
}

#[cold]
#[inline(never)]
fn sheet_cell_to_calc_value(book: &Book<'_>, cell: &SheetCell<'_>) -> CalcValue {
    if !cell.has_value && cell.kind != CellKind::Inline {
        return CalcValue::Empty;
    }
    match decode_typed_value(book, cell) {
        SheetValue::Empty => CalcValue::Empty,
        SheetValue::Bool(b) => CalcValue::Bool(b),
        SheetValue::Number(n) => read_double(&n).map_or(CalcValue::Text(n), CalcValue::Number),
        SheetValue::String(s) => CalcValue::Text(s),
        SheetValue::Error(e) => CalcValue::Error(parse_error_code(e.trim()).unwrap_or("#VALUE!")),
    }
}

#[cold]
#[inline(never)]
fn apply_calc_value(cell: &mut SheetCell<'_>, value: CalcValue) {
    cell.has_value = true;
    cell.item = None;
    match value {
        CalcValue::Empty => {
            cell.kind = CellKind::Number;
            cell.value = std::borrow::Cow::Borrowed("0");
        }
        CalcValue::Number(n) => {
            cell.kind = CellKind::Number;
            cell.value = std::borrow::Cow::Owned(format_calc_number(n));
        }
        CalcValue::Bool(b) => {
            cell.kind = CellKind::Bool;
            cell.value = std::borrow::Cow::Borrowed(if b { "1" } else { "0" });
        }
        CalcValue::Text(s) => {
            cell.kind = CellKind::Formula;
            cell.value = std::borrow::Cow::Owned(s);
        }
        CalcValue::Error(e) => {
            cell.kind = CellKind::Error;
            cell.value = std::borrow::Cow::Borrowed(e);
        }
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
