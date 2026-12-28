use super::*;

const CLAIM: &str = "<pdfaid:part>2</pdfaid:part>";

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

/// An assembly drops the metadata of each file that is not the main file, so the
/// new file can satisfy the claim of the main file.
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

#[test]
fn no_command_keeps_the_claim_of_a_file_with_a_stream_that_pdfa_does_not_permit() {
    let work = Work::new("streams");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let path = |name: &str| work.0.join(name);
    let image =
        "/Artifact BMC q 9 0 0 9 0 0 cm BI /W 1 /H 1 /CS /G /BPC 8 /F /LZW ID \u{1}\nEI Q EMC";
    let metadata = "/Type /Metadata /Subtype /XML";
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 9 9] /Metadata @0";
    let bad = || ("<foo/>".to_owned(), metadata);
    for (case, streams, page) in [
        (
            "an inline image",
            vec![(image.to_owned(), "")],
            "/Contents @0",
        ),
        ("a page", vec![bad()], "/Metadata @0"),
        (
            "content",
            vec![bad(), ("0 0 m n".to_owned(), "/Metadata @0")],
            "/Contents @1",
        ),
        (
            "a form",
            vec![bad(), ("0 0 m n".to_owned(), form)],
            "/Resources <</XObject <</Form @1>>>>",
        ),
    ] {
        let streams: Vec<_> = streams
            .iter()
            .map(|(data, entries)| (*entries, data.clone().into_bytes()))
            .collect();
        with_streams(&path("a.pdf"), &path("in.pdf"), &streams, page);
        assert_no_command_keeps_the_claim(&work, case);
    }

    let claims = [
        ("pdfaid:part", "2"),
        ("pdfaid:conformance", "U"),
        ("pdfuaid:part", "1"),
    ];
    with_catalog(&path("a.pdf"), &path("in.pdf"), |_, packet| {
        let mut attributes = String::from(
            "xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\" \
             xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\"",
        );
        for (name, value) in claims {
            *packet = packet.replace(&format!("<{name}>{value}</{name}>"), "");
            attributes += &format!(" {name}=\"{value}\"");
        }
        let after = format!("</rdf:RDF><x:outer><x:inner {attributes}/></x:outer>");
        *packet = packet.replace("</rdf:RDF>", &after);
    });
    assert_no_command_keeps_the_claim(&work, "a claim after the end of RDF");
}

#[test]
fn only_a_tagged_file_keeps_a_claim_of_level_a() {
    let work = Work::new("level-a");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let path = |name: &str| work.0.join(name);
    let level_a = |packet: &mut String| {
        let old = "<pdfaid:conformance>U<";
        assert!(packet.contains(old), "{packet}");
        *packet = packet.replace(old, "<pdfaid:conformance>A<");
    };
    let commands: [&[&str]; 4] = [
        &["pdf", "merge", "in.pdf", "in.pdf"],
        &["pdf", "set-info", "in.pdf", "Author", "Ann"],
        &["pdf", "optimize", "in.pdf"],
        &["pdf", "redact", "in.pdf", "--term=Desk"],
    ];
    let mark = |marked: &str| {
        let object = parse_object(marked.as_bytes(), &CosLimits::default());
        object.unwrap()
    };
    type Change<'c> = &'c dyn Fn(&mut Dict);
    with_structure(
        &path("a.pdf"),
        &path("b.pdf"),
        ["/Lang (en_US)", "", "", ""],
    );
    let changes: [(&str, bool, Change<'_>); 6] = [
        ("a structure element with a wrong language", false, &|_| {}),
        ("a tagged file", true, &|_| {}),
        ("no mark", false, &|catalog| {
            catalog.remove(b"MarkInfo");
        }),
        ("a false mark", false, &|catalog| {
            catalog.insert("MarkInfo", mark("<</Marked false>>"));
        }),
        ("a wrong language", false, &|catalog| {
            catalog.insert("Lang", mark("(en_US)"));
        }),
        ("no structure", false, &|catalog| {
            catalog.remove(b"StructTreeRoot");
        }),
    ];
    for (case, is_tagged, change) in changes {
        let from = if case.starts_with("a structure") {
            "b.pdf"
        } else {
            "a.pdf"
        };
        with_catalog(&path(from), &path("in.pdf"), |catalog, packet| {
            level_a(packet);
            change(catalog);
        });
        for command in commands {
            work.ok(".", &[command, &["-o", "out.pdf"]].concat());
            let pdfa = claims(&path("out.pdf")).pdfa;
            let level = pdfa.map(|claim| claim.conformance);
            let expected = is_tagged.then(|| "A".to_owned());
            assert_eq!(level, expected, "{case} {command:?}");
            std::fs::remove_file(path("out.pdf")).unwrap();
        }
    }
}

#[test]
fn valid_pdfa_2a_keeps_level_a_claim_without_strict_pdfua_rules() {
    let work = Work::new("level-a-valid");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let path = |name: &str| work.0.join(name);
    let mark = |text: &str| parse_object(text.as_bytes(), &CosLimits::default()).unwrap();
    let set_level_a = |packet: &mut String| {
        let old = "<pdfaid:conformance>U<";
        assert!(packet.contains(old), "{packet}");
        *packet = packet.replace(old, "<pdfaid:conformance>A<");
    };

    type CatalogEdit<'c> = &'c dyn Fn(&mut Dict);
    let catalog_cases: [(&str, CatalogEdit<'_>); 3] = [
        ("absent /Lang", &|catalog| {
            catalog.remove(b"Lang");
        }),
        ("empty /Lang", &|catalog| {
            catalog.insert("Lang", mark("()"));
        }),
        ("/Suspects true", &|catalog| {
            catalog.insert("MarkInfo", mark("<</Marked true /Suspects true>>"));
        }),
    ];
    for (case, change) in catalog_cases {
        with_catalog(&path("a.pdf"), &path("in.pdf"), |catalog, packet| {
            set_level_a(packet);
            change(catalog);
        });
        work.ok(
            ".",
            &[
                "pdf", "set-info", "in.pdf", "Author", "Ann", "-o", "out.pdf",
            ],
        );
        let out = path("out.pdf");
        let level = claims(&out).pdfa.map(|claim| claim.conformance);
        assert_eq!(level.as_deref(), Some("A"), "{case}");
        let checks = weavon_pdf::check_pdfa_2a(&std::fs::read(&out).unwrap());
        assert!(checks.iter().all(|c| c.passed), "{case}: {checks:?}");
        std::fs::remove_file(out).unwrap();
    }

    with_structure(
        &path("a.pdf"),
        &path("role.pdf"),
        ["", "/RoleMap <</P /H1>>", "", ""],
    );
    with_catalog(&path("role.pdf"), &path("in.pdf"), |_, packet| {
        set_level_a(packet);
    });
    work.ok(
        ".",
        &[
            "pdf", "set-info", "in.pdf", "Author", "Ann", "-o", "out.pdf",
        ],
    );
    let level = claims(&path("out.pdf")).pdfa.map(|claim| claim.conformance);
    assert_eq!(level.as_deref(), Some("A"), "standard role map");
    std::fs::remove_file(path("out.pdf")).unwrap();

    let source = SliceSource(std::fs::read(path("a.pdf")).unwrap());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let tree_ref = first(&doc, b"Type", b"StructTreeRoot");
    let mut empty_tree = Dict::new();
    empty_tree.insert("Type", Object::Name("StructTreeRoot".into()));
    let mut edit = IncrementalWriter::new(&doc).unwrap();
    edit.set_object(tree_ref, Object::Dict(empty_tree));
    let mut empty_bytes = Vec::new();
    edit.write_to(&mut empty_bytes).unwrap();
    std::fs::write(path("empty-tree.pdf"), empty_bytes).unwrap();
    with_catalog(&path("empty-tree.pdf"), &path("in.pdf"), |_, packet| {
        set_level_a(packet);
    });
    work.ok(
        ".",
        &[
            "pdf", "set-info", "in.pdf", "Author", "Ann", "-o", "out.pdf",
        ],
    );
    let level = claims(&path("out.pdf")).pdfa.map(|claim| claim.conformance);
    assert_eq!(level.as_deref(), Some("A"), "empty structure tree");
    std::fs::remove_file(path("out.pdf")).unwrap();

    with_streams(
        &path("a.pdf"),
        &path("unmarked.pdf"),
        &[("", b"0 0 1 1 re f".to_vec())],
        "/Contents @0",
    );
    with_catalog(&path("unmarked.pdf"), &path("in.pdf"), |_, packet| {
        set_level_a(packet);
    });
    work.ok(
        ".",
        &[
            "pdf", "set-info", "in.pdf", "Author", "Ann", "-o", "out.pdf",
        ],
    );
    let level = claims(&path("out.pdf")).pdfa.map(|claim| claim.conformance);
    assert_eq!(level.as_deref(), Some("A"), "unmarked content");
    std::fs::remove_file(path("out.pdf")).unwrap();
}

fn first(doc: &CosDoc<'_>, key: &[u8], name: &[u8]) -> ObjRef {
    let mut objects = (1..doc.size()).map(|num| ObjRef::new(num, 0));
    let found = objects.find(|r| {
        let object = doc.get_object(*r).unwrap();
        object.dict().is_some_and(|dict| dict.has_name(key, name))
    });
    found.unwrap()
}

fn with_structure(from: &Path, to: &Path, changes: [&str; 4]) {
    let source = SliceSource(std::fs::read(from).unwrap());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut edit = IncrementalWriter::new(&doc).unwrap();
    let parse = |entries: &str| {
        let text = format!("<<{entries}>>");
        let object = parse_object(text.as_bytes(), &CosLimits::default()).unwrap();
        object.as_dict().unwrap().clone()
    };
    let [paragraph, tree, catalog, stream] = changes;
    let mut catalog = catalog.to_owned();
    if !stream.is_empty() {
        let stream = edit.add_stream(parse(stream), b"x".to_vec());
        catalog = format!("/Own {} 0 R", stream.num);
    }
    for (r, entries) in [
        (first(&doc, b"S", b"P"), paragraph),
        (first(&doc, b"Type", b"StructTreeRoot"), tree),
        (doc.root().unwrap(), &catalog),
    ] {
        let mut dict = doc.get_object(r).unwrap().dict().unwrap().clone();
        for (key, value) in parse(entries).iter() {
            dict.insert(key.clone(), value.clone());
        }
        edit.set_object(r, Object::Dict(dict));
    }
    let mut out = Vec::new();
    edit.write_to(&mut out).unwrap();
    std::fs::write(to, out).unwrap();
}

#[test]
fn a_command_keeps_only_the_claims_that_the_structure_and_the_streams_permit() {
    let work = Work::new("structure");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let path = |name: &str| work.0.join(name);
    let many = "/FlateDecode ".repeat(10);
    let many = format!("/Filter [{many}/LZWDecode]");
    let crypt = "/Filter /Crypt /DecodeParms <</Name (Bad)>>";
    let commands: [&[&str]; 9] = [
        &["pdf", "merge", "in.pdf", "a.pdf"],
        &["pdf", "merge", "a.pdf", "in.pdf"],
        &["doc.md", "--pdf-prepend=in.pdf"],
        &["doc.md", "--pdf-append=in.pdf"],
        &["pdf", "stamp", "in.pdf", "--text", "DRAFT"],
        &["pdf", "set-info", "in.pdf", "Author", "Ann"],
        &["pdf", "rotate", "in.pdf", "90"],
        &["pdf", "optimize", "in.pdf"],
        &["pdf", "redact", "in.pdf", "--term=Desk"],
    ];
    for (changes, is_ua, is_archive) in [
        (["", "", "", ""], true, true),
        (["/Lang (de)", "", "", ""], true, true),
        (["/Lang (en_US)", "", "", ""], false, true),
        (["", "", "/Lang (en_US)", ""], false, true),
        (
            ["/S /Own", "/RoleMap <</Own /B /B /P /P /B>>", "", ""],
            false,
            true,
        ),
        (
            ["/S /Own", "/RoleMap <</Own /P /P /H1>>", "", ""],
            false,
            true,
        ),
        (["", "", "", &many], true, false),
        (["", "", "", crypt], true, false),
    ] {
        with_structure(&path("a.pdf"), &path("in.pdf"), changes);
        for command in commands {
            let out = path("out.pdf");
            let command_line = [command, &["-o", "out.pdf"]].concat();
            if command[1] == "redact" && !is_archive {
                let mut redact = Command::new(env!("CARGO_BIN_EXE_weavon"));
                let result = redact.current_dir(&work.0).args(command_line).output();
                assert!(!result.unwrap().status.success() && !out.exists());
                continue;
            }
            work.ok(".", &command_line);
            let claims = claims(&out);
            let is_assembly = command[0] == "doc.md" || command[1] == "merge";
            if !is_assembly {
                assert_eq!(claims.is_pdfua1(), is_ua, "{changes:?} {command:?}");
                assert_eq!(claims.pdfa.is_some(), is_archive, "{changes:?} {command:?}");
            }
            if claims.is_pdfua1() {
                let pdf = std::fs::read(&out).unwrap();
                assert_no_wrong_language(&pdf, &format!("{changes:?} {command:?}"));
                check(&out, ComplianceStandard::PdfUa1);
            }
            if claims.pdfa.is_some() {
                check(&out, ComplianceStandard::PdfA2u);
            }
            std::fs::remove_file(out).unwrap();
        }
    }
}

fn assert_no_wrong_language(pdf: &[u8], case: &str) {
    let source = SliceSource(pdf);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    for num in 1..doc.size() {
        let object = doc.get_object(ObjRef::new(num, 0)).unwrap();
        let lang = object.dict().and_then(|dict| dict.get(b"Lang"));
        if let Some(Object::String(lang)) = lang {
            assert_ne!(lang.bytes, b"en_US", "{case}");
        }
    }
}

#[test]
fn no_command_keeps_the_claim_of_a_file_with_a_wrong_language_in_an_appearance_or_a_glyph() {
    let work = Work::new("appearances");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let path = |name: &str| work.0.join(name);
    let commands: [&[&str]; 6] = [
        &["pdf", "merge", "in.pdf", "a.pdf"],
        &["pdf", "set-info", "in.pdf", "Author", "Ann"],
        &["pdf", "optimize", "in.pdf"],
        &["pdf", "redact", "in.pdf", "--rect=1:0,0,1,1"],
        &["doc.md", "--pdf-prepend=in.pdf"],
        &["doc.md", "--pdf-append=in.pdf"],
    ];
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 9 9] /Resources <<>>";
    let map =
        b"1 begincodespacerange <00> <FF> endcodespacerange 1 beginbfchar <61> <0061> endbfchar";
    let font = "/Contents @2 /Resources <</Font <</Glyphs <</Type /Font /Subtype /Type3 \
        /FontBBox [0 0 9 9] /FontMatrix [1 0 0 1 0 0] /FirstChar 97 /LastChar 97 /Widths [9] \
        /Encoding <</Differences [97 /a]>> /ToUnicode @1 /CharProcs <</a @0>>>>>>>>";
    for (language, is_permitted) in [("en-US", true), ("en_US", false)] {
        let marked = format!("/Span <</Lang ({language})>> BDC 0 0 1 1 re f EMC").into_bytes();
        for appearance in ["/N @", "/N <</On @>>", "/R @", ""] {
            if appearance.is_empty() {
                let glyph = [b"9 0 d0 ", &marked[..]].concat();
                let shows = b"/Artifact BMC BT /Glyphs 9 Tf (a) Tj ET EMC".to_vec();
                let streams = [("", glyph), ("", map.to_vec()), ("", shows)];
                with_streams(&path("a.pdf"), &path("in.pdf"), &streams, font);
            } else {
                with_appearance(&path("a.pdf"), &path("in.pdf"), form, &marked, appearance);
            }
            for command in commands {
                work.ok(".", &[command, &["-o", "out.pdf"]].concat());
                let out = path("out.pdf");
                let has_claim = claims(&out).is_pdfua1();
                if command[0] == "pdf" && command[1] != "merge" {
                    assert_eq!(has_claim, is_permitted, "{command:?} {appearance}");
                }
                if has_claim {
                    check(&out, ComplianceStandard::PdfUa1);
                }
                std::fs::remove_file(out).unwrap();
            }
        }
    }
}

fn with_appearance(from: &Path, to: &Path, form: &str, content: &[u8], appearance: &str) {
    let source = SliceSource(std::fs::read(from).unwrap());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut edit = IncrementalWriter::new(&doc).unwrap();
    let parse = |entries: &str| {
        let text = format!("<<{entries}>>");
        parse_object(text.as_bytes(), &CosLimits::default()).unwrap()
    };
    let form = edit.add_stream(parse(form).as_dict().unwrap().clone(), content.to_vec());
    let link = first(&doc, b"Subtype", b"Link");
    let mut dict = doc.get_object(link).unwrap().dict().unwrap().clone();
    let appearance = appearance.replace('@', &format!("{} 0 R", form.num));
    dict.insert("AP", parse(&appearance));
    edit.set_object(link, Object::Dict(dict));
    let mut out = Vec::new();
    edit.write_to(&mut out).unwrap();
    std::fs::write(to, out).unwrap();
}
