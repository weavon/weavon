//! Key ordering, per-use limits and closure validation.

use weavon_base::{
    Fuel,
    hash::{Digest32, Sha256},
    json::JsonError,
};
use weavon_companion_ipc::{Error, Result, records::*};

const LIMITS: RecordLimits = RecordLimits {
    max_record: 4096,
    max_suffix: 8192,
};

fn budget() -> Fuel {
    Fuel::new(1 << 20, 1 << 20, 10)
}

fn member(bytes: &[u8]) -> Record<'_> {
    Record {
        key: Sha256::digest(bytes),
        bytes,
    }
}

fn body(primary: &[u8], records: &mut [Record<'_>]) -> Result<Vec<u8>> {
    records.sort_unstable_by_key(|r| r.key);
    encode_records(primary, records, LIMITS, 8192, &mut budget())
}

#[test]
fn exact_record_layout_including_empty_value() -> Result<()> {
    let records = [
        Record {
            key: Digest32::from_bytes([0; 32]),
            bytes: b"",
        },
        Record {
            key: Digest32::from_bytes([1; 32]),
            bytes: b"\0\xff",
        },
    ];
    let wire = encode_records(b"abc", &records, LIMITS, 77, &mut budget())?;
    assert_eq!(
        wire,
        [b"abc".as_slice(), &[0; 36], &[1; 32], &[2, 0, 0, 0, 0, 255]].concat()
    );
    let p = decode_records(&wire, 74, LIMITS, &mut budget())?;
    assert_eq!(p.primary, b"abc");
    assert_eq!(p.records, records);
    assert_eq!(
        encode_records(b"abc", &records, LIMITS, 76, &mut budget()),
        Err(Error::BodyLimit)
    );
    Ok(())
}

#[test]
fn structural_failures_allocate_no_index() -> Result<()> {
    let low = Record {
        key: Digest32::from_bytes([1; 32]),
        bytes: b"one",
    };
    let high = Record {
        key: Digest32::from_bytes([2; 32]),
        bytes: b"two",
    };
    let mut f = Fuel::new(0, 1 << 20, 1);
    let a = body(b"", &mut [low])?;
    let b = body(b"", &mut [high])?;
    for (records, wire, err) in [
        ([low, low], [&a[..], &a[..]].concat(), Error::DuplicateKey),
        ([high, low], [&b[..], &a[..]].concat(), Error::OutOfOrder),
    ] {
        assert_eq!(encode_records(b"", &records, LIMITS, 100, &mut f), Err(err));
        assert_eq!(
            decode_records(&wire, wire.len() as u64, LIMITS, &mut f).err(),
            Some(err)
        );
    }
    for n in 1..a.len() {
        assert_eq!(
            decode_records(&a[..n], n as u64, LIMITS, &mut f).err(),
            Some(Error::Truncated)
        );
    }
    let garbage = [&a[..], &[0]].concat();
    assert_eq!(
        decode_records(&garbage, 40, LIMITS, &mut f).err(),
        Some(Error::Truncated)
    );
    assert_eq!(
        decode_records(&a, 40, LIMITS, &mut f).err(),
        Some(Error::Truncated)
    );
    for (limits, err) in [
        (
            RecordLimits {
                max_record: 2,
                ..LIMITS
            },
            Error::RecordLimit,
        ),
        (
            RecordLimits {
                max_suffix: 38,
                ..LIMITS
            },
            Error::SuffixLimit,
        ),
    ] {
        assert_eq!(encode_records(b"", &[low], limits, 100, &mut f), Err(err));
        assert_eq!(decode_records(&a, 39, limits, &mut f).err(), Some(err));
    }
    let mut changed = a;
    changed[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        decode_records(&changed, 39, LIMITS, &mut f).err(),
        Some(Error::RecordLimit)
    );
    Ok(())
}

#[test]
fn each_brotli_use_has_a_separate_cap_and_replay() -> Result<()> {
    let stage = BrotliStage {
        coded: b"coded",
        decoded_cap: 3,
        regenerated: Some(b"raw"),
    };
    let record = Record {
        key: Sha256::digest(stage.coded),
        bytes: b"raw",
    };
    let data = body(b"%PDF", &mut [record])?;
    let verify =
        |uses: &[BrotliStage<'_>]| verify_pdf_glyphs(&data, 39, LIMITS, uses, &mut budget());
    let checked = verify(&[stage, stage])?;
    assert_eq!(checked.primary, b"%PDF");
    assert_eq!(checked.records, [record]);
    assert_eq!(
        verify(&[
            stage,
            BrotliStage {
                decoded_cap: 2,
                ..stage
            }
        ])
        .err(),
        Some(Error::DecodedLimit)
    );
    assert_eq!(
        verify(&[BrotliStage {
            regenerated: Some(b"bad"),
            ..stage
        }])
        .err(),
        Some(Error::ReplayMismatch)
    );
    assert_eq!(
        verify(&[BrotliStage {
            coded: b"foreign",
            ..stage
        }])
        .err(),
        Some(Error::ForeignRecord)
    );
    assert_eq!(verify(&[]).err(), Some(Error::ForeignRecord));
    assert_eq!(
        verify_pdf_glyphs(b"%PDF", 0, LIMITS, &[stage], &mut budget()).err(),
        Some(Error::MissingRecord)
    );
    assert!(
        verify_pdf_glyphs(b"%PDF", 0, LIMITS, &[], &mut budget())?
            .records
            .is_empty()
    );
    Ok(())
}

fn pins(map: &[u8], body: &[u8]) -> (InvoiceMeta<'static>, InvoiceDescriptor<'static>) {
    let closure_sha256 = Sha256::digest(map);
    let closure_bytes = (body.len() - 4) as u64;
    (
        InvoiceMeta {
            scenario: "cii",
            closure_sha256,
            closure_bytes,
        },
        InvoiceDescriptor {
            scenario: "cii",
            closure_sha256,
            declared_closure_bytes: closure_bytes,
        },
    )
}

#[test]
fn invoice_pins_the_whole_map_and_every_member() -> Result<()> {
    let x = member(b"schema");
    let y = member(b"rules");
    let map = format!(r#"{{"schemas/a.xsd":"{}","b.sch":"{}"}}"#, x.key, y.key);
    let m = member(map.as_bytes());
    let data = body(b"<i/>", &mut [m, x, y])?;
    let (meta, desc) = pins(m.bytes, &data);
    let invoice = verify_invoice_xml(&data, meta, desc, LIMITS, &mut budget())?;
    assert_eq!(invoice.xml, b"<i/>");
    assert_eq!(invoice.member("schemas/a.xsd"), Some(x.bytes));
    assert_eq!(invoice.member("b.sch"), Some(y.bytes));
    assert_eq!(invoice.member("other"), None);
    for changed in [
        InvoiceMeta {
            scenario: "ubl",
            ..meta
        },
        InvoiceMeta {
            closure_bytes: meta.closure_bytes - 1,
            ..meta
        },
        InvoiceMeta {
            closure_sha256: x.key,
            ..meta
        },
    ] {
        assert_eq!(
            verify_invoice_xml(&data, changed, desc, LIMITS, &mut budget()).err(),
            Some(Error::DescriptorMismatch)
        );
    }
    for record in [x, y, m] {
        let mut corrupted = data.clone();
        let offset = corrupted
            .windows(32)
            .position(|w| w == record.key.as_bytes())
            .ok_or(Error::MissingRecord)?;
        corrupted[offset + 36] ^= 1;
        assert_eq!(
            verify_invoice_xml(&corrupted, meta, desc, LIMITS, &mut budget()).err(),
            Some(Error::DigestMismatch)
        );
    }
    let mut reversed = b"<i/>".to_vec();
    for record in decode_records(&data, meta.closure_bytes, LIMITS, &mut budget())?
        .records
        .iter()
        .rev()
    {
        reversed.extend_from_slice(&body(b"", &mut [*record])?);
    }
    assert_eq!(
        verify_invoice_xml(&reversed, meta, desc, LIMITS, &mut budget()).err(),
        Some(Error::OutOfOrder)
    );
    for (wrong, err) in [
        (body(b"<i/>", &mut [m, y])?, Error::MissingRecord),
        (body(b"<i/>", &mut [x, y])?, Error::MissingRecord),
        (
            body(b"<i/>", &mut [x, y, m, member(b"extra")])?,
            Error::ForeignRecord,
        ),
    ] {
        let (meta, desc) = pins(m.bytes, &wrong);
        assert_eq!(
            verify_invoice_xml(&wrong, meta, desc, LIMITS, &mut budget()).err(),
            Some(err)
        );
    }
    Ok(())
}

#[test]
fn invalid_manifest_names_after_json_unescaping() -> Result<()> {
    let x = member(b"member");
    for name in [
        "..",
        "a/../z",
        "/root",
        r"a\\b",
        "C:/x",
        "D:x",
        r"z\u0000",
        r"\u002e\u002e/f",
        "file:///x",
        "",
        "a//b",
        "./x",
    ] {
        let map = format!(r#"{{"{name}":"{}"}}"#, x.key);
        let data = body(b"<i/>", &mut [x, member(map.as_bytes())])?;
        let (meta, desc) = pins(map.as_bytes(), &data);
        assert_eq!(
            verify_invoice_xml(&data, meta, desc, LIMITS, &mut budget()).err(),
            Some(Error::InvalidName),
            "{name}"
        );
    }
    for (map, err) in [
        ("[]", Error::InvalidManifest),
        ("{}", Error::InvalidManifest),
        (r#"{"x":"wrong"}"#, Error::InvalidManifest),
        (
            r#"{"a":1,"\u0061":1}"#,
            Error::Json(JsonError::DuplicateKey),
        ),
    ] {
        let data = body(b"<i/>", &mut [x, member(map.as_bytes())])?;
        let (meta, desc) = pins(map.as_bytes(), &data);
        assert_eq!(
            verify_invoice_xml(&data, meta, desc, LIMITS, &mut budget()).err(),
            Some(err)
        );
    }
    Ok(())
}

#[test]
fn invoice_grant_includes_exact_suffix() -> Result<()> {
    let desc = InvoiceDescriptor {
        scenario: "ubl",
        closure_sha256: Sha256::digest(b"{}"),
        declared_closure_bytes: 40,
    };
    assert_eq!(desc.body_grant(300)?, 300);
    assert_eq!(desc.body_grant(u64::MAX)?, MAX_XML + 40);
    assert_eq!(
        InvoiceDescriptor {
            declared_closure_bytes: u64::MAX,
            ..desc
        }
        .body_grant(1),
        Err(Error::Overflow)
    );
    let meta = InvoiceMeta {
        scenario: "ubl",
        closure_sha256: desc.closure_sha256,
        closure_bytes: 40,
    };
    assert_eq!(
        verify_invoice_xml(
            &vec![0; MAX_XML as usize + 41],
            meta,
            desc,
            LIMITS,
            &mut budget()
        )
        .err(),
        Some(Error::BodyLimit)
    );
    Ok(())
}
