use crate::{accepts, find, refusal, support::*};
use weavon_safe_output::GrammarId::{self, *};

const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;

type Parts = Vec<(&'static str, &'static str, Vec<u8>)>;
type Edit = (&'static str, &'static str, &'static str);

fn flat(mut parts: Parts) -> Parts {
    for (name, _, bytes) in &mut parts {
        if !name.ends_with(".ttf") && !name.ends_with(".png") {
            let xml = std::str::from_utf8(bytes).unwrap();
            let rows = xml.split('\n').map(|row| row.trim_start_matches(' '));
            *bytes = rows
                .collect::<Vec<_>>()
                .join("\n")
                .replace(">\n<", "><")
                .into();
        }
    }
    parts
}

fn package(parts: &Parts) -> Vec<Member> {
    let mut types = format!(
        r#"{XML}<Types xmlns="{NS}/package/2006/content-types">
            <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
            <Default Extension="png" ContentType="image/png"/>
            <Default Extension="ttf" ContentType="font/ttf"/>"#
    );
    let mut files = vec![];
    for (name, kind, bytes) in parts {
        if !kind.is_empty() {
            types.push_str(&format!(
                r#"<Override PartName="/{name}" ContentType="{MIME}.{kind}+xml"/>"#
            ));
        }
        files.push(((*name).to_owned(), bytes.clone(), !name.contains(".rels")));
    }
    types.push_str("</Types>");
    let types = types.replace(">\n            <", "><").into_bytes();
    files.insert(0, ("[Content_Types].xml".into(), types, false));
    files
}

fn verdict(g: GrammarId, parts: &Parts) -> bool {
    accepts(g, &zip(&package(parts)))
}

fn check(g: GrammarId, base: &Parts, accepted: &[Edit], rejected: &[Edit]) {
    assert!(verdict(g, base), "the base package must be accepted");
    for (edits, expected) in [(accepted, true), (rejected, false)] {
        for (name, from, to) in edits {
            let mut parts = base.clone();
            let part = parts.iter_mut().find(|p| p.0 == *name).expect(name);
            replace(&mut part.2, from, to);
            assert_eq!(verdict(g, &parts), expected, "{name}: {from} -> {to}");
        }
    }
}

fn theme() -> Vec<u8> {
    let color = |name: &str| format!(r#"<a:{name}><a:srgbClr val="1F497D"/></a:{name}>"#);
    let colors: String = [
        "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5",
        "accent6", "hlink", "folHlink",
    ]
    .map(color)
    .concat();
    let fonts = r#"<a:latin typeface="Aptos"/><a:ea typeface=""/><a:cs typeface=""/>"#;
    let fill = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    format!(
        r#"{XML}<a:theme xmlns:a="{NS}/drawingml/2006/main" name="Plain"><a:themeElements>
            <a:clrScheme name="Plain">{colors}</a:clrScheme><a:fontScheme name="Plain">
            <a:majorFont>{fonts}</a:majorFont><a:minorFont>{fonts}</a:minorFont></a:fontScheme>
            <a:fmtScheme name="Plain"><a:fillStyleLst>{fill}{fill}{fill}</a:fillStyleLst>
            <a:lnStyleLst><a:ln w="6350">{fill}</a:ln></a:lnStyleLst><a:effectStyleLst>
            <a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>
            <a:bgFillStyleLst>{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements>
            </a:theme>"#
    )
    .into_bytes()
}

fn root(main: &str) -> (&'static str, &'static str, Vec<u8>) {
    ("_rels/.rels", "", rels(&[("rId1", "officeDocument", main)]))
}

fn docx() -> Parts {
    let ns = format!(
        r#"xmlns:w="{NS}/wordprocessingml/2006/main" xmlns:r="{R}" xmlns:wp="{NS}/drawingml/2006/wordprocessingDrawing" xmlns:a="{NS}/drawingml/2006/main" xmlns:pic="{NS}/drawingml/2006/picture""#
    );
    let w = format!(r#"xmlns:w="{NS}/wordprocessingml/2006/main""#);
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:keepNext/><w:jc w:val="center"/>
        </w:pPr><w:bookmarkStart w:id="0" w:name="top"/><w:r><w:rPr><w:rStyle w:val="Strong"/>
        <w:b/><w:color w:val="1F497D"/><w:sz w:val="32"/><w:u w:val="single"/></w:rPr>
        <w:t>Title</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p><w:p><w:pPr><w:numPr>
        <w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:hyperlink w:anchor="top">
        <w:r><w:t xml:space="preserve">Back to the </w:t><w:br/><w:t>top</w:t></w:r>
        </w:hyperlink></w:p><w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>
        <w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr>
        <w:tcW w:w="2000" w:type="dxa"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r>
        <w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr><w:tr><w:tc><w:tcPr>
        <w:tcW w:w="2000" w:type="dxa"/><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:tcPr>
        <w:gridSpan w:val="1"/></w:tcPr><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:sectPr><w:headerReference w:type="default" r:id="rId4"/>
        <w:footerReference w:type="default" r:id="rId5"/><w:pgSz w:w="12240" w:h="15840"/>
        <w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>
        </w:sectPr>"#;
    flat(vec![
        root("word/document.xml"),
        (
            "word/document.xml",
            "wordprocessingml.document.main",
            format!("{XML}\r\n<w:document {ns}><w:body>{body}</w:body></w:document>").into_bytes(),
        ),
        (
            "word/_rels/document.xml.rels",
            "",
            rels(&[
                ("rId1", "styles", "styles.xml"),
                ("rId2", "numbering", "numbering.xml"),
                ("rId3", "theme", "theme/theme1.xml"),
                ("rId4", "header", "header1.xml"),
                ("rId5", "footer", "footer1.xml"),
            ]),
        ),
        (
            "word/styles.xml",
            "wordprocessingml.styles",
            format!(
                r#"<w:styles {w}>
                <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
                <w:name w:val="Normal"/></w:style>
                <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/>
                <w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:keepNext/></w:pPr>
                <w:rPr><w:b/></w:rPr></w:style><w:style w:type="character" w:styleId="Strong">
                <w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>
                </w:styles>"#
            )
            .into_bytes(),
        ),
        (
            "word/numbering.xml",
            "wordprocessingml.numbering",
            format!(
                r#"<w:numbering {w}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">
                <w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
                <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/>
                <w:lvlText w:val="%2."/></w:lvl></w:abstractNum><w:num w:numId="1">
                <w:abstractNumId w:val="0"/></w:num></w:numbering>"#
            )
            .into_bytes(),
        ),
        ("word/theme/theme1.xml", "theme", theme()),
        (
            "word/header1.xml",
            "wordprocessingml.header",
            format!("<w:hdr {ns}>{PICTURE}</w:hdr>").into_bytes(),
        ),
        (
            "word/_rels/header1.xml.rels",
            "",
            rels(&[("rId1", "image", "media/image1.png")]),
        ),
        (
            "word/footer1.xml",
            "wordprocessingml.footer",
            format!("<w:ftr {ns}><w:p><w:r><w:t>Page</w:t></w:r></w:p></w:ftr>").into_bytes(),
        ),
        ("word/media/image1.png", "", png()),
    ])
}

#[test]
fn word_structure_and_references() {
    let doc = "word/document.xml";
    let styles = "word/styles.xml";
    check(
        SafeDocxV1,
        &docx(),
        &[
            (doc, "<w:t>Title</w:t>", "<w:t>A &amp; B &lt;C&gt;</w:t>"),
            (doc, "<w:t>Title</w:t>", "<w:t>Título 日本 \u{1f600}</w:t>"),
            (doc, r#"w:val="restart""#, r#"w:val="restart" "#.trim_end()),
            (doc, "<w:vMerge/>", r#"<w:vMerge w:val="continue"/>"#),
            (
                styles,
                r#"<w:next w:val="Normal"/>"#,
                r#"<w:next w:val="Heading1"/>"#,
            ),
            ("word/numbering.xml", r#"w:val="%1.""#, r#"w:val="""#),
            (doc, "\r\n", "\n"),
        ],
        &[
            (doc, r#"w:anchor="top""#, r#"w:anchor="absent""#),
            (doc, r#"<w:bookmarkEnd w:id="0"/>"#, ""),
            (
                doc,
                r#"<w:bookmarkEnd w:id="0"/>"#,
                r#"<w:bookmarkEnd w:id="1"/>"#,
            ),
            (
                doc,
                r#"<w:pStyle w:val="Heading1"/>"#,
                r#"<w:pStyle w:val="Strong"/>"#,
            ),
            (
                doc,
                r#"<w:rStyle w:val="Strong"/>"#,
                r#"<w:rStyle w:val="Normal"/>"#,
            ),
            (doc, r#"<w:numId w:val="1"/>"#, r#"<w:numId w:val="2"/>"#),
            (
                doc,
                r#"<w:keepNext/><w:jc w:val="center"/>"#,
                r#"<w:jc w:val="center"/><w:keepNext/>"#,
            ),
            (
                doc,
                "<w:vMerge/></w:tcPr><w:p/>",
                "<w:vMerge/></w:tcPr><w:p><w:r><w:t>hidden</w:t></w:r></w:p>",
            ),
            (doc, "<w:t>Title</w:t>", "<w:t> Title</w:t>"),
            (doc, "<w:t>Title</w:t>", "<w:t>Ti\u{7f}tle</w:t>"),
            (doc, "<w:t>Title</w:t>", "<w:t>Ti\u{85}tle</w:t>"),
            (doc, "<w:t>Title</w:t>", "<w:t>Ti\u{ffff}tle</w:t>"),
            (doc, "<w:t>Title</w:t>", "<w:t>Title</w:t><w:t/><w:x/>"),
            (doc, r#"w:val="32""#, r#"w:val="032""#),
            (doc, r#"w:val="32""#, r#"w:val="32" w:val="32""#),
            (doc, "<w:body>", "<w:body> "),
            (doc, "</w:document>", "</w:document>\n"),
            (doc, r#"r:id="rId4""#, r#"r:id="rId5""#),
            (doc, "\r\n", "\r"),
            (
                styles,
                r#"<w:basedOn w:val="Normal"/>"#,
                r#"<w:basedOn w:val="Heading1"/>"#,
            ),
            (styles, r#"w:styleId="Heading1""#, r#"w:styleId="Normal""#),
            (
                styles,
                r#"<w:basedOn w:val="Normal"/>"#,
                r#"<w:basedOn w:val="Strong"/>"#,
            ),
            ("word/numbering.xml", r#"w:ilvl="1""#, r#"w:ilvl="0""#),
            (
                "word/numbering.xml",
                r#"<w:abstractNumId w:val="0"/>"#,
                r#"<w:abstractNumId w:val="1"/>"#,
            ),
            ("word/header1.xml", r#"r:embed="rId1""#, r#"r:embed="rId2""#),
            (
                "word/_rels/header1.xml.rels",
                "media/image1.png",
                "../word/media/image1.png ",
            ),
            ("word/_rels/document.xml.rels", "styles.xml", "./styles.xml"),
        ],
    );
}

#[test]
fn word_relationship_ownership() {
    let base = docx();
    let without = |name: &str| {
        base.iter()
            .filter(|p| p.0 != name)
            .cloned()
            .collect::<Parts>()
    };
    assert!(!verdict(SafeDocxV1, &without("word/media/image1.png")));
    assert!(!verdict(
        SafeDocxV1,
        &without("word/_rels/header1.xml.rels")
    ));
    assert!(!verdict(SafeDocxV1, &without("word/theme/theme1.xml")));
    let rel = "word/_rels/document.xml.rels";
    check(
        SafeDocxV1,
        &base,
        &[
            (rel, "rId3", "theme"),
            (
                rel,
                r#"Target="theme/"#,
                r#"TargetMode="Internal" Target="theme/"#,
            ),
        ],
        &[
            (rel, "relationships/theme", "relationships/image"),
            (
                rel,
                r#"Target="theme/"#,
                r#"TargetMode="External" Target="theme/"#,
            ),
            (rel, "rId3", "rId2"),
            (rel, "</Relationships>", OWNED_TWICE),
        ],
    );
}

const OWNED_TWICE: &str = r#"<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>
    </Relationships>"#;

fn xlsx() -> Parts {
    let ns = format!(r#"xmlns="{NS}/spreadsheetml/2006/main" xmlns:r="{R}""#);
    let sheet = r#"<dimension ref="A1:C4"/><cols>
        <col min="1" max="1" width="12.5" customWidth="1"/><col min="2" max="3" width="9"/>
        </cols><sheetData><row r="1" ht="20" customHeight="1"><c r="A1" t="s"><v>0</v></c>
        <c r="B1" s="1"><v>-12.5</v></c><c r="C1" t="b"><v>1</v></c></row><row r="3">
        <c r="A3" t="inlineStr"><is><t>inline</t></is></c><c r="B3"><f>6*7</f><v>42</v></c>
        </row><row r="4"><c r="A4" t="s"><v>1</v></c><c r="B4"/></row></sheetData>
        <mergeCells count="1"><mergeCell ref="B4:C4"/></mergeCells><drawing r:id="rId1"/>"#;
    flat(vec![
        root("xl/workbook.xml"),
        (
            "xl/workbook.xml",
            "spreadsheetml.sheet.main",
            format!(r#"{XML}<workbook {ns}><sheets><sheet name="Data" sheetId="1" r:id="rId1"/>
                <sheet name="More" sheetId="2" r:id="rId2"/></sheets>
                </workbook>"#).into_bytes(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "",
            rels(&[
                ("rId1", "worksheet", "worksheets/sheet1.xml"),
                ("rId2", "worksheet", "worksheets/sheet2.xml"),
                ("rId3", "styles", "styles.xml"),
                ("rId4", "sharedStrings", "sharedStrings.xml"),
            ]),
        ),
        (
            "xl/worksheets/sheet1.xml",
            "spreadsheetml.worksheet",
            format!("<worksheet {ns}>{sheet}</worksheet>").into_bytes(),
        ),
        (
            "xl/worksheets/sheet2.xml",
            "spreadsheetml.worksheet",
            format!("<worksheet {ns}><sheetData/></worksheet>").into_bytes(),
        ),
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            "",
            rels(&[("rId1", "drawing", "../drawings/drawing1.xml")]),
        ),
        (
            "xl/styles.xml",
            "spreadsheetml.styles",
            format!(r#"<styleSheet {ns}><numFmts count="1">
                <numFmt numFmtId="164" formatCode="yyyy-mm-dd"/></numFmts><fonts count="2">
                <font><sz val="11"/><name val="Aptos"/><family val="2"/></font><font><b/>
                <sz val="11"/><color rgb="FF000000"/><name val="Aptos"/></font></fonts>
                <fills count="2"><fill><patternFill patternType="none"/></fill><fill>
                <patternFill patternType="gray125"/></fill></fills><borders count="1"><border>
                <left/><right/><top/><bottom/><diagonal/></border></borders>
                <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
                </cellStyleXfs><cellXfs count="2">
                <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
                <xf numFmtId="164" fontId="1" fillId="1" borderId="0" xfId="0">
                <alignment horizontal="right"/></xf></cellXfs></styleSheet>"#).into_bytes(),
        ),
        (
            "xl/sharedStrings.xml",
            "spreadsheetml.sharedStrings",
            format!(r#"<sst {ns} uniqueCount="2"><si><t>first</t></si><si><r><rPr><b/></rPr>
                <t>second</t></r></si></sst>"#).into_bytes(),
        ),
        (
            "xl/drawings/drawing1.xml",
            "drawing",
            format!(r#"<xdr:wsDr xmlns:xdr="{NS}/drawingml/2006/spreadsheetDrawing" xmlns:a="{NS}/drawingml/2006/main" xmlns:r="{R}">
                <xdr:twoCellAnchor><xdr:from><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff>
                <xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to>
                <xdr:col>6</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>5</xdr:row>
                <xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:pic><xdr:nvPicPr>
                <xdr:cNvPr id="2" name="Picture 1"/><xdr:cNvPicPr/></xdr:nvPicPr><xdr:blipFill>
                <a:blip r:embed="rId1"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill>
                <xdr:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>
                <xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>"#).into_bytes(),
        ),
        (
            "xl/drawings/_rels/drawing1.xml.rels",
            "",
            rels(&[("rId1", "image", "../media/image1.png")]),
        ),
        ("xl/media/image1.png", "", png()),
    ])
}

#[test]
fn spreadsheet_values_and_references() {
    let sheet = "xl/worksheets/sheet1.xml";
    let styles = "xl/styles.xml";
    check(
        SafeXlsxV1,
        &xlsx(),
        &[
            (sheet, "<v>-12.5</v>", "<v>1.25E-7</v>"),
            (sheet, "<f>6*7</f><v>42</v>", "<f>6-7</f><v>-1</v>"),
            (sheet, r#"ref="B4:C4""#, r#"ref="B4:C9""#),
            (sheet, r#"ref="B4:C4""#, r#"ref="A4:C4""#),
            (sheet, "<v>1</v></c></row><row", "<v>0</v></c></row><row"),
            (
                styles,
                r#"formatCode="yyyy-mm-dd""#,
                r##"formatCode="#,##0.00;-0.0""##,
            ),
            ("xl/workbook.xml", r#"name="More""#, r#"name="日本""#),
        ],
        &[
            (sheet, "<v>-12.5</v>", "<v>-12.50</v>"),
            (sheet, "<v>-12.5</v>", "<v>+12.5</v>"),
            (sheet, "<v>-12.5</v>", "<v>1E309</v>"),
            (sheet, "<f>6*7</f><v>42</v>", "<f>6*7</f><v>41</v>"),
            (sheet, "<f>6*7</f><v>42</v>", "<f>6*7</f>"),
            (sheet, "<f>6*7</f><v>42</v>", "<v>42</v><f>6*7</f>"),
            (sheet, r#"r="B3""#, r#"r="A3""#),
            (sheet, r#"r="B3""#, r#"r="B4""#),
            (sheet, r#"<row r="3">"#, r#"<row r="1">"#),
            (sheet, r#"ref="B4:C4""#, r#"ref="A3:C4""#),
            (sheet, r#"ref="B4:C4""#, r#"ref="B4""#),
            (sheet, r#"ref="B4:C4""#, r#"ref="C4:B4""#),
            (
                sheet,
                r#"<mergeCell ref="B4:C4"/>"#,
                r#"<mergeCell ref="B4:C4"/><mergeCell ref="C4:D4"/>"#,
            ),
            (
                sheet,
                r#"<mergeCells count="1">"#,
                r#"<mergeCells count="2">"#,
            ),
            (sheet, r#"min="2" max="3""#, r#"min="1" max="3""#),
            (sheet, r#"min="2" max="3""#, r#"min="3" max="2""#),
            (sheet, r#"s="1""#, r#"s="2""#),
            (
                sheet,
                r#"<c r="A4" t="s"><v>1</v></c>"#,
                r#"<c r="A4" t="s"><v>2</v></c>"#,
            ),
            (
                sheet,
                r#"<c r="A4" t="s"><v>1</v></c>"#,
                r#"<c r="A4" t="s"><v>0</v></c>"#,
            ),
            (
                sheet,
                r#"<c r="C1" t="b"><v>1</v>"#,
                r#"<c r="C1" t="b"><v>2</v>"#,
            ),
            (
                sheet,
                r#"<c r="C1" t="b"><v>1</v>"#,
                r#"<c r="C1" t="e"><v>1</v>"#,
            ),
            (
                styles,
                r#"<numFmt numFmtId="164""#,
                r#"<numFmt numFmtId="165""#,
            ),
            (styles, r#"formatCode="yyyy-mm-dd""#, r#"formatCode=";;;""#),
            (styles, r#"fontId="1""#, r#"fontId="2""#),
            (styles, r#"fontId="1""#, r#"fontId="""#),
            (styles, r#"fillId="1""#, r#"fillId="01""#),
            (styles, r#"<fills count="2">"#, r#"<fills count="1">"#),
            (
                "xl/sharedStrings.xml",
                r#"uniqueCount="2""#,
                r#"uniqueCount="3""#,
            ),
            ("xl/workbook.xml", r#"name="More""#, r#"name="Data""#),
            ("xl/workbook.xml", r#"name="More""#, r#"name="DATA""#),
            ("xl/workbook.xml", r#"name="More""#, r#"name="a/b""#),
            ("xl/workbook.xml", r#"sheetId="2""#, r#"sheetId="1""#),
            ("xl/workbook.xml", r#"r:id="rId2""#, r#"r:id="rId1""#),
        ],
    );
}

const SHAPES: &str =
    r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#;

fn pptx() -> Parts {
    let ns = format!(
        r#"xmlns:p="{NS}/presentationml/2006/main" xmlns:a="{NS}/drawingml/2006/main" xmlns:r="{R}" xmlns:c="{NS}/drawingml/2006/chart""#
    );
    let text = r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="-1" y="0"/><a:ext cx="9525" cy="9525"/></a:xfrm>
        <a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr/>
        <a:lstStyle/><a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="en-US" sz="1800" b="1">
        <a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:rPr><a:t>Title</a:t></a:r>
        <a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>"#;
    let frame = |id: u8, uri: &str, inner: &str| {
        format!(
            r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="Frame {id}"/>
                <p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/>
                <a:ext cx="9525" cy="9525"/></p:xfrm><a:graphic>
                <a:graphicData uri="{NS}/drawingml/2006/{uri}">{inner}</a:graphicData>
                </a:graphic></p:graphicFrame>"#
        )
    };
    let table = frame(
        3,
        "table",
        r#"<a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="9525"/></a:tblGrid><a:tr h="9525"><a:tc>
            <a:txBody><a:bodyPr/><a:p><a:r><a:t>Cell</a:t></a:r></a:p></a:txBody><a:tcPr/>
            </a:tc></a:tr></a:tbl>"#,
    );
    let chart = frame(4, "chart", r#"<c:chart r:id="rId2"/>"#);
    let tree = |inner: &str| format!("<p:cSld><p:spTree>{SHAPES}{inner}</p:spTree></p:cSld>");
    flat(vec![
        root("ppt/presentation.xml"),
        (
            "ppt/presentation.xml",
            "presentationml.presentation.main",
            format!(r#"{XML}<p:presentation {}><p:sldMasterIdLst>
                <p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>
                <p:sldId id="256" r:id="rId2"/></p:sldIdLst>
                <p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/>
                <p:embeddedFontLst><p:embeddedFont><p:font typeface="Plain"/>
                <p:regular r:id="rId4"/></p:embeddedFont></p:embeddedFontLst>
                </p:presentation>"#, ns.replace(" xmlns:c=", "\0").split('\0').next().unwrap()).into_bytes(),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            "",
            rels(&[
                ("rId1", "slideMaster", "slideMasters/slideMaster1.xml"),
                ("rId2", "slide", "slides/slide1.xml"),
                ("rId3", "theme", "theme/theme1.xml"),
                ("rId4", "font", "fonts/font1.ttf"),
            ]),
        ),
        (
            "ppt/slides/slide1.xml",
            "presentationml.slide",
            format!("<p:sld {ns}>{}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
                </p:sld>", tree(&[text, &table, &chart].concat())).into_bytes(),
        ),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            "",
            rels(&[
                ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
                ("rId2", "chart", "../charts/chart1.xml"),
            ]),
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml",
            "presentationml.slideLayout",
            format!("<p:sldLayout {ns}>{}</p:sldLayout>", tree("")).into_bytes(),
        ),
        (
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            "",
            rels(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]),
        ),
        (
            "ppt/slideMasters/slideMaster1.xml",
            "presentationml.slideMaster",
            format!(r#"<p:sldMaster {ns}>{}<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
                </p:sldMaster>"#, tree("")).into_bytes(),
        ),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            "",
            rels(&[("rId1", "theme", "../theme/theme1.xml")]),
        ),
        ("ppt/theme/theme1.xml", "theme", theme()),
        (
            "ppt/charts/chart1.xml",
            "drawingml.chart",
            format!(r#"<c:chartSpace xmlns:c="{NS}/drawingml/2006/chart"><c:chart><c:plotArea>
                <c:layout/><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser>
                <c:idx val="0"/><c:order val="0"/><c:tx><c:v>Sales</c:v></c:tx><c:cat><c:strLit>
                <c:ptCount val="2"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1">
                <c:v>Q2</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:ptCount val="2"/>
                <c:pt idx="0"><c:v>1.5</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt></c:numLit>
                </c:val></c:ser></c:barChart></c:plotArea></c:chart>
                </c:chartSpace>"#).into_bytes(),
        ),
        ("ppt/fonts/font1.ttf", "", sfnt(false, None, false)),
    ])
}

#[test]
fn presentation_shapes_and_charts() {
    let slide = "ppt/slides/slide1.xml";
    let chart = "ppt/charts/chart1.xml";
    let main = "ppt/presentation.xml";
    check(
        SafePptxV1,
        &pptx(),
        &[
            (slide, r#"x="-1""#, r#"x="1""#),
            (
                slide,
                "<a:noFill/>",
                r#"<a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill>"#,
            ),
            (chart, r#"<c:v>2</c:v>"#, r#"<c:v>-2.5E+3</c:v>"#),
        ],
        &[
            (slide, r#"x="-1""#, r#"x="-0""#),
            (
                slide,
                r#"id="3" name="Frame 3""#,
                r#"id="2" name="Frame 3""#,
            ),
            (slide, r#"prst="rect""#, r#"prst="custom""#),
            (
                slide,
                r#"<p:cNvSpPr/><p:nvPr/>"#,
                r#"<p:nvPr/><p:cNvSpPr/>"#,
            ),
            (slide, "<p:nvPr/></p:nvSpPr>", "</p:nvSpPr>"),
            (
                slide,
                r#"<c:chart r:id="rId2"/>"#,
                r#"<c:chart r:id="rId1"/>"#,
            ),
            (slide, "<a:t>Cell</a:t>", "Cell"),
            (
                chart,
                r#"<c:ptCount val="2"/><c:pt idx="0"><c:v>Q1"#,
                r#"<c:ptCount val="3"/><c:pt idx="0"><c:v>Q1"#,
            ),
            (
                chart,
                r#"<c:pt idx="1"><c:v>Q2"#,
                r#"<c:pt idx="0"><c:v>Q2"#,
            ),
            (chart, "<c:v>2</c:v>", "<c:v>two</c:v>"),
            (main, r#"id="256""#, r#"id="255""#),
            (
                main,
                r#"<p:regular r:id="rId4"/>"#,
                r#"<p:regular r:id="rId2"/>"#,
            ),
            (main, r#"<p:notesSz cx="6858000" cy="9144000"/>"#, ""),
            (
                "ppt/slideMasters/slideMaster1.xml",
                r#"tx1="dk1""#,
                r#"tx1="tx1""#,
            ),
            ("ppt/theme/theme1.xml", r#"<a:ea typeface=""/>"#, ""),
        ],
    );
}

#[test]
fn a_refusal_points_into_the_faulty_element() {
    let mut files = package(&docx());
    let part = files.iter_mut().find(|p| p.0 == "word/document.xml");
    let part = part.unwrap();
    part.2 = false;
    replace(&mut part.1, r#"<w:sz w:val="32"/>"#, r#"<w:sz w:val="1"/>"#);
    let file = zip(&files);
    let fault = find(&file, br#"<w:sz w:val="1"/>"#);
    assert_eq!(refusal(SafeDocxV1, &file), Some(fault));
}

#[test]
fn a_false_member_size_is_a_refusal() {
    for (g, file) in fixtures().into_iter().skip(1).take(3) {
        let local = find(&file, b"PK\x03\x04") + 22;
        for at in [local - 4, local] {
            let mut bad = file.clone();
            bad[at..at + 4].fill(0xff);
            assert!(!accepts(g, &bad), "{g:?} {at}");
        }
    }
}
