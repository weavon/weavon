//! What a person with the exported DOCX, and without the key, can learn.

mod common;

use std::num::NonZeroU32;

use common::{Review, TestResult, key, para};
use weavon_review_manifest::*;

const DELETED: &str = "We will accept a price of 4.2 million dollars.";

/// All tags that an attacker can compute for a guess with public values.
fn public_tags(manifest: &EmbeddedCustomXmlManifest, guess: &str) -> Vec<String> {
    let hex = |bytes: [u8; 32]| Sha256Digest::from_bytes(bytes).to_string();
    let text = NormalizedText::new(BlockKind::Para, guess);
    let text = text.as_str();
    let review_id = manifest.review_id().as_str();
    let mut messages = vec![text.as_bytes().to_vec(), guess.as_bytes().to_vec()];
    for entry in manifest.entries() {
        messages.push([entry.block_id.as_str().as_bytes(), b"\0", text.as_bytes()].concat());
    }
    let digest = Sha256Digest::of(review_id.as_bytes());
    let keys: [&[u8]; 5] = [
        b"",
        &[0; 32],
        review_id.as_bytes(),
        digest.as_bytes(),
        b"0.4.0",
    ];
    let mut tags = Vec::new();
    for message in &messages {
        tags.push(Sha256Digest::of(message).to_string());
        for key in keys {
            let mut hmac = HmacSha256::new(key);
            hmac.update(message);
            tags.push(hex(hmac.finalize()));
        }
    }
    tags
}

fn embedded(
    texts: &[&str],
) -> Result<(Review, EmbeddedCustomXmlManifest), Box<dyn std::error::Error>> {
    let review = Review::of(&common::paras(texts))?;
    let embedded = review
        .sidecar
        .to_embedded(CustomXmlPackaging::new(NonZeroU32::MIN))?;
    Ok((review, embedded))
}

#[test]
fn a_guess_of_a_deleted_paragraph_cannot_be_confirmed() -> TestResult {
    let (review, manifest) = embedded(&["Dear Ms Doe,", DELETED, "Regards"])?;
    let xml = manifest.to_custom_xml();
    let dictionary = ["We will accept a price of 4.1 million dollars.", DELETED];
    for guess in dictionary {
        for tag in public_tags(&manifest, guess) {
            assert!(!xml.contains(&tag), "{guess}");
        }
    }

    let sidecar = review.sidecar.to_json();
    let confirmed: Vec<&str> = dictionary
        .into_iter()
        .filter(|guess| {
            public_tags(&manifest, guess)
                .iter()
                .any(|tag| sidecar.contains(tag))
        })
        .collect();
    assert_eq!(
        confirmed,
        [DELETED],
        "the attack works on the raw digests of the sidecar"
    );
    let id = &manifest.entries()[1].block_id;
    let tag = key()?.tag(id, &NormalizedText::new(BlockKind::Para, DELETED));
    assert!(
        xml.contains(&tag.to_string()),
        "the author can confirm the text"
    );
    Ok(())
}

#[test]
fn a_deleted_paragraph_that_repeats_a_visible_one_has_another_tag() -> TestResult {
    let (review, manifest) = embedded(&["Confidential", "Price", "Confidential"])?;
    let tags: Vec<_> = manifest
        .entries()
        .iter()
        .map(|e| e.exported_hmac_sha256)
        .collect();
    assert_ne!(tags[0], tags[2]);
    let blocks = review.sidecar.blocks();
    assert_eq!(
        blocks[0].exported_digest_sha256,
        blocks[2].exported_digest_sha256
    );
    Ok(())
}

#[test]
fn two_sends_of_the_same_text_have_no_common_tag() -> TestResult {
    let blocks = common::sent_blocks(&[para(DELETED)])?;
    let other = ReviewKey::from_random_bytes(std::array::from_fn(|i| i as u8))?;
    let first = LocalSidecarManifest::for_send(common::record()?, &blocks, &key()?)?;
    let second = LocalSidecarManifest::for_send(common::record()?, &blocks, &other)?;
    assert_ne!(
        first.blocks()[0].exported_hmac_sha256,
        second.blocks()[0].exported_hmac_sha256
    );
    Ok(())
}

#[test]
fn the_exported_parts_hold_no_fact_of_the_source() -> TestResult {
    let (review, manifest) = embedded(&["Dear Ms Doe,", DELETED])?;
    let record = review.sidecar.record();
    let sidecar = review.sidecar.to_json();
    let parts = manifest.custom_xml_parts();
    let mut private = vec![
        "msa.md".to_owned(),
        "msa.docx".to_owned(),
        "markdown".to_owned(),
        ".weavon".to_owned(),
        record.source_digest.to_string(),
        review.sidecar.content_tree_digest().to_string(),
        key()?.to_key_file().trim_end().to_owned(),
    ];
    for block in review.sidecar.blocks() {
        private.push(block.exported_digest_sha256.to_string());
    }
    for part in [parts.item, parts.item_props, parts.item_rels] {
        let text = String::from_utf8(part.data)?;
        for secret in &private {
            assert!(!text.contains(secret), "{secret} is in {}", part.name);
        }
        assert!(!text.contains("million") && !text.contains("Doe"));
    }
    assert!(sidecar.contains("msa.md#b1") && sidecar.contains(&private[4]));
    assert!(!sidecar.contains("million") && !sidecar.contains(&private[6]));
    Ok(())
}
