use std::io::{Read, Write};

use super::*;

use weavon::redact::RedactOptions;
use weavon_cli::subcommands::redact::verify_redacted_output;

/// The places in a PDF that no page shows.
const PLACES: [&str; 14] = [
    "name",
    "name key",
    "comment of a page",
    "comment of a form",
    "XFA template",
    "XFA data",
    "script",
    "attached file",
    "metadata with no type",
    "metadata with no key",
    "JPEG comment",
    "JPEG Exif",
    "JPEG Photoshop",
    "comment of the metadata",
];

/// Gives the text for each index of [`PLACES`].
type Token<'t> = &'t dyn Fn(usize) -> String;

fn pattern_token(place: usize) -> String {
    format!("PAT_SECRET_{}", 100 + place)
}

/// A JPEG file with one gray sample and with `segments`.
fn jpeg(segments: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut data = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0".to_vec();
    for (marker, body) in segments {
        data.extend([0xFF, *marker]);
        data.extend((body.len() as u16 + 2).to_be_bytes());
        data.extend(body);
    }
    data.extend(b"\xFF\xDB\x00\x43\x00");
    data.extend([1; 64]);
    data.extend(b"\xFF\xC0\x00\x0B\x08\0\x01\0\x01\x01\x01\x11\0");
    data.extend(b"\xFF\xC4\x00\x14\0\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0");
    data.extend(b"\xFF\xC4\x00\x14\x10\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0");
    data.extend(b"\xFF\xDA\x00\x08\x01\x01\0\0\x3F\0\x3F\xFF\xD9");
    data
}

/// The metadata of the catalog also has `packet`.
fn planted(pdf: &[u8], token: Token<'_>, packet: &str) -> Vec<u8> {
    let source = SliceSource(pdf);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut edit = IncrementalWriter::new(&doc).unwrap();
    let dict = |text: String| {
        let object = parse_object(text.as_bytes(), &CosLimits::default()).unwrap();
        object.as_dict().unwrap().clone()
    };
    let mut stream = |entries: &str, data: Vec<u8>| {
        let r = edit.add_stream(dict(format!("<<{entries}>>")), data);
        format!("{} 0 R", r.num)
    };
    let xmp = |token: &str| {
        format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
             xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
             rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:source>{token}\
             </dc:source></rdf:Description></rdf:RDF></x:xmpmeta>"
        )
        .into_bytes()
    };
    let comment = |token: String| format!("/Artifact BMC % {token}\n0 0 m n EMC").into_bytes();

    let template = stream(
        "",
        format!("<template><t>{}</t></template>", token(4)).into(),
    );
    let data = stream(
        "",
        format!("<datasets><t>{}</t></datasets>", token(5)).into(),
    );
    let script = stream("", format!("app.alert('{}');", token(6)).into());
    let file = stream("/Type /EmbeddedFile", format!("Note {}\n", token(7)).into());
    let untyped = stream("", xmp(&token(8)));
    let unnamed = stream("", xmp(&token(9)));
    let image = jpeg(&[
        (0xFE, token(10).into()),
        (
            0xE1,
            [b"Exif\0\0II*\0", token(11).as_bytes(), b"\0"].concat(),
        ),
        (0xED, [b"Photoshop 3.0\0", token(12).as_bytes()].concat()),
    ]);
    let image = stream(
        "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 \
         /ColorSpace /DeviceGray /Filter /DCTDecode",
        image,
    );
    let form = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 9 9] /Resources <<>>",
        comment(token(3)),
    );
    let draw = b"/Artifact BMC q 9 0 0 9 0 0 cm /Image Do Q /Form Do EMC % ".to_vec();
    let draw = stream("", [draw, token(2).into(), b"\n".to_vec()].concat());

    let page = doc.pages().unwrap().remove(0);
    let mut page_dict = page.materialized();
    let resources = doc.resolve(page_dict.get(b"Resources").unwrap()).unwrap();
    let mut resources = resources.dict().unwrap().clone();
    for (key, value) in dict(format!("<</XObject <</Image {image} /Form {form}>>>>")).iter() {
        resources.insert(key.clone(), value.clone());
    }
    page_dict.insert("Resources", Object::Dict(resources));
    let old = page_dict.get(b"Contents").unwrap().clone();
    let mut contents = old
        .as_array()
        .map_or_else(|| vec![old.clone()], <[Object]>::to_vec);
    let entries = format!(
        "<</Contents [{draw}] /PieceInfo <</Own <</Kind /{} /{} 1 /Data {unnamed}>>>> \
         /Metadata {untyped}>>",
        token(0),
        token(1)
    );
    for (key, value) in dict(entries).iter() {
        page_dict.insert(key.clone(), value.clone());
    }
    contents.extend_from_slice(page_dict.get(b"Contents").unwrap().as_array().unwrap());
    page_dict.insert("Contents", Object::Array(contents));
    edit.set_object(page.r, Object::Dict(page_dict));

    let root = doc.root().unwrap();
    let mut catalog = doc.get_object(root).unwrap().dict().unwrap().clone();
    let entries = format!(
        "<</AcroForm <</Fields [] /XFA [(template) {template} (datasets) {data}]>> \
         /Names <</JavaScript <</Names [(a) <</S /JavaScript /JS {script}>>]>> \
         /EmbeddedFiles <</Names [(a.txt) <</Type /Filespec /F (a.txt) /EF <</F {file}>>>>]>>\
         >>>>"
    );
    for (key, value) in dict(entries).iter() {
        catalog.insert(key.clone(), value.clone());
    }
    let metadata = catalog.get_ref(b"Metadata").unwrap();
    let Indirect::Stream(old) = doc.get_object(metadata).unwrap() else {
        panic!("the metadata is not a stream");
    };
    let text = String::from_utf8(doc.decode_stream(&old).unwrap()).unwrap();
    let text = text.replace("<rdf:RDF", &format!("<!-- {} --><rdf:RDF", token(13)));
    let text = text.replace("</rdf:RDF>", &format!("{packet}</rdf:RDF>"));
    edit.set_stream(metadata, old.dict.clone(), text.into_bytes());
    edit.set_object(root, Object::Dict(catalog));
    let mut out = Vec::new();
    edit.write_to(&mut out).unwrap();
    out
}

/// Returns each decoded stream and the bytes of the file as text, with no XML
/// comment that splits a word.
fn all_text(path: &Path) -> String {
    let parts = searchable(std::fs::read(path).unwrap());
    let parts: Vec<String> = parts
        .iter()
        .map(|part| String::from_utf8_lossy(part).replace("<!--x-->", ""))
        .collect();
    parts.join("\n").replace("#40", "@")
}

fn planted_file(work: &Work, token: Token<'_>, packet: &str) {
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let pdf = planted(&std::fs::read(work.0.join("a.pdf")).unwrap(), token, packet);
    std::fs::write(work.0.join("in.pdf"), pdf).unwrap();
    let text = all_text(&work.0.join("in.pdf"));
    for (place, name) in PLACES.iter().enumerate() {
        assert!(text.contains(&token(place)), "{name}");
    }
}

#[test]
fn a_redaction_removes_the_matches_of_each_hidden_place() {
    let address = |place: usize| format!("person{}@example.org", 100 + place);
    let key = |place: usize| format!("AKIAABCDEFGHIJKLM{}", 100 + place);
    let rules: [(Token<'_>, &[&str]); 5] = [
        (&address, &["--profile", "pii"]),
        (&key, &["--profile", "secrets"]),
        (&pattern_token, &["--pattern", r"PAT_SECRET_\d\d\d"]),
        (&address, &["--profile", "all", "--scrub-metadata"]),
        (&key, &["--profile", "all", "--scrub-metadata"]),
    ];
    for (index, (token, rule)) in rules.into_iter().enumerate() {
        let work = Work::new(&format!("places-{index}"));
        planted_file(&work, token, "");
        for (out, verify) in [("out.pdf", &[][..]), ("verified.pdf", &["--verify"])] {
            let command = ["redact", "in.pdf", "-o", out];
            work.ok(".", &[&command[..], rule, verify].concat());
            let text = all_text(&work.0.join(out));
            for (place, name) in PLACES.iter().enumerate() {
                assert!(!text.contains(&token(place)), "{rule:?} {out} {name}");
            }
        }
    }
}

#[test]
fn the_audit_of_a_redaction_reads_each_hidden_place() {
    let work = Work::new("audit");
    planted_file(&work, &pattern_token, "");
    let pdf = std::fs::read(work.0.join("in.pdf")).unwrap();
    let surface = format!("{:?}", extract_pdf_audit_surface(&pdf).unwrap());
    for (place, name) in PLACES.iter().enumerate() {
        assert!(surface.contains(&pattern_token(place)), "{name}");
    }
}

#[test]
fn a_redaction_leaves_no_metadata_in_a_jpeg_image() {
    let work = Work::new("jpeg");
    planted_file(&work, &pattern_token, "");
    for rule in [
        &["--profile", "all", "--scrub-metadata"][..],
        &["--profile", "all"],
        &["--profile", "pii"],
        &["--scrub-metadata"],
        &["--term", "Ann Lee"],
    ] {
        for verify in [&[][..], &["--verify"]] {
            let command = ["redact", "in.pdf", "-o", "out.pdf"];
            work.ok(".", &[&command[..], rule, verify].concat());
            let pdf = std::fs::read(work.0.join("out.pdf")).unwrap();
            std::fs::remove_file(work.0.join("out.pdf")).unwrap();
            let surface = extract_pdf_audit_surface(&pdf).unwrap();
            assert_eq!(surface.embedded_jpegs.len(), 1, "{rule:?}");
            assert_eq!(surface.embedded_jpegs[0].1, jpeg(&[]), "{rule:?}");
        }
    }
}

#[test]
fn a_redaction_reads_the_metadata_with_and_without_its_comments() {
    let split = "<rdf:Description rdf:about=\"\" \
        xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"><xmp:Label>PAT_SECRET_2<!--x-->00</xmp:Label>\
        <xmp:Nickname>PAT&#95;SECRET_201</xmp:Nickname></rdf:Description>\
        <!-- PAT_SECRET_202 W5M0MpCehiHzreSzNTczkc9d -->";
    let tokens = [200, 201, 202].map(|number| format!("PAT_SECRET_{number}"));
    let work = Work::new("packet");
    planted_file(&work, &pattern_token, split);

    for token in &tokens {
        let term = format!("--term={token}");
        let check = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&work.0)
            .args(["pdf", "verify-redaction", "in.pdf", &term])
            .output()
            .unwrap();
        assert!(!check.status.success(), "{token}");
    }
    let terms: Vec<String> = tokens
        .iter()
        .map(|token| format!("--term={token}"))
        .collect();
    let terms: Vec<&str> = terms.iter().map(String::as_str).collect();
    let pattern = ["--pattern", r"PAT_SECRET_\d\d\d"];
    let commands: [(&[&str], &[&str]); 4] = [
        (&["pdf", "redact"], &terms),
        (&["redact"], &terms),
        (&["redact"], &pattern),
        (&["redact", "--verify"], &pattern),
    ];
    for (command, rule) in commands {
        let files = ["in.pdf", "-o", "out.pdf"];
        work.ok(".", &[command, &files, rule].concat());
        let text = all_text(&work.0.join("out.pdf")).replace("&#95;", "_");
        for token in &tokens {
            assert!(!text.contains(token.as_str()), "{command:?} {token}");
        }
        work.ok(
            ".",
            &[&["pdf", "verify-redaction", "out.pdf"], &terms[..]].concat(),
        );
        std::fs::remove_file(work.0.join("out.pdf")).unwrap();
    }
}

const IMAGE: &str = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 \
    /ColorSpace /DeviceGray";
const ADDRESS: &str = "alice@secret.example";

fn hexadecimal(data: &[u8]) -> Vec<u8> {
    let text: String = data.iter().map(|byte| format!("{byte:02X}")).collect();
    format!("{text}>").into_bytes()
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn inline_jpegs(path: &Path) -> Vec<Vec<u8>> {
    let mut images = Vec::new();
    for part in searchable(std::fs::read(path).unwrap()) {
        let part = String::from_utf8_lossy(&part);
        for data in part.split(" ID ").skip(1) {
            let (data, _) = data.split_once('>').unwrap();
            let pairs = (0..data.len()).step_by(2);
            let data: Vec<u8> = pairs
                .map(|at| u8::from_str_radix(&data[at..at + 2], 16).unwrap())
                .collect();
            if data.starts_with(b"\xFF\xD8") {
                images.push(data);
                continue;
            }
            let mut image = Vec::new();
            let mut decoder = flate2::read::ZlibDecoder::new(&data[..]);
            decoder.read_to_end(&mut image).unwrap();
            images.push(image);
        }
    }
    images
}

fn assert_redacted(work: &Work, case: &str) {
    for rule in [
        &["--profile", "pii"][..],
        &["--profile", "all", "--scrub-metadata"],
    ] {
        for verify in [&[][..], &["--verify"]] {
            let command = ["redact", "in.pdf", "-o", "out.pdf"];
            work.ok(".", &[&command[..], rule, verify].concat());
            let path = work.0.join("out.pdf");
            for part in searchable(std::fs::read(&path).unwrap()) {
                let part = String::from_utf8_lossy(&part);
                assert!(!part.contains("alice"), "{case} {rule:?} {part}");
            }
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[test]
fn a_redaction_reads_each_part_of_an_image() {
    let work = Work::new("image-parts");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let boxed = |kind: &[u8], body: &[u8]| {
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
    };
    let code = b"\xFF\x4F\xFF\x51\0\x04ab\xFF\x90\0\x0A\0\0\0\0\0\0\0\x01\xFF\x93data\xFF\xD9";
    let text = ADDRESS.as_bytes();
    let head = |inner: &[u8]| [boxed(b"jP  ", b"\r\n\x87\n"), boxed(b"jp2h", inner)].concat();
    let to_the_end = [&b"\0\0\0\0jp2c"[..], code, &boxed(b"xml ", text)].concat();
    let restart = jpeg(&[(0xDD, [b"\0\0", text].concat())]);
    let table = |head: &[u8], len: usize| {
        let mut body = [head, text].concat();
        body.resize(len, b'X');
        body
    };
    let huffman = [&[0x20][..], &[0; 15], &[20]].concat();
    let binary = b"\x01alice<!--x-->@secret.example";
    let no_length = [&b"\0\0\0\0ihdr"[..], &[1; 14]].concat();
    let flate = format!("{IMAGE} /Filter [/ASCIIHexDecode /DCTDecode]");
    let below_flate = format!("{IMAGE} /Filter [/FlateDecode /DCTDecode]");
    let (dct, jpx) = ("/Filter /DCTDecode", "/Filter /JPXDecode");
    let (dct, jpx) = (format!("{IMAGE} {dct}"), format!("{IMAGE} {jpx}"));
    for (case, entries, data) in [
        ("a restart interval", &dct, restart.clone()),
        ("a filter before the codec", &flate, hexadecimal(&restart)),
        ("a clean image", &flate, hexadecimal(&jpeg(&[]))),
        (
            "a quantization table",
            &below_flate,
            zlib(&jpeg(&[(0xDB, table(b"a", 129))])),
        ),
        (
            "a Huffman table",
            &below_flate,
            zlib(&jpeg(&[(0xC4, table(&huffman, 37))])),
        ),
        (
            "an arithmetic table",
            &below_flate,
            zlib(&jpeg(&[(0xCC, text.to_vec())])),
        ),
        (
            "a box after a header box with no length",
            &jpx,
            [head(&no_length), boxed(b"xml ", text), boxed(b"jp2c", code)].concat(),
        ),
        ("after a codestream", &jpx, [code, text].concat()),
        (
            "after a codestream in a box",
            &jpx,
            [head(b""), boxed(b"jp2c", &[code, text].concat())].concat(),
        ),
        (
            "a box after a codestream",
            &jpx,
            [head(b""), to_the_end].concat(),
        ),
        (
            "a box of the header",
            &jpx,
            [head(&boxed(b"xml ", text)), boxed(b"jp2c", code)].concat(),
        ),
    ] {
        let (from, to) = (work.0.join("a.pdf"), work.0.join("in.pdf"));
        let draw = b"/Artifact BMC q 9 0 0 9 0 0 cm /Image Do Q EMC".to_vec();
        let streams = [(entries.as_str(), data), ("", draw)];
        let page = "/Contents @1 /Resources <</XObject <</Image @0>>>>";
        with_streams(&from, &to, &streams, page);
        assert_redacted(&work, case);
    }

    let profile = [&b"\x02\0\0desc\0"[..], text, b"\0"].concat();
    let split = [&b"\x02\0\0desc"[..], binary, b"\0"].concat();
    let short_header = [
        &b"\xFF\x4F\xFF\x90\0\x02\xFF\x93xxxx"[..],
        text,
        b"\xFF\xD9",
    ]
    .concat();
    let start = &code[..code.len() - 6];
    let over_the_end = [start, b"\xFF\x91\xFF\xD9\0\0", text, b"\xFF\xD9"].concat();
    let after_a_byte = |byte: u8, text: &[u8]| {
        let header = head(&boxed(b"colr", &[&[byte][..], text].concat()));
        [header, boxed(b"jp2c", code)].concat()
    };
    for data in [
        over_the_end,
        [start, text].concat(),
        after_a_byte(0xFF, text),
        after_a_byte(0xC3, text),
        after_a_byte(0xFF, &binary[1..]),
        [head(&boxed(b"colr", &profile)), boxed(b"jp2c", code)].concat(),
        [head(&boxed(b"colr", &split)), boxed(b"jp2c", code)].concat(),
        [head(&boxed(b"res ", binary)), boxed(b"jp2c", code)].concat(),
        short_header,
    ] {
        let (from, to) = (work.0.join("a.pdf"), work.0.join("in.pdf"));
        with_streams(&from, &to, &[(&jpx, data)], "/Own @0");
        let command = ["redact", "in.pdf", "--profile", "pii", "-o", "out.pdf"];
        let result = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&work.0)
            .args(command)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(!work.0.join("out.pdf").exists());
    }
}

#[test]
fn a_redaction_reads_each_table_of_an_inline_image() {
    let work = Work::new("inline-tables");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let mut table = [b"a", ADDRESS.as_bytes()].concat();
    table.resize(129, b'X');
    let data = hexadecimal(&zlib(&jpeg(&[(0xDB, table)])));
    let start = b"/Artifact BMC q 9 0 0 9 0 0 cm BI /W 1 /H 1 /CS /G /BPC 8 /F [/AHx /Fl /DCT] ID ";
    let content = [&start[..], &data, b"\nEI Q EMC"].concat();
    let (from, to) = (work.0.join("a.pdf"), work.0.join("in.pdf"));
    with_streams(&from, &to, &[("", content)], "/Contents @0");
    let is_leak = |image: &Vec<u8>| String::from_utf8_lossy(image).contains("alice");
    assert!(inline_jpegs(&to).iter().any(is_leak));
    let commands: [&[&str]; 3] = [
        &["redact", "in.pdf", "--profile", "pii"],
        &[
            "redact",
            "in.pdf",
            "--profile",
            "pii",
            "--scrub-metadata",
            "--verify",
        ],
        &["pdf", "redact", "in.pdf", "--term", ADDRESS],
    ];
    for command in commands {
        work.ok(".", &[command, &["-o", "out.pdf"]].concat());
        let out = work.0.join("out.pdf");
        assert!(!inline_jpegs(&out).iter().any(is_leak), "{command:?}");
        std::fs::remove_file(out).unwrap();
    }
}

#[test]
fn a_redaction_finds_an_address_that_a_markup_divides_or_follows() {
    let work = Work::new("markup");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let (from, to) = (work.0.join("a.pdf"), work.0.join("in.pdf"));
    for text in [
        "<p><span>alice</span><span title=\"a>b\">@secret.example</span></p>",
        "<p><SPAN>alice</SPAN><B>@secret.example</B></p>",
        "<p><mark>alice</mark><code>@secret</code><del>.example</del></p>",
        "<p>alice<i/>@secret.example</p>",
        "<p>alice<br/>@secret.example</p>",
        "<p>caf\u{E9}<b>alice@secret.example</b></p>",
    ] {
        let streams = [("", text.as_bytes().to_vec())];
        with_streams(&from, &to, &streams, "/PieceInfo <</Own @0>>");
        assert_redacted(&work, text);
        let text: String = text.chars().filter(char::is_ascii).collect();
        with_streams(&from, &to, &[], &format!("/PieceInfo <</RV ({text})>>"));
        assert_redacted(&work, &text);
    }
    for text in [
        &b"\xFFalice@secret.example"[..],
        b"\xC3alice<!--x-->@secret.example",
    ] {
        with_streams(&from, &to, &[("", text.to_vec())], "/PieceInfo <</Own @0>>");
        assert_redacted(&work, &String::from_utf8_lossy(text));
    }
    for text in [
        "caf\u{E9}<!--x-->alice@secret.example",
        "caf\u{E9}_<!--x-->alice@secret.example",
        "alice@secret.example<!--x-->caf\u{E9}",
    ] {
        with_catalog(&from, &to, |_, packet| {
            let more = format!(
                "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
                 <dc:source>{text}</dc:source></rdf:Description></rdf:RDF>"
            );
            *packet = packet.replace("</rdf:RDF>", &more);
        });
        assert_redacted(&work, text);
    }
}

#[test]
fn a_removal_of_the_metadata_leaves_no_author_in_a_page_a_form_or_an_image() {
    let work = Work::new("authors");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let packet = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
        xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" \
        xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:creator><rdf:Seq><rdf:li>Secret Author\
        </rdf:li></rdf:Seq></dc:creator></rdf:Description></rdf:RDF></x:xmpmeta>";
    let image = format!("{IMAGE} /Metadata @0");
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 9 9] /Metadata @0";
    let packet = ("/Type /Metadata /Subtype /XML", packet.as_bytes().to_vec());
    let (from, to) = (work.0.join("a.pdf"), work.0.join("in.pdf"));
    for (streams, page) in [
        (vec![packet.clone()], "/Metadata @0"),
        (
            vec![packet.clone(), (form, b"0 0 m n".to_vec())],
            "/Resources <</XObject <</Form @1>>>>",
        ),
        (
            vec![packet.clone(), (&image, vec![0])],
            "/Resources <</XObject <</Image @1>>>>",
        ),
        (vec![packet.clone()], "/PieceInfo <</Own @0>>"),
    ] {
        with_streams(&from, &to, &streams, page);
        let options = RedactOptions {
            scrub_metadata: true,
            ..RedactOptions::default()
        };
        let pdf = std::fs::read(&to).unwrap();
        let before = verify_redacted_output(&pdf, "pdf", &options, &[], &[]).unwrap();
        let of_objects = before.leaks.iter().filter(|leak| {
            leak.category == "PDF_METADATA" && !leak.location.starts_with("pdf:xmp")
        });
        assert!(of_objects.count() > 1, "{page} {:?}", before.leaks);
        for verify in [&[][..], &["--verify"]] {
            let command = ["redact", "in.pdf", "-o", "out.pdf", "--scrub-metadata"];
            work.ok(".", &[&command[..], verify].concat());
            let path = work.0.join("out.pdf");
            assert!(!all_text(&path).contains("Secret Author"), "{page}");
            check(&path, ComplianceStandard::PdfA2u);
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[test]
fn xmp_br_split_email_is_caught_by_verify_and_redacted() {
    let work = Work::new("xmp-br-verify");
    std::fs::write(work.0.join("doc.md"), "# Terms\n\nPlain text.\n").unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let (from, to) = (work.0.join("a.pdf"), work.0.join("in.pdf"));
    with_catalog(&from, &to, |_, packet| {
        let more = "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
             <dc:source>alice<br/>@secret.example</dc:source></rdf:Description></rdf:RDF>";
        *packet = packet.replace("</rdf:RDF>", more);
    });

    let pii = RedactOptions {
        profile: weavon::redact::RedactProfile::Pii,
        ..RedactOptions::default()
    };
    let unredacted = std::fs::read(&to).unwrap();
    let before = verify_redacted_output(&unredacted, "pdf", &pii, &[], &[]).unwrap();
    assert!(
        !before.passed,
        "unredacted XMP <br/> split email must fail verification: {before:?}"
    );
    assert!(
        before.leaks.iter().any(|leak| leak.location == "pdf:xmp"),
        "expected pdf:xmp leak for <br/> split email: {:?}",
        before.leaks
    );

    work.ok(
        ".",
        &[
            "redact",
            "in.pdf",
            "--profile",
            "pii",
            "--verify",
            "-o",
            "out.pdf",
        ],
    );
    let redacted = std::fs::read(work.0.join("out.pdf")).unwrap();
    let after = verify_redacted_output(&redacted, "pdf", &pii, &[], &[]).unwrap();
    assert!(
        after.passed,
        "redacted PDF must pass verification: {after:?}"
    );
}

#[test]
fn xmp_verify_catches_both_break_separated_and_inline_joined_secrets_without_duplicates() {
    let work = Work::new("xmp-break-and-inline");
    std::fs::write(work.0.join("doc.md"), "# Terms\n\nPlain text.\n").unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let base_pdf = work.0.join("a.pdf");

    let cases = [
        ("pii", "Ann<br/>123-<b>45</b>-6789", "SSN"),
        ("pii", "Ann<br/>192.168.<i>10</i>.25", "IP"),
        ("secrets", "key<br/>AKIAIOSFODNN7<b/>EXAMPLE", "SECRET"),
        ("pii", "alice<cr/>@secret.example", "EMAIL"),
        ("pii", "alice<p/>@secret.example", "EMAIL"),
        ("pii", "alice<div/>@secret.example", "EMAIL"),
        ("pii", "alice<li/>@secret.example", "EMAIL"),
        ("pii", "123-<b>45</b>-6789", "SSN"),
    ];
    for (index, (profile_name, fragment, expected_category)) in cases.iter().enumerate() {
        let input = work.0.join(format!("case-{index}.pdf"));
        let output = work.0.join(format!("case-{index}-out.pdf"));
        with_catalog(&base_pdf, &input, |_, packet| {
            let more = format!(
                "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
                 <dc:source>{fragment}</dc:source></rdf:Description></rdf:RDF>"
            );
            *packet = packet.replace("</rdf:RDF>", &more);
        });
        let options = RedactOptions {
            profile: if *profile_name == "secrets" {
                weavon::redact::RedactProfile::Secrets
            } else {
                weavon::redact::RedactProfile::Pii
            },
            ..RedactOptions::default()
        };
        let bytes = std::fs::read(&input).unwrap();
        let report = verify_redacted_output(&bytes, "pdf", &options, &[], &[]).unwrap();
        assert!(
            !report.passed,
            "fragment {fragment} must fail verification: {report:?}"
        );
        let matching: Vec<_> = report
            .leaks
            .iter()
            .filter(|leak| leak.location == "pdf:xmp" && leak.category == *expected_category)
            .collect();
        assert_eq!(
            matching.len(),
            1,
            "fragment {fragment} must report one deduplicated {expected_category} leak: {:?}",
            report.leaks
        );
        if *fragment != "123-<b>45</b>-6789" {
            let run = std::process::Command::new(env!("CARGO_BIN_EXE_weavon"))
                .current_dir(&work.0)
                .args([
                    "redact",
                    &format!("case-{index}.pdf"),
                    "--profile",
                    profile_name,
                    "--verify",
                    "-o",
                    &format!("case-{index}-out.pdf"),
                ])
                .output()
                .unwrap();
            assert_eq!(
                run.status.code(),
                Some(1),
                "fragment {fragment} CLI redact --verify must fail: {}",
                String::from_utf8_lossy(&run.stderr)
            );
            assert!(
                !output.exists(),
                "fragment {fragment} must not write an output file when verification fails"
            );
        }
    }

    let control = work.0.join("control.pdf");
    with_catalog(&base_pdf, &control, |_, packet| {
        let more = "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
             <dc:source>x123-45-6789</dc:source></rdf:Description></rdf:RDF>";
        *packet = packet.replace("</rdf:RDF>", more);
    });
    let pii = RedactOptions {
        profile: weavon::redact::RedactProfile::Pii,
        ..RedactOptions::default()
    };
    let control_report =
        verify_redacted_output(&std::fs::read(&control).unwrap(), "pdf", &pii, &[], &[]).unwrap();
    assert!(
        control_report.passed,
        "clean control must pass verification: {control_report:?}"
    );
}
