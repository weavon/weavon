use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CheckSeverity, CosDoc, CosError, CosLimits, FacturXReport, FacturXRuleId, Limit, ParsePolicy,
    PdfXProfile, PdfXReport, PdfXRuleId, check_facturx, check_pdfx, check_pdfx_source,
};

use crate::common::{Pdf, zlib};

use PdfXProfile::{X1a2001, X1a2003, X4, X6, X32002, X32003};

const FONT_FILE: &[u8] = include_bytes!("../../../weavon-data/data/fonts/cousine-regular.ttf");
const OPEN_TYPE: &[u8] =
    include_bytes!("../../../../conformance/fixtures/fonts/weavon-test-serif.otf");
const SRGB: &[u8] = include_bytes!("../../../weavon-data/data/srgb_v2.icc");

const CATALOG: u32 = 1;
const PAGE: u32 = 3;
const CONTENT: u32 = 4;
const INFO: u32 = 5;
const XMP: u32 = 6;
const FONT: u32 = 7;
const DESCRIPTOR: u32 = 8;
const PROFILE: u32 = 10;
const INTENT: u32 = 11;
const RESOURCES: u32 = 12;
const IMAGE: u32 = 13;
const FORM: u32 = 14;
const TINT: u32 = 16;
const LAYER: u32 = 18;
const ANNOTATION: u32 = 19;
const NEW: u32 = 30;

const TRIM: &str = "/TrimBox [10 10 190 190]";
const BLEED: &str = "/BleedBox [5 5 195 195]";

#[derive(Clone)]
struct Sheet {
    version: &'static str,
    objects: BTreeMap<u32, (String, Option<Vec<u8>>)>,
    trailer: String,
}

impl Sheet {
    fn object(&mut self, num: u32, body: &str) -> &mut Self {
        self.objects.insert(num, (body.to_owned(), None));
        self
    }

    fn stream(&mut self, num: u32, dict: &str, data: &[u8]) -> &mut Self {
        self.objects
            .insert(num, (dict.to_owned(), Some(data.to_vec())));
        self
    }

    fn replace(&mut self, num: u32, from: &str, to: &str) -> &mut Self {
        let (body, data) = self.objects.get_mut(&num).unwrap();
        if body.contains(from) {
            *body = body.replacen(from, to, 1);
            return self;
        }
        let text = String::from_utf8(data.take().unwrap()).unwrap();
        assert!(text.contains(from), "object {num} has no {from}");
        *data = Some(text.replacen(from, to, 1).into_bytes());
        self
    }

    fn insert(&mut self, num: u32, entries: &str) -> &mut Self {
        let (body, data) = self.objects.get_mut(&num).unwrap();
        if data.is_some() {
            body.push(' ');
            body.push_str(entries);
        } else {
            let end = body.rfind(">>").unwrap();
            body.insert_str(end, entries);
        }
        self
    }

    fn draw(&mut self, operators: &str) -> &mut Self {
        let data = self.objects.get_mut(&CONTENT).unwrap().1.as_mut().unwrap();
        data.extend_from_slice(b"\n");
        data.extend_from_slice(operators.as_bytes());
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let mut pdf = Pdf::new();
        pdf.bytes[5..8].copy_from_slice(self.version.as_bytes());
        for (&num, (body, data)) in &self.objects {
            match data {
                Some(data) => pdf.stream(num, body, data),
                None => pdf.object(num, body),
            };
        }
        pdf.xref_table(&self.trailer);
        pdf.bytes
    }
}

fn icc(class: &[u8; 4], space: &[u8; 4]) -> Vec<u8> {
    fn padded(mut data: Vec<u8>) -> Vec<u8> {
        data.resize(data.len().next_multiple_of(4), 0);
        data
    }
    fn lut(inputs: usize, outputs: usize, node: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        let mut data = b"mft1\0\0\0\0".to_vec();
        data.extend([inputs as u8, outputs as u8, 2, 0]);
        for at in 0..9 {
            data.extend(if at % 4 == 0 { 0x1_0000u32 } else { 0 }.to_be_bytes());
        }
        data.extend((0..inputs).flat_map(|_| 0..=255u8));
        for corner in 0..1usize << inputs {
            data.extend((0..outputs).map(|output| node(corner, output)));
        }
        data.extend((0..outputs).flat_map(|_| 0..=255u8));
        padded(data)
    }
    let channels = match space {
        b"GRAY" => 1,
        b"CMYK" => 4,
        _ => 3,
    };
    let is_ink = space == b"CMYK";
    let light = move |corner: usize, output: usize| {
        let on = corner.count_ones() as usize;
        let steps = if is_ink { channels - on } else { on };
        match output {
            0 => (255 * steps / channels) as u8,
            _ => 128,
        }
    };
    let device = move |corner: usize, _: usize| {
        let is_light = corner >> 2 == 1;
        if is_light == is_ink { 0 } else { 255 }
    };
    let mut description = b"desc\0\0\0\0\0\0\0\x05test\0".to_vec();
    description.resize(12 + 5 + 8 + 3 + 67, 0);
    let xyz = |values: [u32; 3]| {
        let mut data = b"XYZ \0\0\0\0".to_vec();
        data.extend(values.iter().flat_map(|value| value.to_be_bytes()));
        data
    };
    let mut tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"desc", padded(description)),
        (b"cprt", b"text\0\0\0\0CC0\0".to_vec()),
        (b"wtpt", xyz([0xF6D6, 0x1_0000, 0xD32D])),
    ];
    if space == b"GRAY" {
        tags.push((b"kTRC", padded(b"curv\0\0\0\0\0\0\0\x01\x01\x00".to_vec())));
    } else {
        for tag in [b"A2B0", b"A2B1", b"A2B2"] {
            tags.push((tag, lut(channels, 3, light)));
        }
        for tag in [b"B2A0", b"B2A1", b"B2A2"] {
            tags.push((tag, lut(3, channels, device)));
        }
        tags.push((b"gamt", lut(3, 1, |_, _| 0)));
    }
    let mut out = vec![0; 128];
    out[8..12].copy_from_slice(&[2, 0x20, 0, 0]);
    out[12..16].copy_from_slice(class);
    out[16..20].copy_from_slice(space);
    out[20..24].copy_from_slice(if space == b"GRAY" { b"XYZ " } else { b"Lab " });
    out[24..36].copy_from_slice(&[0x07, 0xEA, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
    out[36..40].copy_from_slice(b"acsp");
    out[68..80].copy_from_slice(&xyz([0xF6D6, 0x1_0000, 0xD32D])[8..]);
    out.extend((tags.len() as u32).to_be_bytes());
    let mut at = out.len() + 12 * tags.len();
    for (tag, data) in &tags {
        out.extend_from_slice(*tag);
        out.extend((at as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len();
    }
    out.extend(tags.into_iter().flat_map(|(_, data)| data));
    let len = out.len() as u32;
    out[..4].copy_from_slice(&len.to_be_bytes());
    out
}

fn xmp(properties: &str) -> Vec<u8> {
    format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" \
         xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">\
         <rdf:Description rdf:about=\"\" xmp:CreatorTool=\"Test\">\
         <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Sheet</rdf:li></rdf:Alt></dc:title>\
         <xmp:CreateDate>2026-01-02T03:04:05Z</xmp:CreateDate>\
         <xmp:ModifyDate>2026-01-02T03:04:05Z</xmp:ModifyDate>\
         </rdf:Description>{properties}</rdf:RDF></x:xmpmeta>\n<?xpacket end=\"r\"?>"
    )
    .into_bytes()
}

fn add_font(sheet: &mut Sheet) {
    let widths = "600 ".repeat(95);
    sheet
        .object(
            FONT,
            &format!(
                "<</Type /Font /Subtype /TrueType /BaseFont /ABCDEF+Cousine /FirstChar 32 \
                 /LastChar 126 /Widths [{widths}] /Encoding /WinAnsiEncoding \
                 /FontDescriptor {DESCRIPTOR} 0 R>>"
            ),
        )
        .object(
            DESCRIPTOR,
            "<</Type /FontDescriptor /FontName /ABCDEF+Cousine /Flags 32 \
             /FontBBox [-50 -300 650 850] /ItalicAngle 0 /Ascent 833 /Descent -300 \
             /CapHeight 660 /StemV 80 /FontFile2 9 0 R>>",
        )
        .stream(
            9,
            &format!("/Filter /FlateDecode /Length1 {}", FONT_FILE.len()),
            &zlib(FONT_FILE),
        );
}

fn valid(profile: PdfXProfile) -> Sheet {
    let version = match profile {
        X1a2001 | X32002 => "1.3",
        X1a2003 | X32003 => "1.4",
        X4 => "1.6",
        _ => "2.0",
    };
    let mut sheet = Sheet {
        version,
        objects: BTreeMap::new(),
        trailer: "/Root 1 0 R /Info 5 0 R /ID [<0123456789ABCDEF0123456789ABCDEF> \
                  <0123456789ABCDEF0123456789ABCDEF>]"
            .to_owned(),
    };
    add_font(&mut sheet);
    let identification = match profile {
        X1a2001 => "/GTS_PDFXVersion (PDF/X-1:2001) /GTS_PDFXConformance (PDF/X-1a:2001)",
        X1a2003 => "/GTS_PDFXVersion (PDF/X-1a:2003)",
        X32002 => "/GTS_PDFXVersion (PDF/X-3:2002)",
        X32003 => "/GTS_PDFXVersion (PDF/X-3:2003)",
        _ => "",
    };
    sheet
        .object(
            CATALOG,
            "<</Type /Catalog /Pages 2 0 R /OutputIntents [11 0 R] \
             /ViewerPreferences <</PrintArea /MediaBox>>>>",
        )
        .object(2, "<</Type /Pages /Kids [3 0 R] /Count 1>>")
        .object(
            PAGE,
            &format!(
                "<</Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] {BLEED} {TRIM} \
                 /Resources 12 0 R /Contents 4 0 R>>"
            ),
        )
        .stream(
            CONTENT,
            "",
            b"q 0 0 0 1 k BT /F1 12 Tf 20 160 Td (Hello press) Tj ET Q\n\
              q 0.5 g 20 120 40 20 re f Q\n\
              q /Spot cs 0.8 scn 70 120 40 20 re f Q\n\
              q /Pattern cs /Tiles scn 120 120 40 20 re f Q\n\
              q 40 0 0 40 20 60 cm /Image Do Q\n\
              q 70 60 40 40 re W n /Shade sh Q\n\
              q 1 0 0 1 120 60 cm /Form Do Q",
        )
        .object(
            INFO,
            &format!(
                "<</Title (Sheet) /Creator (Test) /Trapped /False \
                 /CreationDate (D:20260102030405Z) /ModDate (D:20260102030405Z) {identification}>>"
            ),
        )
        .stream(PROFILE, "/N 4", &icc(b"prtr", b"CMYK"))
        .object(
            INTENT,
            "<</Type /OutputIntent /S /GTS_PDFX /OutputConditionIdentifier (Test press) \
             /Info (A press for tests) /DestOutputProfile 10 0 R>>",
        )
        .object(
            RESOURCES,
            "<</Font <</F1 7 0 R>> \
             /ColorSpace <</Spot [/Separation /Orange /DeviceCMYK 16 0 R]>> \
             /Pattern <</Tiles 15 0 R>> /XObject <</Image 13 0 R /Form 14 0 R>> \
             /Shading <</Shade 17 0 R>> /ExtGState <<>>>>",
        )
        .stream(
            IMAGE,
            "/Type /XObject /Subtype /Image /Width 2 /Height 1 /BitsPerComponent 8 \
             /ColorSpace /DeviceCMYK",
            &[255, 0, 0, 0, 0, 255, 0, 0],
        )
        .stream(
            FORM,
            "/Type /XObject /Subtype /Form /BBox [0 0 40 40] /Resources <<>>",
            b"0 1 1 0 K 2 w 5 5 30 30 re S",
        )
        .stream(
            15,
            "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 8 8] \
             /XStep 8 /YStep 8 /Resources <<>>",
            b"1 0 0 0 k 0 0 4 4 re f",
        )
        .object(
            TINT,
            "<</FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [0 0.5 1 0] /N 1>>",
        )
        .object(
            17,
            "<</ShadingType 2 /ColorSpace /DeviceCMYK /Coords [70 60 110 60] \
             /Function <</FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [1 0 0 0] /N 1>>>>",
        );
    if !matches!(profile, X1a2001 | X1a2003) {
        sheet
            .stream(20, "/N 3", SRGB)
            .replace(
                RESOURCES,
                "/ColorSpace <<",
                "/ColorSpace <</Web [/ICCBased 20 0 R] \
                 /Paper [/Lab <</WhitePoint [0.9642 1 0.8249]>>] ",
            )
            .draw("q /Web cs 1 0 0 scn 20 20 40 20 re f /Paper CS 50 20 20 SCN 70 20 40 20 re S Q");
    }
    if matches!(profile, X4 | X6) {
        let id = format!(
            "<rdf:Description rdf:about=\"\" \
             xmlns:pdfxid=\"http://www.npes.org/pdfx/ns/id/\" \
             pdfxid:GTS_PDFXVersion=\"{profile}\"><pdf:Trapped>False</pdf:Trapped>\
             </rdf:Description>"
        );
        sheet
            .stream(XMP, "/Type /Metadata /Subtype /XML", &xmp(&id))
            .insert(
                CATALOG,
                " /Metadata 6 0 R /OCProperties <</OCGs [18 0 R] /D <</Order [18 0 R]>>>>",
            )
            .object(LAYER, "<</Type /OCG /Name (Varnish)>>")
            .insert(PAGE, " /Group <</S /Transparency /CS /DeviceCMYK>>")
            .insert(RESOURCES, " /Properties <</Layer 18 0 R>>")
            .replace(
                RESOURCES,
                "/ExtGState <<",
                "/ExtGState <</Glass <</ca 0.5 /BM /Multiply>>",
            )
            .draw("/OC /Layer BDC q /Glass gs 1 0 0 0 k 30 30 100 100 re f Q EMC");
    }
    if profile == X6 {
        sheet
            .insert(CATALOG, " /AcroForm <</Fields [19 0 R] /DR 12 0 R>>")
            .insert(PAGE, " /Annots [19 0 R] /OutputIntents [11 0 R]")
            .object(
                ANNOTATION,
                "<</Type /Annot /Subtype /Widget /FT /Tx /T (Name) /F 4 \
                 /Rect [120 20 160 40] /P 3 0 R /AP <</N 14 0 R>>>>",
            );
    }
    sheet
}

fn check(sheet: &Sheet, profile: PdfXProfile) -> PdfXReport {
    let source = SliceSource(sheet.bytes());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    check_pdfx(&doc, profile).unwrap()
}

fn rules(report: &PdfXReport) -> Vec<PdfXRuleId> {
    let mut rules: Vec<_> = report.findings.iter().map(|finding| finding.rule).collect();
    rules.sort_by_key(|rule| rule.id());
    rules.dedup();
    rules
}

#[test]
fn a_valid_sheet_of_each_profile_has_no_finding() {
    for profile in PdfXProfile::ALL {
        let report = check(&valid(profile), profile);
        assert_eq!(report.findings, [], "{profile}");
        assert!(report.is_conforming(), "{profile}");
    }
}

type Change = fn(&mut Sheet) -> &mut Sheet;

struct Planted {
    name: &'static str,
    profile: PdfXProfile,
    rule: PdfXRuleId,
    change: Change,
}

fn plant(name: &'static str, profile: PdfXProfile, rule: PdfXRuleId, change: Change) -> Planted {
    Planted {
        name,
        profile,
        rule,
        change,
    }
}

const GSTATE: &str = "/ExtGState <<";
const SPACES: &str = "/ColorSpace <<";
const PAINT: &str = " 60 60 20 20 re f";

fn planted() -> Vec<Planted> {
    use PdfXRuleId as R;
    let mut all = document_violations();
    all.extend(page_violations());
    all.extend(color_violations());
    all.push(plant("damaged_content", X4, R::Unreadable, |s| {
        s.stream(CONTENT, "", b"(open string")
    }));
    all.push(plant("damaged_xmp", X1a2003, R::Unreadable, |s| {
        s.insert(CATALOG, " /Metadata 6 0 R").stream(
            XMP,
            "/Type /Metadata /Subtype /XML",
            b"<a><b></a>",
        )
    }));
    all.push(plant("missing_xobject", X4, R::Unreadable, |s| {
        s.draw("/Nothing Do")
    }));
    all
}

fn document_violations() -> Vec<Planted> {
    use PdfXRuleId as R;
    vec![
        plant("x6_with_pdf_17", X6, R::PdfVersion, |s| {
            s.version = "1.7";
            s
        }),
        plant("x4_with_pdf_17", X4, R::PdfVersion, |s| {
            s.version = "1.7";
            s
        }),
        plant("no_file_id", X1a2001, R::FileId, |s| {
            s.trailer = "/Root 1 0 R /Info 5 0 R".to_owned();
            s
        }),
        plant("x1a_without_version", X1a2003, R::Identification, |s| {
            s.replace(INFO, "/GTS_PDFXVersion (PDF/X-1a:2003)", "")
        }),
        plant(
            "x1a_2001_without_conformance",
            X1a2001,
            R::Identification,
            |s| s.replace(INFO, "/GTS_PDFXConformance (PDF/X-1a:2001)", ""),
        ),
        plant("x4_without_xmp_version", X4, R::Identification, |s| {
            s.replace(XMP, "pdfxid:GTS_PDFXVersion=\"PDF/X-4\"", "")
        }),
        plant("x6_with_the_version_of_x4", X6, R::Identification, |s| {
            s.replace(XMP, "\"PDF/X-6\"", "\"PDF/X-4\"")
        }),
        plant(
            "x4_version_in_another_namespace",
            X4,
            R::Identification,
            |s| s.replace(XMP, "pdfx/ns/id/", "other/"),
        ),
        plant("no_title", X32002, R::Metadata, |s| {
            s.replace(INFO, "/Title (Sheet)", "")
        }),
        plant("x4_without_creator", X4, R::Metadata, |s| {
            s.replace(INFO, "/Creator (Test)", "")
                .replace(XMP, "xmp:CreatorTool=\"Test\"", "")
        }),
        plant("no_trapped", X1a2001, R::Trapped, |s| {
            s.replace(INFO, "/Trapped /False", "")
        }),
        plant("trapped_unknown", X32003, R::Trapped, |s| {
            s.replace(INFO, "/Trapped /False", "/Trapped /Unknown")
        }),
        plant("trapped_as_boolean", X1a2003, R::Trapped, |s| {
            s.replace(INFO, "/Trapped /False", "/Trapped false")
        }),
        plant("x4_xmp_trapped_unknown", X4, R::Trapped, |s| {
            s.replace(XMP, "Trapped>False", "Trapped>Unknown")
        }),
        plant("no_output_intent", X1a2003, R::OutputIntent, |s| {
            s.replace(CATALOG, "/OutputIntents [11 0 R]", "")
        }),
        plant("pdfa_intent_only", X4, R::OutputIntent, |s| {
            s.replace(INTENT, "/GTS_PDFX", "/GTS_PDFA1")
        }),
        plant("two_output_intents", X32003, R::OutputIntent, |s| {
            s.replace(CATALOG, "[11 0 R]", "[11 0 R 11 0 R]")
        }),
        plant("x6_without_any_intent", X6, R::OutputIntent, |s| {
            s.replace(CATALOG, "/OutputIntents [11 0 R]", "").replace(
                PAGE,
                "/OutputIntents [11 0 R]",
                "",
            )
        }),
        plant("no_output_condition", X1a2001, R::OutputCondition, |s| {
            s.replace(INTENT, "/OutputConditionIdentifier (Test press)", "")
        }),
        plant(
            "x4_registered_condition_without_profile",
            X4,
            R::OutputProfile,
            |s| {
                s.replace(
                    INTENT,
                    "/DestOutputProfile 10 0 R",
                    "/RegistryName (http://www.color.org)",
                )
            },
        ),
        plant(
            "x1a_unregistered_condition_without_profile",
            X1a2001,
            R::OutputProfile,
            |s| s.replace(INTENT, "/DestOutputProfile 10 0 R", ""),
        ),
        plant(
            "x3_managed_color_without_profile",
            X32002,
            R::OutputProfile,
            |s| {
                s.replace(
                    INTENT,
                    "/DestOutputProfile 10 0 R",
                    "/RegistryName (http://www.color.org)",
                )
            },
        ),
        plant("monitor_profile", X4, R::OutputProfile, |s| {
            s.stream(PROFILE, "/N 4", &icc(b"mntr", b"CMYK"))
        }),
        plant(
            "output_profile_with_wrong_n",
            X1a2003,
            R::OutputProfile,
            |s| s.stream(PROFILE, "/N 3", &icc(b"prtr", b"CMYK")),
        ),
        plant(
            "viewer_prints_the_trim_box",
            X32003,
            R::ViewerPreferences,
            |s| s.replace(CATALOG, "/PrintArea /MediaBox", "/PrintArea /TrimBox"),
        ),
        plant("x1a_with_layers", X1a2003, R::OptionalContent, |s| {
            s.insert(CATALOG, " /OCProperties <</OCGs [18 0 R] /D <<>>>>")
                .object(LAYER, "<</Type /OCG /Name (Varnish)>>")
        }),
        plant("x4_layers_without_default", X4, R::OptionalContent, |s| {
            s.replace(CATALOG, "/D <</Order [18 0 R]>>", "")
        }),
        plant("x4_base_state_off", X4, R::OptionalContent, |s| {
            s.replace(CATALOG, "/D <<", "/D <</BaseState /OFF ")
        }),
        plant("x4_with_form_fields", X4, R::InteractiveForm, |s| {
            s.insert(CATALOG, " /AcroForm <</Fields [30 0 R]>>")
                .object(NEW, "<</FT /Tx /T (Name)>>")
        }),
        plant("x6_with_xfa", X6, R::InteractiveForm, |s| {
            s.replace(CATALOG, "/AcroForm <<", "/AcroForm <</XFA (data) ")
        }),
        plant("open_action", X4, R::Action, |s| {
            s.insert(CATALOG, " /OpenAction <</S /Named /N /Print>>")
        }),
        plant("launch_action", X1a2001, R::Action, |s| {
            s.insert(
                CATALOG,
                " /AA <</WC <</Type /Action /S /Launch /F (a.exe)>>>>",
            )
        }),
        plant("x6_action_that_hides", X6, R::Action, |s| {
            s.insert(ANNOTATION, " /A <</S /Hide /T (Name)>>")
        }),
        plant("javascript", X6, R::JavaScript, |s| {
            s.insert(
                CATALOG,
                " /Names <</JavaScript <</Names [(a) <</S /JavaScript /JS (1)>>]>>>>",
            )
        }),
        plant("javascript_with_a_stray_key", X6, R::JavaScript, |s| {
            s.insert(ANNOTATION, " /A <</S /JavaScript /JS (1) /P 3 0 R>>")
        }),
        plant("x3_with_embedded_file", X32003, R::EmbeddedFile, |s| {
            s.insert(
                CATALOG,
                " /Names <</EmbeddedFiles <</Names [(a) 30 0 R]>>>>",
            )
            .object(NEW, "<</Type /Filespec /F (a.txt) /EF <</F 31 0 R>>>>")
            .stream(NEW + 1, "/Type /EmbeddedFile", b"text")
        }),
        plant("external_image", X4, R::ExternalContent, |s| {
            s.insert(IMAGE, "/F (image.raw)")
        }),
        plant("opi_link", X1a2001, R::ExternalContent, |s| {
            s.insert(IMAGE, "/OPI <</1.3 <</F (image.tif)>>>>")
        }),
        plant("reference_xobject", X4, R::ExternalContent, |s| {
            s.insert(FORM, "/Ref <</F (other.pdf) /Page 0>>")
        }),
        plant("postscript_xobject", X1a2001, R::PostScript, |s| {
            s.stream(NEW, "/Type /XObject /Subtype /PS", b"showpage")
                .replace(RESOURCES, "/XObject <<", "/XObject <</Code 30 0 R ")
        }),
        plant("postscript_operator", X32002, R::PostScript, |s| {
            s.draw("(showpage) PS")
        }),
        plant("x4_lzw_image", X4, R::LzwFilter, |s| {
            s.insert(IMAGE, "/Filter [/ASCIIHexDecode /LZWDecode]")
                .objects
                .get_mut(&IMAGE)
                .unwrap()
                .1 = Some(b"800B6050220C0C8501>".to_vec());
            s
        }),
        plant("inline_lzw_image", X1a2003, R::LzwFilter, |s| {
            s.draw("BI /W 1 /H 1 /BPC 8 /CS /G /F [/AHx /LZW] ID 800B6050> EI")
        }),
        plant("x3_jbig2_image", X32003, R::Jbig2Filter, |s| {
            s.stream(NEW, "/Filter /JBIG2Decode", b"data")
                .insert(IMAGE, "/Spare 30 0 R")
        }),
        plant("x1a_jpx_image", X1a2003, R::JpxFilter, |s| {
            s.stream(NEW, "/Filter /JPXDecode", b"data")
                .insert(IMAGE, "/Spare 30 0 R")
        }),
        plant(
            "alternate_image_for_print",
            X32002,
            R::AlternateImage,
            |s| {
                s.insert(
                    IMAGE,
                    "/Alternates [<</Image 13 0 R /DefaultForPrinting true>>]",
                )
            },
        ),
    ]
}

fn page_violations() -> Vec<Planted> {
    use PdfXRuleId as R;
    vec![
        plant("no_media_box", X4, R::MediaBox, |s| {
            s.replace(PAGE, "/MediaBox [0 0 200 200]", "")
        }),
        plant("empty_media_box", X1a2001, R::MediaBox, |s| {
            s.replace(PAGE, "[0 0 200 200]", "[0 0 0 200]")
        }),
        plant("no_trim_or_art_box", X1a2001, R::TrimOrArtBox, |s| {
            s.replace(PAGE, TRIM, "")
        }),
        plant("trim_and_art_box", X32003, R::TrimAndArtBox, |s| {
            s.insert(PAGE, " /ArtBox [10 10 190 190]")
        }),
        plant("trim_box_outside_the_bleed_box", X4, R::BoxNesting, |s| {
            s.replace(PAGE, BLEED, "/BleedBox [20 20 180 180]")
        }),
        plant(
            "trim_box_outside_the_media_box",
            X1a2003,
            R::BoxNesting,
            |s| {
                s.replace(PAGE, BLEED, "")
                    .replace(PAGE, TRIM, "/TrimBox [10 10 210 190]")
            },
        ),
        plant("art_box_outside_the_crop_box", X6, R::BoxNesting, |s| {
            s.replace(
                PAGE,
                TRIM,
                "/ArtBox [10 10 190 190] /CropBox [50 50 150 150]",
            )
        }),
        plant(
            "bleed_box_outside_the_media_box",
            X32002,
            R::BoxNesting,
            |s| s.replace(PAGE, BLEED, "/BleedBox [-5 -5 205 205]"),
        ),
        plant("separated_page", X1a2001, R::Preseparated, |s| {
            s.insert(
                PAGE,
                " /SeparationInfo <</DeviceColorant /Cyan /Pages [3 0 R]>>",
            )
        }),
        plant(
            "annotation_on_the_trim_box",
            X4,
            R::AnnotationPlacement,
            |s| {
                s.insert(
                    PAGE,
                    " /Annots [<</Type /Annot /Subtype /Square /Rect [50 50 90 90]>>]",
                )
            },
        ),
        plant(
            "annotation_on_the_bleed",
            X1a2003,
            R::AnnotationPlacement,
            |s| {
                s.insert(
                    PAGE,
                    " /Annots [<</Type /Annot /Subtype /Square /Rect [0 0 7 7]>>]",
                )
            },
        ),
        plant(
            "printer_mark_on_the_trim_box",
            X1a2003,
            R::AnnotationPlacement,
            |s| {
                s.insert(
                    PAGE,
                    " /Annots [<</Type /Annot /Subtype /PrinterMark /Rect [0 0 12 12]>>]",
                )
            },
        ),
        plant(
            "x6_annotation_without_appearance",
            X6,
            R::AnnotationAppearance,
            |s| s.replace(ANNOTATION, "/AP <</N 14 0 R>>", ""),
        ),
        plant(
            "x6_annotation_that_does_not_print",
            X6,
            R::AnnotationAppearance,
            |s| s.replace(ANNOTATION, "/F 4", "/F 0"),
        ),
        plant("x6_hidden_annotation", X6, R::AnnotationAppearance, |s| {
            s.replace(ANNOTATION, "/F 4", "/F 6")
        }),
        plant("movie_annotation", X32003, R::AnnotationType, |s| {
            s.insert(
                PAGE,
                " /Annots [<</Type /Annot /Subtype /Movie /Rect [0 0 4 4]>>]",
            )
        }),
        plant("font_not_embedded", X4, R::FontEmbedding, |s| {
            s.replace(DESCRIPTOR, "/FontFile2 9 0 R", "")
        }),
        plant(
            "standard_font_not_embedded",
            X1a2001,
            R::FontEmbedding,
            |s| s.object(FONT, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>"),
        ),
        plant(
            "composite_font_not_embedded",
            X32003,
            R::FontEmbedding,
            |s| {
                s.object(
                    FONT,
                    "<</Type /Font /Subtype /Type0 /BaseFont /Song /Encoding /Identity-H \
                     /DescendantFonts [<</Type /Font /Subtype /CIDFontType2 /BaseFont /Song \
                     /FontDescriptor <</Type /FontDescriptor /FontName /Song>>>>]>>",
                )
            },
        ),
        plant(
            "invisible_text_without_font_file",
            X32003,
            R::FontEmbedding,
            |s| {
                s.object(NEW, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>")
                    .replace(RESOURCES, "/Font <<", "/Font <</F2 30 0 R ")
                    .draw("BT 3 Tr /F2 9 Tf (scan) Tj ET")
            },
        ),
        plant("font_in_a_type3_glyph", X4, R::FontEmbedding, |s| {
            s.object(NEW, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>")
                .object(
                    NEW + 1,
                    "<</Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] \
                         /FontMatrix [1 0 0 1 0 0] /FirstChar 97 /LastChar 97 /Widths [1] \
                         /Encoding <</Differences [97 /a]>> /CharProcs <</a 32 0 R>> \
                         /Resources <</Font <</F2 30 0 R>>>>>>",
                )
                .stream(NEW + 2, "", b"1 0 d0 BT /F2 1 Tf (x) Tj ET")
                .replace(RESOURCES, "/Font <<", "/Font <</F3 31 0 R ")
                .draw("BT /F3 9 Tf 0 0 0 1 k [(a)] TJ ET")
        }),
        plant("font_in_a_direct_type3_font", X4, R::FontEmbedding, |s| {
            s.object(NEW, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>")
                .stream(NEW + 1, "", b"1 0 d0 BT /F2 1 Tf (x) Tj ET")
                .replace(
                    RESOURCES,
                    "/Font <<",
                    "/Font <</F3 <</Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] \
                         /FontMatrix [1 0 0 1 0 0] /FirstChar 97 /LastChar 97 /Widths [1] \
                         /Encoding <</Differences [97 /a]>> /CharProcs <</a 31 0 R>> \
                         /Resources <</Font <</F2 30 0 R>>>>>> ",
                )
                .draw("BT /F3 9 Tf 0 0 0 1 k [(a)] TJ ET")
        }),
        plant(
            "font_name_of_the_page_in_an_appearance",
            X6,
            R::Unreadable,
            |s| {
                s.stream(
                    NEW,
                    "/Type /XObject /Subtype /Form /BBox [0 0 40 40]",
                    b"BT /F1 9 Tf 0 0 0 1 k (a) Tj ET",
                )
                .replace(ANNOTATION, "/N 14 0 R", "/N 30 0 R")
            },
        ),
        plant("open_type_in_pdf_14", X1a2003, R::FontFormat, |s| {
            s.replace(DESCRIPTOR, "/FontFile2 9 0 R", "/FontFile3 30 0 R")
                .stream(NEW, "/Subtype /OpenType", OPEN_TYPE)
        }),
    ]
}

fn color_violations() -> Vec<Planted> {
    use PdfXRuleId as R;
    vec![
        plant("x1a_device_rgb", X1a2001, R::DeviceColor, |s| {
            s.draw("1 0 0 rg 20 20 5 5 re f")
        }),
        plant(
            "x1a_device_rgb_stroke_in_a_form",
            X1a2003,
            R::DeviceColor,
            |s| s.replace(FORM, "0 1 1 0 K", "0 1 1 RG"),
        ),
        plant(
            "x3_device_rgb_with_a_cmyk_intent",
            X32002,
            R::DeviceColor,
            |s| s.replace(IMAGE, "/DeviceCMYK", "/DeviceRGB"),
        ),
        plant(
            "x4_rgb_alternate_with_a_cmyk_intent",
            X4,
            R::DeviceColor,
            |s| s.replace(RESOURCES, "/Orange /DeviceCMYK", "/Orange /DeviceRGB"),
        ),
        plant(
            "x4_rgb_blend_space_with_a_cmyk_intent",
            X4,
            R::DeviceColor,
            |s| s.replace(PAGE, "/CS /DeviceCMYK", "/CS /DeviceRGB"),
        ),
        plant("x6_rgb_in_a_tiling_pattern", X6, R::DeviceColor, |s| {
            s.replace(15, "1 0 0 0 k", "1 0 0 rg")
        }),
        plant("x6_rgb_in_an_annotation", X6, R::DeviceColor, |s| {
            s.replace(ANNOTATION, "/N 14 0 R", "/N <</On 30 0 R>>")
                .stream(
                    NEW,
                    "/Type /XObject /Subtype /Form /BBox [0 0 9 9]",
                    b"1 0 0 rg 0 0 9 9 re f",
                )
        }),
        plant("x4_rgb_in_a_soft_mask_group", X4, R::DeviceColor, |s| {
            s.replace(
                RESOURCES,
                GSTATE,
                "/ExtGState <</Mask <</SMask <</S /Luminosity /G 30 0 R>>>> ",
            )
            .stream(
                NEW,
                "/Type /XObject /Subtype /Form /BBox [0 0 9 9] \
                     /Group <</S /Transparency /CS /DeviceCMYK>>",
                b"1 0 0 rg 0 0 9 9 re f",
            )
            .draw("/Mask gs")
        }),
        plant("x4_gray_with_an_rgb_intent", X4, R::DeviceGray, |s| {
            *s = rgb_press(X4);
            s.replace(CONTENT, "1 0 0 RG", "0 G")
        }),
        plant("x1a_icc_based", X1a2001, R::ManagedColor, |s| {
            s.stream(NEW, "/N 3", SRGB)
                .replace(RESOURCES, SPACES, "/ColorSpace <</Web [/ICCBased 30 0 R] ")
                .draw(&format!("/Web cs 1 0 0 scn{PAINT}"))
        }),
        plant("x1a_lab_behind_an_index", X1a2003, R::ManagedColor, |s| {
            s.replace(
                RESOURCES,
                SPACES,
                "/ColorSpace <</Table [/Indexed [/Lab <</WhitePoint [0.9 1 0.8]>>] 0 <000000>] ",
            )
            .draw(&format!("/Table cs 0 sc{PAINT}"))
        }),
        plant("x1a_default_cmyk", X1a2003, R::ManagedColor, |s| {
            s.replace(
                RESOURCES,
                SPACES,
                "/ColorSpace <</DefaultCMYK [/ICCBased 10 0 R] ",
            )
        }),
        plant("damaged_icc_profile", X4, R::IccProfile, |s| {
            s.stream(20, "/N 3", b"not a profile")
        }),
        plant("icc_profile_with_wrong_n", X32003, R::IccProfile, |s| {
            s.stream(20, "/N 4", SRGB)
        }),
        plant(
            "x4_icc_based_with_the_output_profile",
            X4,
            R::IccProfile,
            |s| {
                s.replace(
                    RESOURCES,
                    SPACES,
                    "/ColorSpace <</Press [/ICCBased 10 0 R] ",
                )
                .draw(&format!("/Press cs 0 0 0 1 scn{PAINT}"))
            },
        ),
        plant(
            "two_alternates_of_a_spot_color",
            X4,
            R::SpotAlternate,
            |s| {
                s.replace(
                    RESOURCES,
                    SPACES,
                    "/ColorSpace <</Other [/Separation /Orange /DeviceCMYK <</FunctionType 2 \
                     /Domain [0 1] /C0 [0 0 0 0] /C1 [1 0 0 0] /N 1>>] ",
                )
                .draw(&format!("/Other cs 1 scn{PAINT}"))
            },
        ),
        plant("x1a_opacity", X1a2003, R::Transparency, |s| {
            s.replace(RESOURCES, GSTATE, "/ExtGState <</Glass <</ca 0.5>> ")
                .draw("/Glass gs")
        }),
        plant("x3_blend_mode", X32002, R::Transparency, |s| {
            s.replace(RESOURCES, GSTATE, "/ExtGState <</Glass <</BM /Multiply>> ")
                .draw("/Glass gs")
        }),
        plant("x3_soft_mask", X32003, R::Transparency, |s| {
            s.insert(IMAGE, "/SMask 30 0 R").stream(
                NEW,
                "/Type /XObject /Subtype /Image /Width 2 /Height 1 /BitsPerComponent 8 \
                     /ColorSpace /DeviceGray",
                &[0, 255],
            )
        }),
        plant("x1a_transparency_group", X1a2001, R::Transparency, |s| {
            s.insert(FORM, "/Group <</S /Transparency>>")
        }),
        plant("transfer_function", X4, R::TransferFunction, |s| {
            s.replace(RESOURCES, GSTATE, "/ExtGState <</Curve <</TR 16 0 R>> ")
                .draw("/Curve gs")
        }),
        plant("halftone_phase", X4, R::Halftone, |s| {
            s.replace(RESOURCES, GSTATE, "/ExtGState <</Screen <</HTP [1 1]>> ")
                .draw("/Screen gs")
        }),
        plant("halftone_name", X1a2001, R::Halftone, |s| {
            s.replace(
                RESOURCES,
                GSTATE,
                "/ExtGState <</Screen <</HT <</Type /Halftone /HalftoneType 5 /Default \
                     <</Type /Halftone /HalftoneType 1 /HalftoneName (Own) /Frequency 60 \
                     /Angle 45 /SpotFunction /Round>>>>>> ",
            )
            .draw("/Screen gs")
        }),
        plant("threshold_halftone", X32002, R::Halftone, |s| {
            s.replace(RESOURCES, GSTATE, "/ExtGState <</Screen <</HT 30 0 R>> ")
                .stream(
                    NEW,
                    "/Type /Halftone /HalftoneType 6 /Width 1 /Height 1",
                    &[128],
                )
                .draw("/Screen gs")
        }),
    ]
}

fn rgb_press(profile: PdfXProfile) -> Sheet {
    let mut sheet = valid(profile);
    sheet
        .stream(PROFILE, "/N 3", &icc(b"prtr", b"RGB "))
        .stream(
            CONTENT,
            "",
            b"1 0 0 rg 1 0 0 RG 20 20 50 50 re B /Spot cs 1 scn 90 20 50 50 re f",
        )
        .replace(RESOURCES, "/Orange /DeviceCMYK", "/Orange /DeviceRGB")
        .replace(TINT, "[0 0 0 0]", "[1 1 1]")
        .replace(TINT, "[0 0.5 1 0]", "[1 0.5 0]");
    if matches!(profile, X4 | X6) {
        sheet.replace(PAGE, "/CS /DeviceCMYK", "/CS /DeviceRGB");
    }
    sheet
}

#[test]
fn a_planted_violation_breaks_its_rule_and_no_other_rule() {
    let mut planted_rules = HashSet::new();
    for Planted {
        name,
        profile,
        rule,
        change,
    } in planted()
    {
        let mut sheet = valid(profile);
        change(&mut sheet);
        let report = check(&sheet, profile);
        assert_eq!(rules(&report), [rule], "{name}: {:#?}", report.findings);
        let warns = rule.severity(profile) == CheckSeverity::Warning;
        assert_eq!(report.is_conforming(), warns, "{name}");
        planted_rules.insert(rule);
    }
    let missing: Vec<_> = PdfXRuleId::ALL
        .iter()
        .filter(|&&rule| rule != PdfXRuleId::Encryption && !planted_rules.contains(&rule))
        .collect();
    assert!(missing.is_empty(), "no planted violation for {missing:?}");
}

#[test]
fn an_encrypted_file_is_a_finding_and_not_an_error() {
    let mut sheet = valid(X4);
    sheet.trailer.push_str(" /Encrypt <</Filter /Standard>>");
    let source = SliceSource(sheet.bytes());
    let report = check_pdfx_source(&source, CosLimits::default(), X4).unwrap();
    assert_eq!(rules(&report), [PdfXRuleId::Encryption]);
    assert!(!report.is_conforming());
}

#[test]
fn a_permitted_feature_is_not_a_finding() {
    let permitted: Vec<(&str, PdfXProfile, Change)> = vec![
        ("the version of an X-1a file has no effect", X1a2001, |s| {
            s.version = "1.7";
            s
        }),
        ("an X-4 file can have an earlier version", X4, |s| {
            s.version = "1.4";
            s
        }),
        ("a registered condition needs no profile", X1a2001, |s| {
            s.replace(
                INTENT,
                "/DestOutputProfile 10 0 R",
                "/RegistryName (http://www.color.org)",
            )
        }),
        ("an art box replaces a trim box", X32003, |s| {
            s.replace(PAGE, "/TrimBox", "/ArtBox")
        }),
        ("a font that shows no text", X1a2001, |s| {
            s.object(NEW, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>")
                .replace(RESOURCES, "/Font <<", "/Font <</F2 30 0 R ")
                .draw("BT /F2 9 Tf () Tj ET")
        }),
        ("invisible text in X-4", X4, |s| {
            s.object(NEW, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>")
                .replace(RESOURCES, "/Font <<", "/Font <</F2 30 0 R ")
                .draw("BT 3 Tr /F2 9 Tf (scan) Tj ET")
        }),
        ("a color that paints nothing", X1a2003, |s| {
            s.draw("1 0 0 rg 0 0 0 1 k 20 20 5 5 re f")
        }),
        ("a default space for RGB", X32002, |s| {
            s.replace(
                RESOURCES,
                SPACES,
                "/ColorSpace <</DefaultRGB [/ICCBased 20 0 R] ",
            )
            .draw("1 0 0 rg 20 20 5 5 re f")
        }),
        ("black generation and undercolor removal", X1a2001, |s| {
            s.replace(
                RESOURCES,
                GSTATE,
                "/ExtGState <</Black <</BG 16 0 R /UCR 16 0 R /TR /Identity /SMask /None \
                 /ca 1.0 /BM /Normal>> ",
            )
            .draw("/Black gs")
        }),
        ("an annotation outside the bleed box", X1a2001, |s| {
            s.insert(
                PAGE,
                " /Annots [<</Type /Annot /Subtype /Text /Rect [0 0 5 200]>>]",
            )
        }),
        ("a printer mark on the bleed", X1a2003, |s| {
            s.insert(
                PAGE,
                " /Annots [<</Type /Annot /Subtype /PrinterMark /Rect [0 0 9 9]>>]",
            )
        }),
        ("a link to a web page in X-6", X6, |s| {
            s.insert(ANNOTATION, " /A <</S /URI /URI (https://example.org)>>")
        }),
        ("a structure type with the name of an action", X4, |s| {
            s.insert(CATALOG, " /StructTreeRoot <</K <</S /Thread /P 1 0 R>>>>")
        }),
        ("an image with a stencil mask", X1a2001, |s| {
            s.insert(IMAGE, "/Mask [0 1 0 1 0 1 0 1]")
        }),
        ("equal copies of a spot color", X4, |s| {
            let tint = s.objects[&TINT].0.clone();
            s.object(NEW, &tint)
                .replace(
                    RESOURCES,
                    SPACES,
                    "/ColorSpace <</Copy [/Separation /Orange /DeviceCMYK 30 0 R] ",
                )
                .draw("/Copy cs 1 scn 20 20 5 5 re f")
        }),
        ("RGB color with an RGB intent", X32003, |s| {
            *s = rgb_press(X32003);
            s
        }),
        ("gray with an RGB intent in X-6", X6, |s| {
            *s = rgb_press(X6);
            s.replace(FORM, "0 1 1 0 K", "0 G").draw("0 g 0 0 5 5 re f")
        }),
        (
            "a page intent replaces the document intent in X-6",
            X6,
            |s| {
                *s = rgb_press(X6);
                s.replace(FORM, "0 1 1 0 K", "0 G")
                    .stream(NEW, "/N 4", &icc(b"prtr", b"CMYK"))
                    .object(
                        NEW + 1,
                        "<</Type /OutputIntent /S /GTS_PDFX /OutputConditionIdentifier (Other) \
                     /DestOutputProfile 30 0 R>>",
                    )
                    .replace(CATALOG, "[11 0 R]", "[31 0 R]")
            },
        ),
        (
            "an earlier PDF/X version leaves X-4 metadata in XMP only",
            X4,
            |s| s.object(INFO, "<<>>"),
        ),
    ];
    for (name, profile, change) in permitted {
        let mut sheet = valid(profile);
        change(&mut sheet);
        assert_eq!(check(&sheet, profile).findings, [], "{name}");
    }
}

#[test]
fn a_finding_names_its_page_and_its_object() {
    let mut sheet = valid(X1a2003);
    sheet
        .replace(2, "/Kids [3 0 R] /Count 1", "/Kids [3 0 R 30 0 R] /Count 2")
        .object(
            NEW,
            &format!(
                "<</Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] {TRIM} \
                 /Resources <</XObject <</Image 32 0 R>>>> /Contents 31 0 R>>"
            ),
        )
        .stream(NEW + 1, "", b"/Image Do")
        .stream(
            NEW + 2,
            "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 \
             /ColorSpace /DeviceRGB",
            &[0, 0, 0],
        );
    let report = check(&sheet, X1a2003);
    let [finding] = report.findings.as_slice() else {
        panic!("{:#?}", report.findings);
    };
    assert_eq!(finding.rule.id(), "pdfx.color.device");
    assert_eq!(finding.page, Some(2));
    assert_eq!(finding.object.map(|object| object.num), Some(NEW + 2));
    assert_eq!(finding.message, "PDF/X-1a:2003 does not permit DeviceRGB");
}

#[test]
fn streams_that_show_each_other_end_the_check() {
    let mut sheet = valid(X4);
    sheet
        .replace(
            FORM,
            "/Resources <<>>",
            "/Resources <</XObject <</Again 14 0 R>>>>",
        )
        .replace(FORM, "re S", "re S /Again Do")
        .replace(
            RESOURCES,
            SPACES,
            "/ColorSpace <</Loop 30 0 R /DefaultRGB /DeviceRGB ",
        )
        .object(NEW, "[/Indexed 30 0 R 1 <0000>]")
        .draw("/Loop cs 1 sc 20 20 5 5 re f");
    assert_eq!(rules(&check(&sheet, X4)), [PdfXRuleId::Unreadable]);
}

#[test]
fn a_document_with_too_much_repeated_content_reaches_a_limit() {
    let mut sheet = valid(X4);
    let fonts: String = (0..200)
        .map(|at| format!("/M{at} <</Type /Font /Subtype /Type1 /BaseFont /M{at}>> "))
        .collect();
    let draws: String = (0..200)
        .map(|at| format!("/M{at} 1 Tf /Form Do "))
        .collect();
    sheet
        .replace(RESOURCES, "/Font <<", &format!("/Font <<{fonts}"))
        .stream(
            FORM,
            "/Type /XObject /Subtype /Form /BBox [0 0 9 9]",
            "0 0 m ".repeat(100).as_bytes(),
        )
        .draw(&draws);
    let limits = CosLimits {
        max_content_ops: 10_000,
        ..CosLimits::default()
    };
    let source = SliceSource(sheet.bytes());
    let doc = CosDoc::open(&source, limits).unwrap();
    let result = check_pdfx(&doc, X4);
    assert!(
        matches!(result, Err(CosError::Limit(Limit::ContentOps))),
        "{result:?}"
    );
}

#[test]
fn a_damaged_file_gives_a_report_or_an_error() {
    const ROUNDS: usize = 100;
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut random = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let mut sheets: Vec<Vec<u8>> = PdfXProfile::ALL
        .iter()
        .map(|&profile| {
            valid(profile)
                .object(FONT, "<<>>")
                .stream(9, "", b"")
                .bytes()
        })
        .collect();
    sheets.push(invoice(InvoiceKind::FacturX).stream(9, "", b"").bytes());
    let mut reports = 0;
    for sheet in &sheets {
        for round in 0..ROUNDS {
            let mut bytes = sheet.clone();
            for _ in 0..=random(6) {
                let from = random(bytes.len());
                let to = random(bytes.len());
                match random(3) {
                    0 => bytes[to] = random(256) as u8,
                    1 => bytes[to] = bytes[from],
                    _ => {
                        let len = random(24).min(bytes.len() - from.max(to));
                        bytes.copy_within(from..from + len, to);
                    }
                }
            }
            let limits = CosLimits {
                policy: [ParsePolicy::Strict, ParsePolicy::Repair][round % 2],
                ..CosLimits::default()
            };
            let source = SliceSource(bytes);
            let Ok(doc) = CosDoc::open(&source, limits) else {
                continue;
            };
            for profile in PdfXProfile::ALL {
                reports += usize::from(check_pdfx(&doc, profile).is_ok());
            }
            reports += usize::from(check_facturx(&doc).is_ok());
        }
    }
    assert!(reports > sheets.len() * ROUNDS, "{reports} reports");
}

const INVOICE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rsm:CrossIndustryInvoice \
    xmlns:rsm=\"urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100\" \
    xmlns:ram=\"urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100\">\
    <rsm:ExchangedDocument><ram:ID>A &amp; 1</ram:ID></rsm:ExchangedDocument>\
    </rsm:CrossIndustryInvoice>";
const FILE_SPEC: u32 = 21;
const FILE: u32 = 22;

#[derive(Clone, Copy)]
enum InvoiceKind {
    FacturX,
    XRechnung,
    Zugferd,
}

fn invoice(kind: InvoiceKind) -> Sheet {
    let (prefix, namespace, file, version, level) = match kind {
        InvoiceKind::FacturX => ("fx", "factur-x", "factur-x.xml", "1.0", "EN 16931"),
        InvoiceKind::XRechnung => ("fx", "factur-x", "xrechnung.xml", "3.0", "XRECHNUNG"),
        InvoiceKind::Zugferd => ("zf", "zugferd", "zugferd-invoice.xml", "2p0", "BASIC"),
    };
    let uri = format!("urn:{namespace}:pdfa:CrossIndustryDocument:invoice:1p0#");
    let properties: String = [
        "DocumentFileName",
        "DocumentType",
        "Version",
        "ConformanceLevel",
    ]
    .iter()
    .map(|name| {
        format!(
            "<rdf:li rdf:parseType=\"Resource\"><pdfaProperty:name>{name}</pdfaProperty:name>\
                 <pdfaProperty:valueType>Text</pdfaProperty:valueType>\
                 <pdfaProperty:category>external</pdfaProperty:category>\
                 <pdfaProperty:description>{name}</pdfaProperty:description></rdf:li>"
        )
    })
    .collect();
    let metadata = format!(
        "<rdf:Description rdf:about=\"\" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\">\
         <pdfaid:part>3</pdfaid:part><pdfaid:conformance>B</pdfaid:conformance>\
         </rdf:Description>\
         <rdf:Description rdf:about=\"\" xmlns:{prefix}=\"{uri}\">\
         <{prefix}:DocumentType>INVOICE</{prefix}:DocumentType>\
         <{prefix}:DocumentFileName>{file}</{prefix}:DocumentFileName>\
         <{prefix}:Version>{version}</{prefix}:Version>\
         <{prefix}:ConformanceLevel>{level}</{prefix}:ConformanceLevel></rdf:Description>\
         <rdf:Description rdf:about=\"\" \
         xmlns:pdfaExtension=\"http://www.aiim.org/pdfa/ns/extension/\" \
         xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\" \
         xmlns:pdfaProperty=\"http://www.aiim.org/pdfa/ns/property#\">\
         <pdfaExtension:schemas><rdf:Bag><rdf:li rdf:parseType=\"Resource\">\
         <pdfaSchema:schema>Invoice PDFA Extension Schema</pdfaSchema:schema>\
         <pdfaSchema:namespaceURI>{uri}</pdfaSchema:namespaceURI>\
         <pdfaSchema:prefix>{prefix}</pdfaSchema:prefix>\
         <pdfaSchema:property><rdf:Seq>{properties}</rdf:Seq></pdfaSchema:property>\
         </rdf:li></rdf:Bag></pdfaExtension:schemas></rdf:Description>"
    );
    let mut sheet = Sheet {
        version: "1.7",
        objects: BTreeMap::new(),
        trailer: "/Root 1 0 R /Info 5 0 R /ID [<0123456789ABCDEF0123456789ABCDEF> \
                  <0123456789ABCDEF0123456789ABCDEF>]"
            .to_owned(),
    };
    add_font(&mut sheet);
    sheet
        .object(
            CATALOG,
            "<</Type /Catalog /Pages 2 0 R /Metadata 6 0 R /AF [21 0 R] \
             /Names <</EmbeddedFiles <</Kids [23 0 R]>>>> \
             /OutputIntents [<</Type /OutputIntent /S /GTS_PDFA1 \
             /OutputConditionIdentifier (sRGB) /DestOutputProfile 10 0 R>>]>>",
        )
        .object(2, "<</Type /Pages /Kids [3 0 R] /Count 1>>")
        .object(
            PAGE,
            "<</Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] \
             /Resources <</Font <</F1 7 0 R>>>> /Contents 4 0 R>>",
        )
        .stream(CONTENT, "", b"BT /F1 12 Tf 20 160 Td (Invoice) Tj ET")
        .object(
            INFO,
            "<</Title (Sheet) /Creator (Test) /CreationDate (D:20260102030405Z) \
             /ModDate (D:20260102030405Z)>>",
        )
        .stream(XMP, "/Type /Metadata /Subtype /XML", &xmp(&metadata))
        .stream(PROFILE, "/N 3", SRGB)
        .object(
            23,
            &format!("<</Limits [({file}) ({file})] /Names [({file}) 21 0 R]>>"),
        )
        .object(
            FILE_SPEC,
            &format!(
                "<</Type /Filespec /F ({file}) /UF ({file}) /Desc (Invoice) \
                 /AFRelationship /Alternative /EF <</F 22 0 R /UF 22 0 R>>>>"
            ),
        )
        .stream(
            FILE,
            "/Type /EmbeddedFile /Subtype /text#2Fxml /Params <</ModDate (D:20260102030405Z)>>",
            INVOICE.as_bytes(),
        );
    sheet
}

fn check_invoice(sheet: &Sheet) -> FacturXReport {
    let source = SliceSource(sheet.bytes());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    check_facturx(&doc).unwrap()
}

#[test]
fn a_valid_invoice_of_each_kind_has_no_finding() {
    for (kind, file, level) in [
        (InvoiceKind::FacturX, "factur-x.xml", "EN 16931"),
        (InvoiceKind::XRechnung, "xrechnung.xml", "XRECHNUNG"),
        (InvoiceKind::Zugferd, "zugferd-invoice.xml", "BASIC"),
    ] {
        let report = check_invoice(&invoice(kind));
        assert_eq!(report.findings, [], "{file}");
        assert_eq!(report.file_name.as_deref(), Some(file));
        assert_eq!(report.level.as_deref(), Some(level));
        assert!(report.is_conforming());
    }
}

fn invoice_case(
    name: &'static str,
    rule: FacturXRuleId,
    change: Change,
) -> (&'static str, FacturXRuleId, Change) {
    (name, rule, change)
}

fn planted_invoices() -> Vec<(&'static str, FacturXRuleId, Change)> {
    use FacturXRuleId as R;
    vec![
        invoice_case("facturx_pdfa2", R::PdfA3, |s| {
            s.replace(XMP, "part>3<", "part>2<")
        }),
        invoice_case("facturx_no_invoice", R::InvoiceFile, |s| {
            s.replace(FILE_SPEC, "/F (factur-x.xml)", "/F (a.xml)")
                .replace(FILE_SPEC, "/UF (factur-x.xml)", "/UF (a.xml)")
        }),
        invoice_case("facturx_two_invoices", R::InvoiceFile, |s| {
            let copy = s.objects[&FILE_SPEC].0.clone();
            s.object(NEW, &copy)
                .replace(CATALOG, "/AF [21 0 R]", "/AF [21 0 R 30 0 R]")
        }),
        invoice_case("facturx_no_file_stream", R::InvoiceFile, |s| {
            s.replace(FILE_SPEC, "/EF <</F 22 0 R /UF 22 0 R>>", "")
        }),
        invoice_case("facturx_no_af", R::AssociatedFile, |s| {
            s.replace(CATALOG, "/AF [21 0 R]", "")
        }),
        invoice_case("facturx_not_in_the_name_tree", R::EmbeddedFiles, |s| {
            s.replace(CATALOG, "/EmbeddedFiles", "/Other")
        }),
        invoice_case("facturx_no_f", R::FileName, |s| {
            s.replace(FILE_SPEC, "/F (factur-x.xml)", "")
        }),
        invoice_case("facturx_relationship_unspecified", R::Relationship, |s| {
            s.replace(FILE_SPEC, "/Alternative", "/Unspecified")
        }),
        invoice_case("facturx_no_relationship", R::Relationship, |s| {
            s.replace(FILE_SPEC, "/AFRelationship /Alternative", "")
        }),
        invoice_case(
            "facturx_minimum_as_alternative",
            R::RelationshipForLevel,
            |s| s.replace(XMP, "EN 16931", "MINIMUM"),
        ),
        invoice_case("facturx_application_xml", R::MediaType, |s| {
            s.replace(FILE, "/text#2Fxml", "/application#2Fxml")
        }),
        invoice_case("facturx_no_mod_date", R::ModDate, |s| {
            s.replace(FILE, "/Params <</ModDate (D:20260102030405Z)>>", "")
        }),
        invoice_case("facturx_unclosed_xml", R::InvoiceXml, |s| {
            s.replace(FILE, "</rsm:CrossIndustryInvoice>", "")
        }),
        invoice_case("facturx_undeclared_prefix", R::InvoiceXml, |s| {
            s.replace(FILE, "xmlns:ram", "xmlns:other")
        }),
        invoice_case("facturx_ubl_root", R::InvoiceRoot, |s| {
            s.stream(
                FILE,
                "/Type /EmbeddedFile /Subtype /text#2Fxml \
                     /Params <</ModDate (D:20260102030405Z)>>",
                b"<Invoice xmlns=\"urn:oasis:names:specification:ubl:schema:xsd:Invoice-2\"/>",
            )
        }),
        invoice_case("facturx_no_properties", R::Metadata, |s| {
            s.replace(XMP, "xmlns:fx=\"urn:factur-x:", "xmlns:fx=\"urn:other:")
        }),
        invoice_case("facturx_order", R::DocumentType, |s| {
            s.replace(XMP, "INVOICE", "ORDER")
        }),
        invoice_case("facturx_other_name_in_xmp", R::DocumentFileName, |s| {
            s.replace(XMP, "FileName>factur-x.xml", "FileName>invoice.xml")
        }),
        invoice_case("facturx_no_version", R::Version, |s| {
            s.replace(XMP, "<fx:Version>1.0</fx:Version>", "")
        }),
        invoice_case("facturx_unknown_level", R::ConformanceLevel, |s| {
            s.replace(XMP, "EN 16931", "COMFORT")
        }),
        invoice_case(
            "facturx_xrechnung_level_with_factur_x_file",
            R::ConformanceLevel,
            |s| s.replace(XMP, "EN 16931", "XRECHNUNG"),
        ),
    ]
}

#[test]
fn a_planted_violation_of_an_invoice_breaks_its_rule() {
    let mut planted_rules = HashSet::new();
    for (name, rule, change) in planted_invoices() {
        let mut sheet = invoice(InvoiceKind::FacturX);
        change(&mut sheet);
        let report = check_invoice(&sheet);
        let found: Vec<_> = report.findings.iter().map(|finding| finding.rule).collect();
        assert_eq!(found, [rule], "{name}: {:#?}", report.findings);
        let warns = rule.severity() == CheckSeverity::Warning;
        assert_eq!(report.is_conforming(), warns, "{name}");
        planted_rules.insert(rule);
    }
    let missing: Vec<_> = FacturXRuleId::ALL
        .iter()
        .filter(|rule| !planted_rules.contains(rule))
        .collect();
    assert!(missing.is_empty(), "no planted violation for {missing:?}");
}

#[test]
fn utf16_metadata_and_invoices_are_readable() {
    let utf16 = |text: &str| -> Vec<u8> {
        let units = std::iter::once(0xFEFF).chain(text.encode_utf16());
        units.flat_map(u16::to_le_bytes).collect()
    };
    let mut sheet = invoice(InvoiceKind::FacturX);
    for num in [XMP, FILE] {
        let data = sheet.objects.get_mut(&num).unwrap().1.as_mut().unwrap();
        *data = utf16(&String::from_utf8(std::mem::take(data)).unwrap());
    }
    assert_eq!(check_invoice(&sheet).findings, []);
}

#[test]
fn rule_identifiers_are_unique() {
    let pdfx = PdfXRuleId::ALL.iter().map(|rule| rule.id());
    let facturx = FacturXRuleId::ALL.iter().map(|rule| rule.id());
    let mut seen = HashSet::new();
    for id in pdfx.chain(facturx) {
        assert!(seen.insert(id), "{id} occurs two times");
    }
}

#[test]
#[ignore = "writes files for qpdf, Ghostscript and veraPDF, LIM-645"]
fn write_the_fixtures() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("pdfx");
    let write = |kind: &str, name: &str, sheet: &Sheet| {
        let folder = folder.join(kind);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name).with_extension("pdf"), sheet.bytes()).unwrap();
    };
    for profile in PdfXProfile::ALL {
        let name = profile.name().replace(['/', ':'], "-");
        write("valid", &name, &valid(profile));
    }
    write("valid", "factur-x", &invoice(InvoiceKind::FacturX));
    write("valid", "xrechnung", &invoice(InvoiceKind::XRechnung));
    write("valid", "zugferd", &invoice(InvoiceKind::Zugferd));
    for case in planted() {
        let mut sheet = valid(case.profile);
        write("planted", case.name, (case.change)(&mut sheet));
    }
    for (name, _, change) in planted_invoices() {
        let mut sheet = invoice(InvoiceKind::FacturX);
        write("planted", name, change(&mut sheet));
    }
    println!("{}", folder.display());
}

#[test]
#[ignore = "needs a list of PDF files in WEAVON_PDFX_LIST, LIM-645"]
fn check_a_list_of_files() {
    let list = std::fs::read_to_string(std::env::var("WEAVON_PDFX_LIST").unwrap()).unwrap();
    for path in list.lines() {
        let Ok(bytes) = std::fs::read(path) else {
            println!("{path}\tcannot be read");
            continue;
        };
        let source = SliceSource(bytes);
        for profile in PdfXProfile::ALL {
            let outcome = match check_pdfx_source(&source, CosLimits::default(), profile) {
                Ok(report) if report.is_conforming() => "conforms".to_owned(),
                Ok(report) => rules(&report)
                    .iter()
                    .map(|rule| rule.id())
                    .collect::<Vec<_>>()
                    .join(","),
                Err(error) => format!("error: {error}"),
            };
            println!("{path}\t{profile}\t{outcome}");
        }
        let invoice = CosDoc::open(&source, CosLimits::default())
            .and_then(|doc| check_facturx(&doc))
            .map(|report| report.findings.len());
        println!("{path}\tFactur-X\t{invoice:?}");
    }
}
