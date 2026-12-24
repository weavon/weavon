use weavon_core::Severity;

macro_rules! rules {
    ($($name:ident, $severity:ident, $id:literal, $criterion:literal, $doc:literal, $help:literal;)*) => {
        /// A requirement or a recommendation for an accessible book.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[non_exhaustive]
        pub enum Rule {
            $(#[doc = $doc] $name,)*
        }

        impl Rule {
            /// Each rule, in the order of the documentation.
            pub const ALL: &'static [Rule] = &[$(Rule::$name,)*];

            fn texts(self) -> [&'static str; 4] {
                match self {
                    $(Rule::$name => [$id, $criterion, $doc, $help],)*
                }
            }

            /// The severity of each finding of the rule. `Error` is for a
            /// requirement, `Warning` for a recommendation or a probable
            /// problem, and `Info` for optional metadata.
            pub fn severity(self) -> Severity {
                match self {
                    $(Rule::$name => Severity::$severity,)*
                }
            }
        }
    };
}

rules! {
    PackageLanguage, Error, "epub-a11y-package-language", "WCAG 3.1.1",
        "The package names the language of the book.",
        "Set `dc:language` to a language tag such as `en` or `pt-BR`.";
    MetadataLanguage, Warning, "epub-a11y-metadata-language", "WCAG 3.1.1",
        "The package names the language of its metadata.",
        "Set `xml:lang` of the `package` element to a language tag.";
    PublicationTitle, Error, "epub-a11y-publication-title", "WCAG 2.4.2",
        "The package has the title of the book.",
        "Write the title in `dc:title`.";
    AccessMode, Error, "epub-a11y-access-mode", "EPUB Accessibility 1.1, 2.2",
        "The package tells which senses the content needs.",
        "Add `schema:accessMode` for each sense, for example `textual` and `visual`.";
    AccessibilityFeature, Error, "epub-a11y-accessibility-feature", "EPUB Accessibility 1.1, 2.2",
        "The package names the accessibility features.",
        "Add `schema:accessibilityFeature` for each feature, for example `tableOfContents`, or `none`.";
    AccessibilityHazard, Error, "epub-a11y-accessibility-hazard", "EPUB Accessibility 1.1, 2.2",
        "The package names the hazards of the content.",
        "Add `schema:accessibilityHazard` with each hazard, or with `none` or `unknown`.";
    AccessModeSufficient, Warning, "epub-a11y-access-mode-sufficient", "EPUB Accessibility 1.1, 2.2",
        "The package tells which senses are sufficient to read the book.",
        "Add `schema:accessModeSufficient`, for example `textual` when each image has a description.";
    AccessibilitySummary, Warning, "epub-a11y-accessibility-summary", "EPUB Accessibility 1.1, 2.2",
        "The package describes the accessibility of the book.",
        "Add `schema:accessibilitySummary` with one or more sentences for the reader.";
    MetadataValue, Warning, "epub-a11y-metadata-value", "EPUB Accessibility 1.1, 2.2",
        "The accessibility metadata has only known values.",
        "Use a value of the Schema.org accessibility vocabulary. The values `none` and `unknown` stand alone.";
    ConformsTo, Info, "epub-a11y-conforms-to", "EPUB Accessibility 1.1, 3.5.2",
        "The package claims conformance to EPUB Accessibility 1.1.",
        "After an evaluation, add `dcterms:conformsTo` with `EPUB Accessibility 1.1 - WCAG 2.2 Level AA`.";
    ConformanceClaim, Error, "epub-a11y-conformance-claim", "EPUB Accessibility 1.1, 3.5.2",
        "The conformance claim has the exact form.",
        "Write the claim as `EPUB Accessibility 1.1 - WCAG 2.2 Level AA`.";
    CertifiedBy, Error, "epub-a11y-certified-by", "EPUB Accessibility 1.1, 3.5.3.1",
        "A conformance claim names the evaluator.",
        "Add `a11y:certifiedBy` with the name of the person or the organization that evaluated the book.";
    TableOfContents, Error, "epub-a11y-table-of-contents", "WCAG 2.4.5",
        "The book has a table of contents.",
        "Add a `nav` element with `epub:type=\"toc\"` and a list of links. EPUB 2 has the NCX file.";
    Landmarks, Warning, "epub-a11y-landmarks", "WCAG 2.4.5",
        "The book names its landmarks.",
        "Add a `nav` element with `epub:type=\"landmarks\"`. EPUB 2 has the `guide` element.";
    PageList, Error, "epub-a11y-page-list", "EPUB Accessibility 1.1, 3.4.1.3.2",
        "A page list has a link to each page break.",
        "Add a `nav` element with `epub:type=\"page-list\"` and a link to each page break.";
    PageSource, Error, "epub-a11y-page-source", "EPUB Accessibility 1.1, 3.4.1.3.1",
        "The package names the source of the page numbers.",
        "Add `pageBreakSource` with the ISBN of the print book, or with `none` when no print book exists.";
    PageBreakLabel, Error, "epub-a11y-page-break-label", "WCAG 1.1.1",
        "Each page break has its page number.",
        "Write the page number in `aria-label` or as the text of the page break.";
    Unreadable, Error, "epub-a11y-unreadable-file", "EPUB 3.3, 6.1",
        "The check can read each page.",
        "Correct the XML of the file, or add the file to the book.";
    PageTitle, Error, "epub-a11y-page-title", "WCAG 2.4.2",
        "Each page has a title.",
        "Write the title of the page in the `title` element.";
    PageLanguage, Error, "epub-a11y-page-language", "WCAG 3.1.1",
        "Each page names its language.",
        "Set `lang` and `xml:lang` of the `html` element to the same language tag.";
    PartLanguage, Error, "epub-a11y-part-language", "WCAG 3.1.2",
        "A part of a page in another language has a correct language tag.",
        "Set `lang` and `xml:lang` to a language tag such as `fr` or `zh-Hant`.";
    ImageAlt, Error, "epub-a11y-image-alt", "WCAG 1.1.1",
        "Each image has a text alternative.",
        "Describe the image in `alt`. Use an empty `alt` for a decorative image.";
    HeadingOrder, Warning, "epub-a11y-heading-order", "WCAG 1.3.1",
        "The headings of a page skip no level.",
        "Change the level of the heading, or add the heading that is missing.";
    EmptyHeading, Warning, "epub-a11y-empty-heading", "WCAG 2.4.6",
        "Each heading has text.",
        "Write the text of the heading, or remove the heading.";
    TableHeader, Warning, "epub-a11y-table-header", "WCAG 1.3.1",
        "Each data table has header cells.",
        "Use `th` with `scope` for the header cells. Use `role=\"presentation\"` for a table that only sets the layout.";
    HeaderScope, Error, "epub-a11y-header-scope", "WCAG 1.3.1",
        "The `scope` of a header cell is correct.",
        "Set `scope` of a `th` element to `row`, `col`, `rowgroup`, or `colgroup`.";
    LinkText, Error, "epub-a11y-link-text", "WCAG 2.4.4",
        "Each link has text.",
        "Write the purpose of the link as its text, or as the `alt` of its image.";
    GenericLinkText, Warning, "epub-a11y-generic-link-text", "WCAG 2.4.4",
        "The text of a link tells its purpose.",
        "Name the target in the text of the link, for example `the user guide`.";
    FormLabel, Error, "epub-a11y-form-label", "WCAG 4.1.2",
        "Each form control has a label.",
        "Add a `label` element with the `id` of the control in `for`, or write the label in `aria-label`.";
    VideoCaptions, Warning, "epub-a11y-video-captions", "WCAG 1.2.2",
        "Each video has captions or a link to a transcript.",
        "Add a `track` element with `kind=\"captions\"`, or add a link to a transcript next to the video.";
    AudioTranscript, Warning, "epub-a11y-audio-transcript", "WCAG 1.2.1",
        "Each audio has a link to a transcript.",
        "Add a link to a transcript next to the audio.";
    ColorContrast, Error, "epub-a11y-color-contrast", "WCAG 1.4.3",
        "The text and its background have sufficient contrast when the book sets both colors.",
        "Use a darker color and a lighter color, or let the reading system set the two colors.";
    StructureRole, Warning, "epub-a11y-structure-role", "WCAG 4.1.2",
        "An element with a structure in `epub:type` has the same structure in `role`.",
        "Add the matching `role`, for example `role=\"doc-chapter\"` for `epub:type=\"chapter\"`.";
}

impl Rule {
    /// The stable identifier, for example `epub-a11y-image-alt`.
    pub fn id(self) -> &'static str {
        self.texts()[0]
    }

    /// The success criterion of WCAG or the section of the EPUB standard.
    pub fn criterion(self) -> &'static str {
        self.texts()[1]
    }

    /// The condition that the rule checks, in one sentence.
    pub fn summary(self) -> &'static str {
        self.texts()[2]
    }

    /// The way to correct the book.
    pub fn help(self) -> &'static str {
        self.texts()[3]
    }
}
