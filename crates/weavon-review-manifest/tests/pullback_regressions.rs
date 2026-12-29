//! Review decisions that must agree across the three recovery tiers.

mod common;
use common::*;
use weavon_review_manifest::*;

fn reviews(sent: &[ReadBackBlock]) -> Result<[Review; 3], Box<dyn std::error::Error>> {
    let mut one = Review::of(sent)?;
    one.tier1.push(sent_copy(sent, Sha256Digest::of(b"sent")));
    let mut two = Review::of(sent)?;
    two.rejected = Some(sent.to_vec());
    Ok([one, two, Review::of(sent)?])
}

#[test]
fn removing_one_of_two_indistinguishable_blocks_is_ambiguous() -> TestResult {
    let mut sent = paras(&["A", "A"]);
    for block in &mut sent {
        block.source_locator = Some("draft.md#b1".parse()?);
    }
    for review in reviews(&sent)? {
        let result = review.returned(paras(&["A"])).run();
        assert_eq!(refusal(&result)?.error_code(), "E_AMBIGUOUS");
        assert_eq!(refusal(&result)?.reason(), "ambiguous_match");
    }
    Ok(())
}

#[test]
fn concurrent_insertions_must_agree_in_order_and_count() -> TestResult {
    for (local, returned) in [
        (vec!["A", "X"], vec!["A", "X", "X"]),
        (vec!["A", "X", "Y"], vec!["A", "Y", "X"]),
        (vec!["A", "X", "X"], vec!["A", "X", "X"]),
        (vec!["X", "Y", "A"], vec!["X", "Y", "A"]),
    ] {
        for review in reviews(&paras(&["A"]))? {
            let result = review.local(paras(&local)).returned(paras(&returned)).run();
            if local == returned {
                assert_eq!(result.unattended_edits(), Some(vec![]));
            } else {
                assert!(
                    summary(&result).contains(&"ask:concurrent_edit".to_owned()),
                    "{:?}",
                    summary(&result)
                );
                assert_eq!(result.unattended_edits(), None);
            }
        }
    }
    Ok(())
}

#[test]
fn a_local_move_conflicts_with_a_review_deletion() -> TestResult {
    for review in reviews(&paras(&["A", "B", "C"]))? {
        let result = review
            .local(paras(&["C", "A", "B"]))
            .returned(paras(&["A", "B"]))
            .run();
        assert_eq!(summary(&result), ["same", "same", "ask:concurrent_edit"]);
        assert_eq!(result.unattended_edits(), None);
    }
    Ok(())
}

#[test]
fn rejecting_a_revision_keeps_the_comment_on_another_block() -> TestResult {
    let sent = paras(&["A", "B"]);
    let comment = Comment {
        author: "Reviewer".into(),
        text: "Check this.".into(),
    };
    for mut review in reviews(&sent)? {
        review.returned[0].comments.push(comment.clone());
        review.returned[1].revision_ids.push(42);
        review.returned[1].text = "edited".into();
        if let Some(rejected) = &mut review.rejected {
            rejected[0].comments.push(comment.clone());
        }
        let result = review.run();
        assert_eq!(result.comments.len(), 1);
        assert_eq!(result.comments[0].comment, comment);
        assert_eq!(summary(&result), ["ask:unverified_binding", "replace"]);
        assert_eq!(result.unattended_edits(), None);
    }
    Ok(())
}

#[test]
fn all_explicit_copies_must_be_valid_in_either_order() -> TestResult {
    let sent = paras(&["A"]);
    let mut review = Review::of(&sent)?;
    let digest = Sha256Digest::of(b"sent");
    review.tier1 = vec![sent_copy(&sent, digest), sent_copy(&paras(&["B"]), digest)];
    let first = review.run();
    review.tier1.reverse();
    assert_eq!(first, review.run());
    assert_eq!(refusal(&first)?, &Refusal::WrongSentCopy);
    Ok(())
}

#[test]
fn tier_two_names_only_the_blocks_that_the_exporter_changed() -> TestResult {
    let sent = paras(&["A", "B", "C"]);
    let mut review = Review::of(&sent)?;
    review.running_version = "0.5.0".parse()?;
    review.rejected = Some(sent);
    review.local[1].text = "different".into();
    let result = review.run();
    let notes: Vec<_> = result.notes.iter().map(ToString::to_string).collect();
    assert!(
        notes.iter().any(|note| note.contains("blk_0002")),
        "{notes:?}"
    );
    assert!(
        notes
            .iter()
            .all(|note| !note.contains("blk_0001") && !note.contains("blk_0003"))
    );
    Ok(())
}

#[test]
fn moves_and_edits_use_only_source_format_operations() -> TestResult {
    for review in reviews(&paras(&["A", "B", "C"]))? {
        let review = review.returned(paras(&["C", "A", "B"]));
        let result = review.run();
        assert_eq!(summary(&result), ["delete", "insert", "same", "same"]);
        assert_eq!(apply(&review.local, &result), texts(&review.returned));
        let EditOp::InsertBlock { position, content } = &unique(&result, 1)?.op else {
            return Err("missing move destination".into());
        };
        assert_eq!(position.after, None);
        assert_eq!(content.format, SourceBlockFormat::Markdown);
    }
    for review in reviews(&paras(&["A", "B"]))? {
        let result = review.returned(paras(&["A", "B2"])).run();
        let EditOp::ReplaceBlock { content, .. } = &unique(&result, 1)?.op else {
            return Err("missing replacement".into());
        };
        assert_eq!(content.format, SourceBlockFormat::Markdown);
    }
    Ok(())
}

#[test]
fn equal_priority_bases_have_a_stable_order_and_reject_conflicting_evidence() -> TestResult {
    let sent = paras(&["A", "B"]);
    let mut review = Review::of(&sent)?;
    let mut second = git_object(&sent)?;
    second.origin = Tier1Origin::GitObject {
        oid: "b".repeat(40).parse()?,
    };
    review.tier1 = vec![second, git_object(&sent)?];
    let result = review.run();
    review.tier1.reverse();
    assert_eq!(result, review.run());
    assert!(matches!(
        result.tier,
        Some(RecoveryTier::Tier1DeterministicReExport { .. })
    ));
    review.tier1[0].blocks[0].markup = Some("**A**".into());
    let result = review.run();
    review.tier1.reverse();
    assert_eq!(result, review.run());
    assert_eq!(refusal(&result)?, &Refusal::AmbiguousMatch);
    Ok(())
}

#[test]
fn a_shared_source_anchor_cannot_select_a_unique_target() -> TestResult {
    let sent = paras(&["A", "B"]);
    for mut review in reviews(&sent)? {
        for block in &mut review.local {
            block.source_locator = Some("draft.md#b1".parse()?);
        }
        review.returned.pop();
        assert_eq!(refusal(&review.run())?, &Refusal::AmbiguousMatch);
    }
    Ok(())
}

#[test]
fn a_move_without_insertable_text_cannot_delete_the_original() -> TestResult {
    let rule = ReadBackBlock::new(BlockKind::HorizontalRule, "");
    let sent = [para("A"), para("B"), rule.clone()];
    for review in reviews(&sent)? {
        let result = review
            .returned(vec![rule.clone(), para("A"), para("B")])
            .run();
        assert_eq!(cause(&result, 0)?, &AskCause::UnverifiedInsertion);
        assert_eq!(result.unattended_edits(), None);
        assert_eq!(apply(&sent, &result), texts(&sent));
    }
    Ok(())
}

#[test]
fn swapping_neighbors_conflicts_with_deleting_either_of_them() -> TestResult {
    for kept in ["A", "B"] {
        for review in reviews(&paras(&["A", "B", "C"]))? {
            let result = review
                .local(paras(&["B", "A", "C"]))
                .returned(paras(&[kept, "C"]))
                .run();
            assert!(
                result.unattended_edits().is_none(),
                "{kept} {:?}",
                summary(&result)
            );
        }
    }
    Ok(())
}

#[test]
fn only_a_unique_hint_identifies_the_surviving_copy() -> TestResult {
    for review in reviews(&paras(&["A", "A"]))? {
        let result = review.returned(paras(&["A"])).run();
        assert_eq!(refusal(&result)?, &Refusal::AmbiguousMatch);
    }
    let sent = [with_id(para("A"), 1)?, with_id(para("A"), 2)?];
    for review in reviews(&sent)? {
        let result = review.returned(vec![sent[1].clone()]).run();
        let edits = result.unattended_edits().ok_or("unresolved deletion")?;
        assert!(
            matches!(edits.as_slice(), [EditProposal { op: EditOp::DeleteBlock { target }, .. }] if target.index == 0)
        );
    }
    Ok(())
}
