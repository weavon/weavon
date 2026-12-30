//! The names that `weavon-for` gives to checks, elements, files and units.

const fn nth_nul_str(table: &'static str, mut idx: usize) -> &'static str {
    let bytes = table.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0 {
            if idx == 0 {
                let Ok(s) = std::str::from_utf8(bytes.split_at(i).0.split_at(start).1) else {
                    unreachable!()
                };
                return s;
            }
            idx -= 1;
            start = i + 1;
        }
        i += 1;
    }
    ""
}

macro_rules! names {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $wire:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $(#[doc = concat!("`", $wire, "`")] $variant,)+
        }

        impl $name {
            /// Each value, in declaration order.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            const WIRE_NAMES: &'static str = concat!($($wire, "\0",)+);

            /// The name in `weavon-for`.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                nth_nul_str(Self::WIRE_NAMES, self as usize)
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

names! {
    /// The 88 checks of `weavon-for`: the 62 of `CheckType`, then the 26 of `ExtensionCheck`.
    Check {
        PageWidth => "page_width",
        PageHeight => "page_height",
        TextAreaWidth => "text_area_width",
        TextAreaHeight => "text_area_height",
        MarginTop => "margin_top",
        MarginBottom => "margin_bottom",
        MarginLeft => "margin_left",
        MarginRight => "margin_right",
        ColumnCount => "column_count",
        HeadingLevelLimit => "heading_level_limit",
        MarginContentPolicy => "margin_content_policy",
        FontFamily => "font_family",
        FontSize => "font_size",
        LineLeading => "line_leading",
        LineSpacing => "line_spacing",
        TypefaceSpacing => "typeface_spacing",
        FontSerifStyle => "font_serif_style",
        MonospacedPitch => "monospaced_pitch",
        TextStyle => "text_style",
        BlockQuoteIndentThreshold => "block_quote_indent_threshold",
        WordLimit => "word_limit",
        PageLimit => "page_limit",
        LineLimit => "line_limit",
        CharLimit => "char_limit",
        LengthLimitIncludes => "length_limit_includes",
        PrintSides => "print_sides",
        TextColor => "text_color",
        PaperColor => "paper_color",
        PaperOpaque => "paper_opaque",
        PaperFinish => "paper_finish",
        PaperWeight => "paper_weight",
        CoverColor => "cover_color",
        BindingEdge => "binding_edge",
        BindingPoints => "binding_points",
        BindingType => "binding_type",
        CopyCount => "copy_count",
        PageNumbers => "page_numbers",
        LineNumbers => "line_numbers",
        ContinuousLineNumbers => "continuous_line_numbers",
        Footnotes => "footnotes",
        EmbeddedFigures => "embedded_figures",
        CertificateOfCompliance => "certificate_of_compliance",
        InlineCitations => "inline_citations",
        DocumentLanguage => "document_language",
        CitationStyle => "citation_style",
        FileFormat => "file_format",
        FileSizeLimit => "file_size_limit",
        FileProtection => "file_protection",
        ResolutionDpi => "resolution_dpi",
        ImageWidth => "image_width",
        ImageHeight => "image_height",
        ImagePixelWidth => "image_pixel_width",
        ImagePixelHeight => "image_pixel_height",
        ColorSpace => "color_space",
        ColorBitDepth => "color_bit_depth",
        ImageCompression => "image_compression",
        ImageLayers => "image_layers",
        ImageAlphaChannel => "image_alpha_channel",
        ImageMultipage => "image_multipage",
        FontEmbedding => "font_embedding",
        EmbeddedCaption => "embedded_caption",
        FigureGeneratorTool => "figure_generator_tool",
        TrimWidth => "trim_width",
        TrimHeight => "trim_height",
        MarginInside => "margin_inside",
        MarginOutside => "margin_outside",
        MarginAllSides => "margin_all_sides",
        BleedElements => "bleed_elements",
        BleedTrimEdges => "bleed_trim_edges",
        BleedBindEdge => "bleed_bind_edge",
        TotalInkCoverage => "total_ink_coverage",
        SpotOrIccColor => "spot_or_icc_color",
        PrinterMarks => "printer_marks",
        PageSpreads => "page_spreads",
        LineArtResolution => "line_art_resolution",
        Transparency => "transparency",
        Bookmarks => "bookmarks",
        Comments => "comments",
        HiddenContent => "hidden_content",
        TrackedChanges => "tracked_changes",
        ContentControls => "content_controls",
        CustomXml => "custom_xml",
        FieldCodes => "field_codes",
        LocalHyperlinks => "local_hyperlinks",
        DuplicateParts => "duplicate_parts",
        ParagraphCount => "paragraph_count",
        RunInQuotation => "run_in_quotation",
        LightPaper => "light_paper",
    }
}

names! {
    /// The part of a document that a fact is about.
    Element {
        Document => "document",
        File => "file",
        Body => "body",
        Heading => "heading",
        Footnote => "footnote",
        Endnote => "endnote",
        BlockQuote => "block_quote",
        Caption => "caption",
        Title => "title",
        Abstract => "abstract",
        Header => "header",
        Footer => "footer",
        PageNumber => "page_number",
        TextArea => "text_area",
        Table => "table",
        Figure => "figure",
        FigureText => "figure_text",
        Reference => "reference",
        Emphasis => "emphasis",
    }
}

names! {
    /// The file of a submission that a fact is about.
    FileKind {
        Document => "document",
        CoverLetter => "cover_letter",
        Figure => "figure",
        TiffFigure => "tiff_figure",
        EpsFigure => "eps_figure",
        TableFile => "table_file",
        SupportingInfo => "supporting_info",
        Appendix => "appendix",
    }
}

impl FileKind {
    pub(super) fn is_figure(self) -> bool {
        matches!(self, Self::Figure | Self::TiffFigure | Self::EpsFigure)
    }
}

names! {
    /// The unit of a measurement.
    Unit {
        Inch => "in",
        Point => "pt",
        Pixel => "px",
        Dpi => "dpi",
        Words => "words",
        Pages => "pages",
        Megabytes => "mb",
        Cpi => "cpi",
        Count => "count",
        Percent => "percent",
    }
}
