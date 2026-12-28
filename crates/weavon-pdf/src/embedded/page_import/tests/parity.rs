use super::*;

#[test]
fn copied_page_objects_keep_their_serialized_bytes() {
    let pdf = table_pdf(&[
        Some("<< /Type /Catalog /Pages 2 0 R >>".into()),
        Some("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into()),
        Some("<< /Type /Page /MediaBox [0 0 50 40] /Resources << /Font << /P 4 0 R >> >> /Contents [5 0 R 5 0 R] /Annots [6 0 R] >>".into()),
        Some("<< /Type /Font /A#42 null /AB +001.00 /#FF (a\r\nb) /Name /A#Z /Hex <41424> >>".into()),
        Some(stream("", "BT /P 12 Tf ET")),
        Some("<< /Type /Annot /P 3 0 R /Dest [3 0 R /Fit] >>".into()),
    ]);
    let first = import_first_page(&pdf, 2, 30).unwrap();
    let all = import_all_pages(&pdf, 1, 2, 30).unwrap();
    assert_eq!(first.content, b"BT /P 12 Tf ET\nBT /P 12 Tf ET\n");
    assert_eq!(all.pages[0].content, first.content);
    assert_eq!(all.bytes_used, 30);
    assert_eq!(
        first.serialize(&first.resources, &[42]),
        "<< /Font << /P 42 0 R >> >>"
    );
    let font = "<< /Type /Font /AB null /AB +001.00 /#FF <610A62> /Name /A#23Z /Hex <414240> >>";
    assert_eq!(first.serialize(&first.objects[0].value, &[]), font);
    assert_eq!(all.serialize(&all.objects[0].value, &[], &[]), font);
    assert_eq!(all.objects[0].value.get("AB"), Some(&Obj::Null));
    assert_eq!(
        all.serialize(&all.objects[1].value, &[42, 43], &[17]),
        "<< /Type /Annot /Dest [17 0 R /Fit] >>"
    );
    assert_eq!(
        all.serialize(&all.objects[1].value, &[], &[]),
        "<< /Type /Annot /Dest [null /Fit] >>"
    );
    assert_eq!(
        all.serialize(all.pages[0].annots.as_ref().unwrap(), &[42, 43], &[17]),
        "[43 0 R]"
    );
}

#[test]
fn a_stream_borrows_the_first_length_and_replaces_all_lengths_on_output() {
    for eol in ["", "\n", "\r", "\r\n"] {
        let stream = format!("<< /Length 3 /Length 9 /X 7 65536 R >>stream{eol}a b\0 \nendstreamX");
        let pdf = table_pdf(&[Some(stream)]);
        let file = file_of(&pdf).unwrap();
        let mut source = Source::open(&file, 100).unwrap();
        let (dict, bytes) = source.get(1).unwrap();
        let start = find(&pdf, b"a b", 0).unwrap();
        assert!(std::ptr::eq(bytes.unwrap(), &pdf[start..start + 3]));
        assert_eq!(source.budget, 100);
        assert_eq!(
            serialize_dict_with_length(&dict, &[0, 0, 0, 0, 0, 0, 0, 8], &[], Some(3)),
            "<< /Length 3 /X 8 0 R >>"
        );
    }
    for (length, message) in [
        ("null /Length 3", "a stream has no valid /Length"),
        ("-1", "a stream has no valid /Length"),
        ("1.5", "a stream has no valid /Length"),
        ("2", "a stream /Length does not end at endstream"),
        ("1e30", "a stream runs past the end of the file"),
        ("99 0 R", "the stream length object is missing"),
    ] {
        let pdf = table_pdf(&[Some(format!(
            "<< /Length {length} >>stream\nabc\nendstream"
        ))]);
        let file = file_of(&pdf).unwrap();
        let mut source = Source::open(&file, 100).unwrap();
        assert_eq!(String::from(source.get(1).unwrap_err()), message);
    }
}

#[test]
fn first_and_all_page_walks_have_separate_limits() {
    let chain = |levels| {
        let mut objects = vec![Some("<< /Pages 2 0 R >>".into())];
        for i in 0..levels {
            objects.push(Some(format!("<< /Kids [{} 0 R] >>", i + 3)));
        }
        objects.push(Some("<< /Type /Page /MediaBox [0 0 1 1] >>".into()));
        table_pdf(&objects)
    };
    for levels in [63, 64, 65] {
        let pdf = chain(levels);
        assert_eq!(import_first_page(&pdf, 1, 100).is_ok(), levels <= 63);
        assert_eq!(import_all_pages(&pdf, 1, 1, 100).is_ok(), levels <= 64);
    }
    let cycle = table_pdf(&[
        Some("<< /Pages 2 0 R >>".into()),
        Some("<< /Kids [2 0 R] >>".into()),
    ]);
    assert_eq!(
        import_first_page(&cycle, 1, 100).unwrap_err(),
        "the page tree nests too deeply"
    );
    assert_eq!(
        import_all_pages(&cycle, 1, 1, 100).unwrap_err(),
        "the page tree has a cycle"
    );
    for count in [9999, 10000] {
        let kids = "<<>>".repeat(count);
        let pdf = table_pdf(&[
            Some("<< /Pages 2 0 R >>".into()),
            Some(format!("<< /MediaBox [0 0 1 1] /Kids [{kids}] >>")),
        ]);
        let result = import_all_pages(&pdf, count, 0, 1);
        if count == 9999 {
            assert_eq!(result.unwrap().pages.len(), count);
        } else {
            assert_eq!(result.unwrap_err(), "the page tree has too many nodes");
        }
    }
}

#[test]
fn numeric_suffixes_and_inline_pixels_are_not_color_operators() {
    for bytes in [
        b"1k 2e3K".as_slice(),
        b"BI /W 1 ID k /DeviceCMYK EI Q",
        b"(/DeviceCMYK)",
    ] {
        assert!(!content_stream_uses_device_cmyk(bytes));
    }
    for bytes in [
        b"1 k".as_slice(),
        b"BI /CS /CMYK ID x EI",
        b"BI ID x EI 1 K",
        b"/DeviceCMYK",
    ] {
        assert!(content_stream_uses_device_cmyk(bytes));
    }
}

#[test]
fn import_errors_use_the_original_file_offset() {
    for (value, message) in [
        ("+123x", "a bad number at byte 17"),
        ("[  X ]", "an unexpected token at byte 20"),
        ("<< /A >>", "an unexpected token at byte 23"),
        ("<< 1 2 >>", "a dictionary key is not a name"),
        ("(hello", "the file ends in a string"),
    ] {
        let pdf = table_pdf(&[Some(value.into())]);
        let file = file_of(&pdf).unwrap();
        let mut source = Source::open(&file, 100).unwrap();
        assert_eq!(String::from(source.get(1).unwrap_err()), message);
    }
    let pdf = table_pdf(&[
        Some("<< /Pages 2 0 R >>".into()),
        Some("<< /MediaBox [0 0 1 1] >>".into()),
    ]);
    for prefix in [1019, 1020] {
        let mut prefixed = vec![b' '; prefix];
        prefixed.extend(&pdf);
        assert_eq!(import_first_page(&prefixed, 1, 100).is_ok(), prefix == 1019);
    }
    for (header, valid) in [
        ("1 1 obj", true),
        ("2 0 obj", false),
        ("1 . obj", false),
        ("1 0 obx", false),
    ] {
        let mut changed = pdf.clone();
        changed[9..16].copy_from_slice(header.as_bytes());
        assert_eq!(import_first_page(&changed, 1, 100).is_ok(), valid);
    }
}

#[test]
fn an_indirect_stream_length_stops_after_four_links() {
    for links in [4, 5] {
        let mut entries = Vec::new();
        for index in 1..=links {
            entries.push(Some(format!(
                "<< /Length {} 0 R >>stream\nabc\nendstream",
                index + 1
            )));
        }
        entries.push(Some("3".into()));
        let pdf = table_pdf(&entries);
        let file = file_of(&pdf).unwrap();
        let mut source = Source::open(&file, 100).unwrap();
        assert_eq!(
            String::from(source.get(1).unwrap_err()),
            if links == 4 {
                "a stream has no valid /Length"
            } else {
                "stream /Length indirection nests too deeply"
            }
        );
    }
}

#[test]
fn each_filter_spends_the_remaining_budget() {
    let pdf = table_pdf(&[Some("<<>>".into())]);
    let file = file_of(&pdf).unwrap();
    let inner = deflate(b"abc");
    let outer = deflate(&inner);
    let filter = |name: &[u8]| Obj::Name(name.to_vec());
    let dict = Obj::Dict(vec![(
        b"Filter".to_vec(),
        Obj::Array(vec![filter(b"Fl"), filter(b"FlateDecode")]),
    )]);
    let mut source = Source::open(&file, inner.len() + 3).unwrap();
    assert_eq!(source.decode(&dict, &outer).unwrap(), b"abc");
    assert_eq!(source.budget, 0);
    let mut source = Source::open(&file, inner.len() + 2).unwrap();
    assert_eq!(
        String::from(source.decode(&dict, &outer).unwrap_err()),
        "the streams of the page need too many bytes"
    );
    let params = Obj::Dict(vec![
        (b"Filter".to_vec(), Obj::Null),
        (b"DecodeParms".to_vec(), Obj::Dict(vec![])),
    ]);
    assert_eq!(
        String::from(source.decode(&params, b"abc").unwrap_err()),
        "a stream uses decode parameters"
    );
}

#[test]
fn the_revision_limit_includes_the_first_cross_reference_table() {
    let mut pdf = table_pdf(&[
        Some("<< /Pages 2 0 R >>".into()),
        Some("<< /MediaBox [0 0 1 1] >>".into()),
    ]);
    let mut prev = find(&pdf, b"xref", 0).unwrap();
    for count in 2..=65 {
        let offset = pdf.len();
        pdf.extend(format!("xref\n0 1\n0000000000 65535 f \ntrailer\n<< /Size 3 /Root 1 0 R /Prev {prev} >>\nstartxref\n{offset}\n%%EOF\n").bytes());
        prev = offset;
        if count >= 64 {
            assert_eq!(import_first_page(&pdf, 1, 100).is_ok(), count == 64);
        }
    }
}
