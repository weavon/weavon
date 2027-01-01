use weavon_ast::{Meta, MetaValue};

use super::conform::Content;
use super::metadata::{Form, scalar, values};
use super::{epub_xml, fill};

/// The metadata keys, their properties, and the values that Pandoc writes
/// without them.
const PROPERTIES: [(&str, &str, &str); 4] = [
    ("accessModes", "schema:accessMode", "textual"),
    (
        "accessModeSufficient",
        "schema:accessModeSufficient",
        "textual",
    ),
    (
        "accessibilityFeatures",
        "schema:accessibilityFeature",
        "alternativeText readingOrder structuralNavigation tableOfContents",
    ),
    ("accessibilityHazards", "schema:accessibilityHazard", "none"),
];
const SUMMARY: &str = "schema:accessibilitySummary";

/// Writes the metadata of Pandoc, which takes a list only.
#[inline(never)]
pub(super) fn append_compat(xml: &mut String, meta: &Meta, form: Form) {
    for (key, property, default) in PROPERTIES {
        if let Some(MetaValue::MetaList(values)) = meta.get(key) {
            for value in values {
                form.property(xml, "", property, "", &scalar(value));
            }
        } else {
            for value in default.split(' ') {
                form.property(xml, "", property, "", value);
            }
        }
    }
    if let Some(summary) = meta.get("accessibilitySummary") {
        form.property(xml, "", SUMMARY, "", &scalar(summary));
    }
}

#[inline(never)]
pub(super) fn append(xml: &mut String, meta: &Meta, form: Form, content: &Content) {
    let given = |key: &str| {
        let mut given = Vec::new();
        for value in values(meta.get(key)) {
            let value = scalar(value);
            if !value.trim().is_empty() {
                given.push(value);
            }
        }
        given
    };
    for ((key, property, _), found) in PROPERTIES.into_iter().zip(VALUES) {
        let given = given(key);
        for value in &given {
            form.property(xml, "", property, "", value);
        }
        if given.is_empty() {
            let found = content.words(form.modern, true, found);
            for value in found.split_ascii_whitespace() {
                form.property(xml, "", property, "", value);
            }
        }
    }
    let claims = given("accessibilityConformsTo");
    if let Some(summary) = given("accessibilitySummary").first() {
        form.property(xml, "", SUMMARY, "", summary);
    } else {
        let language = if form.modern { " xml:lang=\"en\"" } else { "" };
        let mut summary = String::new();
        let template = content.summary_template(form.modern, !claims.is_empty());
        fill(
            &mut summary,
            &template,
            &[
                &weavon_data::usize_str(content.undescribed_images),
                &weavon_data::usize_str(content.images),
            ],
        );
        form.property(xml, "", SUMMARY, language, &summary);
    }
    if let Some(claim) = claims.first() {
        let id = " id=\"epub-conformance\"";
        form.property(xml, "", "dcterms:conformsTo", id, claim);
        let refines = if form.modern {
            " refines=\"#epub-conformance\""
        } else {
            ""
        };
        for name in &given("accessibilityCertifiedBy") {
            form.property(xml, refines, "a11y:certifiedBy", "", name);
        }
    }
}

/// The facts about a book that select the words of its metadata.
#[derive(Clone, Copy)]
enum Fact {
    Always,
    Visual,
    Sound,
    Readable,
    Mixed,
    Described,
    Undescribed,
    MathMl,
    Structured,
    SkippedLevel,
    Still,
    Motion,
    NoClaim,
}

use Fact::{
    Always, Described, MathMl, Mixed, Motion, NoClaim, Readable, SkippedLevel, Sound, Still,
    Structured, Undescribed, Visual,
};

/// The values of each entry of [`PROPERTIES`].
const VALUES: [&[(Fact, &str)]; 4] = [
    &[
        (Always, "textual"),
        (Visual, " visual"),
        (Sound, " auditory"),
    ],
    &[
        (Readable, "textual "),
        (Mixed, "textual"),
        (Visual, ",visual"),
        (Sound, ",auditory"),
    ],
    &[
        (Described, "alternativeText "),
        (MathMl, "MathML "),
        (Always, "readingOrder "),
        (Structured, "structuralNavigation "),
        (Always, "tableOfContents"),
    ],
    &[(Still, "none"), (Motion, "unknown")],
];

const SUMMARY_FACTS: [Fact; 7] = [
    Always,
    Undescribed,
    Described,
    SkippedLevel,
    Sound,
    Motion,
    NoClaim,
];

impl Content {
    fn fact_applies(&self, modern: bool, claimed: bool, fact: Fact) -> bool {
        let visual = self.images > 0 || self.video;
        let sound = self.audio || self.video;
        let motion = sound || self.script || self.animation;
        let undescribed = self.undescribed_images > 0;
        match fact {
            Always => true,
            Visual => visual,
            Sound => sound,
            Readable => !undescribed && !sound,
            Mixed => visual || sound,
            Described => self.images > 0 && !undescribed,
            Undescribed => undescribed,
            MathMl => modern && self.math,
            Structured => self.headings && !self.skipped_level,
            SkippedLevel => self.skipped_level,
            Still => !motion,
            Motion => motion,
            NoClaim => !claimed,
        }
    }

    /// Joins the texts whose facts are true.
    fn words(&self, modern: bool, claimed: bool, texts: &[(Fact, &str)]) -> String {
        let mut out = String::new();
        for &(fact, text) in texts {
            if self.fact_applies(modern, claimed, fact) {
                out.push_str(text);
            }
        }
        out
    }

    fn summary_template(&self, modern: bool, claimed: bool) -> String {
        let mut out = String::new();
        for (idx, fact) in SUMMARY_FACTS.into_iter().enumerate() {
            if self.fact_applies(modern, claimed, fact) {
                out.push_str(epub_xml(13 + idx));
            }
        }
        out
    }
}
