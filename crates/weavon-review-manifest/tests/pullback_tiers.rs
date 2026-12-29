//! The recovery tiers, and the bases that are refused.

mod common;

use common::*;
use weavon_review_manifest::*;

#[test]
fn tier_1_uses_the_sent_copy_then_git_then_the_snapshot() -> TestResult {
    let sent = paras(&[A, B]);
    let digest = Sha256Digest::of(b"the sent file");
    let mut review = Review::of(&sent)?;
    review.sidecar = review.sidecar.with_exported_docx_digest(digest);
    review.key = None;
    review.tier1 = vec![
        snapshot(&sent)?,
        git_object(&sent)?,
        sent_copy(&sent, digest),
    ];
    while !review.tier1.is_empty() {
        let expected = review.tier1[review.tier1.len() - 1].origin.clone();
        let result = review.run();
        assert_eq!(
            result.tier,
            Some(RecoveryTier::Tier1DeterministicReExport {
                source_origin: expected,
                source_digest: Sha256Digest::of(SOURCE),
            })
        );
        assert_eq!(summary(&result), ["same", "same"]);
        review.tier1.pop();
    }
    assert!(matches!(refusal(&review.run())?, Refusal::NoKey(_)));
    Ok(())
}

#[test]
fn a_wrong_sent_copy_is_refused() -> TestResult {
    let sent = paras(&[A, B]);
    let current = paras(&[A, B_AUTHOR]);
    let mut review = Review::of(&sent)?.local(current.clone());
    review.tier1 = vec![sent_copy(&current, Sha256Digest::of(b"the current export"))];
    assert_eq!(refusal(&review.run())?, &Refusal::WrongSentCopy);
    review.sidecar = review
        .sidecar
        .with_exported_docx_digest(Sha256Digest::of(b"the sent file"));
    review.tier1 = vec![sent_copy(&sent, Sha256Digest::of(b"another file"))];
    assert_eq!(refusal(&review.run())?, &Refusal::WrongSentCopy);
    assert_eq!(refusal(&review.run())?.reason(), "stale_revision");
    Ok(())
}

#[test]
fn a_source_that_is_not_the_sent_one_is_not_a_base() -> TestResult {
    let sent = paras(&[A, B]);
    let mut review = Review::of(&sent)?.returned(paras(&[A, B_REVIEWER]));
    let mut wrong_digest = git_object(&sent)?;
    wrong_digest.digest = Sha256Digest::of(EDITED_SOURCE);
    review.tier1 = vec![wrong_digest, snapshot(&paras(&[A, B_AUTHOR]))?];
    let result = review.run();
    assert!(matches!(
        result.tier,
        Some(RecoveryTier::Tier3ReadBackManifest { .. })
    ));
    assert_eq!(result.notes.len(), 2);
    assert_eq!(summary(&result), ["same", "replace"]);
    Ok(())
}

#[test]
fn tier_2_uses_tier_3_for_a_block_with_an_untracked_edit() -> TestResult {
    let mut review = Review::of(&paras(&[A, B, C]))?.returned(paras(&[
        "The supplier delivers the goods within five days of the order.",
        B_REVIEWER,
        C,
    ]));
    review.rejected = Some(paras(&[
        A,
        "Payment is due forty days after the date of the invoice.",
        C,
    ]));
    let result = review.run();
    assert_eq!(
        result.tier,
        Some(RecoveryTier::Tier2TrackChangesRejected { verified_blocks: 2 })
    );
    assert_eq!(summary(&result), ["replace", "replace", "same"]);
    assert_eq!(unique(&result, 0)?.base_tier, BaseTier::Tier2);
    assert_eq!(unique(&result, 1)?.base_tier, BaseTier::Tier3);
    assert_eq!(
        result.notes,
        [PullbackNote::UntrackedEdits {
            block_ids: vec!["blk_0002".parse()?]
        }]
    );
    Ok(())
}

#[test]
fn a_pull_back_with_no_proof_of_the_base_is_refused() -> TestResult {
    let review = Review::of(&paras(&[A, B]))?;
    let request = PullbackRequest {
        running_version: &review.running_version,
        local_source_digest: review.local_source_digest,
        sidecar: None,
        embedded: None,
        key: review.key.as_ref(),
        tier1: &[],
        returned_rejected: None,
        local: &review.local,
        returned: &review.returned,
    };
    let result = reconcile(&request);
    assert_eq!(refusal(&result)?, &Refusal::NoSidecar);
    assert_eq!(refusal(&result)?.reason(), "missing_required_source");

    let unrelated = Review::of(&paras(&[A, B]))?
        .local(paras(&["Q", "S"]))
        .returned(paras(&["Q", "T"]));
    assert_eq!(refusal(&unrelated.run())?, &Refusal::UnrelatedManifest);
    let mut other_key = Review::of(&paras(&[A, B]))?;
    other_key.key = Some(ReviewKey::from_random_bytes(std::array::from_fn(|i| {
        i as u8
    }))?);
    assert_eq!(refusal(&other_key.run())?, &Refusal::TamperedSidecar);
    Ok(())
}

#[test]
fn a_changed_sidecar_is_refused() -> TestResult {
    let review = Review::of(&paras(&[A, B]))?;
    let json = review.sidecar.to_json();
    let digest = |text| {
        NormalizedText::new(BlockKind::Para, text)
            .digest()
            .to_string()
    };
    for (from, to) in [
        (digest(B), digest(B_AUTHOR)),
        (
            "\"kind\":\"para\"".to_owned(),
            "\"kind\":\"plain\"".to_owned(),
        ),
    ] {
        let mut changed = Review::of(&paras(&[A, B]))?;
        changed.sidecar = LocalSidecarManifest::from_json(&json.replacen(&from, &to, 1))?;
        assert_eq!(refusal(&changed.run())?, &Refusal::TamperedSidecar);
    }
    Ok(())
}

#[test]
fn a_changed_embedded_manifest_is_refused() -> TestResult {
    let mut review = Review::of(&[with_id(para(A), 1)?, with_id(para(B), 2)?])?;
    let embedded = review
        .sidecar
        .to_embedded(CustomXmlPackaging::new(std::num::NonZeroU32::MIN))?;
    let json = embedded.to_json();
    review.embedded = Some(embedded);
    assert!(matches!(
        review.run().tier,
        Some(RecoveryTier::Tier3ReadBackManifest {
            manifest_source: ManifestSource::EmbeddedPlusLocalSidecar,
            ..
        })
    ));
    let tag = review.sidecar.blocks()[0].exported_hmac_sha256.to_string();
    for (from, to) in [
        (tag.as_str(), "0".repeat(64).as_str()),
        ("\"para_id_hint\":2", "\"para_id_hint\":3"),
        ("blk_0001", "blk_0009"),
        ("\"kind\":\"para\"", "\"kind\":\"table\""),
    ] {
        review.embedded = Some(EmbeddedCustomXmlManifest::from_json(
            &json.replacen(from, to, 1),
        )?);
        assert_eq!(
            refusal(&review.run())?,
            &Refusal::TamperedEmbeddedManifest,
            "{from}"
        );
    }
    let other = json.replace("rev_0123456789abcdef", "rev_0123456789abcdee");
    review.embedded = Some(EmbeddedCustomXmlManifest::from_json(&other)?);
    assert!(matches!(
        refusal(&review.run())?,
        Refusal::OtherReview { .. }
    ));
    Ok(())
}

/// The new version exports B in another way, and the source is unchanged.
fn upgraded() -> Result<Review, Box<dyn std::error::Error>> {
    let mut review = Review::of(&paras(&[A, B, C]))?;
    review.running_version = "0.5.0".parse()?;
    review.local = paras(&[
        A,
        "Payment is due thirty days after the date of the \u{201C}invoice\u{201D}.",
        C,
    ]);
    Ok(review)
}

#[test]
fn after_an_upgrade_tier_3_asks_about_each_block_that_only_the_export_changed() -> TestResult {
    let mut review = upgraded()?;
    review.returned = paras(&[
        "The supplier delivers the goods within five days of the order.",
        B,
        C,
    ]);
    review.tier1 = vec![git_object(&paras(&[A, B, C]))?];
    let result = review.run();
    assert_eq!(summary(&result), ["replace", "ask:stale_snapshot", "same"]);
    assert_eq!(
        result.notes[0].to_string(),
        "Weavon 0.4.0 exported this review, and this is Weavon 0.5.0"
    );
    assert!(matches!(
        result.notes[1],
        PullbackNote::Tier1BaseSkipped { .. }
    ));
    Ok(())
}

#[test]
fn after_an_upgrade_the_sent_copy_is_still_the_base() -> TestResult {
    let mut review = upgraded()?;
    let digest = Sha256Digest::of(b"the sent file");
    review.sidecar = review.sidecar.with_exported_docx_digest(digest);
    review.tier1 = vec![sent_copy(&paras(&[A, B, C]), digest)];
    review.returned = paras(&[A, B, "Either party may end this agreement by e-mail."]);
    assert_eq!(summary(&review.run()), ["same", "keep-local", "replace"]);
    review.returned = paras(&[A, B_REVIEWER, C]);
    assert_eq!(
        summary(&review.run()),
        ["same", "ask:stale_snapshot", "same"]
    );

    let new_reader = paras(&[
        A,
        "Payment is due  30 days after the date of the invoice.",
        C,
    ]);
    review.tier1 = vec![sent_copy(&new_reader, digest)];
    review.returned = new_reader;
    let result = review.run();
    assert_eq!(summary(&result), ["same", "keep-local", "same"]);
    assert_eq!(result.outcomes()[1].block_id, Some("blk_0002".parse()?));
    Ok(())
}

#[test]
fn after_an_upgrade_tier_2_asks_only_about_a_block_that_the_reviewer_changed() -> TestResult {
    let mut review = upgraded()?;
    review.rejected = Some(paras(&[A, B, C]));
    review.returned = paras(&[A, B, "Either party may end this agreement by e-mail."]);
    assert_eq!(summary(&review.run()), ["same", "keep-local", "replace"]);
    review.returned = paras(&[A, B_REVIEWER, C]);
    assert_eq!(
        summary(&review.run()),
        ["same", "ask:stale_snapshot", "same"]
    );
    Ok(())
}
