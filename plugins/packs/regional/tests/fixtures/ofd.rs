use std::fmt::Write;

use weavon_archive::zip::ArchiveWriter;

pub(crate) const NAMESPACE: &str = "http://www.ofdspec.org/2016";

pub(crate) fn zip(files: &[(&str, String)]) -> Vec<u8> {
    let mut writer = ArchiveWriter::new();
    for (name, data) in files {
        writer
            .write_deflated(name, data.as_bytes())
            .expect("the entry writes");
    }
    writer.finish().expect("the archive writes")
}

pub(crate) struct Text {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) size: f32,
    pub(crate) text: &'static str,
}

pub(crate) const fn text(x: f32, y: f32, size: f32, text: &'static str) -> Text {
    Text { x, y, size, text }
}

#[derive(Default)]
pub(crate) struct Content {
    xml: String,
    next_id: u32,
}

impl Content {
    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    pub(crate) fn raw(mut self, xml: &str) -> Self {
        self.xml.push_str(xml);
        self
    }

    pub(crate) fn text(mut self, texts: &[Text]) -> Self {
        for Text { x, y, size, text } in texts {
            let (id, top) = (self.id(), y - size);
            let count = text.chars().count() - 1;
            write!(
                self.xml,
                r#"<ofd:TextObject ID="{id}" Boundary="{x} {top} 200 10" Font="1" Size="{size}"><ofd:TextCode X="0" Y="{size}" DeltaX="g {count} {size}">{text}</ofd:TextCode></ofd:TextObject>"#
            )
            .expect("a string takes the text");
        }
        self
    }

    pub(crate) fn lines(mut self, lines: &[[f32; 4]]) -> Self {
        for [x1, y1, x2, y2] in lines {
            let id = self.id();
            write!(
                self.xml,
                r#"<ofd:PathObject ID="{id}" Boundary="0 0 210 297"><ofd:AbbreviatedData>M {x1} {y1} L {x2} {y2}</ofd:AbbreviatedData></ofd:PathObject>"#
            )
            .expect("a string takes the text");
        }
        self
    }

    pub(crate) fn page(&self, before: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><ofd:Page xmlns:ofd="{NAMESPACE}">{before}<ofd:Content><ofd:Layer ID="900">{}</ofd:Layer></ofd:Content></ofd:Page>"#,
            self.xml
        )
    }
}

pub(crate) const ROOT: &str = "OFD.xml";

pub(crate) fn root(info: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><ofd:OFD xmlns:ofd="{NAMESPACE}" Version="1.0" DocType="OFD"><ofd:DocBody><ofd:DocInfo>{info}</ofd:DocInfo><ofd:DocRoot>Doc_0/Document.xml</ofd:DocRoot></ofd:DocBody></ofd:OFD>"#
    )
}

pub(crate) fn document_xml(common: &str, pages: usize, after: &str) -> String {
    let mut list = String::new();
    for page in 0..pages {
        write!(
            list,
            r#"<ofd:Page ID="{}" BaseLoc="Pages/Page_{page}/Content.xml"/>"#,
            page + 100
        )
        .expect("a string takes the text");
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><ofd:Document xmlns:ofd="{NAMESPACE}"><ofd:CommonData><ofd:PageArea><ofd:PhysicalBox>0 0 210 297</ofd:PhysicalBox></ofd:PageArea>{common}</ofd:CommonData><ofd:Pages>{list}</ofd:Pages>{after}</ofd:Document>"#
    )
}

pub(crate) const DOC_ID: &str = "<ofd:DocID>0a1b</ofd:DocID>";

pub(crate) fn ofd(pages: &[Content]) -> Vec<u8> {
    let names: Vec<String> = (0..pages.len())
        .map(|page| format!("Doc_0/Pages/Page_{page}/Content.xml"))
        .collect();
    let mut files = vec![
        (ROOT, root(DOC_ID)),
        ("Doc_0/Document.xml", document_xml("", pages.len(), "")),
    ];
    for (name, page) in names.iter().zip(pages) {
        files.push((name, page.page("")));
    }
    zip(&files)
}

const INFO: &str = "<ofd:DocID>0a1b</ofd:DocID><ofd:Title>电子发票</ofd:Title><ofd:Author>税务局</ofd:Author><ofd:CreationDate>2024-03-05</ofd:CreationDate><ofd:CustomDatas><ofd:CustomData Name=\"发票号码\">12345678</ofd:CustomData><ofd:CustomData Name=\"价税合计\">106.00</ofd:CustomData></ofd:CustomDatas>";

/// The parts of an invoice. The template page has the title and the lines of
/// the table, and the page has the values. Invoice programs write a tag file
/// that does not declare its prefix.
pub(crate) fn invoice_files() -> Vec<(&'static str, String)> {
    let template = Content::default()
        .text(&[text(70.0, 20.0, 6.0, "电子发票")])
        .lines(&[
            [10.0, 40.0, 110.0, 40.0],
            [10.0, 50.0, 110.0, 50.0],
            [10.0, 60.0, 110.0, 60.0],
            [10.0, 70.0, 110.0, 70.0],
            [10.0, 40.0, 10.0, 70.0],
            [60.0, 40.0, 60.0, 60.0],
            [110.0, 40.0, 110.0, 70.0],
        ]);
    let mut page = Content {
        next_id: 50,
        ..Content::default()
    }
    .text(&[
        text(60.0, 56.0, 3.0, "106.00"),
        text(10.0, 30.0, 3.0, "发票号码"),
        text(60.0, 46.0, 3.0, "金额"),
        text(12.0, 46.0, 3.0, "项目"),
        text(12.0, 56.0, 3.0, "技术服务"),
        text(12.0, 66.0, 3.0, "合计"),
    ]);
    page.xml = page.xml.replace("60 53 200", "62 53 200");
    let tags = format!(
        r#"<ofd:CustomTags xmlns:ofd="{NAMESPACE}"><ofd:CustomTag TypeID="1"><ofd:FileLoc>Invoice.xml</ofd:FileLoc></ofd:CustomTag></ofd:CustomTags>"#
    );
    let tag =
        r#"<Invoice><Amount><ofd:ObjectRef PageRef="100">51</ofd:ObjectRef></Amount></Invoice>"#;
    vec![
        (ROOT, root(INFO)),
        (
            "Doc_0/Document.xml",
            document_xml(
                r#"<ofd:TemplatePage ID="7" BaseLoc="Tpls/Tpl_0/Content.xml"/>"#,
                1,
                "<ofd:CustomTags>Tags/CustomTags.xml</ofd:CustomTags>",
            ),
        ),
        ("Doc_0/Tpls/Tpl_0/Content.xml", template.page("")),
        (
            "Doc_0/Pages/Page_0/Content.xml",
            page.page(r#"<ofd:Template TemplateID="7"/>"#),
        ),
        ("Doc_0/Tags/CustomTags.xml", tags),
        ("Doc_0/Tags/Invoice.xml", tag.into()),
    ]
}

pub(crate) fn invoice() -> Vec<u8> {
    zip(&invoice_files())
}

pub(crate) const INVOICE_OUTLINE: &str = "\
meta author: 税务局
meta date: 2024-03-05
meta ofd-data: MetaMap({\"价税合计\": MetaInlines([Str(\"106.00\")]), \"发票号码\": MetaInlines([Str(\"12345678\")])})
meta ofd-id: 0a1b
meta ofd-tags: MetaMap({\"Amount\": MetaInlines([Str(\"106.00\")])})
meta title: 电子发票
h1: 电子发票
para: 发票号码
td: 项目 | 金额
td: 技术服务 | 106.00
td: 合计";
