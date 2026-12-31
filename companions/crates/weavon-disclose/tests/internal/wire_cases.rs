use super::*;

#[test]
fn closed_schema_and_exact_integer_tokens() {
    for (old, new) in [
        ("\"schema\":", "\"other\":false,\"schema\":"),
        ("\"schema\":", "\"schema\":\"x\",\"schema\":"),
        ("\"layers\": 7", "\"layers\": 7.000000000000000000001"),
        (
            "\"capacity_units\": 1280",
            "\"capacity_units\": 1.28e3000000",
        ),
        (
            "\"byte_size\": 24576",
            "\"byte_size\": 18446744073709551616",
        ),
        ("\"tree_slot\": 0", "\"tree_slot\": -1"),
        ("\"capacity_pages\": 1", "\"capacity_pages\": NaN"),
        ("\"capacity_pages\": 1", "\"capacity_pages\": Infinity"),
        ("\"capacity_pages\": 1", "\"capacity_pages\": true"),
        ("\"capacity_pages\": 1", "\"capacity_pages\": 0"),
        ("\"capacity_pages\": 1", "\"capacity_pages\": 2"),
        ("\"capacity_units\": 1280", "\"capacity_units\": 1279"),
        ("\"layers\": 7", "\"layers\": 6"),
        ("\"tree_height\": 15", "\"tree_height\": 16"),
        ("\"page_count\": 1", "\"page_count\": 2"),
        ("\"page_count\": 1", "\"page_count\": 0"),
        ("\"byte_size\": 24576", "\"byte_size\": 0"),
        (
            "\"padded_envelope_bytes\": 65536",
            "\"padded_envelope_bytes\": 65535",
        ),
        ("radix3_registered_p1", "radix3_registered_p01"),
        ("radix3_registered_p1", "radix3_signed_by_p1"),
        ("radix3_single_block_50b_v1", "other"),
        ("\"03\"", "\"04\""),
        ("\"sha256\"", "\"sha512\""),
        ("\"1.0\"", "\"1.1\""),
        ("\"word\"", "\"unknown\""),
        ("\"visible_unit\"", "\"visible\""),
        ("\"text\": \"Amount\"", "\"text\": \"\""),
        ("Amount", "\\uD800"),
        ("Amount", "\\xAB"),
        ("\"style_digest_sha256\":", "\"other_digest\":"),
        ("\"salt\":", "\"extra\":1,\"salt\":"),
        ("\"para_break\",", "\"para_break\",\"text\":\"hidden\","),
        ("\"layer\": 0", "\"decision\":true,\"layer\":0"),
    ] {
        refuse(&replace(ONE, old, new));
    }
    let good = ONE
        .replace("\"capacity_pages\": 1", "\"capacity_pages\": 10.00e-1")
        .replace("\"layers\": 7", "\"layers\": 0.07E+2")
        .replace("\"tree_slot\": 0,", "\"tree_slot\": -0.0e999,")
        .replace(
            "\"capacity_units\": 1280",
            "\"capacity_units\": 12800000000000000000000000e-22",
        );
    let f = &mut budget();
    assert_eq!(
        decode_logical_json(good.as_bytes(), f).unwrap().path(),
        decode_logical_json(ONE.as_bytes(), f).unwrap().path()
    );
    let mut bad = ONE.as_bytes().to_vec();
    bad[ONE.find("Amount").unwrap()] = 255;
    assert!(matches!(decode_logical_json(&bad, f), Err(Error::Schema)));
}

#[test]
fn all_forbidden_keys_at_multiple_depths() {
    for key in FORBIDDEN {
        for at in ["\"schema\":", "\"salt\":", "\"proof_id\":"] {
            let doc = replace(THREE, at, &format!("\"{key}\":true,{at}"));
            assert_eq!(refuse(&doc), Error::ForbiddenKey);
        }
    }
    assert_eq!(
        refuse(r#"{"x":[[[{"\u0076erdict":0}]]]}"#),
        Error::ForbiddenKey
    );
}

#[test]
fn identifiers_tier_and_width_constraints() {
    for (doc, name) in [
        (ONE, "m_1"),
        (ONE, "registry.weavon_issuer_v1"),
        (ONE, "doc_2026_q4_settlement_001"),
        (ONE, "disclose.radix3_redaction_v1"),
        (ONE, "canon.pdf_stream_v1"),
        (ONE, "radix3_registered_p1"),
        (ONE, "a1000000000000000000000000000001"),
        (TWO, "payee_name"),
        (TWO, "forms.irs_w9_v1"),
        (THREE, "r1c1"),
        (THREE, "zk.signed_pdf_radix3_v1"),
        (THREE, "CN=Example Counsel LLP,O=Example Counsel,C=US"),
        (THREE, "zkp_0123456789abcdef0123456789abcdef"),
    ] {
        for suffix in [r"\n", r"\u0000", r"\u007f"] {
            assert_eq!(
                refuse(&replace(doc, name, &format!("{name}{suffix}"))),
                Error::Schema
            );
        }
    }
    for (old, new) in [
        ("ecdsa_p384_sha384", "rsa"),
        ("MEYCIQDf", "MEYCIQD="),
        ("m_1", "m_123456789"),
        ("doc_2026_q4_settlement_001", "doc_xyz"),
        ("registry.weavon_issuer_v1", "reg-istry.x"),
        ("registry.weavon_issuer_v1", "a..b"),
        ("registry.weavon_issuer_v1", "single"),
        ("19d08165", "19D08165"),
        ("b1000000000000000000000000000001", "b1"),
    ] {
        assert_eq!(refuse(&replace(ONE, old, new)), Error::Schema);
    }
    for (old, new) in [
        ("binary_field_sumcheck_v1", "hash_based_zk_v1"),
        ("true", "false"),
        ("zkp_0123456789abcdef0123456789abcdef", "zkp_01234"),
        ("1482912", "0"),
        ("r1c1", "   "),
        ("CN=Example Counsel LLP,O=Example Counsel,C=US", " "),
    ] {
        assert_eq!(refuse(&replace(THREE, old, new)), Error::Schema);
    }
    for (old, new) in [
        ("64,", "4294967296,"),
        ("64,", "0,"),
        ("2026\"", "ééé\""),
        ("payee_name", "9a"),
    ] {
        assert_eq!(refuse(&replace(TWO, old, new)), Error::Schema);
    }
    assert_eq!(
        refuse(&replace(TWO, "filing_year", "payee_name")),
        Error::Duplicate
    );
    assert_eq!(
        refuse(&replace(THREE, "1482912", "2752512")),
        Error::EnvelopeOverflow
    );
}

#[test]
fn continuity_unique_nodes_and_sibling_use() {
    for (old, new) in [
        (
            "a1000000000000000000000000000001",
            "a100000000000000000000000000000b",
        ),
        (
            "a100000000000000000000000000000b",
            "a100000000000000000000000000000c",
        ),
        (
            "a1000000000000000000000000000002",
            "a10000000000000000000000000000ff",
        ),
        (
            "a1000000000000000000000000000009",
            "a1000000000000000000000000000008",
        ),
        ("\"layer\": 2", "\"layer\": 3"),
        ("\"layer\": 0", "\"layer\": 256"),
    ] {
        assert_eq!(refuse(&replace(ONE, old, new)), Error::Chain);
    }
    for id in ["1", "2", "3", "a"] {
        let changed = ONE.replace(
            "a1000000000000000000000000000005",
            &format!("a100000000000000000000000000000{id}"),
        );
        assert_eq!(refuse(&changed), Error::Duplicate);
    }
    for (old, new) in [
        ("\"tree_slot\": 1,", "\"tree_slot\": 0,"),
        (
            "b1000000000000000000000000000002",
            "b1000000000000000000000000000001",
        ),
    ] {
        assert_eq!(refuse(&replace(ONE, old, new)), Error::Duplicate);
    }
    for (old, new) in [
        ("\"tree_slot\": 0", "\"tree_slot\": 32768"),
        ("f50d2209", "f50d2208"),
        ("19d08165", "19d08166"),
        ("Amount", "Amounts"),
        ("\"tree_slot\": 9", "\"tree_slot\": 17"),
        ("b1000000", "b2000000"),
    ] {
        assert_eq!(refuse(&replace(ONE, old, new)), Error::Merkle);
    }
    let first = "f50d220994e023ea32be4743999196334dedb990a5eb3c9d721fcf33b8655da8";
    let second = "41d999d612c5d03a51dabfe0ed4673535b396bb2c5ee64e44f1d2ed5602a5f8c";
    assert_eq!(
        refuse(&replace(ONE, &format!("\"{first}\","), "")),
        Error::Merkle
    );
    assert_eq!(
        refuse(&replace(ONE, first, &format!("{first}\",\"{first}"))),
        Error::Merkle
    );
    assert_eq!(
        refuse(
            &ONE.replace(first, "TEMP")
                .replace(second, first)
                .replace("TEMP", second)
        ),
        Error::Merkle
    );
    let start = ONE.find("{\n          \"layer\": 0").unwrap();
    let end = ONE.find("{\n          \"layer\": 1").unwrap();
    let short = replace(ONE, &ONE[start..end], "");
    assert_eq!(refuse(&short), Error::Chain);
    let long = replace(ONE, &ONE[start..end], &ONE[start..end].repeat(2));
    assert_eq!(refuse(&long), Error::Chain);
}

fn valid_frame() -> Vec<u8> {
    let f = &mut budget();
    let decoded = decode_logical_json(ONE.as_bytes(), f).unwrap();
    encode_frame(decoded.path(), f).unwrap().into_vec()
}

fn compact(json: &str) -> String {
    let f = &mut budget();
    let decoded = decode_logical_json(json.as_bytes(), f).unwrap();
    let bytes = encode_logical_json(decoded.path(), f).unwrap();
    String::from_utf8(bytes.into_vec()).unwrap()
}

fn wrap(payload: &str, padded: usize) -> Vec<u8> {
    let mut frame = WEAVON_DISCLOSURE_V1.to_vec();
    frame.extend((payload.len() as u32).to_be_bytes());
    frame.extend((padded as u32).to_be_bytes());
    frame.extend(payload.as_bytes());
    frame.resize(padded, 0);
    frame
}

#[test]
fn number_tokens_keep_the_validator_limits() {
    let zero = |token: &str| {
        replace(
            ONE,
            "\"tree_slot\": 0,",
            &format!("\"tree_slot\": {token},"),
        )
    };
    let one = |token: &str| {
        replace(
            ONE,
            "\"capacity_pages\": 1,",
            &format!("\"capacity_pages\": {token},"),
        )
    };
    let zeros = |n| "0".repeat(n);
    let f = &mut budget();
    for json in [
        zero("0e999999999999999999"),
        zero("0.0e1000000000000000000"),
        zero("0e-1999999999999999997"),
        zero(&format!("0.{}", zeros(4298))),
        one(&format!("1{}e-4293", zeros(4293))),
    ] {
        let decoded = decode_logical_json(json.as_bytes(), f).unwrap();
        assert_eq!(compact(ONE), compact(&json));
        assert_eq!(decoded.path().commitment().capacity.pages(), 1);
    }
    for json in [
        zero("0e1000000000000000000"),
        zero("0.0e1000000000000000001"),
        zero("0e-1999999999999999998"),
        zero("0.0e-1999999999999999997"),
        zero("0e99999999999999999999999999"),
        zero("-0.0e99999999999999999999999999"),
        zero(&format!("0.{}", zeros(4299))),
        one(&format!("1{}e-4294", zeros(4294))),
    ] {
        assert_eq!(refuse(&json), Error::Schema);
    }
}

#[test]
fn a_frame_has_one_spelling() {
    let good = compact(ONE);
    let f = &mut budget();
    assert!(decode_frame(&wrap(&good, 65536), f).is_ok());
    let head = "\"schema\":\"weavon.disclosure\",\"schema_version\":\"1.0\"";
    let swapped = "\"schema_version\":\"1.0\",\"schema\":\"weavon.disclosure\"";
    for (from, to) in [
        ("Amount", "\\u0041mount"),
        ("+/", "+\\/"),
        ("\"capacity_pages\":1", "\"capacity_pages\":1e0"),
        ("\"capacity_pages\":1", "\"capacity_pages\":1.0"),
        ("\"tree_slot\":0", "\"tree_slot\":-0"),
        ("\":", "\": "),
        (head, swapped),
    ] {
        let other = replace(&good, from, to);
        assert_eq!(compact(&other), good);
        assert!(
            matches!(decode_frame(&wrap(&other, 65536), f), Err(Error::Frame)),
            "{to}"
        );
    }
}

#[test]
fn a_short_number_spelling_cannot_hide_an_overflow() {
    let f = &mut budget();
    let one = replace(&compact(ONE), "24576", "10000000");
    let grown = "Q".repeat(65537 - 16 - one.len() + "Amount".len());
    let one = replace(&one, "Amount", &grown);
    let three = replace(&compact(THREE), "312400", "100000000");
    let room = 2752513 - 16 - three.len();
    let three = replace(&three, "1482912", &room.to_string());
    for (long, from, to, padded) in [
        (one, ":10000000", ":1e7", 65536),
        (three, ":100000000", ":1e8", 2752512),
    ] {
        let short = replace(&long, from, to);
        for json in [&long, &short] {
            assert!(matches!(
                decode_logical_json(json.as_bytes(), f),
                Err(Error::EnvelopeOverflow)
            ));
        }
        assert!(matches!(
            decode_frame(&wrap(&short, padded), f),
            Err(Error::EnvelopeOverflow)
        ));
    }
}

#[test]
fn transport_rejects_lengths_padding_and_pretty_payload() {
    let good = valid_frame();
    for n in [0, 8, 15, 16, good.len() - 1] {
        assert!(matches!(
            decode_frame(&good[..n], &mut budget()),
            Err(Error::Frame)
        ));
    }
    for i in [0, 7, 8, 11, 12, 15, 16, good.len() - 1] {
        let mut bad = good.clone();
        bad[i] ^= 1;
        assert!(decode_frame(&bad, &mut budget()).is_err());
    }
    let mut bad = good.clone();
    bad.push(0);
    assert!(matches!(
        decode_frame(&bad, &mut budget()),
        Err(Error::Frame)
    ));
    bad[12..16].copy_from_slice(&65537u32.to_be_bytes());
    assert!(matches!(
        decode_frame(&bad, &mut budget()),
        Err(Error::Frame)
    ));
    bad[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(matches!(
        decode_frame(&bad, &mut budget()),
        Err(Error::EnvelopeOverflow)
    ));
    let mut pretty = good.clone();
    pretty[8..12].copy_from_slice(&(ONE.len() as u32).to_be_bytes());
    pretty[16..].fill(0);
    pretty[16..16 + ONE.len()].copy_from_slice(ONE.as_bytes());
    assert!(matches!(
        decode_frame(&pretty, &mut budget()),
        Err(Error::Frame)
    ));
    assert!(decode_frame(ONE.as_bytes(), &mut budget()).is_err());
    assert!(decode_logical_json(&good, &mut budget()).is_err());
}

#[test]
fn exact_fit_and_one_byte_over_for_both_tiers() {
    let f = &mut budget();
    let frame = valid_frame();
    let len = u32::from_be_bytes(frame[8..12].try_into().unwrap()) as usize;
    let payload = std::str::from_utf8(&frame[16..16 + len]).unwrap();
    let value = "Q".repeat(frame.len() - 16 - len + 6);
    let exact = replace(payload, "Amount", &value);
    assert_eq!(exact.len() + 16, 65536);
    assert!(decode_logical_json(exact.as_bytes(), f).is_ok());
    assert!(matches!(
        decode_logical_json(replace(&exact, &value, &format!("{value}Q")).as_bytes(), f),
        Err(Error::EnvelopeOverflow)
    ));
    let doc = decode_logical_json(THREE.as_bytes(), f).unwrap();
    let len = encode_logical_json(doc.path(), f).unwrap().len();
    let available = 2752512 - len - 16;
    for extra in [0, 1] {
        let json = replace(THREE, "1482912", &(available + extra).to_string());
        let answer = decode_logical_json(json.as_bytes(), f);
        if extra == 0 {
            let frame = encode_frame(answer.unwrap().path(), f).unwrap();
            assert!(decode_frame(&frame, f).is_ok());
        } else {
            assert!(matches!(answer, Err(Error::EnvelopeOverflow)));
        }
    }
}

#[test]
fn real_commitment_right_at_the_registered_limit() {
    let make = |value: &str| {
        let units = [word(value)];
        let tree = build(&units, 1, 70);
        project(&tree, std::slice::from_ref(&(0..1)), &[], &registered()).unwrap()
    };
    let f = &mut budget();
    let min_len = encode_logical_json(&make("x"), f).unwrap().len();
    let value = "x".repeat(65536 - 16 - min_len + 1);
    let path = make(&value);
    let frame = encode_frame(&path, f).unwrap();
    assert_eq!(frame.last(), Some(&b'}'));
    let file = ObservedRelease {
        output: pin(1),
        steps: &[ObservedStep::Visible(word(&value))],
    };
    assert_eq!(check_path(&frame, &file, f).unwrap().public_words(), 1);
    assert_eq!(
        encode_frame(&make(&(value + "x")), f),
        Err(Error::EnvelopeOverflow)
    );
}

#[test]
fn nonempty_steps_and_capacity_bound_count_masks() {
    let prefix = ONE.split("\"steps\": [").next().unwrap();
    let suffix = ONE.split("\"merkle_proof\":").nth(1).unwrap();
    let payload = String::from_utf8(
        encode_logical_json(
            decode_logical_json(ONE.as_bytes(), &mut budget())
                .unwrap()
                .path(),
            &mut budget(),
        )
        .unwrap()
        .into_vec(),
    )
    .unwrap();
    let (_, objects) = payload.split_once("\"steps\":[").unwrap();
    let (word, rest) = objects.split_once("},{\"step_kind\":\"mask\"").unwrap();
    let (edges, _) = rest
        .split_once("},{\"step_kind\":\"visible_unit\"")
        .unwrap();
    let mask = format!("{{\"step_kind\":\"mask\"{edges}}}");
    let overflow = format!("{word}}},").repeat(1280) + &mask;
    for body in [String::new(), overflow] {
        let json = format!("{prefix}\"steps\":[{body}],\"merkle_proof\":{suffix}");
        assert_eq!(refuse(&json), Error::Capacity);
    }
}
