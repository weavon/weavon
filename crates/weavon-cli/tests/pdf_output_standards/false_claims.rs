use super::*;

const CLAIM: &str = "<pdfaid:part>2</pdfaid:part>";

/// Writes a copy of `from` whose first page draws a new image and uses a new
/// graphics state.
fn with_graphics(from: &Path, to: &Path, image: &str, state: &str) {
    let source = SliceSource(std::fs::read(from).unwrap());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut edit = IncrementalWriter::new(&doc).unwrap();
    let dict = |text: String| {
        let object = parse_object(text.as_bytes(), &CosLimits::default()).unwrap();
        object.as_dict().unwrap().clone()
    };
    let entries = format!(
        "<</Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 \
         /ColorSpace /DeviceGray {image}>>"
    );
    let image = edit.add_stream(dict(entries), vec![0]);
    let content = b"/Artifact BMC q /State gs 9 0 0 9 0 0 cm /Image Do Q EMC".to_vec();
    let content = edit.add_stream(Dict::new(), content);
    let page = doc.pages().unwrap().remove(0);
    let mut page_dict = page.materialized();
    let resources = doc.resolve(page_dict.get(b"Resources").unwrap()).unwrap();
    let mut resources = resources.dict().unwrap().clone();
    let entries = format!(
        "<</XObject <</Image {} 0 R>> /ExtGState <</State <<{state}>>>>>>",
        image.num
    );
    for (key, value) in dict(entries).iter() {
        resources.insert(key.clone(), value.clone());
    }
    page_dict.insert("Resources", Object::Dict(resources));
    let old = page_dict.get(b"Contents").unwrap().clone();
    let mut contents = old
        .as_array()
        .map_or_else(|| vec![old.clone()], <[Object]>::to_vec);
    contents.push(Object::Ref(content));
    page_dict.insert("Contents", Object::Array(contents));
    edit.set_object(page.r, Object::Dict(page_dict));
    let mut out = Vec::new();
    edit.write_to(&mut out).unwrap();
    std::fs::write(to, out).unwrap();
}

/// Checks that `--pdf-check` refuses `in.pdf` and that no command writes a new
/// file with its PDF/A claim. An assembly drops the metadata of each file that
/// is not the main file, so the new file can satisfy the claim of the main file.
fn assert_no_command_keeps_the_claim(work: &Work, case: &str) {
    let result = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&work.0)
        .args(["--pdf-check=pdfa-2u", "in.pdf"])
        .output()
        .unwrap();
    assert!(!result.status.success(), "{case}");
    let commands: [&[&str]; 9] = [
        &["pdf", "merge", "in.pdf", "a.pdf"],
        &["pdf", "merge", "a.pdf", "in.pdf"],
        &["doc.md", "--pdf-prepend=in.pdf"],
        &["doc.md", "--pdf-append=in.pdf"],
        &["pdf", "stamp", "in.pdf", "--text", "DRAFT"],
        &["pdf", "set-info", "in.pdf", "Author", "Ann"],
        &["pdf", "rotate", "in.pdf", "90"],
        &["pdf", "optimize", "in.pdf"],
        &["pdf", "repair", "in.pdf"],
    ];
    for (index, command) in commands.iter().enumerate() {
        let out = format!("out-{index}.pdf");
        work.ok(".", &[command, &["-o", &out][..]].concat());
        let path = work.0.join(&out);
        let is_other_main = command[0] == "doc.md" || command[2] == "a.pdf";
        if is_other_main && claims(&path).pdfa.is_some() {
            check(&path, ComplianceStandard::PdfA2u);
        } else {
            let packet = packet(&path);
            let has_claim = packet.contains("<pdfaid:part") || claims(&path).pdfa.is_some();
            assert!(!has_claim, "{case} {command:?} {packet}");
        }
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn no_command_keeps_the_claim_of_a_file_with_graphics_that_pdfa_does_not_permit() {
    let work = Work::new("graphics");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let path = |name: &str| work.0.join(name);
    with_graphics(
        &path("a.pdf"),
        &path("in.pdf"),
        "/Interpolate false",
        "/BM /Multiply",
    );
    let new = [
        "pdf", "set-info", "in.pdf", "Author", "Ann", "-o", "out.pdf",
    ];
    work.ok(".", &new);
    check(&path("out.pdf"), ComplianceStandard::PdfA2u);

    let halftone = "/HT <</HalftoneType 1 /HalftoneName (x) /Frequency 60 /Angle 45 \
                    /SpotFunction /Round>>";
    for (image, state) in [
        ("", "/TR /Identity"),
        ("", "/TR2 /Identity"),
        ("", "/BM /Bogus"),
        ("", halftone),
        ("/Interpolate true", ""),
    ] {
        with_graphics(&path("a.pdf"), &path("in.pdf"), image, state);
        assert_no_command_keeps_the_claim(&work, &format!("{image} {state}"));
    }
}

#[test]
fn no_command_keeps_the_claim_of_a_file_with_metadata_that_pdfa_does_not_permit() {
    let work = Work::new("metadata");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let path = |name: &str| work.0.join(name);
    let property = |text: &str| {
        format!(
            "<rdf:Description rdf:about=\"\" xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\" \
             xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">{text}</rdf:Description></rdf:RDF>"
        )
    };
    let bogus = property("<tiff:Bogus>x</tiff:Bogus>");
    let minutes = property("<xmp:MetadataDate>2026-05-01T10:20.5Z</xmp:MetadataDate>");
    let lines = property("<xmp:MetadataDate>2026-05-01\n2026-05-02</xmp:MetadataDate>");
    for (from, to) in [
        ("<x:xmpmeta", "<!DOCTYPE x:xmpmeta><x:xmpmeta"),
        (CLAIM, "<pdfaid:part><![CDATA[2]]></pdfaid:part>"),
        ("<pdfaSchema:prefix>pdfuaid</pdfaSchema:prefix>", ""),
        ("</rdf:RDF>", &*bogus),
        ("</rdf:RDF>", &*minutes),
        ("</rdf:RDF>", &*lines),
    ] {
        with_catalog(&path("a.pdf"), &path("in.pdf"), |_, packet| {
            assert!(packet.contains(from), "{from} {packet}");
            *packet = packet.replace(from, to);
        });
        assert_no_command_keeps_the_claim(&work, to);
    }
}
