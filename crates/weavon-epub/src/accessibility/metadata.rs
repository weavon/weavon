use weavon_archive::xml::XmlElement;

use super::{Report, Rule, XML, has_word, is_epub2, quoted};
use crate::writer::language_tag;

struct Vocabulary {
    property: &'static str,
    values: &'static str,
    exclusive_values: &'static str,
    exclusive_groups: &'static str,
}

fn vocabularies() -> [(Rule, Vocabulary); 4] {
    [
        (
            Rule::AccessMode,
            Vocabulary {
                property: "schema:accessMode",
                values: "auditory chartOnVisual chemOnVisual colorDependent diagramOnVisual mathOnVisual \
                     musicOnVisual tactile textOnVisual textual visual",
                exclusive_values: "",
                exclusive_groups: "",
            },
        ),
        (
            Rule::AccessibilityFeature,
            Vocabulary {
                property: "schema:accessibilityFeature",
                values: "annotations ARIA bookmarks index pageBreakMarkers pageNavigation printPageNumbers \
                     readingOrder structuralNavigation tableOfContents taggedPDF alternativeText \
                     audioDescription captions closedCaptions describedMath longDescription openCaptions \
                     signLanguage transcript displayTransformability synchronizedAudioText timingControl \
                     unlocked ChemML latex latex-chemistry MathML MathML-chemistry ttsMarkup \
                     highContrastAudio highContrastDisplay largePrint braille tactileGraphic tactileObject \
                     fullRubyAnnotations horizontalWriting rubyAnnotations verticalWriting \
                     withAdditionalWordSegmentation withoutAdditionalWordSegmentation",
                exclusive_values: "none unknown",
                exclusive_groups: "",
            },
        ),
        (
            Rule::AccessibilityHazard,
            Vocabulary {
                property: "schema:accessibilityHazard",
                values: "flashing motionSimulation sound noFlashingHazard noMotionSimulationHazard \
                     noSoundHazard unknownFlashingHazard unknownMotionSimulationHazard unknownSoundHazard",
                exclusive_values: "none unknown",
                exclusive_groups: "flashing noFlashingHazard unknownFlashingHazard\n\
                     motionSimulation noMotionSimulationHazard unknownMotionSimulationHazard\n\
                     sound noSoundHazard unknownSoundHazard",
            },
        ),
        (
            Rule::AccessModeSufficient,
            Vocabulary {
                property: "schema:accessModeSufficient",
                values: "auditory tactile textual visual",
                exclusive_values: "",
                exclusive_groups: "",
            },
        ),
    ]
}

/// Returns the values of a property of the package. EPUB 2 writes a property
/// as the `name` and `content` of a `meta` element.
pub(super) fn values(package: &XmlElement, property: &str) -> Vec<String> {
    let old = is_epub2(package);
    package
        .child_local("metadata")
        .into_iter()
        .flat_map(|metadata| metadata.children_local("meta"))
        .filter(|meta| {
            meta.attr_unqualified(if old { "name" } else { "property" })
                .is_some_and(|name| name.trim() == property)
        })
        .map(|meta| {
            if old {
                meta.attr_unqualified("content")
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            } else {
                meta.all_text().trim().to_owned()
            }
        })
        .filter(|value| !value.is_empty())
        .collect()
}

pub(super) fn check(package: &XmlElement, part: &str, report: &mut Report) {
    let metadata = package.child_local("metadata");
    let elements = |name| {
        metadata
            .into_iter()
            .flat_map(move |metadata| metadata.children_ns(DC, name))
            .map(|element| element.all_text().trim().to_owned())
    };
    let mut languages = elements("language").peekable();
    if languages.peek().is_none() {
        report.add(Rule::PackageLanguage, part, || {
            "The package has no `dc:language`.".into()
        });
    }
    for language in languages.filter(|language| !language_tag(language)) {
        report.add(Rule::PackageLanguage, part, || {
            not_a_language("dc:language", &language)
        });
    }
    // EPUB 2 permits no `xml:lang` here.
    if !is_epub2(package) && !package.attr(XML, "lang").is_some_and(language_tag) {
        report.add(Rule::MetadataLanguage, part, || {
            "The `package` element has no `xml:lang` with a language tag.".into()
        });
    }
    if elements("title").all(|title| title.is_empty()) {
        report.add(Rule::PublicationTitle, part, || {
            "The package has no `dc:title` with text.".into()
        });
    }

    for (rule, vocabulary) in vocabularies() {
        let mut values = values(package, vocabulary.property);
        if values.is_empty() {
            report.add(rule, part, || missing(vocabulary.property));
        }
        if rule == Rule::AccessModeSufficient {
            values = values
                .iter()
                .flat_map(|list| list.split(','))
                .map(|value| value.trim().to_owned())
                .collect();
        }
        vocabulary.check(&values, part, report);
    }
    if values(package, "schema:accessibilitySummary").is_empty() {
        report.add(Rule::AccessibilitySummary, part, || {
            missing("schema:accessibilitySummary")
        });
    }
    conformance(package, part, report);
}

const DC: &str = "http://purl.org/dc/elements/1.1/";

fn missing(property: &str) -> String {
    weavon_data::concat3("The package has no `", property, "`.")
}

pub(super) fn not_a_language(place: &str, language: &str) -> String {
    weavon_data::concat4(
        "The `",
        place,
        "` is not a language tag: ",
        &quoted(language),
    )
}

impl Vocabulary {
    fn check(&self, values: &[String], part: &str, report: &mut Report) {
        for value in values {
            let known = match value.split_once('/') {
                Some((term, detail)) => has_word(self.values, term) && can_have(term, detail),
                None => has_word(self.values, value),
            };
            let problem = if has_word(self.exclusive_values, value) {
                if values.len() == 1 {
                    continue;
                }
                "` has another value next to "
            } else if known {
                continue;
            } else {
                "` has the unknown value "
            };
            report.add(Rule::MetadataValue, part, || {
                weavon_data::concat4("The `", self.property, problem, &quoted(value)) + "."
            });
        }
        for group in self.exclusive_groups.lines() {
            let mut found = values.iter().filter(|value| has_word(group, value));
            if let Some(first) = found.next()
                && let Some(second) = found.find(|value| *value != first)
            {
                report.add(Rule::MetadataValue, part, || {
                    weavon_data::concat_slices(&[
                        "The `",
                        self.property,
                        "` has the values ",
                        &quoted(first),
                        " and ",
                        &quoted(second),
                        ", which contradict each other.",
                    ])
                });
            }
        }
    }
}

/// The Schema.org Accessibility Properties for Discoverability
/// Vocabulary of 2022-06-09 defines the details in its section 4.2.
fn can_have(term: &str, detail: &str) -> bool {
    let is_name = |text: &str| {
        !text.is_empty() && text.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    };
    match term {
        "braille" => detail.split('/').all(is_name),
        "displayTransformability" | "signLanguage" => is_name(detail),
        "highContrastAudio" => has_word(
            "noBackground reducedBackground switchableBackground",
            detail,
        ),
        "largePrint" => number(detail).is_some(),
        _ => false,
    }
}

pub(super) fn number(digits: &str) -> Option<u32> {
    let has_sign = digits.starts_with('+');
    digits.parse().ok().filter(|_| !has_sign)
}

fn conformance(package: &XmlElement, part: &str, report: &mut Report) {
    let mut claimed = false;
    for value in values(package, "dcterms:conformsTo") {
        // Other values name other standards, or `none`.
        if !value.to_ascii_lowercase().contains("epub accessibility") {
            continue;
        }
        claimed = true;
        if !is_claim(&value) {
            report.add(Rule::ConformanceClaim, part, || {
                weavon_data::concat3(
                    "The form of the claim ",
                    &quoted(&value),
                    " is not correct.",
                )
            });
        }
    }
    if !claimed {
        report.add(Rule::ConformsTo, part, || {
            "The package has no claim of conformance to EPUB Accessibility 1.1.".into()
        });
    } else if values(package, "a11y:certifiedBy").is_empty() {
        report.add(Rule::CertifiedBy, part, || {
            "The package has a conformance claim, but no `a11y:certifiedBy`.".into()
        });
    }
}

fn is_claim(value: &str) -> bool {
    let version = |text: &str| -> Option<(u32, u32)> {
        let (major, minor) = text.split_once('.')?;
        Some((number(major)?, number(minor)?))
    };
    let parts = value
        .strip_prefix("EPUB Accessibility ")
        .and_then(|rest| rest.split_once(" - WCAG "))
        .and_then(|(epub, rest)| Some((epub, rest.split_once(" Level ")?)));
    parts.is_some_and(|(epub, (wcag, level))| {
        version(epub) >= Some((1, 1))
            && version(wcag) >= Some((2, 0))
            && matches!(level, "A" | "AA" | "AAA")
    })
}
