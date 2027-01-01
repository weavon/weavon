use std::fmt;

use super::{CheckSeverity, Generation, PdfXProfile};

macro_rules! rule_ids {
    ($(#[$meta:meta])* $name:ident { $($(#[$doc:meta])* $variant:ident => $id:literal,)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $name {
            $($(#[$doc])* $variant,)*
        }

        impl $name {
            /// Each rule of the check.
            pub const ALL: &'static [$name] = &[$($name::$variant,)*];

            /// Returns the stable identifier of the rule.
            pub fn id(self) -> &'static str {
                const IDS: &str = concat!($($id, "\n",)*);
                IDS.split('\n').nth(self as usize).unwrap_or_default()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.id())
            }
        }
    };
}

pub(super) use rule_ids;

rule_ids! {
    /// A rule of [`check_pdfx`](crate::check_pdfx).
    PdfXRuleId {
        /// The file is not encrypted.
        Encryption => "pdfx.encryption",
        /// The file version is one that the profile permits.
        PdfVersion => "pdfx.pdf_version",
        /// The trailer has a file identifier.
        FileId => "pdfx.file_id",
        /// The metadata names the profile.
        Identification => "pdfx.identification",
        /// The metadata has a title, a creation date and a modification date,
        /// and from PDF/X-4 a creator.
        Metadata => "pdfx.metadata",
        /// The metadata tells whether the file is trapped.
        Trapped => "pdfx.trapped",
        /// Each page has one PDF/X output intent.
        OutputIntent => "pdfx.output_intent",
        /// The output intent names its printing condition.
        OutputCondition => "pdfx.output_condition",
        /// The output intent has an ICC printer profile, unless the
        /// PDF/X profile permits a printing condition of the ICC registry.
        OutputProfile => "pdfx.output_profile",
        /// The viewer preferences show and print the media or bleed box.
        ViewerPreferences => "pdfx.viewer_preferences",
        /// Layers occur only where the profile permits them, with a valid
        /// default configuration.
        OptionalContent => "pdfx.optional_content",
        /// Form fields occur only where the profile permits them, and no form
        /// has XFA data.
        InteractiveForm => "pdfx.interactive_form",
        /// Actions occur only where the profile permits them.
        Action => "pdfx.action",
        /// The file has no JavaScript.
        JavaScript => "pdfx.javascript",
        /// Embedded files occur only where the profile permits them.
        EmbeddedFile => "pdfx.embedded_file",
        /// No stream, image or form takes its content from outside the file.
        ExternalContent => "pdfx.external_content",
        /// The file has no PostScript code to run.
        PostScript => "pdfx.postscript",
        /// No stream uses the LZW filter.
        LzwFilter => "pdfx.filter.lzw",
        /// JBIG2 images occur only where the profile permits them.
        Jbig2Filter => "pdfx.filter.jbig2",
        /// JPEG 2000 images occur only where the profile permits them.
        JpxFilter => "pdfx.filter.jpx",
        /// No alternate image replaces the base image in print.
        AlternateImage => "pdfx.alternate_image",
        /// Each page has a media box with an area.
        MediaBox => "pdfx.box.media",
        /// Each page has a trim box or an art box.
        TrimOrArtBox => "pdfx.box.trim_or_art",
        /// No page has both a trim box and an art box.
        TrimAndArtBox => "pdfx.box.trim_and_art",
        /// The trim or art box is inside the bleed, crop and media boxes, and
        /// the bleed box is inside the media box.
        BoxNesting => "pdfx.box.nesting",
        /// No page is one separation of a separated page.
        Preseparated => "pdfx.preseparated",
        /// Annotations are outside the printed area, where the profile asks
        /// for this.
        AnnotationPlacement => "pdfx.annotation.placement",
        /// An annotation in the printed area prints with its own appearance.
        AnnotationAppearance => "pdfx.annotation.appearance",
        /// The file has no sound, movie, screen, 3D or rich media annotation.
        AnnotationType => "pdfx.annotation.type",
        /// Each font that shows text is embedded.
        FontEmbedding => "pdfx.font.embedding",
        /// OpenType font files occur only where the profile permits them.
        FontFormat => "pdfx.font.format",
        /// Device color matches the output intent.
        DeviceColor => "pdfx.color.device",
        /// Device gray matches the output intent.
        DeviceGray => "pdfx.color.device_gray",
        /// Device-independent color occurs only where the profile permits it.
        ManagedColor => "pdfx.color.managed",
        /// Each ICC profile of a color space is readable and agrees with `/N`.
        /// In PDF/X-4 it is not the CMYK profile of the output intent.
        IccProfile => "pdfx.color.icc_profile",
        /// A spot color has the same alternate color at each use.
        SpotAlternate => "pdfx.color.spot_alternate",
        /// Transparency occurs only where the profile permits it.
        Transparency => "pdfx.transparency",
        /// No graphics state sets a transfer function.
        TransferFunction => "pdfx.transfer_function",
        /// A halftone is not a threshold array, has no name and has no phase.
        Halftone => "pdfx.halftone",
        /// The check can read each part of the file that it needs.
        Unreadable => "pdfx.unreadable",
    }
}

impl PdfXRuleId {
    /// Returns the severity of a finding of this rule in a check of `profile`.
    pub fn severity(self, profile: PdfXProfile) -> CheckSeverity {
        let warns = match self {
            PdfXRuleId::PdfVersion => profile.generation() == Generation::Live,
            PdfXRuleId::InteractiveForm => profile.is_opaque(),
            PdfXRuleId::DeviceGray => true,
            _ => false,
        };
        if warns {
            CheckSeverity::Warning
        } else {
            CheckSeverity::Error
        }
    }
}
