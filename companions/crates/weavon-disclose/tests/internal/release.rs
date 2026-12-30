use super::*;

fn frame_for(tree: &PrivateTree<'_>, h: &DocumentHandle) -> BoundedBuf {
    let path = project(tree, &[0..1, 2..3], &[M], h).unwrap();
    encode_frame(&path, &mut budget()).unwrap()
}

fn steps() -> [ObservedStep<'static>; 3] {
    [
        ObservedStep::Visible(word("a")),
        ObservedStep::Mask(M),
        ObservedStep::Visible(Unit::ParaBreak),
    ]
}

fn source() -> [Unit<'static>; 3] {
    [word("a"), word("private"), Unit::ParaBreak]
}

struct Issuer {
    expected: Vec<u8>,
    calls: u32,
    accept: bool,
}
impl IssuerSignatureVerifier for Issuer {
    fn verify(
        &mut self,
        r: &Registration,
        payload: &[u8],
        signature: &str,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(payload.len())?;
        self.calls += 1;
        assert_eq!(self.expected, payload);
        assert_eq!(r.issuer_key, Sha256::digest(b"issuer"));
        if self.accept && signature == "AQIDBA==" {
            Ok(())
        } else {
            Err(Error::Signature)
        }
    }
}

struct Zk {
    calls: u32,
    accept: bool,
}
impl ZkProofVerifier for Zk {
    fn verify(&mut self, path: &VerifiedPath, proof: &[u8], f: &mut Fuel) -> Result<()> {
        f.step(proof.len())?;
        self.calls += 1;
        assert_eq!(proof, PROOF);
        assert_eq!(path.handle(), &signed());
        if self.accept {
            Ok(())
        } else {
            Err(Error::Witness)
        }
    }
}

#[test]
fn registration_algorithms_exact_payload_approval_and_refusal() {
    let units = source();
    let tree = build(&units, 1, 245);
    let file = ObservedRelease {
        output: pin(1),
        steps: &steps(),
    };
    let mut issuer = Issuer {
        expected: Vec::new(),
        calls: 0,
        accept: true,
    };
    let mut zk = Zk {
        calls: 0,
        accept: true,
    };
    for alg in [
        SignatureAlgorithm::Ed25519,
        SignatureAlgorithm::MlDsa65,
        SignatureAlgorithm::EcdsaP384Sha384,
    ] {
        let mut h = registered();
        let DocumentHandle::Registered { registration, .. } = &mut h else {
            panic!()
        };
        registration.algorithm = alg;
        let f = &mut budget();
        issuer.expected = registration_payload(tree.commitment(), registration, f)
            .unwrap()
            .into_vec();
        let frame = frame_for(&tree, &h);
        let statement = check_path(&frame, &file, f).unwrap().statement();
        assert_eq!(
            verify_release(&frame, &file, statement, Origin::Registered(&mut issuer), f)
                .unwrap()
                .path()
                .handle(),
            &h
        );
        assert!(matches!(
            verify_release(
                &frame,
                &file,
                statement,
                Origin::SignedBy {
                    verifier: &mut zk,
                    proof: PROOF
                },
                f
            ),
            Err(Error::Authorization)
        ));
        assert!(matches!(
            verify_release(
                &frame,
                &file,
                Sha256::digest(b"other"),
                Origin::Registered(&mut issuer),
                f
            ),
            Err(Error::Authorization)
        ));
        issuer.accept = false;
        assert!(matches!(
            verify_release(&frame, &file, statement, Origin::Registered(&mut issuer), f),
            Err(Error::Signature)
        ));
        issuer.accept = true;
    }
    assert_eq!((issuer.calls, zk.calls), (6, 0));
}

#[test]
fn signed_by_checks_detached_bytes_before_calling_the_port() {
    let units = source();
    let tree = build(&units, 1, 245);
    let file = ObservedRelease {
        output: pin(1),
        steps: &steps(),
    };
    let f = &mut budget();
    let frame = frame_for(&tree, &signed());
    let path = check_path(&frame, &file, f).unwrap();
    let statement = path.statement();
    let mut issuer = Issuer {
        expected: Vec::new(),
        calls: 0,
        accept: true,
    };
    let mut zk = Zk {
        calls: 0,
        accept: true,
    };
    assert!(matches!(
        verify_release(&frame, &file, statement, Origin::Registered(&mut issuer), f),
        Err(Error::Authorization)
    ));
    let mut altered = PROOF.to_vec();
    altered[0] ^= 1;
    for proof in [&PROOF[1..], &altered] {
        assert!(matches!(
            verify_release(
                &frame,
                &file,
                statement,
                Origin::SignedBy {
                    verifier: &mut zk,
                    proof
                },
                f
            ),
            Err(Error::Witness)
        ));
    }
    assert_eq!((issuer.calls, zk.calls), (0, 0));
    assert_eq!(
        verify_release(
            &frame,
            &file,
            statement,
            Origin::SignedBy {
                verifier: &mut zk,
                proof: PROOF
            },
            f
        )
        .unwrap()
        .path()
        .root(),
        path.root()
    );
    zk.accept = false;
    assert!(matches!(
        verify_release(
            &frame,
            &file,
            statement,
            Origin::SignedBy {
                verifier: &mut zk,
                proof: PROOF
            },
            f
        ),
        Err(Error::Witness)
    ));
    assert_eq!(zk.calls, 2);
}

#[test]
fn observed_order_content_and_file_pins_are_independent() {
    let units = source();
    let tree = build(&units, 1, 245);
    let frame = frame_for(&tree, &registered());
    let observed = steps();
    let f = &mut budget();
    let good = check_path(
        &frame,
        &ObservedRelease {
            output: pin(1),
            steps: &observed,
        },
        f,
    )
    .unwrap();
    assert_eq!(good.public_words(), 1);
    for output in [
        pin(2),
        DisclosedOutputPin {
            digest: Sha256::digest(b"wrong"),
            ..pin(1)
        },
        DisclosedOutputPin {
            byte_size: 15,
            ..pin(1)
        },
    ] {
        assert!(matches!(
            check_path(
                &frame,
                &ObservedRelease {
                    output,
                    steps: &observed
                },
                f
            ),
            Err(Error::Observation)
        ));
    }
    for (i, replacement) in [
        (0, ObservedStep::Visible(word("b"))),
        (1, ObservedStep::Mask(N)),
        (2, ObservedStep::Visible(word("x"))),
        (
            0,
            ObservedStep::Visible(Unit::Word {
                text: "a",
                style: Sha256::digest(b"style"),
                outline: Sha256::digest(b"a"),
                cell: Some("r1c1"),
            }),
        ),
    ] {
        let mut changed = steps();
        changed[i] = replacement;
        assert!(matches!(
            check_path(
                &frame,
                &ObservedRelease {
                    output: pin(1),
                    steps: &changed
                },
                f
            ),
            Err(Error::Observation)
        ));
    }
    let mut moved = steps();
    moved.swap(0, 1);
    for wrong in [&moved[..], &observed[..2]] {
        assert!(matches!(
            check_path(
                &frame,
                &ObservedRelease {
                    output: pin(1),
                    steps: wrong
                },
                f
            ),
            Err(Error::Observation)
        ));
    }
    let path = project(&tree, &[0..1, 2..3], &[N], &registered()).unwrap();
    let mut changed = steps();
    changed[1] = ObservedStep::Mask(N);
    let different = check_path(
        &encode_frame(&path, f).unwrap(),
        &ObservedRelease {
            output: pin(1),
            steps: &changed,
        },
        f,
    )
    .unwrap();
    assert_eq!(good.root(), different.root());
    assert_ne!(good.statement(), different.statement());
}

#[test]
fn certificate_is_bound_to_the_artifact_public_pins_and_inventory() {
    let units = source();
    let tree = build(&units, 1, 245);
    let file = ObservedRelease {
        output: pin(1),
        steps: &steps(),
    };
    let f = &mut budget();
    let mut certs: Vec<Vec<u8>> = Vec::new();
    for (h, proof) in [(registered(), None), (signed(), Some(PROOF))] {
        let frame = frame_for(&tree, &h);
        let approved = check_path(&frame, &file, f).unwrap().statement();
        let accepted = release(&frame, &file, approved, proof, f).unwrap();
        assert_eq!(accepted.statement(), approved);
        let path = accepted.path();
        let bytes = emit_certificate(&accepted, info(), f).unwrap();
        assert_eq!(
            wire::replay_certificate(&bytes, f),
            Ok(CheckerResult::Verified)
        );
        assert_eq!(
            replay_certificate(&bytes, &accepted, info(), f),
            Ok(CheckerResult::Verified)
        );
        let doc = JsonValue::parse_bytes(&bytes, f).unwrap();
        assert_eq!(doc.canonical(f).unwrap().as_bytes(), &bytes[..]);
        let cert = wire::Certificate::decode(&doc, f).unwrap();
        assert_eq!(cert.inputs[0].digest, path.root());
        assert_eq!(
            cert.inputs.len(),
            if h.kind() == "registered" { 2 } else { 1 }
        );
        assert_eq!(cert.output.digest, path.output());
        assert_eq!(
            cert.coverage.population,
            Sha256::digest(path.word_inventory())
        );
        assert_eq!(cert.coverage.covered, 1);
        let wire::Evidence::Binding(binding) = cert.evidence else {
            panic!()
        };
        assert_eq!(binding.digest, Sha256::digest(&frame));
        assert_eq!(binding.byte_size, frame.len() as u64);
        assert_eq!(binding.schema, wire::ArtifactSchema::Disclosure);
        let s = std::str::from_utf8(&bytes).unwrap();
        for (from, to) in [
            ("\"total\":1", "\"total\":2"),
            ("\"covered\":1", "\"covered\":0"),
            ("disclosed_pdf", "source_pdf"),
            ("commitment_root", "zk_witness_proof"),
            ("weavon.disclosure", "weavon.page_diff"),
            ("faithful_redaction", "safe_output"),
            ("\"word\"", "\"byte\""),
            ("\"schema\":", "\"verdict\":true,\"schema\":"),
        ] {
            assert!(
                replay_certificate(replace(s, from, to).as_bytes(), &accepted, info(), f).is_err()
            );
        }
        assert!(
            emit_certificate(
                &accepted,
                CertificateInfo {
                    certificate_id: "x",
                    ..info()
                },
                f
            )
            .is_err()
        );
        if let Some(other) = certs.last() {
            assert_eq!(
                replay_certificate(other, &accepted, info(), f),
                Err(Error::Certificate)
            );
        }
        certs.push(bytes.into_vec());
    }
}

#[test]
fn utf8_control_escapes_and_repeated_visible_words() {
    let unit = Unit::Word {
        text: "雨 \"x\"\\\n\t\u{0001}\u{0008}\u{000c}\r",
        style: pin(1).digest,
        outline: pin(1).digest,
        cell: Some("A B"),
    };
    let units = [unit, unit];
    let tree = build(&units, 1, 188);
    let path = project(&tree, &[0..1, 1..2], &[], &registered()).unwrap();
    let f = &mut budget();
    let frame = encode_frame(&path, f).unwrap();
    let file = ObservedRelease {
        output: pin(1),
        steps: &[ObservedStep::Visible(unit); 2],
    };
    let checked = check_path(&frame, &file, f).unwrap();
    assert_eq!(checked.public_words(), 2);
    assert_eq!(checked.mask_ids().count(), 0);
    let ids = JsonValue::parse_bytes(checked.word_inventory(), f).unwrap();
    assert_ne!(
        ids.root().element(0).unwrap().kind(),
        ids.root().element(1).unwrap().kind()
    );
}

fn exhausted<T>(r: Result<T>, f: &Fuel) {
    assert!(matches!(r, Err(Error::Budget(_))));
    assert_eq!(f.depth(), 0);
}

#[test]
fn fuel_bytes_steps_depth_and_nested_error_recovery() {
    let units = source();
    let tree = build(&units, 1, 245);
    let h = registered();
    let file = ObservedRelease {
        output: pin(1),
        steps: &steps(),
    };
    let plan = ApprovedPlan {
        visible: &[0..1, 2..3],
        masks: &[M],
        output: pin(1),
        handle: &h,
    };
    let path = open(&tree, &plan, &mut budget()).unwrap();
    let frame = encode_frame(&path, &mut budget()).unwrap();
    let approved = path.statement(&mut budget()).unwrap();
    let accepted = release(&frame, &file, approved, None, &mut budget()).unwrap();
    let cert = emit_certificate(&accepted, info(), &mut budget()).unwrap();
    for (bytes, steps) in [(0, usize::MAX), (usize::MAX, 0)] {
        let f = &mut Fuel::new(bytes, steps, 32);
        exhausted(
            commit(
                &units,
                tree.commitment().capacity,
                &mut FixtureEntropy(1),
                f,
            ),
            f,
        );
        exhausted(open(&tree, &plan, f), f);
        exhausted(encode_frame(&path, f), f);
        exhausted(check_path(&frame, &file, f), f);
        exhausted(path.statement(f), f);
        exhausted(registration_artifact(&h, f), f);
        exhausted(release(&frame, &file, approved, None, f), f);
        exhausted(emit_certificate(&accepted, info(), f), f);
        exhausted(replay_certificate(&cert, &accepted, info(), f), f);
    }
    for depth in 0..5 {
        let f = &mut Fuel::new(16 << 20, 8_000_000, depth);
        exhausted(encode_frame(&path, f), f);
        exhausted(decode_frame(&frame, f), f);
    }
    let f = &mut Fuel::new(1 << 20, 1 << 20, 12);
    let deep = "[".repeat(5000) + &"]".repeat(5000);
    exhausted(decode_logical_json(deep.as_bytes(), f), f);
    let f = &mut Fuel::new(1000, 1 << 20, 32);
    f.enter().unwrap();
    assert!(matches!(
        encode_frame(&path, f),
        Err(Error::Budget(BudgetError::BytesExhausted))
    ));
    assert_eq!(f.depth(), 1);
    f.leave().unwrap();
    let f = &mut Fuel::new(32 << 20, 10_000_000, 32);
    let decoded = decode_frame(&frame, f).unwrap();
    let before = f.steps_left();
    check_decoded(decoded, &file, f).unwrap();
    let mut limited = Fuel::new(32 << 20, before - f.steps_left() - 1, 32);
    exhausted(
        check_decoded(decode_frame(&frame, f).unwrap(), &file, &mut limited),
        &limited,
    );
}

#[test]
fn an_approval_covers_one_tier_and_one_identity() {
    let units = source();
    let tree = build(&units, 1, 245);
    let file = ObservedRelease {
        output: pin(1),
        steps: &steps(),
    };
    let f = &mut budget();
    let approve = |h: &DocumentHandle, f: &mut Fuel| {
        project(&tree, &[0..1, 2..3], &[M], h)
            .unwrap()
            .statement(f)
            .unwrap()
    };
    let approved = approve(&registered(), f);
    let frame = frame_for(&tree, &registered());
    assert!(release(&frame, &file, approved, None, f).is_ok());

    let mut other = registered();
    let DocumentHandle::Registered { registration, .. } = &mut other else {
        panic!()
    };
    registration.document_handle = "doc_public_0043".into();
    for (h, proof) in [(other, None), (signed(), Some(PROOF))] {
        let frame = frame_for(&tree, &h);
        assert!(matches!(
            release(&frame, &file, approved, proof, f),
            Err(Error::Authorization)
        ));
        let own = approve(&h, f);
        assert!(release(&frame, &file, own, proof, f).is_ok());
    }
}

#[test]
fn a_statement_binds_each_public_field_known_before_signing() {
    let f = &mut budget();
    let mut statement = |json: &str| {
        let decoded = decode_logical_json(json.as_bytes(), f).unwrap();
        decoded.path().statement(f).unwrap()
    };
    for (doc, bound, free) in [
        (
            ONE,
            &[
                ("doc_2026_q4_settlement_001", "doc_2026_q4_settlement_002"),
                ("registry.weavon_issuer_v1", "registry.weavon_issuer_v2"),
                ("sha256\": \"aaaa", "sha256\": \"aaab"),
                ("ecdsa_p384_sha384", "ed25519"),
                (
                    "disclose.radix3_redaction_v1",
                    "disclose.radix3_redaction_v2",
                ),
                ("sha256\": \"bbbb", "sha256\": \"bbba"),
                ("canon.pdf_stream_v1", "canon.pdf_stream_v2"),
                ("19d08165", "19d08166"),
                ("\"start_node\": \"a1000000", "\"start_node\": \"a2000000"),
                ("\"end_node\": \"a1000000", "\"end_node\": \"a2000000"),
                ("sha256\": \"cccc", "sha256\": \"cccd"),
                ("24576", "24577"),
                ("Amount", "Amounts"),
            ][..],
            &[("MEYCIQDf", "MEYCIQDg")][..],
        ),
        (
            THREE,
            &[
                ("sha256\": \"9999", "sha256\": \"9998"),
                ("CN=Example Counsel LLP", "CN=Example Counsel LLC"),
                ("zk.signed_pdf_radix3_v1", "zk.signed_pdf_radix3_v2"),
                ("binary_field_sumcheck_v1", "hash_masked_zk_v1"),
                ("\"page_count\": 10", "\"page_count\": 9"),
                ("312400", "312401"),
            ],
            &[
                ("zkp_01234567", "zkp_01234568"),
                ("sha256\": \"7777", "sha256\": \"7778"),
                ("1482912", "1482913"),
            ],
        ),
    ] {
        let base = statement(doc);
        for (from, to) in bound {
            assert_ne!(statement(&replace(doc, from, to)), base, "{from}");
        }
        for (from, to) in free {
            assert_eq!(statement(&replace(doc, from, to)), base, "{from}");
        }
    }
}

struct Store(Vec<(String, String, Vec<u8>)>);
impl weavon_proof_check::Pins for Store {
    fn load(
        &mut self,
        role: &str,
        id: &str,
        digest: Digest32,
        f: &mut Fuel,
    ) -> weavon_proof_check::R<BoundedBuf> {
        let (_, _, bytes) = self
            .0
            .iter()
            .find(|(r, i, b)| r == role && i == id && Sha256::digest(b) == digest)
            .ok_or(weavon_proof_check::Error::Evidence)?;
        let mut out = BoundedBuf::new();
        out.extend_from_slice(bytes, f)?;
        Ok(out)
    }
    fn observe(&mut self, _: &str, _: Digest32, _: &mut Fuel) -> weavon_proof_check::R<BoundedBuf> {
        Err(weavon_proof_check::Error::Evidence)
    }
}

#[test]
fn registration_artifact_is_the_file_that_the_certificate_pins() {
    use weavon_proof_check::Pins;
    let units = source();
    let tree = build(&units, 1, 245);
    let file = ObservedRelease {
        output: pin(1),
        steps: &steps(),
    };
    let f = &mut budget();
    let h = registered();
    let frame = frame_for(&tree, &h);
    let approved = check_path(&frame, &file, f).unwrap().statement();
    let accepted = release(&frame, &file, approved, None, f).unwrap();
    let cert = emit_certificate(&accepted, info(), f).unwrap();
    let doc = JsonValue::parse_bytes(&cert, f).unwrap();
    let cert = wire::Certificate::decode(&doc, f).unwrap();
    let pinned = &cert.inputs[1];
    assert_eq!(
        (pinned.role, pinned.artifact_id),
        ("issuer_registration", "registration.json")
    );

    let artifact = registration_artifact(&h, f).unwrap();
    let mut store = Store(vec![(
        "issuer_registration".into(),
        "registration.json".into(),
        artifact.to_vec(),
    )]);
    let loaded = store
        .load(pinned.role, pinned.artifact_id, pinned.digest, f)
        .unwrap();
    assert_eq!(loaded.len() as u64, pinned.byte_size);
    let handle = format!(
        "\"handle\":{},\"disclosed_output\"",
        std::str::from_utf8(&loaded).unwrap()
    );
    assert!(frame.windows(handle.len()).any(|w| w == handle.as_bytes()));

    let signature = |text: &str| {
        let mut h = registered();
        if let DocumentHandle::Registered { signature_b64, .. } = &mut h {
            *signature_b64 = text.into();
        }
        h
    };
    store.0[0].2 = registration_artifact(&signature("BBBB"), f)
        .unwrap()
        .into_vec();
    assert!(
        store
            .load(pinned.role, pinned.artifact_id, pinned.digest, f)
            .is_err()
    );
    assert_eq!(
        registration_artifact(&signature("?"), f),
        Err(Error::Schema)
    );
    assert_eq!(
        registration_artifact(&signed(), f),
        Err(Error::Authorization)
    );
}

#[test]
fn registration_payload_refuses_equal_endpoints() {
    let units = source();
    let mut c = build(&units, 1, 245).commitment();
    let DocumentHandle::Registered { registration, .. } = registered() else {
        panic!()
    };
    let f = &mut budget();
    assert!(registration_payload(c, &registration, f).is_ok());
    c.end = c.start;
    assert_eq!(registration_payload(c, &registration, f), Err(Error::Chain));
}
