use crate::RefusalReason;
use crate::text::{find, fold_without_spaces, folded_words, identifier_words, split_words};

const SIGNATURE: &[&str] = &[
    "signature|signaturer|signaturedate|datesigned",
    "signed",
    "signatory",
    "signatories",
    "signer",
    "signor",
    "sig",
    "esign",
    "esignature",
    "esig",
    "countersign",
    "countersigned",
    "countersignature",
    "undersigned",
    "initials",
    "^ initial $",
    "please initial",
    "initial here|below|above|each|every|this|all|the|on|page|box",
    "initialed|initialled|initialing|initialling",
    "notary",
    "notarial",
    "notarized|notarised|notarization|notarisation",
    "witness|witnessed",
    "affiant",
];

const ATTESTATION: &[&str] = &[
    "perjury|penalty",
    "authorize|authorise|authorization|authorisation",
    "authorized|authorised",
    "consent|consented",
    "attest|attestation|attesting|attested",
    "certify|certifier|certification",
    "certified by|that",
    "declaration",
    "declare|declared",
    "hereby swear|affirm|acknowledge|agree|understand",
    "i|we hereby? certify|declare|attest|swear|affirm|consent|acknowledge|agree|understand",
    "sworn",
    "subscribed",
    "oath",
    "jurat",
    "affidavit",
    "acknowledge|acknowledged and agree|agreed",
    "read and agree",
    "accept|accepted|agree|agreed to? the|these? terms|conditions",
    "by checking this box",
    "accept and submit",
    "legally bound",
    "waiver",
    "release of claim|liability|record|information",
    "executed this|by",
    "true correct and? complete",
];

pub(crate) fn in_label(text: &str) -> Option<RefusalReason> {
    classify(text, false)
}

pub(crate) fn in_prose(text: &str) -> Option<RefusalReason> {
    classify(text, true)
}

fn sign_cue(words: &[String], prose: bool) -> bool {
    words.iter().enumerate().any(|(i, word)| {
        let next = words.get(i + 1).map(String::as_str);
        match word.as_str() {
            "sign" | "signs" => !(prose && (next == Some("of") || i > 0 && words[i - 1] == "road")),
            "signing" => {
                !(prose
                    && matches!(next, Some("a" | "an" | "the"))
                    && words[i + 1..]
                        .iter()
                        .take(6)
                        .any(|w| matches!(w.as_str(), "contract" | "agreement")))
            }
            _ => false,
        }
    })
}

fn classify(text: &str, prose: bool) -> Option<RefusalReason> {
    let squashed = fold_without_spaces(text);
    let ruled_line = squashed.strip_prefix('x').is_some_and(|line| {
        line.chars()
            .take_while(|c| matches!(c, '_' | '-' | '–' | '—'))
            .take(3)
            .count()
            == 3
    });
    if ruled_line || squashed.contains("/s/") {
        return Some(RefusalReason::SignatureOrAttestationForbidden);
    }
    let letters = text
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let mut views = vec![
        split_words(text),
        identifier_words(text),
        letters,
        folded_words(text),
    ];
    views.dedup();
    if views.iter().any(|words| sign_cue(words, prose)) {
        return Some(RefusalReason::SignatureOrAttestationForbidden);
    }
    [
        (SIGNATURE, RefusalReason::SignatureOrAttestationForbidden),
        (ATTESTATION, RefusalReason::AttestationRequired),
    ]
    .into_iter()
    .find_map(|(phrases, reason)| {
        views
            .iter()
            .any(|words| find(phrases, words))
            .then_some(reason)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disguised_cue_is_still_a_cue() {
        for text in [
            "TaxpayerSignature",
            "sig_1",
            "Sig\u{ad}nature",
            "\u{ff33}ignature",
            "Certi\u{fb01}cation",
            "\u{17f}igned",
            "form1.Signature[0]",
            "/ s /",
            "X ______",
            "unsignedfield signed",
            "Employee\u{2019}s Initials",
            "I, the applicant, hereby consent",
        ] {
            assert!(in_label(text).is_some(), "{text}");
        }
    }

    #[test]
    fn labels_ignore_combining_marks_and_format_controls() {
        for mark in ('\u{fe00}'..='\u{fe0f}').chain('\u{1dc0}'..='\u{1dff}') {
            assert_eq!(
                in_label(&format!("Si{mark}gnature")),
                Some(RefusalReason::SignatureOrAttestationForbidden)
            );
        }
        for label in ["Sιgnature", "Cοnsent", "Nοtary", "Wιtness", "Şignature"] {
            assert!(in_label(label).is_some(), "{label}");
        }
    }

    #[test]
    fn a_common_word_is_not_a_cue() {
        for text in [
            "Assigned employee name",
            "Design number",
            "Date of birth",
            "Latest address",
            "Xerox __",
        ] {
            assert_eq!(in_label(text), None, "{text}");
        }
    }
}
