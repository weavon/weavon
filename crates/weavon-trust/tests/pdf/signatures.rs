use super::common::*;
use weavon_cos::CosLimits;
use weavon_trust::{
    BrokenReason, ByteRangeError, Certificate, ChangeKind, CheckOptions, FindingKind,
    HashAlgorithm, Integrity, KeyBackend, PathError, Permission, PublicKey, SignatureAlgorithm,
    SignatureDraft, SignatureKind, SigningPolicy, Trust, TrustAnchors, TrustError,
    UnverifiedReason, Verdict, check_signatures,
};

fn find(file: &[u8], text: &str) -> usize {
    let text = text.as_bytes();
    let mut windows = file.windows(text.len());
    windows.position(|window| window == text).unwrap()
}

#[test]
fn a_change_of_the_signed_bytes_breaks_the_signature() {
    let signed = sign(&Base::contract().build());
    let contents = find(&signed, "/Contents <") + 11;
    let numbers = find(&signed, "/ByteRange [") + 12;
    let end = signed.len();
    for at in [0, 9, 200, numbers - 20, contents - 12, end - 60, end - 2] {
        let mut changed = signed.clone();
        changed[at] ^= 1;
        let reports = check_signatures(&changed, &CheckOptions::default());
        let is_valid = reports.is_ok_and(|reports| {
            reports
                .iter()
                .any(|report| report.verdict() == Verdict::Valid)
        });
        assert!(!is_valid, "byte {at}");
    }
    let mut changed = signed.clone();
    changed[find(&signed, "100 EUR")] = b'9';
    let report = &check(&changed)[0];
    assert_eq!(report.integrity, Integrity::Broken(BrokenReason::Digest));
    assert_eq!(report.verdict(), Verdict::Broken);
}

#[test]
fn a_gap_other_than_the_signature_breaks_the_signature() {
    let draft = SignatureDraft::new("first", SIGNED_AT);
    let file = Base::contract().build();
    let signed = draft
        .prepare(&file, &CosLimits::default())
        .unwrap()
        .sign(&signer(), SigningPolicy::default())
        .unwrap();
    let start = find(&signed, "/ByteRange [") + 12;
    let end = start + find(&signed[start..], "/");
    let text = String::from_utf8(signed[start..end].to_vec()).unwrap();
    let numbers = text.trim_end().trim_end_matches(']').split(' ');
    let numbers: Vec<i64> = numbers.map(|number| number.parse().unwrap()).collect();
    let [a, b, c, d] = numbers[..] else {
        panic!("{text}");
    };
    let with = |numbers: [i64; 4]| {
        let mut changed = signed.clone();
        let text = format!("{}]", numbers.map(|number| number.to_string()).join(" "));
        changed[start..end].fill(b' ');
        changed[start..start + text.len()].copy_from_slice(text.as_bytes());
        check(&changed)[0].integrity.clone()
    };
    use ByteRangeError as Error;
    for (numbers, error) in [
        ([a, b - 1, c, d], Error::GapIsNotContents),
        ([a, b, c + 1, d - 1], Error::GapIsNotContents),
        ([a + 1, b - 1, c, d], Error::NotFromStart),
        ([a, b, c, d + 1], Error::PastEnd),
        ([a, c, c, d], Error::NoGap),
        ([a, b, c, -d], Error::Negative),
        ([a, b, c, 0], Error::EmptyRange),
    ] {
        let expected = Integrity::Broken(BrokenReason::ByteRange(error));
        assert_eq!(with(numbers), expected, "{numbers:?}");
    }
    assert!(matches!(with([a, b, c, d]), Integrity::Intact { .. }));
}

#[test]
fn a_byte_range_with_another_value_than_four_integers_is_broken() {
    let signed = sign(&Base::contract().build());
    let start = find(&signed, "/ByteRange [") + 12;
    let end = start + find(&signed[start..], "/");
    let text = String::from_utf8(signed[start..end].to_vec()).unwrap();
    let numbers = text.trim_end().trim_end_matches(']').split(' ');
    let [a, b, c, d] = numbers.collect::<Vec<_>>()[..] else {
        panic!("{text}");
    };
    let expected = Integrity::Broken(BrokenReason::ByteRange(ByteRangeError::NotFourIntegers));
    for array in [
        format!("{a}/x {b}(a){c} {d}]"),
        format!("{a} {b} {c} {d} true]"),
        format!("{a} {b} {c} {d}.0]"),
        format!("{a} {b} {c}]"),
        format!("{a} {b} {c} {d} 0]"),
        "]".to_owned(),
    ] {
        let mut changed = signed.clone();
        changed[start..end].fill(b' ');
        changed[start..start + array.len()].copy_from_slice(array.as_bytes());
        assert_eq!(check(&changed)[0].integrity, expected, "{array}");
    }
}

fn with_dictionary(old: &str, new: &str) -> Integrity {
    assert_eq!(old.len(), new.len());
    let mut signed = sign(&Base::contract().build());
    let at = find(&signed, old);
    signed[at..at + new.len()].copy_from_slice(new.as_bytes());
    check(&signed)[0].integrity.clone()
}

#[test]
fn a_signature_dictionary_with_two_meanings_is_broken() {
    let broken = |reason| Integrity::Broken(reason);
    assert_eq!(
        with_dictionary("/SubFilter", "/ByteRange"),
        broken(BrokenReason::Dictionary)
    );
    assert_eq!(
        with_dictionary("/Contents <", "/contents <"),
        broken(BrokenReason::Dictionary)
    );
    assert_eq!(
        with_dictionary("ETSI.CAdES.detached", "ETSI.CAdES.Detached"),
        Integrity::Unverified(UnverifiedReason::Format)
    );
}

#[test]
fn an_empty_signature_is_not_valid() {
    let signed = sign(&Base::contract().build());
    let start = find(&signed, "/Contents <") + 11;
    let end = start + find(&signed[start..], ">");
    let mut empty = signed.clone();
    empty[start..end].fill(b'0');
    let report = &check(&empty)[0];
    let expected = Integrity::Unverified(UnverifiedReason::Encoding);
    assert_eq!(report.integrity, expected);
    assert_eq!(report.verdict(), Verdict::Unverified);

    let mut hidden = signed.clone();
    hidden[end - 1] = b'7';
    let expected = Integrity::Broken(BrokenReason::Padding);
    assert_eq!(check(&hidden)[0].integrity, expected);
}

#[test]
fn a_removed_signature_stays_in_the_result() {
    let signed = sign(&Base::contract().build());
    let removed = update(&signed, |u| {
        u.edit(CATALOG, "<</AcroForm<</Fields[]>>>>");
        u.edit(PAGE_1, "<</Annots[12 0 R]>>");
    });
    let reports = check(&removed);
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].verdict(), Verdict::Changed);
    assert!(findings(&removed).contains(&FindingKind::FieldRemoved));
}

#[test]
fn an_update_with_an_irregular_structure_is_found() {
    let signed = sign(&Base::contract().build());
    let prev = newest_xref(&signed);
    let trailer = format!("/Size 30/Root 1 0 R/Prev {prev}");
    let note = "<</Type/Annot/Subtype/Text/Rect[540 600 560 620]/Contents(Read this)/F 4>>";

    let after_end = [&signed[..], b"<script>1</script>"].concat();
    assert_eq!(findings(&after_end), [FindingKind::StrayBytes]);
    let after_line = [&signed[..], b"\n\r\n"].concat();
    assert_eq!(check(&after_line)[0].verdict(), Verdict::Valid);

    let regular = raw_update(&signed, &[(NOTE, note)], &trailer);
    assert_eq!(check(&regular)[0].verdict(), Verdict::Valid);

    let mut unlisted = signed.clone();
    unlisted.extend(b"6 0 obj\n<<>>\nendobj\n");
    let unlisted = raw_update(&unlisted, &[(NOTE, note)], &trailer);
    assert_eq!(findings(&unlisted), [FindingKind::StrayBytes]);

    let stream = "40 0 obj\n<</Type/XRef/W[1 1 1]/Index[40 1]/Size 41/Root 1 0 R/Length 3>>\n\
                  stream\n\0\0\0\nendstream\nendobj\n";
    let hybrid = raw_update(
        &[&signed[..], stream.as_bytes()].concat(),
        &[(NOTE, note)],
        &format!("{trailer}/XRefStm {}", signed.len()),
    );
    assert!(findings(&hybrid).contains(&FindingKind::HybridUpdate));

    let first = newest_xref(&Base::contract().build());
    let skips = raw_update(
        &signed,
        &[(NOTE, note)],
        &format!("/Size 30/Root 1 0 R/Prev {first}"),
    );
    assert!(findings(&skips).contains(&FindingKind::NotAnUpdate));

    let mut damaged = regular.clone();
    let at = damaged.len() - 12;
    damaged.splice(at..at, *b"999999");
    assert_eq!(findings(&damaged), [FindingKind::Unreadable]);
}

#[test]
fn a_signature_can_forbid_a_change() {
    let certified = |permission| {
        let kind = SignatureKind::Certification(permission);
        sign_as(&Base::form().build(), "first", kind)
    };
    let refused = FindingKind::NotPermitted;
    let no_change = certified(Permission::NoChange);
    let filled = update(&no_change, |u| u.edit(NAME_FIELD, "<</V(Ann)>>"));
    assert_eq!(findings(&filled), [refused(ChangeKind::FieldValue)]);
    let signed = sign_as(&no_change, "second", SignatureKind::Approval);
    assert_eq!(findings(&signed), [refused(ChangeKind::Signature)]);

    let note = |u: &mut Update<'_, '_, '_>| {
        u.annotate(PAGE_1, "<</Type/Annot/Subtype/Text/Rect[330 690 350 710]>>");
    };
    let commented = update(&certified(Permission::FillForms), note);
    assert_eq!(findings(&commented), [refused(ChangeKind::Annotation)]);
    let commented = update(&certified(Permission::Annotate), note);
    assert_eq!(findings(&commented), []);
}

#[test]
fn a_file_with_no_permitted_change_keeps_its_version() {
    let certified = |permission| {
        let kind = SignatureKind::Certification(permission);
        sign_as(&Base::contract().build(), "first", kind)
    };
    let change = |file: &[u8], entries: &str| findings(&update(file, |u| u.edit(CATALOG, entries)));
    let no_change = certified(Permission::NoChange);
    let adobe = "/Extensions<</ADBE<</BaseVersion/1.7/ExtensionLevel 99>>>>";
    let etsi = "/ESIC<</Type/DeveloperExtensions/BaseVersion/1.7/ExtensionLevel 1>>";
    for entries in [
        "<</Version/2.0>>".to_string(),
        format!("<<{adobe}>>"),
        format!("<</Version/2.0{adobe}>>"),
        format!("<</Extensions<<{etsi}/ADBE<</BaseVersion/1.7/ExtensionLevel 8>>>>>>"),
    ] {
        let found = change(&no_change, &entries);
        let is_refused = matches!(found[..], [FindingKind::NotPermitted(_)]);
        assert!(is_refused, "{entries}, {found:?}");
        assert_eq!(change(&certified(Permission::FillForms), &entries), []);
    }
    // A tool names the extension of ETSI EN 319 142-1 with validation data
    // and time stamps, which `/P 1` permits.
    assert_eq!(
        change(&no_change, &format!("<</Extensions<<{etsi}>>>>")),
        []
    );
}

#[test]
fn a_locked_field_keeps_its_value() {
    let lock = |entries: &str| {
        let mut base = Base::form();
        base.add(
            EMPTY_SIGNATURE,
            &format!("/Lock<</Type/SigFieldLock{entries}>>"),
        );
        sign_as(&base.build(), "second", SignatureKind::Approval)
    };
    let fill = |file: &[u8]| findings(&update(file, |u| u.edit(NAME_FIELD, "<</V(Ann)>>")));
    let locked = [FindingKind::LockedField];
    assert_eq!(fill(&lock("/Action/All")), locked);
    assert_eq!(fill(&lock("/Action/Include/Fields[(name)]")), locked);
    assert_eq!(fill(&lock("/Action/Include/Fields[(nam)]")), []);
    assert_eq!(fill(&lock("/Action/Exclude/Fields[(agree)]")), locked);
    assert_eq!(fill(&lock("/Action/Exclude/Fields[(name)]")), []);
    let refused = [FindingKind::NotPermitted(ChangeKind::FieldValue)];
    let limit = "/Action/Include/Fields[(agree)]/P 1";
    assert_eq!(fill(&lock(limit)), refused);

    let mut base = Base::form();
    base.add(NAME_FIELD, "/Ff 1");
    assert_eq!(fill(&sign(&base.build())), locked);
}

#[test]
fn a_change_that_no_reader_shows_first_is_found() {
    let contract = sign(&Base::contract().build());
    let form = sign(&Base::form().build());
    let reorder = update(&contract, |u| u.edit(PAGES, "<</Kids[4 0 R 3 0 R]>>"));
    assert!(findings(&reorder).contains(&FindingKind::PageRemoved));
    let page_script = update(&contract, |u| {
        u.edit(PAGE_1, "<</AA<</O<</S/JavaScript/JS(1)>>>>>>");
    });
    assert_eq!(findings(&page_script), [FindingKind::PageEntry]);
    let program = update(&contract, |u| {
        let action = "/A<</S/Launch/F(program)>>";
        u.annotate(
            PAGE_1,
            &format!("<</Type/Annot/Subtype/Link/Rect[72 50 90 60]{action}>>"),
        );
    });
    assert_eq!(findings(&program), [FindingKind::Action]);
    let certifies_later = update(&contract, |u| {
        u.edit(CATALOG, "<</Perms<</DocMDP 6 0 R>>>>");
    });
    assert_eq!(findings(&certifies_later), [FindingKind::CatalogEntry]);
    let loose_widget = update(&contract, |u| {
        u.annotate(
            PAGE_1,
            "<</Type/Annot/Subtype/Widget/FT/Tx/T(x)/V(1)/Rect[72 50 90 60]>>",
        );
    });
    assert_eq!(findings(&loose_widget), [FindingKind::FieldAdded]);
    let font = update(&form, |u| {
        u.edit(ACRO_FORM, "<</DR<</Font<</F1 8 0 R>>>>>>");
    });
    assert_eq!(findings(&font), [FindingKind::FieldChanged]);
    let state = update(&form, |u| u.edit(AGREE_FIELD, "<</AS/Yes>>"));
    assert_eq!(findings(&state), [FindingKind::FieldAppearance]);
}

#[test]
fn trust_needs_a_path_to_a_trusted_issuer() {
    let signed = sign(&Base::contract().build());
    let certificate = |name: &str| Certificate::from_der(&data(name)).unwrap();
    let trust = |anchor: &str, time| {
        let anchors = TrustAnchors::new([certificate(anchor)]);
        let options = CheckOptions {
            trust: Some(Trust {
                anchors: &anchors,
                time,
            }),
            ..CheckOptions::default()
        };
        check_signatures(&signed, &options).unwrap()[0].trust
    };
    assert_eq!(trust("root.der", SIGNED_AT), Some(Ok(())));
    let error = |error| Some(Err(error));
    assert_eq!(
        trust("rsa.der", SIGNED_AT),
        error(PathError::NoTrustedIssuer)
    );
    assert_eq!(trust("root.der", 0), error(PathError::NotValidAtTime));
    assert_eq!(check(&signed)[0].trust, None);
}

struct MisfitKey(SignatureAlgorithm, Vec<Vec<u8>>);

impl KeyBackend for MisfitKey {
    fn algorithm(&self) -> SignatureAlgorithm {
        self.0
    }

    fn certificates(&self) -> &[Vec<u8>] {
        &self.1
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
        signer().sign(message)
    }
}

#[test]
fn a_key_that_does_not_fit_is_refused() {
    let file = Base::contract().build();
    let prepared = SignatureDraft::new("first", SIGNED_AT)
        .prepare(&file, &CosLimits::default())
        .unwrap();
    let refusal = |algorithm, certificates: &[&str], policy| {
        let certificates = certificates.iter().map(|name| data(name)).collect();
        match prepared
            .clone()
            .sign(&MisfitKey(algorithm, certificates), policy)
        {
            Err(TrustError::Refused(reason)) => reason,
            other => panic!("{:?}", other.map(|signed| signed.len())),
        }
    };
    let p256 = SignatureAlgorithm::Ecdsa(HashAlgorithm::Sha256);
    let mut allows_p256 = SigningPolicy::default();
    assert!(!allows_p256.allow_p256);
    assert_eq!(
        refusal(p256, &["p256.der"], SigningPolicy::default()),
        "the policy does not permit P-256"
    );
    allows_p256.allow_p256 = true;
    let wrong_key = "the certificate does not belong to the key";
    assert_eq!(refusal(p256, &["p256.der"], allows_p256), wrong_key);
    let ed25519 = SignatureAlgorithm::Ed25519;
    let policy = SigningPolicy::default();
    for fixture in ["stamper.der", "rsa.der", "p384.der"] {
        let reason = refusal(ed25519, &[fixture], policy);
        assert_eq!(reason, wrong_key, "{fixture}");
    }
    let rsa = SignatureAlgorithm::RsaPkcs1(HashAlgorithm::Sha256);
    assert_eq!(refusal(rsa, &["signer.der"], policy), wrong_key);
    let short_key = "the key is too short";
    assert_eq!(refusal(rsa, &["rsa1024.der"], policy), short_key);
    assert_eq!(refusal(ed25519, &[], policy), "the key has no certificate");
}

#[test]
fn a_key_of_an_unknown_type_is_refused() {
    let file = Base::contract().build();
    let prepared = SignatureDraft::new("first", SIGNED_AT)
        .prepare(&file, &CosLimits::default())
        .unwrap();
    let p256_curve = [0x2A, 0x86, 0x48, 0xCE, 0x3D, 3, 1, 7];
    let ed25519_key = [0x2B, 0x65, 0x70, 3, 33, 0];
    let mut allows_p256 = SigningPolicy::default();
    allows_p256.allow_p256 = true;
    for (name, key_type, algorithm) in [
        (
            "p256.der",
            &p256_curve[..],
            SignatureAlgorithm::Ecdsa(HashAlgorithm::Sha256),
        ),
        ("signer.der", &ed25519_key, SignatureAlgorithm::Ed25519),
    ] {
        let mut certificate = data(name);
        let mut windows = certificate.windows(key_type.len());
        let at = windows.position(|window| window == key_type).unwrap();
        certificate[at + 2] ^= 1;
        let parsed = Certificate::from_der(&certificate).unwrap();
        assert!(matches!(parsed.public_key(), PublicKey::Other(_)), "{name}");
        for policy in [SigningPolicy::default(), allows_p256] {
            let key = MisfitKey(algorithm, vec![certificate.clone()]);
            let signed = prepared.clone().sign(&key, policy);
            let reason = signed.map(|file| file.len()).unwrap_err();
            assert!(
                matches!(
                    reason,
                    TrustError::Refused("the type of the key is not supported")
                ),
                "{name}, {reason}"
            );
        }
    }
}

#[test]
fn a_draft_that_does_not_fit_the_file_is_refused() {
    let form = Base::form().build();
    let signed = sign(&form);
    let refuse = |file: &[u8], draft: SignatureDraft| {
        let prepared = draft.prepare(file, &CosLimits::default());
        assert!(matches!(prepared, Err(TrustError::Refused(_))), "{draft:?}");
    };
    refuse(&signed, SignatureDraft::new("first", SIGNED_AT));
    refuse(&signed, SignatureDraft::new("name", SIGNED_AT));
    refuse(&signed, SignatureDraft::new("a.b", SIGNED_AT));
    refuse(&signed, SignatureDraft::new("", SIGNED_AT));
    refuse(&signed, SignatureDraft::new("new", -1));
    let mut late = SignatureDraft::new("new", SIGNED_AT);
    late.kind = SignatureKind::Certification(Permission::FillForms);
    refuse(&signed, late);

    let mut short = SignatureDraft::new("new", SIGNED_AT);
    short.reserved_len = 100;
    let prepared = short.prepare(&form, &CosLimits::default()).unwrap();
    let result = prepared.sign(&signer(), SigningPolicy::default());
    assert!(matches!(result, Err(TrustError::Refused(_))));
}

#[test]
fn a_file_with_no_signature_has_no_report() {
    assert!(check(&Base::form().build()).is_empty());
    let options = CheckOptions::default();
    assert!(check_signatures(b"no PDF", &options).is_err());
    assert!(check_signatures(b"", &options).is_err());
}

#[test]
fn a_pdf_signed_with_a_compressed_ecdsa_certificate_is_valid() {
    let root = Certificate::from_der(&data("root-compressed.der")).unwrap();
    let anchors = TrustAnchors::new([root]);
    let options = CheckOptions {
        trust: Some(Trust {
            anchors: &anchors,
            time: SIGNED_AT,
        }),
        ..CheckOptions::default()
    };
    for (file_name, expected_alg) in [
        (
            "pdf-p256-compressed.pdf",
            SignatureAlgorithm::Ecdsa(HashAlgorithm::Sha256),
        ),
        (
            "pdf-p384-compressed.pdf",
            SignatureAlgorithm::Ecdsa(HashAlgorithm::Sha384),
        ),
    ] {
        let pdf = data(file_name);
        let reports = check_signatures(&pdf, &options).unwrap();
        assert_eq!(reports.len(), 1, "{file_name}");
        let report = &reports[0];
        assert_eq!(report.verdict(), Verdict::Valid, "{file_name}: {report:?}");
        assert_eq!(report.trust, Some(Ok(())), "{file_name}");
        assert!(
            report.findings.is_empty(),
            "{file_name}: {:?}",
            report.findings
        );
        assert!(
            matches!(
                report.integrity,
                Integrity::Intact { algorithm, .. } if algorithm == expected_alg
            ),
            "{file_name}: {:?}",
            report.integrity
        );

        let mut tampered = pdf.clone();
        let at = find(&tampered, "20260602");
        tampered[at] = b'9';
        let bad = &check_signatures(&tampered, &options).unwrap()[0];
        assert_eq!(
            bad.integrity,
            Integrity::Broken(BrokenReason::Digest),
            "{file_name} tampered"
        );
    }
}
