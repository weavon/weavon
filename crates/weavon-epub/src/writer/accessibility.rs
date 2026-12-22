//! The accessibility metadata of the package.

use weavon_ast::{Meta, MetaValue};

use super::conform::Content;
use super::escape_package as escape;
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

/// Writes the metadata of Pandoc, which takes a list only.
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
        form.property(xml, "", "schema:accessibilitySummary", "", &scalar(summary));
    }
}

/// Writes the metadata of a native book. The document metadata has priority
/// over the values that describe the content.
pub(super) fn append(xml: &mut String, meta: &Meta, form: Form, content: &Content) {
    let given = |key: &str| -> Vec<String> {
        meta.get(key)
            .into_iter()
            .flat_map(values)
            .map(scalar)
            .filter(|value| !value.trim().is_empty())
            .collect()
    };
    let found = [
        content.modes(),
        content.sufficient_modes(),
        content.features(form.modern),
        vec![content.hazard()],
    ];
    for ((key, property, _), found) in PROPERTIES.into_iter().zip(found) {
        let mut values = given(key);
        if values.is_empty() {
            values = found.into_iter().map(Into::into).collect();
        }
        for value in values {
            form.property(xml, "", property, "", &value);
        }
    }

    let claims = given("accessibilityConformsTo");
    let property = "schema:accessibilitySummary";
    match given("accessibilitySummary").first() {
        Some(summary) => form.property(xml, "", property, "", summary),
        None => {
            let summary = content.summary(!claims.is_empty());
            if form.modern {
                weavon_data::push_slices(
                    xml,
                    &[
                        "    <meta property=\"",
                        property,
                        "\" xml:lang=\"en\">",
                        &escape(&summary),
                        "</meta>\n",
                    ],
                );
            } else {
                form.property(xml, "", property, "", &summary);
            }
        }
    }
    // Only a person can make the claim, so the writer never makes it.
    if let Some(claim) = claims.first() {
        let id = "epub-conformance";
        form.property(xml, "", "dcterms:conformsTo", id, claim);
        let refines = if form.modern { "#epub-conformance" } else { "" };
        for name in given("accessibilityCertifiedBy") {
            form.property(xml, refines, "a11y:certifiedBy", "", &name);
        }
    }
}

impl Content {
    fn modes(&self) -> Vec<&'static str> {
        let mut modes = vec!["textual"];
        if self.images > 0 || self.video {
            modes.push("visual");
        }
        if self.audio || self.video {
            modes.push("auditory");
        }
        modes
    }

    /// Returns each set of senses that is sufficient. The text is sufficient
    /// when it describes each image and the book has no audio or video.
    fn sufficient_modes(&self) -> Vec<&'static str> {
        let mut sets = Vec::new();
        if self.undescribed_images == 0 && !self.audio && !self.video {
            sets.push("textual");
        }
        match (self.images > 0 || self.video, self.audio || self.video) {
            (false, false) => {}
            (true, false) => sets.push("textual,visual"),
            (false, true) => sets.push("textual,auditory"),
            (true, true) => sets.push("textual,visual,auditory"),
        }
        sets
    }

    fn features(&self, modern: bool) -> Vec<&'static str> {
        [
            (
                self.images > 0 && self.undescribed_images == 0,
                "alternativeText",
            ),
            (modern && self.math, "MathML"),
            (true, "readingOrder"),
            (self.headings && !self.skipped_level, "structuralNavigation"),
            (true, "tableOfContents"),
        ]
        .into_iter()
        .filter_map(|(has, feature)| has.then_some(feature))
        .collect()
    }

    fn hazard(&self) -> &'static str {
        if self.has_motion() { "unknown" } else { "none" }
    }

    fn has_motion(&self) -> bool {
        self.audio || self.video || self.script || self.animation
    }

    fn summary(&self, claimed: bool) -> String {
        let mut text =
            String::from("This publication has a table of contents and a logical reading order.");
        if self.undescribed_images > 0 {
            weavon_data::push_slices(
                &mut text,
                &[
                    " Images without a text description: ",
                    &self.undescribed_images.to_string(),
                    " of ",
                    &self.images.to_string(),
                    ".",
                ],
            );
        } else if self.images > 0 {
            text.push_str(" Each image has a text description or is decorative.");
        }
        if self.skipped_level {
            text.push_str(" Some headings skip a level.");
        }
        if self.audio || self.video {
            text.push_str(
                " The audio and video content was not checked for captions or transcripts.",
            );
        }
        if self.has_motion() {
            text.push_str(" The hazards of the moving or interactive content are not known.");
        }
        if !claimed {
            text.push_str(" No evaluation for conformance to EPUB Accessibility is on record.");
        }
        text
    }
}
