//! Packs the word lists, the VP8 tables and the messages.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::{env, fs};

use weavon_buildutil::lzma_compress;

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

/// Adds the first argument of each `note!`, `cold!` and `say!` in the sources at `path`.
fn collect_messages(path: &Path, texts: &mut BTreeSet<String>) -> io::Result<()> {
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            collect_messages(&entry?.path(), texts)?;
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        let source = fs::read_to_string(path)?;
        for name in ["note!(", "cold!(", "say!("] {
            for (at, _) in source.match_indices(name) {
                if let Some(literal) = source[at + name.len()..].trim_start().strip_prefix('"') {
                    texts.insert(string_value(literal).ok_or_else(|| {
                        io::Error::other(format!("{}: bad text after {name}", path.display()))
                    })?);
                }
            }
        }
    }
    Ok(())
}

/// The value of a string literal from after its first quote.
fn string_value(literal: &str) -> Option<String> {
    let mut value = String::new();
    let mut rest = literal.chars();
    loop {
        match rest.next()? {
            '"' => return Some(value),
            '\\' => match rest.next()? {
                '\n' => rest = rest.as_str().trim_start().chars(),
                same @ ('"' | '\\') => value.push(same),
                _ => return None,
            },
            '\r' => {}
            same => value.push(same),
        }
    }
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src");
    let mut messages = BTreeSet::new();
    collect_messages(Path::new("src"), &mut messages)?;
    let messages: Vec<String> = messages.into_iter().collect();
    let pool = messages.join("\x0c");
    let vp8 = vp8_src::serialize();
    let mut raw = Vec::new();
    let mut ranges = String::new();
    let tables = [
        ("VP8_TABLES", vp8.as_slice()),
        ("MESSAGES", pool.as_bytes()),
    ];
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
    fs::write(out.join("messages.rs"), format!("&{messages:?}"))?;
    fs::write(out.join("cold_tables.lzma"), lzma_compress(&raw)?)?;
    fs::write(out.join("cold_tables.rs"), ranges)
}
