//! Packs the word lists, the VP8 tables and the messages.

use std::fmt::Write as _;
use std::io;
use std::path::PathBuf;
use std::{env, fs};

use weavon_buildutil::{lzma_compress, messages};

const COLD_TEXTS: &[(&str, &str)] = &[
    (
        "XMP_HEADER",
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
<rdf:Description rdf:about=\"\" \
xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" \
xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\" \
xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\">\n\
<dc:format>application/pdf</dc:format>\n",
    ),
    (
        "PDFUA_EXTENSION",
        "<rdf:Description rdf:about=\"\" \
xmlns:pdfaExtension=\"http://www.aiim.org/pdfa/ns/extension/\" \
xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\" \
xmlns:pdfaProperty=\"http://www.aiim.org/pdfa/ns/property#\">\n\
<pdfaExtension:schemas><rdf:Bag><rdf:li rdf:parseType=\"Resource\">\
<pdfaSchema:schema>PDF/UA Universal Accessibility Schema</pdfaSchema:schema>\
<pdfaSchema:namespaceURI>http://www.aiim.org/pdfua/ns/id/</pdfaSchema:namespaceURI>\
<pdfaSchema:prefix>pdfuaid</pdfaSchema:prefix>\
<pdfaSchema:property><rdf:Seq><rdf:li rdf:parseType=\"Resource\">\
<pdfaProperty:name>part</pdfaProperty:name>\
<pdfaProperty:valueType>Integer</pdfaProperty:valueType>\
<pdfaProperty:category>internal</pdfaProperty:category>\
<pdfaProperty:description>Indicates, which part of ISO 14289 standard is followed</pdfaProperty:description>\
</rdf:li></rdf:Seq></pdfaSchema:property>\
</rdf:li></rdf:Bag></pdfaExtension:schemas>\n\
</rdf:Description>\n",
    ),
    (
        "STANDARD_TAGS",
        "Annot Art Artifact Aside BibEntry BlockQuote Caption Code Div Document DocumentFragment Em FENote Figure Form Formula H H1 H2 H3 H4 H5 H6 Index L LBody LI Lbl Link NonStruct Note P Part Private Quote RB RP RT Reference Ruby Sect Span Strong Sub TBody TD TFoot TH THead TOC TOCI TR Table Title WP WT Warichu",
    ),
    (
        "INLINE_TAGS",
        "Annot Em Figure Formula Link Quote RB RP RT Reference Ruby Span Strong Sub WP WT Warichu",
    ),
    (
        "CONTAINER_TAGS",
        "Art Aside Document DocumentFragment Index NonStruct Part Private Sect TOC",
    ),
    (
        "CMEX_SLOTS",
        concat!(
            "()[]⌊⌋⌈⌉{}⟨⟩∣∥/\\",
            "()()[]⌊⌋⌈⌉{}⟨⟩/\\",
            "()[]⌊⌋⌈⌉{}⟨⟩/\\/\\",
            "⎛⎞⎡⎤⎣⎦⎢⎥⎧⎫⎩⎭⎨⎬⎪⏐",
            "⎝⎠⎜⎟⟨⟩⨆⨆∮∮⨀⨀⨁⨁⨂⨂",
            "∑∏∫⋃⋂⨄⋀⋁∑∏∫⋃⋂⨄⋀⋁",
            "∐∐ˆˆˆ˜˜˜[]⌊⌋⌈⌉{}",
            "√√√√⎷⏐┌‖↑↓╭╮╰╯⇑⇓",
        ),
    ),
    (
        "CMSY_SLOTS",
        concat!(
            "−·×∗÷⋄±∓⊕⊖⊗⊘⊙◯∘∙",
            "≍≡⊆⊇≤≥≼≽∼≈⊂⊃≪≫≺≻",
            "←→↑↓↔↗↘≃⇐⇒⇑⇓⇔↖↙∝",
            "′∞∈∋△▽̸↦∀∃¬∅ℜℑ⊤⊥",
            "ℵABCDEFGHIJKLMNOPQRSTUVWXYZ∪∩⊎∧∨",
            "⊢⊣⌊⌋⌈⌉{}⟨⟩∣∥↕⇕∖≀",
            "√∐∇∫⊔⊓⊑⊒§†‡¶♣♢♡♠",
        ),
    ),
    (
        "CMMI_SLOTS",
        concat!(
            "ΓΔΘΛΞΠΣΥΦΨΩαβγδϵ",
            "ζηθικλμνξπρστυϕχ",
            "ψωεϑϖϱςφ↼↽⇀⇁↩↪▷◁",
            "0123456789.,</>⋆",
            "∂ABCDEFGHIJKLMNOPQRSTUVWXYZ♭♮♯⌣⌢",
            "ℓabcdefghijklmnopqrstuvwxyzıȷ℘⃗⁀",
        ),
    ),
    (
        "MATH_GLYPHS",
        "parenleft ( parenright ) bracketleft [ bracketright ] braceleft { braceright } \
angbracketleft ⟨ angbracketright ⟩ floorleft ⌊ floorright ⌋ ceilingleft ⌈ ceilingright ⌉ \
vextendsingle ∣ barex ∣ vextenddouble ∥ summation ∑ product ∏ integral ∫ union ⋃ \
intersection ⋂ radical √ asteriskmath ∗ circledot ⊙ simequal ≃ suppress \u{0337} \
planckover2pi1 ℏ",
    ),
];

mod vp8_src {
    include!("src/embedded/image_decode/vp8_tables_src.rs");

    pub(crate) fn serialize() -> Vec<u8> {
        let mut raw = Vec::with_capacity(256 + 256 + 1056 + 1056 + 900);
        for v in VP8_DC_QLOOKUP {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        for v in VP8_AC_QLOOKUP {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        for a in VP8_DEFAULT_COEFF_PROBS {
            for b in a {
                for c in b {
                    raw.extend_from_slice(&c);
                }
            }
        }
        for a in VP8_COEFF_UPDATE_PROBS {
            for b in a {
                for c in b {
                    raw.extend_from_slice(&c);
                }
            }
        }
        for a in VP8_KF_BMODE_PROBS {
            for b in a {
                raw.extend_from_slice(&b);
            }
        }
        raw
    }
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    messages::pack(&["note!(", "cold!(", "say!("])?;
    let vp8 = vp8_src::serialize();
    let mut raw = Vec::new();
    let mut ranges = String::new();
    let tables = [("VP8_TABLES", vp8.as_slice())];
    let texts = COLD_TEXTS
        .iter()
        .map(|(name, text)| (*name, text.as_bytes()));
    for (name, bytes) in tables.into_iter().chain(texts) {
        let start = raw.len();
        raw.extend_from_slice(bytes);
        writeln!(
            ranges,
            "pub(crate) const {name}: std::ops::Range<usize> = {start}..{};",
            raw.len()
        )
        .map_err(io::Error::other)?;
    }
    let out =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Missing OUT_DIR"))?);
    fs::write(out.join("cold_tables.lzma"), lzma_compress(&raw)?)?;
    fs::write(out.join("cold_tables.rs"), ranges)
}
