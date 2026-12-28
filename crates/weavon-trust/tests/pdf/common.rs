use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosLimits, Dict, IncrementalWriter, ObjRef, Object, parse_object};
use weavon_trust::{
    CheckOptions, Ed25519Backend, FindingKind, HashAlgorithm, KeyBackend, SignatureDraft,
    SignatureKind, SignatureReport, SigningPolicy, check_signatures,
};

pub(crate) const SIGNED_AT: i64 = 1_780_272_000;

pub(crate) fn data(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(path).unwrap()
}

pub(crate) fn signer() -> Ed25519Backend {
    Ed25519Backend::new([7; 32], [data("signer.der"), data("issuing.der")])
}

pub(crate) fn check(file: &[u8]) -> Vec<SignatureReport> {
    check_signatures(file, &CheckOptions::default()).unwrap()
}

pub(crate) fn findings(file: &[u8]) -> Vec<FindingKind> {
    let reports = check(file);
    let found = reports[0].findings.iter().map(|finding| finding.kind);
    found.collect()
}

pub(crate) fn object(text: &str) -> Object {
    parse_object(text.as_bytes(), &CosLimits::default()).unwrap()
}

pub(crate) fn dict(text: &str) -> Dict {
    object(text).as_dict().unwrap().clone()
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Style {
    Table,
    Stream,
}

pub(crate) struct Base {
    objects: Vec<(u32, Vec<u8>)>,
    style: Style,
}

fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
    let head = format!("<<{entries}/Length {}>>\nstream\n", data.len());
    [head.as_bytes(), data, b"\nendstream"].concat()
}

fn page_text(lines: &[&str]) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        let y = 700 - 40 * index;
        out.push_str(&format!("BT /F1 14 Tf 72 {y} Td ({line}) Tj ET\n"));
    }
    out
}

pub(crate) const CATALOG: u32 = 1;
pub(crate) const PAGES: u32 = 2;
pub(crate) const PAGE_1: u32 = 3;
pub(crate) const PAGE_2: u32 = 4;
pub(crate) const FONT: u32 = 5;
pub(crate) const CONTENT_1: u32 = 6;
pub(crate) const CONTENT_2: u32 = 7;
pub(crate) const IMAGE: u32 = 8;
pub(crate) const FORM_XOBJECT: u32 = 9;
pub(crate) const UNUSED_RESOURCES: u32 = 10;
pub(crate) const INFO: u32 = 11;
pub(crate) const NOTE: u32 = 12;
pub(crate) const ACRO_FORM: u32 = 13;
pub(crate) const NAME_FIELD: u32 = 14;
pub(crate) const AGREE_FIELD: u32 = 15;
pub(crate) const RADIO_FIELD: u32 = 16;
pub(crate) const RADIO_A: u32 = 17;
pub(crate) const RADIO_B: u32 = 18;
pub(crate) const COMBO_FIELD: u32 = 19;
pub(crate) const EMPTY_SIGNATURE: u32 = 20;
pub(crate) const LAYER: u32 = 25;
pub(crate) const STRUCTURE: u32 = 26;
pub(crate) const PARAGRAPH: u32 = 27;

impl Base {
    pub(crate) fn contract() -> Self {
        let mut base = Base {
            objects: Vec::new(),
            style: Style::Table,
        };
        base.set(CATALOG, "<</Type/Catalog/Pages 2 0 R>>");
        base.set(
            PAGES,
            "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2/MediaBox[0 0 612 792]\
             /Resources<</Font<</F1 5 0 R>>/XObject<</Logo 8 0 R/Seal 9 0 R>>>>>>",
        );
        base.set(
            PAGE_1,
            "<</Type/Page/Parent 2 0 R/Contents 6 0 R/Annots[12 0 R]>>",
        );
        base.set(PAGE_2, "<</Type/Page/Parent 2 0 R/Contents 7 0 R>>");
        base.set(
            FONT,
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>",
        );
        let first = page_text(&[
            "The buyer pays 100 EUR to the seller.",
            "The seller is Ann.",
        ]);
        base.stream(
            CONTENT_1,
            "",
            &format!("{first}q 40 0 0 40 500 700 cm /Logo Do Q\nq 1 0 0 1 400 500 cm /Seal Do Q\n"),
        );
        base.stream(CONTENT_2, "", &page_text(&["The contract ends in 2030."]));
        base.objects.push((
            IMAGE,
            stream(
                "/Type/XObject/Subtype/Image/Width 2/Height 2/BitsPerComponent 8\
                 /ColorSpace/DeviceGray",
                &[0, 255, 255, 0],
            ),
        ));
        base.stream(
            FORM_XOBJECT,
            "/Type/XObject/Subtype/Form/BBox[0 0 100 20]/Resources<</Font<</F1 5 0 R>>>>",
            "BT /F1 10 Tf 2 6 Td (Seal of Ann) Tj ET",
        );
        base.set(
            UNUSED_RESOURCES,
            "<</Font<</F1 5 0 R>>/XObject<</Logo 9 0 R/Seal 8 0 R>>>>",
        );
        base.set(INFO, "<</Title(Contract)/ModDate(D:20260101000000Z)>>");
        base.set(
            NOTE,
            "<</Type/Annot/Subtype/Text/Rect[540 600 560 620]/Contents(Read this)/F 4>>",
        );
        base
    }

    pub(crate) fn form() -> Self {
        let mut base = Base::contract();
        base.add(CATALOG, "/AcroForm 13 0 R");
        base.set(
            PAGE_1,
            "<</Type/Page/Parent 2 0 R/Contents 6 0 R/Annots[12 0 R 14 0 R 15 0 R 17 0 R 18 0 R \
             19 0 R 20 0 R]>>",
        );
        base.set(
            ACRO_FORM,
            "<</Fields[14 0 R 15 0 R 16 0 R 19 0 R 20 0 R]/DA(/F1 12 Tf 0 g)\
             /DR<</Font<</F1 5 0 R>>>>>>",
        );
        base.set(
            NAME_FIELD,
            "<</Type/Annot/Subtype/Widget/FT/Tx/T(name)/Rect[72 400 272 420]/F 4\
             /AA<</K<</S/JavaScript/JS(1)>>>>>>",
        );
        base.set(
            AGREE_FIELD,
            "<</Type/Annot/Subtype/Widget/FT/Btn/T(agree)/Rect[72 360 92 380]/F 4/V/Off/AS/Off\
             /AP<</N<</Yes 21 0 R/Off 22 0 R>>>>>>",
        );
        base.set(
            RADIO_FIELD,
            "<</FT/Btn/Ff 49152/T(term)/V/Off/Kids[17 0 R 18 0 R]>>",
        );
        for (num, state, x) in [(RADIO_A, "Short", 72), (RADIO_B, "Long", 112)] {
            base.set(
                num,
                &format!(
                    "<</Type/Annot/Subtype/Widget/Parent 16 0 R/Rect[{x} 320 {} 340]/F 4/AS/Off\
                     /AP<</N<</{state} 21 0 R/Off 22 0 R>>>>>>",
                    x + 20
                ),
            );
        }
        base.set(
            COMBO_FIELD,
            "<</Type/Annot/Subtype/Widget/FT/Ch/Ff 131072/T(country)/Rect[72 280 272 300]/F 4\
             /Opt[[(DE)(Germany)][(FR)(France)]]>>",
        );
        base.set(
            EMPTY_SIGNATURE,
            "<</Type/Annot/Subtype/Widget/FT/Sig/T(second)/Rect[72 200 272 240]/F 4>>",
        );
        base.stream(
            21,
            "/Type/XObject/Subtype/Form/BBox[0 0 20 20]",
            "4 4 12 12 re f",
        );
        base.stream(22, "/Type/XObject/Subtype/Form/BBox[0 0 20 20]", "");
        base
    }

    pub(crate) fn layered() -> Self {
        let mut base = Base::contract();
        base.add(
            CATALOG,
            "/OCProperties<</OCGs[25 0 R]/D<</Order[25 0 R]/ON[25 0 R]>>>>",
        );
        base.set(LAYER, "<</Type/OCG/Name(Terms)>>");
        base.add(
            PAGE_1,
            "/Resources<</Font<</F1 5 0 R>>/XObject<</Logo 8 0 R/Seal 9 0 R>>\
             /Properties<</L1 25 0 R>>>>",
        );
        let text = page_text(&["The buyer pays 100 EUR.", "The seller can cancel."]);
        let (first, second) = text.split_at(text.find("ET\n").unwrap() + 3);
        base.stream(CONTENT_1, "", &format!("{first}/OC /L1 BDC\n{second}EMC\n"));
        base
    }

    pub(crate) fn tagged() -> Self {
        let mut base = Base::contract();
        base.add(
            CATALOG,
            "/MarkInfo<</Marked true>>/StructTreeRoot 26 0 R/Lang(en)",
        );
        base.set(
            STRUCTURE,
            "<</Type/StructTreeRoot/K[27 0 R]/ParentTree<</Nums[0[27 0 R]]>>/ParentTreeNextKey 1>>",
        );
        base.set(
            PARAGRAPH,
            "<</Type/StructElem/S/P/P 26 0 R/Pg 3 0 R/K 0/ActualText(The buyer pays 100 EUR)>>",
        );
        base
    }

    pub(crate) fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    pub(crate) fn set(&mut self, num: u32, text: &str) {
        self.objects.retain(|(other, _)| *other != num);
        self.objects.push((num, text.as_bytes().to_vec()));
    }

    pub(crate) fn stream(&mut self, num: u32, entries: &str, content: &str) {
        self.objects.retain(|(other, _)| *other != num);
        self.objects
            .push((num, stream(entries, content.as_bytes())));
    }

    pub(crate) fn add(&mut self, num: u32, entries: &str) {
        let object = self.objects.iter_mut().find(|(other, _)| *other == num);
        let text = &mut object.unwrap().1;
        let end = text.len() - 2;
        text.splice(end..end, entries.bytes());
    }

    pub(crate) fn build(&self) -> Vec<u8> {
        let mut file = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let size = self.objects.iter().map(|(num, _)| num + 1).max().unwrap() + 1;
        let mut offsets = vec![0; size as usize];
        for (num, body) in &self.objects {
            offsets[*num as usize] = file.len();
            file.extend(format!("{num} 0 obj\n").bytes());
            file.extend(body);
            file.extend(b"\nendobj\n");
        }
        let start = file.len();
        let id = "/ID[<00112233445566778899AABBCCDDEEFF><00112233445566778899AABBCCDDEEFF>]";
        let trailer = format!("/Size {size}/Root 1 0 R/Info 11 0 R{id}");
        match self.style {
            Style::Table => {
                file.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
                for &offset in &offsets[1..] {
                    let kind = if offset == 0 { "65535 f" } else { "00000 n" };
                    file.extend(format!("{offset:010} {kind} \n").bytes());
                }
                file.extend(format!("trailer\n<<{trailer}>>\n").bytes());
            }
            Style::Stream => {
                let own = size - 1;
                offsets[own as usize] = start;
                let rows: Vec<u8> = offsets
                    .iter()
                    .flat_map(|&offset| {
                        let kind = u8::from(offset != 0);
                        let offset = (offset as u32).to_be_bytes();
                        [&[kind][..], &offset, &[0]].concat()
                    })
                    .collect();
                file.extend(format!("{own} 0 obj\n").bytes());
                file.extend(stream(&format!("/Type/XRef/W[1 4 1]{trailer}"), &rows));
                file.extend(b"\nendobj\n");
            }
        }
        file.extend(format!("startxref\n{start}\n%%EOF\n").bytes());
        file
    }
}

pub(crate) fn sign_as(file: &[u8], field: &str, kind: SignatureKind) -> Vec<u8> {
    let mut draft = SignatureDraft::new(field, SIGNED_AT);
    draft.kind = kind;
    let prepared = draft.prepare(file, &CosLimits::default()).unwrap();
    if kind == SignatureKind::Timestamp {
        let token = timestamp(&prepared.digest(HashAlgorithm::Sha256));
        return prepared.embed(&token).unwrap();
    }
    prepared.sign(&signer(), SigningPolicy::default()).unwrap()
}

pub(crate) fn sign(file: &[u8]) -> Vec<u8> {
    sign_as(file, "first", SignatureKind::Approval)
}

pub(crate) struct Update<'w, 'd, 's> {
    pub(crate) doc: &'d CosDoc<'s>,
    pub(crate) writer: &'w mut IncrementalWriter<'d, 's>,
}

pub(crate) fn r(num: u32) -> ObjRef {
    ObjRef::new(num, 0)
}

impl Update<'_, '_, '_> {
    pub(crate) fn dict(&self, num: u32) -> Dict {
        let object = self.doc.get_object(r(num)).unwrap();
        object.dict().unwrap().clone()
    }

    pub(crate) fn set(&mut self, num: u32, text: &str) {
        self.writer.set_object(r(num), object(text));
    }

    pub(crate) fn edit(&mut self, num: u32, entries: &str) {
        let mut found = self.dict(num);
        for (key, value) in dict(entries).iter() {
            found.insert(key.clone(), value.clone());
        }
        self.writer.set_object(r(num), Object::Dict(found));
    }

    pub(crate) fn stream(&mut self, num: u32, entries: &str, content: &str) {
        let data = content.as_bytes().to_vec();
        self.writer.set_stream(r(num), dict(entries), data);
    }

    pub(crate) fn add(&mut self, text: &str) -> ObjRef {
        self.writer.add_object(object(text))
    }

    pub(crate) fn add_stream(&mut self, entries: &str, content: &str) -> ObjRef {
        self.writer
            .add_stream(dict(entries), content.as_bytes().to_vec())
    }

    pub(crate) fn annotate(&mut self, page: u32, text: &str) -> ObjRef {
        let annotation = self.add(text);
        self.append(page, "Annots", annotation);
        annotation
    }

    pub(crate) fn append(&mut self, num: u32, key: &str, value: ObjRef) {
        let mut found = self.dict(num);
        let mut items = found
            .get(key.as_bytes())
            .and_then(Object::as_array)
            .unwrap_or_default()
            .to_vec();
        items.push(Object::Ref(value));
        found.insert(key, Object::Array(items));
        self.writer.set_object(r(num), Object::Dict(found));
    }
}

pub(crate) fn update(file: &[u8], change: impl FnOnce(&mut Update<'_, '_, '_>)) -> Vec<u8> {
    let source = SliceSource(file);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut writer = IncrementalWriter::new(&doc).unwrap();
    change(&mut Update {
        doc: &doc,
        writer: &mut writer,
    });
    let mut out = Vec::new();
    writer.write_to(&mut out).unwrap();
    out
}

fn tlv(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let value = parts.concat();
    let len = value.len();
    let head = match len {
        0..0x80 => vec![tag, len as u8],
        0x80..0x100 => vec![tag, 0x81, len as u8],
        _ => vec![tag, 0x82, (len >> 8) as u8, len as u8],
    };
    [head, value].concat()
}

fn timestamp(digest: &[u8]) -> Vec<u8> {
    let certificate = data("stamper.der");
    let key = Ed25519Backend::new([6; 32], [certificate.clone()]);
    let oid = |bytes: &[u8]| tlv(6, &[bytes]);
    let pkcs9 = |last: u8| oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, last]);
    let tst_info = oid(&[
        0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x04,
    ]);
    let sha = |last: u8| {
        let id = oid(&[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, last]);
        tlv(0x30, &[&id])
    };
    let one = [2, 1, 1];
    let info = tlv(
        0x30,
        &[
            &one,
            &oid(&[0x2A, 0x03, 0x04]),
            &tlv(0x30, &[&sha(1), &tlv(4, &[digest])]),
            &one,
            &tlv(0x18, &[b"20260602000000Z"]),
        ],
    );
    let content_type = tlv(0x30, &[&pkcs9(3), &tlv(0x31, &[&tst_info])]);
    let info_digest = HashAlgorithm::Sha512.digest(&info);
    let digest = tlv(0x30, &[&pkcs9(4), &tlv(0x31, &[&tlv(4, &[&info_digest])])]);
    let attributes = [content_type, digest].concat();
    let signature = key.sign(&tlv(0x31, &[&attributes])).unwrap();
    // The issuer of the certificate is the owner of the issuing one, and the
    // serial number is the second value of its body, after the version.
    let issuing = weavon_trust::Certificate::from_der(&data("issuing.der")).unwrap();
    let body = &certificate[8 + 5..];
    let serial = &body[..2 + usize::from(body[1])];
    let ed25519 = tlv(0x30, &[&oid(&[0x2B, 0x65, 0x70])]);
    let signer = tlv(
        0x30,
        &[
            &one,
            &tlv(0x30, &[issuing.subject(), serial]),
            &sha(3),
            &tlv(0xA0, &[&attributes]),
            &ed25519,
            &tlv(4, &[&signature]),
        ],
    );
    let signed_data = tlv(
        0x30,
        &[
            &[2, 1, 3],
            &tlv(0x31, &[&sha(3)]),
            &tlv(0x30, &[&tst_info, &tlv(0xA0, &[&tlv(4, &[&info])])]),
            &tlv(0xA0, &[&certificate, &data("issuing.der")]),
            &tlv(0x31, &[&signer]),
        ],
    );
    let id = oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02]);
    tlv(0x30, &[&id, &tlv(0xA0, &[&signed_data])])
}

pub(crate) fn look(width: u32, height: u32) -> String {
    format!(
        "<</Type/XObject/Subtype/Form/BBox[0 0 {width} {height}]\
         /Resources<</Font<</F1 5 0 R>>/ExtGState<</Mark<</BM/Multiply>>>>>>>>"
    )
}

pub(crate) fn newest_xref(file: &[u8]) -> usize {
    let text = String::from_utf8_lossy(&file[file.len() - 40..]).into_owned();
    let mut words = text.split_whitespace().rev().skip(1);
    words.next().unwrap().parse().unwrap()
}

pub(crate) fn raw_update(file: &[u8], objects: &[(u32, &str)], trailer: &str) -> Vec<u8> {
    let mut out = file.to_vec();
    let mut table = "xref\n".to_string();
    for (num, body) in objects {
        table.push_str(&format!("{num} 1\n{:010} 00000 n \n", out.len()));
        out.extend(format!("{num} 0 obj\n{body}\nendobj\n").bytes());
    }
    let start = out.len();
    out.extend(format!("{table}trailer\n<<{trailer}>>\nstartxref\n{start}\n%%EOF\n").bytes());
    out
}
