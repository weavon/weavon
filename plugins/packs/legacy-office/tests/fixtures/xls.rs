use super::{MIN_STREAM, cfb, le16, le32, utf16};

pub(crate) const FORMULA: u16 = 0x0006;
pub(crate) const EOF: u16 = 0x000A;
pub(crate) const DATE_1904: u16 = 0x0022;
pub(crate) const FILE_PASS: u16 = 0x002F;
pub(crate) const CONTINUE: u16 = 0x003C;
const BOUND_SHEET: u16 = 0x0085;
const MUL_RK: u16 = 0x00BD;
const XF: u16 = 0x00E0;
const MERGE_CELLS: u16 = 0x00E5;
pub(crate) const SST: u16 = 0x00FC;
const LABEL_SST: u16 = 0x00FD;
const NUMBER: u16 = 0x0203;
const LABEL: u16 = 0x0204;
const BOOL_ERR: u16 = 0x0205;
const STRING: u16 = 0x0207;
const RK: u16 = 0x027E;
const FORMAT: u16 = 0x041E;
const BOF: u16 = 0x0809;

pub(crate) const WORKSHEET: u8 = 0;
pub(crate) const CHART: u8 = 2;

pub(crate) fn record(kind: u16, body: &[u8]) -> Vec<u8> {
    let mut record = le16(&[kind, body.len() as u16]);
    record.extend_from_slice(body);
    record
}

pub(crate) fn bof(version: u16, kind: u16) -> Vec<u8> {
    record(BOF, &le16(&[version, kind, 0, 0, 0, 0, 0, 0]))
}

fn characters(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let narrow: Option<Vec<u8>> = units.iter().map(|&unit| u8::try_from(unit).ok()).collect();
    match narrow {
        Some(bytes) => [vec![0], bytes].concat(),
        None => [vec![1], utf16(text)].concat(),
    }
}

/// An `XLUnicodeString`.
pub(crate) fn unicode(text: &str) -> Vec<u8> {
    let mut bytes = le16(&[text.encode_utf16().count() as u16]);
    bytes.extend(characters(text));
    bytes
}

/// An `XLUnicodeRichExtendedString` with one format run and with phonetic
/// text of `phonetic` bytes.
pub(crate) fn rich(text: &str, phonetic: usize) -> Vec<u8> {
    let characters = characters(text);
    let mut bytes = le16(&[text.encode_utf16().count() as u16]);
    bytes.push(characters.first().copied().unwrap_or_default() | 0x0C);
    bytes.extend(le16(&[1]));
    bytes.extend(le32(&[phonetic as u32]));
    bytes.extend(characters.into_iter().skip(1));
    bytes.extend(le16(&[0, 1]));
    bytes.extend(vec![0xEE; phonetic]);
    bytes
}

pub(crate) fn sst_head(count: u32) -> Vec<u8> {
    le32(&[count, count])
}

pub(crate) fn sst(strings: &[&str]) -> Vec<u8> {
    let mut body = sst_head(strings.len() as u32);
    body.extend(strings.iter().flat_map(|text| unicode(text)));
    long_record(SST, &body)
}

pub(crate) fn long_record(kind: u16, body: &[u8]) -> Vec<u8> {
    const MAX_BODY: usize = 8224;
    let mut parts = body.chunks(MAX_BODY);
    let mut records = record(kind, parts.next().unwrap_or_default());
    for part in parts {
        records.extend(record(CONTINUE, part));
    }
    records
}

pub(crate) fn format(id: u16, code: &str) -> Vec<u8> {
    record(FORMAT, &[le16(&[id]), unicode(code)].concat())
}

pub(crate) fn xf(format: u16) -> Vec<u8> {
    let mut body = le16(&[0, format]);
    body.resize(20, 0);
    record(XF, &body)
}

fn cell(kind: u16, row: u16, column: u16, xf: u16, value: &[u8]) -> Vec<u8> {
    record(kind, &[&le16(&[row, column, xf])[..], value].concat())
}

pub(crate) fn number(row: u16, column: u16, xf: u16, number: f64) -> Vec<u8> {
    cell(NUMBER, row, column, xf, &number.to_le_bytes())
}

pub(crate) fn rk(row: u16, column: u16, rk: u32) -> Vec<u8> {
    cell(RK, row, column, 0, &le32(&[rk]))
}

pub(crate) fn rk_integer(number: i32, is_hundredths: bool) -> u32 {
    (number << 2).cast_unsigned() | 2 | u32::from(is_hundredths)
}

pub(crate) fn mul_rk(row: u16, column: u16, values: &[u32]) -> Vec<u8> {
    let mut body = le16(&[row, column]);
    for &value in values {
        body.extend(le16(&[0]));
        body.extend(le32(&[value]));
    }
    body.extend(le16(&[column + values.len() as u16 - 1]));
    record(MUL_RK, &body)
}

pub(crate) fn shared(row: u16, column: u16, string: u32) -> Vec<u8> {
    cell(LABEL_SST, row, column, 0, &le32(&[string]))
}

pub(crate) fn label(row: u16, column: u16, text: &str) -> Vec<u8> {
    cell(LABEL, row, column, 0, &unicode(text))
}

pub(crate) fn bool_or_error(row: u16, column: u16, value: u8, is_error: bool) -> Vec<u8> {
    cell(BOOL_ERR, row, column, 0, &[value, is_error.into()])
}

pub(crate) fn formula(row: u16, column: u16, value: [u8; 8]) -> Vec<u8> {
    let mut rest = value.to_vec();
    rest.extend([0; 10]);
    cell(FORMULA, row, column, 0, &rest)
}

pub(crate) fn string(text: &str) -> Vec<u8> {
    record(STRING, &unicode(text))
}

pub(crate) fn merges(ranges: &[[u16; 4]]) -> Vec<u8> {
    let mut body = le16(&[ranges.len() as u16]);
    body.extend(ranges.iter().flat_map(|range| le16(range)));
    record(MERGE_CELLS, &body)
}

pub(crate) fn stream(globals: &[Vec<u8>], sheets: &[(&str, u8, Vec<Vec<u8>>)]) -> Vec<u8> {
    const BIFF8: u16 = 0x0600;
    let globals = globals.concat();
    let names: Vec<Vec<u8>> = sheets
        .iter()
        .map(|(name, _, _)| {
            let count = name.encode_utf16().count() as u8;
            [vec![count], characters(name)].concat()
        })
        .collect();
    const OTHER: u16 = 0x0FFF;
    let head = [bof(BIFF8, 0x0005), record(OTHER, &[0; MIN_STREAM])].concat();
    let entries: usize = names.iter().map(|name| 4 + 6 + name.len()).sum();
    let mut offset = head.len() + globals.len() + entries + 4;
    let mut stream = [head, globals].concat();
    let mut bodies = Vec::new();
    for ((_, kind, records), name) in sheets.iter().zip(names) {
        let sheet_type = if *kind == CHART { 0x0020 } else { 0x0010 };
        let body = [bof(BIFF8, sheet_type), records.concat(), record(EOF, &[])].concat();
        let entry = [&le32(&[offset as u32])[..], &[0, *kind], &name].concat();
        stream.extend(record(BOUND_SHEET, &entry));
        offset += body.len();
        bodies.extend(body);
    }
    stream.extend(record(EOF, &[]));
    stream.extend(bodies);
    stream
}

pub(crate) fn xls(stream: Vec<u8>) -> Vec<u8> {
    cfb(&[("Workbook", stream), super::summary()])
}

pub(crate) fn workbook() -> Vec<u8> {
    xls(workbook_stream())
}

pub(crate) fn workbook_stream() -> Vec<u8> {
    let first = [
        sst_head(4),
        unicode("Name"),
        le16(&[7]),
        vec![0],
        b"Caf\xE9 ".to_vec(),
    ]
    .concat();
    let second = [vec![1], utf16("ж€"), rich("rich", 3), rich("日本", 5)].concat();
    let globals = [
        format(164, "[h]:mm:ss"),
        format(165, "\"Day \"dd/mm/yyyy"),
        format(166, "000"),
        format(167, "0.0%"),
        xf(0),
        xf(14),
        xf(22),
        xf(9),
        xf(164),
        xf(165),
        xf(166),
        xf(167),
        record(SST, &first),
        record(CONTINUE, &second),
    ];
    let boolean = [1, 0, 1, 0, 0, 0, 0xFF, 0xFF];
    let error = [2, 0, 0x2A, 0, 0, 0, 0xFF, 0xFF];
    let text = [0, 0, 0, 0, 0, 0, 0xFF, 0xFF];
    let data = vec![
        shared(0, 0, 0),
        label(0, 1, "Value"),
        shared(0, 2, 1),
        shared(1, 0, 2),
        number(1, 1, 0, 1234.5),
        shared(1, 2, 3),
        mul_rk(
            2,
            0,
            &[rk_integer(-7, false), rk_integer(12345, true), 0x3FF0_0000],
        ),
        number(3, 0, 1, 45356.0),
        number(3, 1, 2, 45_356.604_166_666_664),
        number(3, 2, 3, 0.25),
        number(4, 0, 4, 1.5),
        number(4, 1, 5, 45356.0),
        number(4, 2, 6, 7.0),
        bool_or_error(5, 0, 1, false),
        bool_or_error(5, 1, 0x07, true),
        number(5, 2, 7, 0.1234),
        formula(6, 0, 42.0_f64.to_le_bytes()),
        formula(6, 1, text),
        string("computed"),
        formula(6, 2, boolean),
        formula(7, 0, error),
        rk(7, 1, rk_integer(8, false)),
        label(8, 0, "wide"),
        label(9, 0, "tall"),
        label(9, 1, "top"),
        label(10, 1, "bottom"),
        merges(&[[8, 8, 0, 2], [9, 10, 0, 0]]),
    ];
    let sheets = [
        ("Data ж", WORKSHEET, data),
        ("Chart", CHART, Vec::new()),
        ("Empty", WORKSHEET, Vec::new()),
    ];
    stream(&globals, &sheets)
}

pub(crate) const WORKBOOK_OUTLINE: &str = "\
meta author: Ann Example
meta date: 2024-03-05T14:30:00Z
meta keywords: [red; green; blue]
meta title: Résumé
h2#sheet-1: Data ж
th: Name | Value | Café ж€
td: rich | 1234.5 | 日本
td: -7 | 123.45 | 1
td: 2024-03-05 | 2024-03-05 14:30 | 25%
td: 36:00:00 | 2024-03-05 | 007
td: TRUE | #DIV/0! | 12.3%
td: 42 | computed | TRUE
td: #N/A | 8 |
td: wide
td: tall | top |
td: bottom |
h2#sheet-2: Empty";
