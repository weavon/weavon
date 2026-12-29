use weavon_base::json::JsonValue;
use weavon_diff_matrix::*;

#[test]
fn renderer_contracts() -> Result<()> {
    let mut f = Fuel::new(16 << 20, 16 << 20, 64);
    let docs = [
        Document::markdown("B", "one two"),
        Document::markdown("A\",|\r\n<script> `*[]&", "one"),
    ];
    let m = compare(&docs, Options::default(), &mut f)?;
    let json = m.json(&mut f)?;
    let parsed = JsonValue::parse(&json, &mut f).map_err(|_| Error::InvalidMetadata)?;
    assert_eq!(
        parsed
            .canonical(&mut f)
            .map_err(|_| Error::InvalidMetadata)?,
        json
    );
    assert!(json.contains(r#""schema":"weavon.diff_matrix""#));
    let md = m.markdown(&mut f)?;
    assert!(md.contains("&#124;  &lt;script&gt; &#96;&#42;&#91;&#93;&amp;"));
    assert!(!md.contains("<script>"));
    assert_eq!(
        md.lines()
            .take(4)
            .map(|s| s.matches('|').count())
            .collect::<Vec<_>>(),
        [7; 4]
    );
    let label = "\"A\"\",|\r\n<script> `*[]&\"";
    assert_eq!(
        m.csv(&mut f)?,
        format!(
            "document,utc,source,{label},\"B\"\r\n{label},,Absent,10000,3333\r\n\"B\",,Absent,3333,10000\r\n"
        )
    );
    for mut small in [Fuel::new(1, 50000, 8), Fuel::new(50000, 1, 8)] {
        assert!(matches!(m.markdown(&mut small), Err(Error::Limit(_))));
        assert!(matches!(m.csv(&mut small), Err(Error::Limit(_))));
        assert!(matches!(m.json(&mut small), Err(Error::Limit(_))));
    }
    Ok(())
}

#[test]
fn generated_malformed_metadata_and_utf8_boundaries() -> Result<()> {
    let mut state = 0x600d_f00du32;
    for i in 0..4096 {
        let mut bytes = b"%PDF-1.7\n<< /ModDate(".to_vec();
        for _ in 0..i % 160 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            bytes.push(state as u8);
        }
        bytes.push(b')');
        let mut fuel = Fuel::new(32 << 20, 1 << 20, 64);
        for fmt in [
            Format::Pdf,
            Format::Yaml,
            Format::Text,
            Format::Html,
            Format::Ooxml,
            Format::Odf,
            Format::Xmp,
        ] {
            let _ = extract(fmt, &bytes, None, &mut fuel);
        }
        let text = String::from_utf8_lossy(&bytes[21..]);
        let _ = Utc::parse(&text);
        let docs = [
            Document::markdown("A", &text),
            Document::markdown("B", "— € 絵 🦀"),
        ];
        let m = compare(&docs, Options::default(), &mut fuel)?;
        let _ = m.json(&mut fuel)?;
    }
    Ok(())
}

#[test]
fn labels_remain_data_for_the_importer() -> Result<()> {
    let mut f = Fuel::new(1 << 20, 1 << 20, 32);
    let m = compare(
        &[
            Document::markdown("=1+1", "a"),
            Document::markdown("https://example.org", "b"),
        ],
        Options::default(),
        &mut f,
    )?;
    assert!(m.csv(&mut f)?.contains("\"=1+1\""));
    assert!(m.markdown(&mut f)?.contains("https://example.org"));
    Ok(())
}
