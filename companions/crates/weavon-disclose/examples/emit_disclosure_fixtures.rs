mod support;
use std::{env, fs, path::Path};
use support::*;
use weavon_base::hash::Sha256;
use weavon_disclose::*;
use weavon_proof_check::wire;

fn emit(
    dir: &Path,
    name: &str,
    (handle, proof): (DocumentHandle, Option<&[u8]>),
    pages: u32,
    units: &[Unit<'_>],
    observed: &[ObservedStep<'_>],
    seed: u64,
) {
    let f = &mut budget();
    let class = Capacity::new(pages, f).unwrap();
    let tree = commit(units, class, &mut FixtureEntropy(seed), f).unwrap();
    let body = format!("fixture-{name}");
    let output = DisclosedOutputPin {
        digest: Sha256::digest(body.as_bytes()),
        byte_size: body.len() as u64,
        ..pin(pages)
    };
    let id = format!("cert_{seed:016x}");
    let meta = CertificateInfo {
        certificate_id: &id,
        ..info()
    };
    let path = open(
        &tree,
        &ApprovedPlan {
            visible: &[0..1, 3..units.len()],
            masks: &[MaskId("m_1")],
            handle: &handle,
            output,
        },
        f,
    )
    .unwrap();
    let file = ObservedRelease {
        output,
        steps: observed,
    };
    let json = encode_logical_json(&path, f).unwrap();
    let frame = encode_frame(&path, f).unwrap();
    let accepted = release(&frame, &file, path.statement(f).unwrap(), proof, f).unwrap();
    let checked = accepted.path();
    let logical = verify_logical_json(&json, &file, f).unwrap();
    assert_eq!(logical.statement(), checked.statement());
    assert_eq!(checked.root(), tree.commitment().root);
    let cert = emit_certificate(&accepted, meta, f).unwrap();
    let expected = if name == "fixed" {
        CheckerResult::Inapplicable
    } else {
        CheckerResult::Verified
    };
    assert_eq!(wire::replay_certificate(&cert, f), Ok(expected));
    assert_eq!(replay_certificate(&cert, &accepted, meta, f), Ok(expected));
    for (suffix, data) in [
        ("json", &json),
        ("wvdisc", &frame),
        ("certificate.json", &cert),
    ] {
        fs::write(dir.join(format!("{name}.{suffix}")), &data[..]).unwrap();
    }
    if proof.is_none() {
        let artifact = registration_artifact(&handle, f).unwrap();
        fs::write(dir.join(format!("{name}.registration")), &artifact[..]).unwrap();
    }
    println!(
        "{name} words={} pages={pages} p={pages} json={} frame={} certificate={} replay={expected:?}",
        checked.public_words(),
        json.len(),
        frame.len(),
        cert.len()
    );
}

fn main() {
    let dir = env::args_os().nth(1).expect("provide an output directory");
    let dir = Path::new(&dir);
    fs::create_dir_all(dir).unwrap();
    let mask = ObservedStep::Mask(MaskId("m_1"));
    let visible = ObservedStep::Visible;
    let units = [
        word("Amount"),
        word("hidden"),
        Unit::ParaBreak,
        Unit::ParaBreak,
        word("Approved"),
    ];
    let seen = [
        visible(word("Amount")),
        mask,
        visible(Unit::ParaBreak),
        visible(word("Approved")),
    ];
    emit(
        dir,
        "registered",
        (registered(), None),
        1,
        &units,
        &seen,
        11,
    );
    let slot = |slot, value| Unit::Fixed {
        template: "forms.tax_v1",
        slot,
        width: 32,
        value,
        outline: Sha256::digest(b"fixed"),
    };
    let a = slot("company", "Northwind");
    let b = slot("year", "2026");
    emit(
        dir,
        "fixed",
        (registered(), None),
        1,
        &[a, word("hidden"), Unit::ParaBreak, b],
        &[visible(a), mask, visible(b)],
        22,
    );
    let proof = b"detached test bytes";
    let signed = DocumentHandle::SignedBy {
        signer_key: Sha256::digest(b"public key"),
        signer_subject: "CN=Example".into(),
        policy: policy(),
        relation_id: "zk.signed_pdf_radix3_v1".into(),
        proof_system: ProofSystem::BinaryFieldSumcheckV1,
        witness: WitnessProofHandle {
            proof_id: "zkp_0123456789abcdef".into(),
            proof_bytes: proof.len() as u64,
            proof_digest: Sha256::digest(proof),
        },
    };
    emit(dir, "signed", (signed, Some(proof)), 10, &units, &seen, 33);
}
