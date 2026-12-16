#![allow(dead_code, reason = "each test crate uses a part of the builders")]
#![allow(clippy::expect_used, reason = "a failed step stops the test")]

mod kindle;
mod outline;
mod zip;

pub(crate) use kindle::*;
pub(crate) use outline::*;
pub(crate) use zip::*;

pub(crate) fn utf16(text: &str, little_endian: bool) -> Vec<u8> {
    let mut out = if little_endian {
        vec![0xFF, 0xFE]
    } else {
        vec![0xFE, 0xFF]
    };
    for unit in text.encode_utf16() {
        let bytes = if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        out.extend_from_slice(&bytes);
    }
    out
}

pub(crate) const COMIC_INFO: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<ComicInfo xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Title>The Long Night</Title>
  <Series>Night Watch</Series>
  <Number>3</Number>
  <Summary>The watch &amp; the storm.</Summary>
  <Year>2024</Year>
  <Month>5</Month>
  <Writer>Ana Ruiz, Ben Okafor</Writer>
  <PageCount>3</PageCount>
  <LanguageISO>en</LanguageISO>
  <Pages>
    <Page Image="0" Type="FrontCover"/>
    <Page Image="2" Bookmark="Chapter 2"/>
  </Pages>
</ComicInfo>"#;

pub(crate) const COMIC_OUTLINE: &str = "\
meta author: [Ana Ruiz; Ben Okafor]
meta date: 2024-05
meta lang: en
meta number: 3
meta page-count: 3
meta series: Night Watch
meta summary: The watch & the storm.
meta title: The Long Night
figure#page-1 (Page 1)> plain: ![Page 1](comic/page1.jpg)
figure#page-2 (Page 2)> plain: ![Page 2](comic/page2.jpg)
h2: Chapter 2
figure#page-3 (Page 3)> plain: ![Page 3](comic/page10.jpg)";

const JPEG: &[u8] = b"\xFF\xD8\xFF\xD9";

pub(crate) fn comic_files(info: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = ["page10.jpg", "page2.jpg", "page1.jpg"]
        .into_iter()
        .map(|name| (format!("comic/{name}"), JPEG.to_vec()))
        .collect();
    files.push(("comic/ComicInfo.xml".to_owned(), info.to_vec()));
    files.push(("comic/notes.txt".to_owned(), b"scan notes".to_vec()));
    files.push(("__MACOSX/comic/._page1.jpg".to_owned(), vec![0; 4]));
    files.push(("comic/._page2.jpg".to_owned(), vec![0; 4]));
    files.push(("comic/.DS_Store".to_owned(), vec![0; 4]));
    files
}

pub(crate) fn comic() -> Vec<u8> {
    zip_owned(&comic_files(COMIC_INFO.as_bytes()))
}

pub(crate) const FDX: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<FinalDraft DocumentType="Script" Template="No" Version="5">
  <Content>
    <Paragraph Number="1" Type="Scene Heading">
      <SceneProperties Length="1" Page="1" Title=""/>
      <Text>INT. LIGHTHOUSE - NIGHT</Text>
    </Paragraph>
    <Paragraph Type="Action">
      <Text>Rain hits the glass. </Text><Text Style="Bold">MARA</Text><Text> climbs the stairs.</Text>
    </Paragraph>
    <Paragraph Type="Action"><Text></Text></Paragraph>
    <Paragraph Type="Character"><Text>MARA</Text></Paragraph>
    <Paragraph Type="Parenthetical"><Text>(to herself)</Text></Paragraph>
    <Paragraph Type="Dialogue">
      <Text>The lamp is </Text><Text Style="Italic+Underline">out</Text><Text>.</Text>
    </Paragraph>
    <Paragraph Type="Transition"><Text>CUT TO:</Text></Paragraph>
    <Paragraph>
      <DualDialogue>
        <Paragraph Type="Character"><Text>TOM</Text></Paragraph>
        <Paragraph Type="Dialogue"><Text>Now?</Text></Paragraph>
        <Paragraph Type="Character"><Text>MARA</Text></Paragraph>
        <Paragraph Type="Dialogue"><Text Style="AllCaps">now</Text></Paragraph>
      </DualDialogue>
    </Paragraph>
    <Paragraph Type="Shot"><Text>CLOSE ON THE LAMP</Text></Paragraph>
  </Content>
  <TitlePage>
    <Content>
      <Paragraph Alignment="Center"><Text>The Last Lamp</Text></Paragraph>
      <Paragraph Alignment="Center"><Text>Written by</Text></Paragraph>
      <Paragraph Alignment="Center"><Text>Jo Park</Text></Paragraph>
      <Paragraph Alignment="Left"><Text>jo@example.com</Text></Paragraph>
    </Content>
  </TitlePage>
</FinalDraft>"#;

pub(crate) const FDX_OUTLINE: &str = "\
meta author: Jo Park
meta title: The Last Lamp
div.title-page> para: The Last Lamp
div.title-page> para: Written by
div.title-page> para: Jo Park
div.title-page> para: jo@example.com
h2[number=1]: INT. LIGHTHOUSE - NIGHT
para: Rain hits the glass. [b:MARA] climbs the stairs.
div.dialogue> div.character> plain: MARA
div.dialogue> div.parenthetical> plain: (to herself)
div.dialogue> para: The lamp is [u:[i:out]].
div.transition> para: CUT TO:
div.dual-dialogue> div.dialogue> div.character> plain: TOM
div.dual-dialogue> div.dialogue> para: Now?
div.dual-dialogue> div.dialogue> div.character> plain: MARA
div.dual-dialogue> div.dialogue> para: NOW
div.shot> para: CLOSE ON THE LAMP";

const XPS_NAMESPACE: &str = "http://schemas.microsoft.com/xps/2005/06";
const OXPS_NAMESPACE: &str = "http://schemas.openxps.org/oxps/v1.0";

const XPS_PAGE_1: &str = r##"<FixedPage xmlns="NS" Width="816" Height="1056" xml:lang="en-US">
  <Glyphs OriginX="96" OriginY="200" FontRenderingEmSize="16" UnicodeString="Body text second line"/>
  <Glyphs OriginX="96" OriginY="160" FontRenderingEmSize="24" UnicodeString="Annual Report"/>
  <Glyphs OriginX="96" OriginY="180" FontRenderingEmSize="16" UnicodeString="{}{braces} open the body"/>
  <Canvas RenderTransform="1,0,0,1,0,300">
    <Glyphs OriginX="200" OriginY="0" FontRenderingEmSize="16" UnicodeString="world" Indices=";;;;"/>
    <Glyphs OriginX="96" OriginY="0" FontRenderingEmSize="16" UnicodeString="Hello" Indices=",60;,50;,22;,22;,55"/>
  </Canvas>
  <Canvas>
    <Canvas.RenderTransform><MatrixTransform Matrix="2,0,0,2,0,0"/></Canvas.RenderTransform>
    <Glyphs OriginX="48" OriginY="200" FontRenderingEmSize="8" UnicodeString="Visit" FixedPage.NavigateUri="https://example.com/"/>
  </Canvas>
  <Path Data="M 0,0 L 10,10" Stroke="#FF000000"/>
</FixedPage>"##;

const XPS_PAGE_2: &str = r#"<FixedPage xmlns="NS" Width="816" Height="1056">
  <Glyphs OriginX="115.6" OriginY="100" FontRenderingEmSize="16" UnicodeString="lo"/>
  <Glyphs OriginX="96" OriginY="103" FontRenderingEmSize="16" UnicodeString="Hel" Indices="(1:1)41,50;,50;,22" StyleSimulations="BoldSimulation"/>
</FixedPage>"#;

const XPS_PAGE_3: &str = r#"<FixedPage xmlns="NS" Width="816" Height="1056"/>"#;

const CORE_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <dc:title>Annual Report 2024</dc:title>
  <dc:creator>Finance Team; Lee Chan</dc:creator>
  <dc:subject>Results</dc:subject>
  <dc:language>en-US</dc:language>
  <dcterms:created xsi:type="dcterms:W3CDTF">2024-03-01T00:00:00Z</dcterms:created>
</cp:coreProperties>"#;

pub(crate) const XPS_OUTLINE: &str = "\
meta author: [Finance Team; Lee Chan]
meta date: 2024-03-01T00:00:00Z
meta lang: en-US
meta subject: Results
meta title: Annual Report 2024
div.page#page-1> para: Annual Report
div.page#page-1> para: {braces} open the body\\nBody text second line
div.page#page-1> para: Hello world
div.page#page-1> para: [Visit](https://example.com/)
div.page#page-2> para: Hello
div.page#page-3 (empty)";

pub(crate) fn xps_files(open: bool) -> Vec<(String, Vec<u8>)> {
    let (namespace, representation) = if open {
        (
            OXPS_NAMESPACE,
            "http://schemas.openxps.org/oxps/v1.0/fixedrepresentation",
        )
    } else {
        (
            XPS_NAMESPACE,
            "http://schemas.microsoft.com/xps/2005/06/fixedrepresentation",
        )
    };
    let rels = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="R0" Type="{representation}" Target="/FixedDocumentSequence.fdseq"/><Relationship Id="R1" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#
    );
    let sequence = format!(
        r#"<FixedDocumentSequence xmlns="{namespace}"><DocumentReference Source="/Documents/1/FixedDocument.fdoc"/></FixedDocumentSequence>"#
    );
    let document = format!(
        r#"<FixedDocument xmlns="{namespace}"><PageContent Source="Pages/1.fpage"/><PageContent Source="Pages/2.fpage"/><PageContent Source="./Pages/3.fpage"/></FixedDocument>"#
    );
    let files: [(&str, String); 7] = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#
                .to_owned(),
        ),
        ("_rels/.rels", rels),
        ("FixedDocumentSequence.fdseq", sequence),
        ("Documents/1/FixedDocument.fdoc", document),
        (
            "Documents/1/Pages/1.fpage",
            XPS_PAGE_1.replace("NS", namespace),
        ),
        (
            "Documents/1/Pages/2.fpage",
            XPS_PAGE_2.replace("NS", namespace),
        ),
        (
            "Documents/1/Pages/3.fpage",
            XPS_PAGE_3.replace("NS", namespace),
        ),
    ];
    let mut files: Vec<(String, Vec<u8>)> = files
        .into_iter()
        .map(|(name, text)| (name.to_owned(), text.into_bytes()))
        .collect();
    files.push(("docProps/core.xml".to_owned(), CORE_XML.as_bytes().to_vec()));
    files
}

pub(crate) fn xps(open: bool) -> Vec<u8> {
    zip_owned(&xps_files(open))
}
