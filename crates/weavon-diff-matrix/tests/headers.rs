use weavon_diff_matrix::*;

fn read(format: Format, bytes: &[u8]) -> Result<Metadata> {
    extract(format, bytes, None, &mut Fuel::new(32 << 20, 32 << 20, 64))
}

#[test]
fn ascii_headers_ignore_unrelated_encoding() -> Result<()> {
    for (format, bytes) in [
        (Format::Text, &b"---\ntitle: caf\xe9\nmodified: 2024-06-01\n---\n\xe9"[..]),
        (Format::Html, &b"<title>Caf\xe9</title><meta name=modified content=2024-06-01><body>\xe9"[..]),
        (Format::Yaml, &b"\n# Caf\xe9\n%YAML 1.2\n---\n'updated': 2024-06-01\ncreated: # empty\n---\nmodified: bad"[..])
    ] {
        let dates = read(format, bytes)?;
        assert_eq!(dates.modified, Some(Utc::parse("2024-06-01")?));
        assert!(!dates.invalid);
    }
    Ok(())
}

#[test]
fn head_boundary_and_references() -> Result<()> {
    for body in [
        "<div>",
        "<body>",
        "</head>",
        "text ",
        "<p title='>'>",
        "<textarea>",
    ] {
        let bytes = format!("<html><head>{body}<meta name=date content=2024-06-01>");
        assert_eq!(read(Format::Html, bytes.as_bytes())?, Metadata::default());
    }
    let bytes = br#"<head><!--<body>--><style>p::after{content:"<p>"}</style><title>hey</title><meta disabled a=">" name=modified property=date content="2024-06-01T10&colon;00:00&plus;02&#x3a;00">"#;
    assert_eq!(
        read(Format::Html, bytes)?.reliable(),
        Some(Utc::parse("2024-06-01T08:00:00Z")?)
    );
    Ok(())
}

#[test]
fn fences_must_enclose_a_mapping() {
    for body in [
        "---\nwords and more\n---\n",
        "---\n\nfee: 100\n---\n",
        "---\n  fee: 100\n---\n",
        "---\nhttps://example.org\n---\n",
    ] {
        assert_eq!(Document::markdown("a", body).text, body);
    }
    assert_eq!(
        Document::markdown("a", "---\ntitle: ok\n---\nbody").text,
        "body"
    );
}

#[test]
fn malformed_documents_keep_scores_and_fallback_but_limits_still_fail() -> Result<()> {
    let fallback = Some(ExternalTimestamp(Utc::parse("2020-01-01")?));
    for (format, bytes) in [
        (Format::Pdf, &b"bad"[..]),
        (Format::Xmp, &b"<x>"[..]),
        (Format::Ooxml, &b"bad"[..]),
    ] {
        let docs = [
            Document {
                label: "a",
                format,
                bytes,
                text: "word",
                fallback,
            },
            Document::markdown("b", "word"),
        ];
        let m = compare(
            &docs,
            Options::default(),
            &mut Fuel::new(1 << 20, 1 << 20, 64),
        )?;
        assert!(m.versions()[0].dates.invalid);
        assert_eq!(m.versions()[0].dates.fallback, fallback);
        assert_eq!(m.pairs()[0].score.distance(), 0);
    }
    let d = Document {
        label: "a",
        format: Format::Xmp,
        bytes: b"<a><b/></a>",
        text: "ok",
        fallback,
    };
    assert_eq!(
        compare(
            &[d],
            Options::default(),
            &mut Fuel::new(1 << 20, 1 << 20, 1)
        ),
        Err(Error::Limit(BudgetError::DepthExceeded))
    );
    Ok(())
}

#[test]
fn package_relationship_takes_priority() -> Result<()> {
    let standard =
        br#"<p xmlns:d="http://purl.org/dc/terms/"><d:modified>2000-01-01</d:modified></p>"#;
    let custom = br#"<p xmlns:d="http://purl.org/dc/terms/"><d:modified>2024-06-01<!--day--><![CDATA[T08:00:00Z]]></d:modified></p>"#;
    let package = |target: &str| -> Result<_> {
        let rels = format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="core" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="{target}"/></Relationships>"#
        );
        Ok(weavon_opc_kernel::zip::write(
            [
                ("_rels/.rels", rels.as_bytes()),
                ("docProps/core.xml", standard),
                ("info/dates.xml", custom),
            ],
            &mut weavon_opc_kernel::Session::new(
                Fuel::new(32 << 20, 32 << 20, 64),
                weavon_archive::zip::FlateCodec::default(),
            ),
        )?)
    };
    for path in ["/info/dates.xml", "info/dates.xml"] {
        assert_eq!(
            read(Format::Ooxml, &package(path)?)?.reliable(),
            Some(Utc::parse("2024-06-01T08:00:00Z")?)
        );
    }
    assert_eq!(
        read(Format::Ooxml, &package("missing.xml")?),
        Err(Error::InvalidPackage)
    );
    Ok(())
}

#[test]
fn xmp_namespace_scope_and_split_text() -> Result<()> {
    let source = br#"<m xmlns:q="http://ns.adobe.com/xap/1.0/" q:CreateDate="2023-06-01T00:00:00Z">
      <n xmlns:q="other" q:ModifyDate="wrong"><q:ModifyDate>never</q:ModifyDate></n>
      <q:ModifyDate>2024-06-01<!-- gap -->T08:<![CDATA[00]]>&#58;00Z</q:ModifyDate>
    </m>"#;
    let m = read(Format::Xmp, source)?;
    assert_eq!(m.created, Some(Utc::parse("2023-06-01")?));
    assert_eq!(m.reliable(), Some(Utc::parse("2024-06-01T08:00:00Z")?));
    assert_eq!(
        read(Format::Xmp, b"<m><x:date/></m>"),
        Err(Error::InvalidMetadata)
    );
    Ok(())
}
