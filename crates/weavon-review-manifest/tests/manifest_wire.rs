//! The JSON form of both manifests.

mod common;

use common::{Review, TestResult, key, para, record, sent_blocks, with_id};
use weavon_review_manifest::*;

const EMBEDDED: &str = r#"{
  "schema": "weavon.review_manifest",
  "schema_version": "1.0",
  "packaging": "embedded_custom_xml",
  "review_id": "rev_0123456789abcdef",
  "weavon_version": "0.4.0",
  "custom_xml_packaging": {
    "item_path": "customXml/item1.xml",
    "namespace_uri": "https://weavon.org/ns/review-manifest/1.0",
    "strip_on_redact": true,
    "strip_on_filing_profiles": ["uspto-docx"]
  },
  "entries": [
    {
      "block_id": "blk_0001",
      "kind": "heading",
      "para_id_hint": 161,
      "exported_hmac_sha256": "3333333333333333333333333333333333333333333333333333333333333333"
    },
    {
      "block_id": "blk_0003",
      "kind": "figure",
      "exported_hmac_sha256": "5555555555555555555555555555555555555555555555555555555555555555"
    }
  ]
}"#;

const SIDECAR: &str = r#"{
  "schema": "weavon.review_manifest",
  "schema_version": "1.0",
  "packaging": "local_sidecar",
  "review_id": "rev_fedcba9876543210",
  "weavon_version": "0.4.0",
  "source_format": "typst",
  "source_digest": "5555555555555555555555555555555555555555555555555555555555555555",
  "digest_basis": "exported_docx_readback_v1",
  "content_tree_digest": "6666666666666666666666666666666666666666666666666666666666666666",
  "exported_docx_digest": "7777777777777777777777777777777777777777777777777777777777777777",
  "hmac_key_ref": ".weavon/keys/rev_fedcba9876543210.key",
  "export_options": {
    "compat_mode": "native",
    "track_changes": "all",
    "number_sections": true,
    "toc": false,
    "extensions": ["smart", "pipe_tables"]
  },
  "normalization": {
    "unicode_form": "NFC",
    "prose_whitespace": "collapse_inline",
    "verbatim_whitespace": "preserve_verbatim",
    "verbatim_block_kinds": ["code_block", "raw_block"],
    "hash_algorithm": "sha256"
  },
  "blocks": [
    {
      "order": 0,
      "block_id": "blk_0001",
      "locator": "memo.docx#b1",
      "kind": "para",
      "exported_digest_sha256": "8888888888888888888888888888888888888888888888888888888888888888",
      "exported_hmac_sha256": "9999999999999999999999999999999999999999999999999999999999999999",
      "source_locator": "memo.typ#b1"
    },
    {
      "order": 1,
      "block_id": "blk_0002",
      "locator": "memo.docx#b2",
      "kind": "code_block",
      "exported_digest_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "exported_hmac_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "source_locator": "memo.typ#b2",
      "para_id_hint": 161
    }
  ],
  "snapshot_ref": {
    "kind": "local_snapshot",
    "relative_path": ".weavon/snapshots/5555555555555555555555555555555555555555555555555555555555555555.typ"
  },
  "prior_author_revision_ids": [1, 2]
}"#;

/// Removes the spaces and the line ends outside of strings.
fn compact(json: &str) -> String {
    let mut in_string = false;
    json.chars()
        .filter(|c| {
            in_string ^= *c == '"';
            in_string || !c.is_whitespace()
        })
        .collect()
}

#[test]
fn both_forms_keep_their_exact_canonical_text() -> TestResult {
    for text in [EMBEDDED, SIDECAR] {
        let manifest = ReviewManifest::from_json(text)?;
        assert_eq!(manifest.to_json(), compact(text));
        assert_eq!(ReviewManifest::from_json(&manifest.to_json())?, manifest);
    }
    Ok(())
}

#[test]
fn each_snapshot_reference_keeps_its_text() -> TestResult {
    let old = SIDECAR
        .split_once("\"snapshot_ref\": ")
        .and_then(|(_, rest)| rest.split_once("},"))
        .map(|(object, _)| format!("{object}}}"))
        .ok_or("no snapshot")?;
    for new in [
        format!(r#"{{"kind":"git_object","oid":"{}"}}"#, "a".repeat(40)),
        format!(r#"{{"kind":"git_object","oid":"{}"}}"#, "a".repeat(64)),
        format!(
            r#"{{"kind":"sent_copy","exported_docx_digest":"{}"}}"#,
            "6".repeat(64)
        ),
        format!(
            r#"{{"kind":"local_snapshot","relative_path":".weavon/snapshots/{}"}}"#,
            "6".repeat(64)
        ),
    ] {
        let text = SIDECAR.replace(&old, &new);
        assert_eq!(ReviewManifest::from_json(&text)?.to_json(), compact(&text));
    }
    Ok(())
}

/// Changes one text of a valid manifest and returns the place of the error.
fn error_path(valid: &str, from: &str, to: &str) -> Result<String, String> {
    if valid.matches(from).count() == 0 {
        return Err(format!("{from} is not in the manifest"));
    }
    match ReviewManifest::from_json(&valid.replacen(from, to, 1)) {
        Ok(_) => Err(format!("{to} was accepted")),
        Err(error) => Ok(error.path().to_owned()),
    }
}

#[test]
fn an_embedded_manifest_rejects_each_private_field() -> TestResult {
    let digest = "1".repeat(64);
    for field in [
        r#""source_text": "secret""#.to_owned(),
        r#""embedded_source": "secret""#.to_owned(),
        format!(r#""source_digest": "{digest}""#),
        format!(r#""exported_docx_digest": "{digest}""#),
        format!(r#""content_tree_digest": "{digest}""#),
        r#""hmac_key_ref": ".weavon/keys/rev-1.key""#.to_owned(),
        r#""hmac_key": "00""#.to_owned(),
        r#""source_format": "markdown""#.to_owned(),
        r#""snapshot_ref": {"kind": "git_object"}"#.to_owned(),
    ] {
        let name = field.split('"').nth(1).ok_or("no name")?;
        let to = format!("{field}, \"review_id\"");
        assert_eq!(
            error_path(EMBEDDED, "\"review_id\"", &to)?,
            format!("$.{name}")
        );
    }
    for field in [
        "source_locator",
        "locator",
        "exported_digest",
        "exported_digest_sha256",
    ] {
        let to = format!(r#""{field}": "memo.md#b1", "block_id""#);
        assert_eq!(
            error_path(EMBEDDED, "\"block_id\"", &to)?,
            format!("$.entries[0].{field}")
        );
    }
    Ok(())
}

#[test]
fn an_embedded_manifest_rejects_each_local_path() -> TestResult {
    for path in [
        "/home/alice/secret.md",
        "C:\\\\alice\\\\secret.md",
        "~/secret.md",
        "../secret.md",
        "\\\\\\\\server\\\\share",
    ] {
        let path = format!("\"{path}\"");
        let review_id = "\"rev_0123456789abcdef\"";
        assert_eq!(error_path(EMBEDDED, review_id, &path)?, "$.review_id");
        assert_eq!(
            error_path(EMBEDDED, "\"blk_0001\"", &path)?,
            "$.entries[0].block_id"
        );
        assert_eq!(
            error_path(EMBEDDED, "\"0.4.0\"", &path)?,
            "$.weavon_version"
        );
    }
    let changed = EMBEDDED.replace("\"0.4.0\"", "\"0.4.0-a..b\"");
    let error = ReviewManifest::from_json(&changed)
        .err()
        .ok_or("accepted")?;
    assert_eq!(error.problem(), &ManifestProblem::LocalPath);
    Ok(())
}

#[test]
fn an_embedded_manifest_rejects_each_invalid_value() -> TestResult {
    let cases = [
        (
            "\"strip_on_redact\": true",
            "\"strip_on_redact\": false",
            "$.custom_xml_packaging.strip_on_redact",
        ),
        (
            "\"strip_on_redact\": true,",
            "",
            "$.custom_xml_packaging.strip_on_redact",
        ),
        ("item1.xml", "item0.xml", "$.custom_xml_packaging.item_path"),
        (
            "item1.xml",
            "item+1.xml",
            "$.custom_xml_packaging.item_path",
        ),
        (
            "review-manifest/1.0",
            "other",
            "$.custom_xml_packaging.namespace_uri",
        ),
        (
            "[\"uspto-docx\"]",
            "[]",
            "$.custom_xml_packaging.strip_on_filing_profiles",
        ),
        (
            "[\"uspto-docx\"]",
            "[\"a\", \"a\"]",
            "$.custom_xml_packaging.strip_on_filing_profiles[1]",
        ),
        ("\"blk_0003\"", "\"blk_0001\"", "$.entries[1].block_id"),
        (
            "\"figure\",",
            "\"figure\", \"para_id_hint\": 161,",
            "$.entries[1].para_id_hint",
        ),
        ("161", "0", "$.entries[0].para_id_hint"),
        ("161", "2147483648", "$.entries[0].para_id_hint"),
        ("161", "\"161\"", "$.entries[0].para_id_hint"),
        ("\"heading\"", "\"header\"", "$.entries[0].kind"),
        ("\"3333", "\"A333", "$.entries[0].exported_hmac_sha256"),
        (
            "\"schema_version\": \"1.0\"",
            "\"schema_version\": \"1.1\"",
            "$.schema_version",
        ),
        ("weavon.review_manifest", "weavon.receipt", "$.schema"),
        ("embedded_custom_xml", "local_sidecar", "$.digest_basis"),
        ("embedded_custom_xml", "other", "$.packaging"),
        ("\"0.4.0\"", "\"0.4\"", "$.weavon_version"),
        ("\"0.4.0\"", "\"0.4.0-\"", "$.weavon_version"),
    ];
    for (from, to, path) in cases {
        assert_eq!(error_path(EMBEDDED, from, to)?, path, "{to}");
    }
    let (before, rest) = EMBEDDED.split_once("\"entries\": [").ok_or("no entries")?;
    assert!(rest.contains("blk_0001"));
    let empty = format!("{before}\"entries\": []}}");
    let error = ReviewManifest::from_json(&empty).err().ok_or("accepted")?;
    assert_eq!(error.problem(), &ManifestProblem::Empty);
    Ok(())
}

#[test]
fn a_sidecar_rejects_each_invalid_value() -> TestResult {
    let cases = [
        (
            "\"source_format\"",
            "\"source_text\": \"secret\", \"source_format\"",
            "$.source_text",
        ),
        (
            "\"locator\"",
            "\"block_text\": \"secret\", \"locator\"",
            "$.blocks[0].block_text",
        ),
        (
            "exported_docx_readback_v1",
            "raw_source_v1",
            "$.digest_basis",
        ),
        ("preserve_verbatim", "collapse_inline", "$.normalization"),
        (
            "[\"code_block\", \"raw_block\"]",
            "[\"code_block\"]",
            "$.normalization",
        ),
        ("\"order\": 1", "\"order\": 3", "$.blocks[1].order"),
        (
            "\"para_id_hint\": 161",
            "\"para_id_hint\": 0",
            "$.blocks[1].para_id_hint",
        ),
        ("\"blk_0002\"", "\"blk_0001\"", "$.blocks[1].block_id"),
        ("memo.docx#b1", "memo.docx", "$.blocks[0].locator"),
        ("memo.docx#b1", "memo.docx#b0", "$.blocks[0].locator"),
        ("memo.docx#b1", "memo#a.docx#b1", "$.blocks[0].locator"),
        (
            "memo.typ#b1",
            "memo.typ#Sheet/B9:A1",
            "$.blocks[0].source_locator",
        ),
        ("\"typst\"", "\"pdf\"", "$.source_format"),
        (".weavon/keys/", "keys/", "$.hmac_key_ref"),
        (
            ".weavon/snapshots/",
            "/tmp/",
            "$.snapshot_ref.relative_path",
        ),
        (".typ\"", ".Typ\"", "$.snapshot_ref.relative_path"),
        ("[1, 2]", "[1, 1]", "$.prior_author_revision_ids[1]"),
        ("[1, 2]", "[2147483648]", "$.prior_author_revision_ids[0]"),
        ("[1, 2]", "[]", "$.prior_author_revision_ids"),
        (
            "\"pipe_tables\"",
            "\"smart\"",
            "$.export_options.extensions[1]",
        ),
        ("\"pipe_tables\"", "\"\"", "$.export_options.extensions[1]"),
        ("\"toc\": false,", "", "$.export_options.toc"),
    ];
    for (from, to, path) in cases {
        assert_eq!(error_path(SIDECAR, from, to)?, path, "{to}");
    }
    Ok(())
}

#[test]
fn a_locator_has_the_parts_of_adr_0002() {
    for good in [
        "a.docx#p1",
        "a.docx#p12/b3",
        "a.docx#b7",
        "a.docx#h1.2.3",
        "a#S 1/XFD1048576",
        "a#S/A1:B2",
    ] {
        assert!(good.parse::<Locator>().is_ok(), "{good}");
    }
    for bad in [
        "#b1", "a#", "a#b", "a#p01", "a#p1/x2", "a#h1.", "a#h", "a#S/XFE1", "a#S/A0", "a#S/a1",
        "a#S:T/A1", "a\n#b1",
    ] {
        assert!(bad.parse::<Locator>().is_err(), "{bad}");
    }
}

#[test]
fn the_parser_rejects_json_that_a_manifest_cannot_be() -> TestResult {
    let deep = "[".repeat(100_000);
    let cases = [
        ("", "the end of the text in a value"),
        ("{", "no key in an object"),
        ("{\"a\":1,\"a\":2}", "a duplicate key"),
        ("{\"a\":1} x", "text after the JSON value"),
        ("{\"a\":-1}", "a value that a manifest does not use"),
        ("{\"a\":null}", "a value that a manifest does not use"),
        ("{\"a\":1.5}", "a number that is not a whole number"),
        ("{\"a\":01}", "a number that is not a whole number"),
        (
            "{\"a\":99999999999999999999}",
            "a number that is not a whole number",
        ),
        ("{\"a\":\"\\ud800\"}", "an invalid escape"),
        ("{\"a\":\"\\u12é\"}", "an invalid escape"),
        ("{\"a\":\"\n\"}", "a control character in a string"),
        ("{\"a\":\"b", "a string with no end"),
        ("{\"a\" 1}", "no ':' after a key"),
        ("[1 2]", "no ',' between items"),
        (deep.as_str(), "too many nested values"),
    ];
    for (text, expected) in cases {
        let error = ReviewManifest::from_json(text).err().ok_or("accepted")?;
        match error.problem() {
            ManifestProblem::Syntax { detail, .. } => assert_eq!(*detail, expected),
            problem => return Err(format!("{expected}: {problem:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn the_parser_reads_escapes_and_the_writer_makes_them_canonical() -> TestResult {
    let text = SIDECAR.replace("\"smart\"", r#""\u0073m\/\"\\\n\u0001\ud83d\ude00é""#);
    let manifest = LocalSidecarManifest::from_json(&text)?;
    assert_eq!(
        manifest.record().export_options.extensions[0],
        "sm/\"\\\n\u{1}\u{1F600}é"
    );
    assert!(manifest.to_json().contains(r#""sm/\"\\\n\u0001😀é""#));
    Ok(())
}

#[test]
fn a_send_gives_a_sidecar_and_a_matching_embedded_manifest() -> TestResult {
    let blocks = [
        with_id(para("One"), 7)?,
        with_id(para("Two"), 8)?,
        with_id(para("Three"), 8)?,
    ];
    let review = Review::of(&blocks)?;
    let sidecar = review
        .sidecar
        .with_exported_docx_digest(Sha256Digest::of(b"docx"));
    assert!(sidecar.is_intact());
    assert_eq!(
        sidecar.hmac_key_ref().to_string(),
        ".weavon/keys/rev_0123456789abcdef.key"
    );
    assert_eq!(
        sidecar.record().review_id.sidecar_path(),
        ".weavon/reviews/rev_0123456789abcdef.json"
    );
    let hints: Vec<Option<u32>> = sidecar
        .blocks()
        .iter()
        .map(|b| b.para_id_hint.map(ParaId::get))
        .collect();
    assert_eq!(hints, [Some(7), None, None]);
    assert_eq!(
        LocalSidecarManifest::from_json(&sidecar.to_json())?,
        sidecar
    );

    let embedded = sidecar.to_embedded(CustomXmlPackaging::new(std::num::NonZeroU32::MIN))?;
    assert_eq!(
        EmbeddedCustomXmlManifest::from_json(&embedded.to_json())?,
        embedded
    );
    assert_eq!(embedded.entries().len(), 3);
    assert_eq!(
        embedded.entries()[0].exported_hmac_sha256,
        Some(sidecar.blocks()[0].exported_hmac_sha256)
    );
    assert!(LocalSidecarManifest::from_json(&embedded.to_json()).is_err());
    assert!(EmbeddedCustomXmlManifest::from_json(&sidecar.to_json()).is_err());
    Ok(())
}

#[test]
fn a_send_with_no_block_or_with_a_wrong_record_is_an_error() -> TestResult {
    let key = key()?;
    assert!(LocalSidecarManifest::for_send(record()?, &[], &key).is_err());
    let blocks = sent_blocks(&[para("One")])?;
    let mut wrong = record()?;
    wrong.prior_author_revision_ids.insert(0x8000_0000);
    assert!(LocalSidecarManifest::for_send(wrong, &blocks, &key).is_err());
    Ok(())
}

#[test]
fn identifiers_have_only_the_opaque_wire_forms() -> TestResult {
    for n in 16..=32 {
        let id = format!("rev_{}", "a".repeat(n));
        assert_eq!(id.parse::<ReviewId>()?.as_str(), id);
    }
    for bad in [
        "Jane_Doe_MSA_2026",
        "rev_0123456789abcde",
        "rev_0123456789abcdeF",
        "rev_0123456789abcdef\n",
        &format!("rev_{}", "a".repeat(33)),
        &"a".repeat(64),
    ] {
        assert!(bad.parse::<ReviewId>().is_err(), "{bad:?}");
    }
    for good in ["blk_0", "blk_0001", "blk_99999999"] {
        assert_eq!(good.parse::<BlockId>()?.as_str(), good);
    }
    for bad in [
        "blk-0001",
        "blk_",
        "blk_123456789",
        "blk_1\n",
        "blk_١",
        &"0".repeat(64),
    ] {
        assert!(bad.parse::<BlockId>().is_err(), "{bad:?}");
    }
    let review = Review::of(&[para("a"), para("b")])?;
    assert_eq!(review.sidecar.blocks()[1].block_id.as_str(), "blk_0002");
    Ok(())
}

#[test]
fn the_key_reference_identifies_the_same_review() -> TestResult {
    for other in ["rev_fedcba9876543211", "rev_fedcba98765432100"] {
        let path = format!(".weavon/keys/{other}.key");
        assert_eq!(
            error_path(SIDECAR, ".weavon/keys/rev_fedcba9876543210.key", &path)?,
            "$.hmac_key_ref"
        );
    }
    Ok(())
}

#[test]
fn normalization_accepts_any_member_order_but_no_other_members() -> TestResult {
    let start = SIDECAR
        .find("    \"unicode_form\"")
        .ok_or("missing normalization")?;
    let end = SIDECAR[start..].find("\n  }").ok_or("missing object end")? + start;
    let members = &SIDECAR[start..end];
    let reverse = members.rsplit(",\n").collect::<Vec<_>>().join(",\n");
    let changed = SIDECAR.replace(members, &reverse);
    assert_eq!(
        ReviewManifest::from_json(&changed)?.to_json(),
        compact(SIDECAR)
    );
    for extra in ["\"extra\":true", "\"unicode_form\":\"NFC\""] {
        assert!(
            ReviewManifest::from_json(&changed.replace(&reverse, &format!("{reverse},{extra}")))
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn an_item_number_is_a_decimal_string_without_a_size_limit() -> TestResult {
    for digits in ["4294967296", "123456789012345678901234567890"] {
        let path = format!("customXml/item{digits}.xml");
        let json = EMBEDDED.replace("customXml/item1.xml", &path);
        let manifest = EmbeddedCustomXmlManifest::from_json(&json)?;
        assert_eq!(manifest.to_json(), compact(&json));
        let parts = manifest.custom_xml_parts();
        assert_eq!(parts.item.name, path);
        assert_eq!(
            parts.item_props.name,
            format!("customXml/itemProps{digits}.xml")
        );
        assert_eq!(
            parts.item_rels.name,
            format!("customXml/_rels/item{digits}.xml.rels")
        );
    }
    for bad in ["", "01", "1a", "1\\n", "-1", "١"] {
        assert!(
            ReviewManifest::from_json(&EMBEDDED.replace("item1.xml", &format!("item{bad}.xml")))
                .is_err()
        );
    }
    Ok(())
}
