use weavon_base::json::JsonValue;
use weavon_disclose::*;
use weavon_proof_check::wire::{self, Certificate, ClaimKind};

const ONE: &[u8] = include_bytes!("fixtures/rfc8-1.json");
const TWO: &[u8] = include_bytes!("fixtures/rfc8-2.json");
const THREE: &[u8] = include_bytes!("fixtures/rfc8-3.json");
const FIVE: &[u8] = include_bytes!("fixtures/rfc7-5.json");

fn fuel() -> Fuel {
    Fuel::new(128 << 20, 200_000_000, 24)
}
fn d(b: u8) -> Digest32 {
    Digest32::from_bytes([b; 32])
}
fn check(
    json: &[u8],
    file: &ObservedRelease<'_>,
    root: &str,
    statement: &str,
    words: u64,
    frame_len: usize,
) -> VerifiedPath {
    let f = &mut fuel();
    let path = verify_logical_json(json, file, f).unwrap();
    assert_eq!(path.root().to_string(), root);
    assert_eq!(path.output_pin(), file.output);
    assert_eq!(path.statement().to_string(), statement);
    assert_eq!(path.path().statement(f), Ok(path.statement()));
    assert_eq!(path.public_words(), words);
    assert_eq!(path.mask_ids().collect::<Vec<_>>(), ["m_1"]);
    let payload = encode_logical_json(path.path(), f).unwrap();
    let expected = std::str::from_utf8(json)
        .unwrap()
        .lines()
        .map(str::trim)
        .collect::<String>()
        .replace("\": ", "\":");
    assert_eq!(payload.as_ref(), expected.as_bytes());
    let frame = encode_frame(path.path(), f).unwrap();
    assert_eq!(frame.len(), frame_len);
    assert_eq!(&frame[..8], b"WVDISC01");
    assert_eq!(&frame[8..12], &(expected.len() as u32).to_be_bytes());
    assert_eq!(&frame[12..16], &(frame_len as u32).to_be_bytes());
    assert_eq!(&frame[16..16 + expected.len()], expected.as_bytes());
    assert!(frame[16 + expected.len()..].iter().all(|b| *b == 0));
    let again = verify_frame(&frame, file, f).unwrap();
    assert_eq!(again.path(), path.path());
    assert_eq!(again.statement(), path.statement());
    assert_eq!(f.depth(), 0);
    path
}

#[test]
fn registered_word_mask_break_and_signing_bytes() {
    let file = ObservedRelease {
        output: DisclosedOutputPin {
            digest: d(0xcc),
            page_count: 1,
            byte_size: 24576,
        },
        steps: &[
            ObservedStep::Visible(Unit::Word {
                text: "Amount",
                style: d(0x11),
                outline: d(0x22),
                cell: None,
            }),
            ObservedStep::Mask(MaskId("m_1")),
            ObservedStep::Visible(Unit::ParaBreak),
            ObservedStep::Visible(Unit::Word {
                text: "Approved",
                style: d(0x11),
                outline: d(0x33),
                cell: None,
            }),
        ],
    };
    let path = check(
        ONE,
        &file,
        "19d08165688f39e0fa8eb54826adccbc015a73c8e3c66b259f1be27af456b5a2",
        "9b9895829b0a114f2d86a1e5ced8e58a0179cfec3aeeebcb00c4c06bc8b03e40",
        2,
        65536,
    );
    let DocumentHandle::Registered { registration, .. } = path.handle() else {
        panic!()
    };
    let msg = registration_payload(path.commitment(), registration, &mut fuel()).unwrap();
    assert_eq!(msg.as_ref(),br#"["doc_2026_q4_settlement_001","registry.weavon_issuer_v1","19d08165688f39e0fa8eb54826adccbc015a73c8e3c66b259f1be27af456b5a2","disclose.radix3_redaction_v1","bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","canon.pdf_stream_v1",1,"a1000000000000000000000000000001","a100000000000000000000000000000b"]"#);
}

#[test]
fn fixed_width_form() {
    check(
        TWO,
        &ObservedRelease {
            output: DisclosedOutputPin {
                digest: d(0xff),
                page_count: 1,
                byte_size: 18432,
            },
            steps: &[
                ObservedStep::Visible(Unit::Fixed {
                    template: "forms.irs_w9_v1",
                    slot: "payee_name",
                    width: 64,
                    value: "Northwind Trading LLC",
                    outline: d(0x44),
                }),
                ObservedStep::Mask(MaskId("m_1")),
                ObservedStep::Visible(Unit::Fixed {
                    template: "forms.irs_w9_v1",
                    slot: "filing_year",
                    width: 4,
                    value: "2026",
                    outline: d(0x55),
                }),
            ],
        },
        "abcdf3fe032f9d7ba5bb0ec582388602eb8d0620d16ee2f3d8679118b9cd98b1",
        "4efce581f814f0800f66de2723d04dc1b5ea537ae32e0e56e3c9a0a4705327f1",
        0,
        65536,
    );
}

#[test]
fn signed_ten_page_table() {
    check(
        THREE,
        &ObservedRelease {
            output: DisclosedOutputPin {
                digest: d(0x55),
                page_count: 10,
                byte_size: 312400,
            },
            steps: &[
                ObservedStep::Visible(Unit::Word {
                    text: "Clause",
                    style: d(0x66),
                    outline: d(0x77),
                    cell: Some("r1c1"),
                }),
                ObservedStep::Mask(MaskId("m_1")),
                ObservedStep::Visible(Unit::Word {
                    text: "applies.",
                    style: d(0x66),
                    outline: d(0x88),
                    cell: None,
                }),
            ],
        },
        "a6e15967159ca7db048683d71478cbc59517d0f007c9606efce7c9006448aad9",
        "cb397b40bfbd1d282a4a6e203b77baa03a68df2b07054a1816391db52d62026f",
        2,
        2752512,
    );
}

#[test]
fn faithful_redaction_example_five() {
    let f = &mut fuel();
    assert_eq!(
        wire::replay_certificate(FIVE, f),
        Ok(CheckerResult::Verified)
    );
    let doc = JsonValue::parse_bytes(FIVE, f).unwrap();
    let cert = Certificate::decode(&doc, f).unwrap();
    assert_eq!(cert.claim, ClaimKind::FaithfulRedaction);
    assert_eq!(cert.coverage.total, 412);
    assert_eq!(
        cert.encode(f).unwrap().as_ref(),
        doc.canonical(f).unwrap().as_bytes()
    );
}
