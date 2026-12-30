use crate::resolution::RefusalReason;
use crate::text::{find, fold_without_spaces, identifier_words, split_words};

const SIGNATURE: &[&str] = &[
    "signature|signaturer|signaturedate|datesigned",
    "signed",
    "sign",
    "signing",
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
    "initialed",
    "notary",
    "notarial",
    "notarized",
    "witness",
    "affiant",
];

const ATTESTATION: &[&str] = &[
    "perjury|penalty",
    "authorize|authorise|authorization|authorisation",
    "authorized|authorised",
    "consent",
    "attest|attestation|attesting",
    "certify|certifier|certification",
    "certified by|that",
    "declaration",
    "declare",
    "i|we hereby? certify|declare|attest|swear|affirm|consent|acknowledge|agree|understand",
    "sworn",
    "subscribed",
    "oath",
    "jurat",
    "affidavit",
    "acknowledge and agree",
    "read and agree",
    "accept|agree to? the|these? terms|conditions",
    "by checking this box",
    "accept and submit",
    "legally bound",
    "waiver",
    "release of claim|liability|record|information",
    "executed this|by",
    "true correct and? complete",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cue {
    pub(crate) reason: RefusalReason,
    pub(crate) words: String,
}

pub(crate) fn in_label(text: &str) -> Option<Cue> {
    let squashed = fold_without_spaces(text);
    let ruled_line = squashed.starts_with("x___");
    if ruled_line || squashed.contains("/s/") {
        return Some(Cue {
            reason: RefusalReason::SignatureOrAttestationForbidden,
            words: if ruled_line { "x ___" } else { "/s/" }.to_owned(),
        });
    }
    let letters = text
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let views = [split_words(text), identifier_words(text), letters];
    [
        (SIGNATURE, RefusalReason::SignatureOrAttestationForbidden),
        (ATTESTATION, RefusalReason::AttestationRequired),
    ]
    .into_iter()
    .find_map(|(phrases, reason)| {
        views.iter().find_map(|words| {
            let found = find(phrases, words).into_iter().next()?;
            Some(Cue {
                reason,
                words: words[found].join(" "),
            })
        })
    })
}

pub(crate) fn is_signature_value(value: &str) -> bool {
    let conformed = split_words(value).first().is_some_and(|word| word == "s")
        && value
            .trim_start()
            .get(1..)
            .is_some_and(|rest| rest.starts_with("/ "));
    conformed
        || fold_without_spaces(value).contains("/s/")
        || !find(&["signed by"], &split_words(value)).is_empty()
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

    #[test]
    fn an_electronic_signature_is_not_a_value() {
        for value in [
            "/s/ Jane Doe",
            " / S / Jane",
            "s/ Jane Doe",
            "Digitally signed by Jane Doe",
            "\u{ff0f}s\u{ff0f} J",
        ] {
            assert!(is_signature_value(value), "{value}");
        }
        for value in ["Jane Doe", "s/o John Doe", "S/N 1234", "Suite /5", ""] {
            assert!(!is_signature_value(value), "{value}");
        }
    }
}
