//! The result for each kind of change.

mod common;

use common::*;
use weavon_review_manifest::*;

#[test]
fn an_unchanged_review_needs_no_edit() -> TestResult {
    let result = Review::of(&paras(&[A, B]))?.run();
    assert_eq!(summary(&result), ["same", "same"]);
    assert_eq!(result.unattended_edits(), Some(Vec::new()));
    assert_eq!(
        result.tier,
        Some(RecoveryTier::Tier3ReadBackManifest {
            manifest_source: ManifestSource::LocalSidecarOnly,
            used_para_id_hints: false,
        })
    );
    Ok(())
}

#[test]
fn an_edit_of_only_the_reviewer_is_unique_and_names_its_target() -> TestResult {
    let mut local = paras(&[A, B, C]);
    local[1].source_locator = Some("msa.md#b2".parse()?);
    let mut returned = paras(&[A, B_REVIEWER, C]);
    returned[1].markup = Some("Payment is due **forty-five** days …".to_owned());
    let mut review = Review::of(&local)?.returned(returned);
    let result = review.run();
    assert_eq!(summary(&result), ["same", "replace", "same"]);
    let edit = unique(&result, 1)?;
    assert_eq!(result.outcomes()[1].block_id, Some("blk_0002".parse()?));
    assert_eq!(edit.base_tier.rule_id(), "pull_back.tier3_manifest_hmac");
    let digest = |text| NormalizedText::new(BlockKind::Para, text).digest();
    assert_eq!(edit.base_digest, Some(digest(B)));
    assert_eq!(edit.returned_digest, Some(digest(B_REVIEWER)));
    let expected = EditOp::ReplaceBlock {
        target: LocalTarget {
            index: 1,
            source_locator: Some("msa.md#b2".parse()?),
            expected_digest: digest(B),
        },
        content: BlockContent {
            kind: BlockKind::Para,
            format: SourceBlockFormat::Markdown,
            text: "Payment is due **forty-five** days …".to_owned(),
        },
    };
    assert_eq!(edit.op, expected);

    review.returned[1].markup = None;
    let EditOp::ReplaceBlock { content, .. } = unique(&review.run(), 1)?.op.clone() else {
        return Err("no replacement".into());
    };
    assert_eq!(
        (content.format, content.text.as_str()),
        (SourceBlockFormat::Markdown, B_REVIEWER)
    );
    Ok(())
}

#[test]
fn a_code_edit_keeps_each_space_of_the_reviewer() -> TestResult {
    let sent = [para(A), code("def f():\n  return 1\n"), para(C)];
    let edited = "def f():\n    return 1\n\n";
    let returned = vec![
        para(A),
        code(edited),
        para("Either  party may end this\nagreement with written notice. "),
    ];
    let result = Review::of(&sent)?.returned(returned).run();
    assert_eq!(summary(&result), ["same", "replace", "same"]);
    let EditOp::ReplaceBlock { content, .. } = &unique(&result, 1)?.op else {
        return Err("no replacement".into());
    };
    assert_eq!(content.kind, BlockKind::CodeBlock);
    assert_eq!(content.text, edited);
    Ok(())
}

#[test]
fn each_tier_gives_the_same_table_for_two_sided_changes() -> TestResult {
    let sent = paras(&[A, B, C, D]);
    let both = "Either party may end this agreement with sixty days of notice.";
    let base = || -> Result<Review, Box<dyn std::error::Error>> {
        Ok(Review::of(&sent)?
            .local(paras(&[
                A,
                B_AUTHOR,
                both,
                "The laws of Ohio govern this agreement.",
            ]))
            .returned(paras(&[
                "The supplier delivers the goods within five days of the order.",
                B_REVIEWER,
                both,
                D,
            ])))
    };
    let expected = ["replace", "ask:concurrent_edit", "both-same", "keep-local"];
    let digest = Sha256Digest::of(b"no digest in the record");

    let mut tier1 = base()?;
    tier1.tier1 = vec![sent_copy(&sent, digest)];
    let mut tier2 = base()?;
    tier2.rejected = Some(sent.clone());
    let tier3 = base()?;
    for (review, tier) in [
        (tier1, BaseTier::Tier1),
        (tier2, BaseTier::Tier2),
        (tier3, BaseTier::Tier3),
    ] {
        let result = review.run();
        assert_eq!(summary(&result), expected, "{tier:?}");
        assert_eq!(unique(&result, 0)?.base_tier, tier);
        assert_eq!(result.unattended_edits(), None);
        let PullbackOutcome::Ask { candidates, .. } = &result.outcomes()[1].outcome else {
            return Err("no question".into());
        };
        let ids: Vec<&str> = candidates.iter().map(Candidate::id).collect();
        assert_eq!(ids, ["reviewer_version", "local_version"]);
    }
    Ok(())
}

#[test]
fn a_removal_against_an_edit_is_a_question() -> TestResult {
    let sent = paras(&[A, B, C]);
    let reviewer_removes = Review::of(&sent)?
        .local(paras(&[A, B_AUTHOR, C]))
        .returned(paras(&[A, C]));
    assert_eq!(
        summary(&reviewer_removes.run()),
        ["same", "ask:concurrent_edit", "same"]
    );
    let author_removes = Review::of(&sent)?
        .local(paras(&[A, C]))
        .returned(paras(&[A, B_REVIEWER, C]));
    assert_eq!(
        summary(&author_removes.run()),
        ["same", "ask:concurrent_edit", "same"]
    );
    let both_remove = Review::of(&sent)?
        .local(paras(&[A, C]))
        .returned(paras(&[A, C]));
    assert_eq!(summary(&both_remove.run()), ["same", "both-same", "same"]);
    let one_removes = Review::of(&sent)?.returned(paras(&[A, C]));
    assert_eq!(summary(&one_removes.run()), ["same", "delete", "same"]);
    Ok(())
}

#[test]
fn an_added_block_has_a_place_and_an_order() -> TestResult {
    let review =
        Review::of(&paras(&[A, B]))?.returned(paras(&["New 1", "New 2", A, "New 3", B, "New 4"]));
    let result = review.run();
    assert_eq!(
        summary(&result),
        ["insert", "insert", "same", "insert", "same", "insert"]
    );
    let places: Vec<(Option<usize>, usize)> = result
        .unattended_edits()
        .ok_or("a question")?
        .iter()
        .filter_map(|edit| match &edit.op {
            EditOp::InsertBlock { position, .. } => Some((
                position.after.as_ref().map(|after| after.index),
                position.sequence,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(places, [(None, 0), (None, 1), (Some(0), 0), (Some(1), 0)]);
    assert_eq!(apply(&review.local, &result), texts(&review.returned));
    Ok(())
}

#[test]
fn two_blocks_added_at_the_same_place_are_a_question() -> TestResult {
    let sent = paras(&[A, B]);
    let different = Review::of(&sent)?
        .local(paras(&[A, "Mine", B]))
        .returned(paras(&[A, "Theirs", B]));
    assert_eq!(
        summary(&different.run()),
        ["same", "ask:concurrent_edit", "same"]
    );
    let same = Review::of(&sent)?
        .local(paras(&[A, "Same", B]))
        .returned(paras(&[A, "Same", B]));
    assert_eq!(summary(&same.run()), ["same", "both-same", "same"]);
    let apart = Review::of(&sent)?
        .local(paras(&["Mine", A, B]))
        .returned(paras(&[A, B, "Theirs"]));
    assert_eq!(summary(&apart.run()), ["same", "same", "insert"]);
    let mut rules = sent.clone();
    rules.push(ReadBackBlock::new(BlockKind::HorizontalRule, ""));
    let mut with_rule = vec![ReadBackBlock::new(BlockKind::HorizontalRule, "")];
    with_rule.extend(sent.clone());
    let rule = Review::of(&sent)?.local(with_rule).returned(rules);
    assert_eq!(cause(&rule.run(), 2)?, &AskCause::UnverifiedInsertion);
    Ok(())
}

#[test]
fn an_edited_and_moved_paragraph_keeps_its_identity_with_a_para_id() -> TestResult {
    let sent = [
        with_id(para(A), 1)?,
        with_id(para(B), 2)?,
        with_id(para(C), 3)?,
        with_id(para(D), 4)?,
    ];
    let returned = vec![
        with_id(
            para("Either party may end this agreement with thirty days of notice."),
            3,
        )?,
        with_id(para(A), 1)?,
        with_id(para(B), 2)?,
        with_id(para(D), 4)?,
    ];
    let review = Review::of(&sent)?.returned(returned);
    let result = review.run();
    assert_eq!(
        summary(&result),
        ["delete", "insert", "same", "same", "same"]
    );
    assert_eq!(result.outcomes()[0].block_id, Some("blk_0003".parse()?));
    assert_eq!(result.outcomes()[1].block_id, Some("blk_0003".parse()?));
    assert!(matches!(
        result.tier,
        Some(RecoveryTier::Tier3ReadBackManifest {
            used_para_id_hints: true,
            ..
        })
    ));
    assert_eq!(apply(&review.local, &result), texts(&review.returned));
    Ok(())
}

#[test]
fn a_reorder_needs_no_para_id() -> TestResult {
    let review = Review::of(&paras(&[A, B, C, D]))?.returned(paras(&[D, A, B, C]));
    let result = review.run();
    assert_eq!(
        summary(&result),
        ["delete", "insert", "same", "same", "same"]
    );
    assert_eq!(apply(&review.local, &result), texts(&review.returned));
    let both = Review::of(&paras(&[A, B, C, D]))?
        .local(paras(&[D, A, B, C]))
        .returned(paras(&[D, A, B, C]));
    assert_eq!(summary(&both.run()), ["same"; 4]);
    Ok(())
}

#[test]
fn a_para_id_never_wins_against_the_content() -> TestResult {
    let sent = [
        with_id(para(A), 1)?,
        with_id(para(B), 2)?,
        with_id(para(C), 3)?,
    ];
    let renumbered = vec![
        with_id(para("A new first paragraph about confidentiality."), 1)?,
        with_id(para(A), 2)?,
        with_id(para(B_REVIEWER), 3)?,
        with_id(para(C), 4)?,
    ];
    let result = Review::of(&sent)?.returned(renumbered).run();
    assert_eq!(summary(&result), ["insert", "same", "replace", "same"]);
    assert_eq!(result.outcomes()[2].block_id, Some("blk_0002".parse()?));
    Ok(())
}

#[test]
fn a_para_id_tells_which_of_two_equal_paragraphs_is_gone() -> TestResult {
    let sent = [
        with_id(para("Reserved."), 1)?,
        with_id(para("Reserved."), 2)?,
        with_id(para(A), 3)?,
    ];
    for (left, gone) in [(1, "blk_0002"), (2, "blk_0001")] {
        let returned = vec![with_id(para("Reserved."), left)?, with_id(para(A), 3)?];
        let result = Review::of(&sent)?.returned(returned).run();
        let deleted: Vec<_> = result
            .outcomes()
            .iter()
            .filter(|block| block.returned_index.is_none())
            .filter_map(|block| block.block_id.as_ref().map(BlockId::as_str))
            .collect();
        assert_eq!(deleted, [gone]);
    }
    Ok(())
}

#[test]
fn a_comment_is_a_question_unless_a_tracked_change_answers_it() -> TestResult {
    let comment = Comment {
        author: "R. Viewer".to_owned(),
        text: "Is this right?".to_owned(),
    };
    let sent = paras(&[A, B]);
    let mut local = sent.clone();
    local[0].source_locator = Some("msa.md#b1".parse()?);
    let run = |text: &str, revisions: &[u32]| -> Result<Pullback, Box<dyn std::error::Error>> {
        let mut returned = paras(&[text, B]);
        returned[0].comments = vec![comment.clone()];
        returned[0].revision_ids = revisions.to_vec();
        let mut review = Review::of(&sent)?.returned(returned);
        review.local = local.clone();
        Ok(review.run())
    };
    let edited = "The supplier delivers the goods within five days of the order.";
    let only_comment = run(A, &[])?;
    assert_eq!(cause(&only_comment, 0)?, &AskCause::ReviewerComment);
    assert_eq!(
        cause(&only_comment, 0)?.ambiguity_code(),
        "unverified_binding"
    );
    assert_eq!(
        only_comment.comments,
        [ReviewComment {
            block_id: Some("blk_0001".parse()?),
            source_locator: Some("msa.md#b1".parse()?),
            comment: comment.clone(),
        }]
    );
    assert_eq!(cause(&run(edited, &[])?, 0)?, &AskCause::ReviewerComment);
    let answered = run(edited, &[9])?;
    assert_eq!(summary(&answered), ["replace", "same"]);
    assert_eq!(answered.comments.len(), 1);

    let mut old = Review::of(&sent)?;
    old.local[0].comments = vec![comment.clone()];
    old.returned[0].comments = vec![comment];
    assert_eq!(summary(&old.run()), ["same", "same"]);
    assert!(old.run().comments.is_empty());
    Ok(())
}

#[test]
fn an_edit_in_a_block_with_a_citation_shows_the_source_citation() -> TestResult {
    let sent = ["As shown (Smith, 2020), the rate fell.", B];
    let citation = Citation {
        rendered: "(Smith, 2020)".to_owned(),
        source_syntax: Some("@smith2020".to_owned()),
    };
    let mut review = Review::of(&paras(&sent))?
        .returned(paras(&["As shown (Smith & Doe, 2021), the rate fell.", B]));
    review.local[0].citations = vec![citation];
    let result = review.run();
    let expected = AskCause::Citation {
        source_syntax: vec!["@smith2020".to_owned()],
    };
    assert_eq!(cause(&result, 0)?, &expected);
    assert_eq!(expected.ambiguity_code(), "concurrent_edit");
    review.returned = review.local.clone();
    assert_eq!(summary(&review.run()), ["same", "same"]);
    Ok(())
}

#[test]
fn a_math_edit_is_unique_only_when_the_conversion_is_lossless() -> TestResult {
    for (math, expected) in [
        (MathContent::Lossless, "replace"),
        (MathContent::Unverified, "ask:unverified_binding"),
        (MathContent::None, "ask:unverified_binding"),
    ] {
        let mut review =
            Review::of(&paras(&["The area is x^2.", B]))?.returned(paras(&["The area is x^3.", B]));
        review.local[0].math = MathContent::Lossless;
        review.returned[0].math = math;
        assert_eq!(summary(&review.run()), [expected, "same"], "{math:?}");
    }
    Ok(())
}

#[test]
fn an_edit_on_a_prior_change_of_the_author_is_a_question() -> TestResult {
    let mut record = record()?;
    record.prior_author_revision_ids.extend([4, 5]);
    let mut sent = paras(&[A, B, C]);
    sent[1].revision_ids = vec![4];
    let untouched = Review::with_record(record.clone(), &sent)?;
    assert_eq!(summary(&untouched.run()), ["same", "same", "same"]);

    let mut edited = paras(&[A, B_REVIEWER, C]);
    edited[1].revision_ids = vec![104, 105];
    let result = Review::with_record(record.clone(), &sent)?
        .returned(edited)
        .run();
    assert_eq!(cause(&result, 1)?, &AskCause::PriorAuthorRevision);
    let removed = Review::with_record(record.clone(), &sent)?
        .returned(paras(&[A, C]))
        .run();
    assert_eq!(cause(&removed, 1)?, &AskCause::PriorAuthorRevision);
    let elsewhere = Review::with_record(record, &sent)?.returned(vec![
        para("The supplier delivers the goods within five days of the order."),
        sent[1].clone(),
        para(C),
    ]);
    assert_eq!(summary(&elsewhere.run()), ["replace", "same", "same"]);
    Ok(())
}

#[test]
fn a_formatting_edit_is_never_lost() -> TestResult {
    let with_markup = |markup: &str| {
        let mut block = para(A);
        block.markup = Some(markup.to_owned());
        vec![block, para(B)]
    };
    let sent = with_markup(A);
    let returned = with_markup("**The supplier** delivers the goods within ten days of the order.");
    let mut review = Review::of(&sent)?.returned(returned);
    assert_eq!(summary(&review.run()), ["replace", "same"]);
    review.local_source_digest = Sha256Digest::of(EDITED_SOURCE);
    assert_eq!(cause(&review.run(), 0)?, &AskCause::Formatting);
    review.rejected = Some(sent.clone());
    assert_eq!(summary(&review.run()), ["replace", "same"]);
    review.rejected = None;
    review.tier1 = vec![git_object(&sent)?];
    assert_eq!(summary(&review.run()), ["replace", "same"]);
    Ok(())
}

#[test]
fn a_formatting_change_of_the_author_is_never_overwritten() -> TestResult {
    let form = |text: &str, markup: &str| {
        let mut block = para(text);
        block.markup = Some(markup.to_owned());
        block
    };
    let bold_author = "Payment is due **thirty days** after the date of the invoice.";
    let bold_kept = "Payment is due **thirty days** after the date of this invoice.";
    let plain = bold_kept.replace("**", "");
    let sent = [form(A, A), form(B, B)];
    let run =
        |local: &str, returned: Option<&str>| -> Result<Pullback, Box<dyn std::error::Error>> {
            let mut after = vec![form(A, A)];
            after.extend(returned.map(|markup| form(&plain, markup)));
            let review = Review::of(&sent)?
                .local(vec![form(A, A), form(B, local)])
                .returned(after);
            Ok(review.run())
        };
    for returned in [Some(plain.as_str()), None] {
        let result = run(bold_author, returned)?;
        assert_eq!(cause(&result, 1)?, &AskCause::Formatting, "{returned:?}");
    }
    assert_eq!(
        summary(&run(bold_author, Some(bold_kept))?),
        ["same", "replace"]
    );
    assert_eq!(summary(&run(B, Some(bold_kept))?), ["same", "replace"]);
    assert_eq!(summary(&run(B, None)?), ["same", "delete"]);
    Ok(())
}

#[test]
fn a_formatting_change_of_the_reviewer_is_never_lost() -> TestResult {
    let form = |text: &str, markup: &str| {
        let mut block = para(text);
        block.markup = Some(markup.to_owned());
        block
    };
    let bold = B.replace("thirty days", "**thirty days**");
    let sent = [form(A, A), form(B, B)];
    let returned = vec![form(A, A), form(B, &bold)];
    let reworded = Review::of(&sent)?
        .local(vec![form(A, A), form(B_AUTHOR, B_AUTHOR)])
        .returned(returned.clone());
    assert_eq!(cause(&reworded.run(), 1)?, &AskCause::Formatting);
    let not_formatted = Review::of(&sent)?
        .local(vec![form(A, A), form(B_AUTHOR, B_AUTHOR)])
        .returned(sent.to_vec());
    assert_eq!(summary(&not_formatted.run()), ["same", "keep-local"]);

    let removed = Review::of(&sent)?
        .local(vec![form(A, A)])
        .returned(returned);
    let result = removed.run();
    assert_eq!(summary(&result), ["same", "keep-local"]);
    let note = PullbackNote::FormattingNotCompared {
        block_ids: vec!["blk_0002".parse()?],
    };
    assert_eq!(result.notes, [note]);
    Ok(())
}

#[test]
fn an_edit_with_no_markup_is_a_question_when_the_source_has_formatting() -> TestResult {
    let mut review = Review::of(&paras(&[B]))?.returned(paras(&[B_REVIEWER]));
    review.local[0].markup = Some(B.replace("thirty", "**thirty**"));
    assert_eq!(cause(&review.run(), 0)?, &AskCause::Formatting);
    review.local[0].markup = Some(B.to_owned());
    assert_eq!(summary(&review.run()), ["replace"]);
    Ok(())
}

#[test]
fn neighbours_that_move_together_keep_their_order() -> TestResult {
    let review = Review::of(&paras(&[A, B, C, D]))?.returned(paras(&[C, D, A, B]));
    let result = review.run();
    assert_eq!(
        summary(&result),
        ["delete", "insert", "delete", "insert", "same", "same"]
    );
    assert_eq!(apply(&review.local, &result), texts(&review.returned));
    Ok(())
}

#[test]
fn joined_paragraphs_stay_in_one_question() -> TestResult {
    let joined = format!("{B} {C}");
    let review = Review::of(&paras(&[A, B, C, D]))?
        .local(paras(&[A, B_AUTHOR, C, D]))
        .returned(paras(&[A, &joined, D]));
    let result = review.run();
    assert_eq!(
        summary(&result),
        ["same", "ask:concurrent_edit", "ask:concurrent_edit", "same"]
    );
    assert_eq!(cause(&result, 2)?, &AskCause::BesideOpenQuestion);
    let clean = Review::of(&paras(&[A, B, C, D]))?.returned(paras(&[A, &joined, D]));
    assert_eq!(apply(&clean.local, &clean.run()), texts(&clean.returned));
    Ok(())
}

#[test]
fn a_split_paragraph_stays_in_one_question() -> TestResult {
    let returned = paras(&[
        A,
        "Payment is due thirty days",
        "after the date of the invoice.",
        C,
    ]);
    let clean = Review::of(&paras(&[A, B, C]))?.returned(returned.clone());
    assert_eq!(apply(&clean.local, &clean.run()), texts(&clean.returned));
    assert!(clean.run().unattended_edits().is_some());
    let conflict = Review::of(&paras(&[A, B, C]))?
        .local(paras(&[A, B_AUTHOR, C]))
        .returned(returned);
    assert_eq!(
        summary(&conflict.run()),
        ["same", "ask:concurrent_edit", "ask:concurrent_edit", "same"]
    );
    Ok(())
}

#[test]
fn a_list_of_more_block_kinds_round_trips_through_the_tiers() -> TestResult {
    let sent: Vec<ReadBackBlock> = BlockKind::ALL
        .iter()
        .map(|kind| ReadBackBlock::new(*kind, format!("Text of the {kind} block.")))
        .collect();
    for at in 0..sent.len() {
        let mut returned = sent.clone();
        returned[at].text = format!("Text of the changed {} block.", sent[at].kind);
        let review = Review::of(&sent)?.returned(returned);
        let result = review.run();
        let mut expected = vec!["same"; sent.len()];
        expected[at] = "replace";
        assert_eq!(summary(&result), expected);
    }
    Ok(())
}
