use weavon_ast::{Meta, MetaValue};

use super::conform::Content;
use super::fill;
use super::metadata::{Form, scalar, values};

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
        fill(
            &mut summary,
            &content.words(form.modern, !claims.is_empty(), &SUMMARY_TEXT),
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

const SUMMARY_TEXT: [(Fact, &str); 7] = [
    (
        Always,
        "This publication has a table of contents and a logical reading order.",
    ),
    (Undescribed, " Images without a text description: {} of {}."),
    (
        Described,
        " Each image has a text description or is decorative.",
    ),
    (SkippedLevel, " Some headings skip a level."),
    (
        Sound,
        " The audio and video content was not checked for captions or transcripts.",
    ),
    (
        Motion,
        " The hazards of the moving or interactive content are not known.",
    ),
    (
        NoClaim,
        " No evaluation for conformance to EPUB Accessibility is on record.",
    ),
];

impl Content {
    /// Joins the texts whose facts are true.
    fn words(&self, modern: bool, claimed: bool, texts: &[(Fact, &str)]) -> String {
        let visual = self.images > 0 || self.video;
        let sound = self.audio || self.video;
        let motion = sound || self.script || self.animation;
        let undescribed = self.undescribed_images > 0;
        let mut out = String::new();
        for (fact, text) in texts {
            let applies = match fact {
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
            };
            if applies {
                out.push_str(text);
            }
        }
        out
    }
}
