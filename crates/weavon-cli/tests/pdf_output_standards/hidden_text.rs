use super::*;

/// The places in a PDF that no page shows.
const PLACES: usize = 14;
const PLACE_NAMES: [&str; PLACES] = [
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

/// Writes a copy of `pdf` with `token` in each of [`PLACES`]. The metadata of
/// the catalog has each token of `packet`.
fn planted(pdf: &[u8], token: &dyn Fn(usize) -> String, packet: &str) -> Vec<u8> {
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

fn planted_file(work: &Work, token: &dyn Fn(usize) -> String, packet: &str) {
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let pdf = planted(&std::fs::read(work.0.join("a.pdf")).unwrap(), token, packet);
    std::fs::write(work.0.join("in.pdf"), pdf).unwrap();
    let text = all_text(&work.0.join("in.pdf"));
    for (place, name) in PLACE_NAMES.iter().enumerate() {
        assert!(text.contains(&token(place)), "{name}");
    }
}

#[test]
fn a_redaction_removes_the_matches_of_each_hidden_place() {
    let address = |place: usize| format!("person{}@example.org", 100 + place);
    let key = |place: usize| format!("AKIAABCDEFGHIJKLM{}", 100 + place);
    let rules: [(&dyn Fn(usize) -> String, &[&str]); 5] = [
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
            for (place, name) in PLACE_NAMES.iter().enumerate() {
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
    for (place, name) in PLACE_NAMES.iter().enumerate() {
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
