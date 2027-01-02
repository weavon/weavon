use std::fmt;

use weavon_ast::Text;

use crate::FormatId;
use crate::compat::CompatMode;
use crate::error::{Error, Result};
pub use crate::extensions_data::{ALL_EXTENSIONS, Extension, FORMAT_EXTENSIONS, FormatExtensions};
use crate::extensions_data::{FORMATS, NATIVE_NAMES, PANDOC_EXTENSIONS, PANDOC_NAMES};

/// Declares [`Extension`], the names, and the extensions of each format.
///
/// `extensions` has the Pandoc extensions in name order. `native` has the
/// extensions of ADR 34. Pandoc has no extension with the `x_` prefix, so the
/// tables of the Pandoc extensions do not list them. A row of `formats` has the
/// extensions that are on by default, then the extensions that the format accepts.
macro_rules! extension_tables {
    (
        extensions { $($variant:ident $name:literal,)+ }
        native { $($native:ident $native_name:literal $summary:literal,)+ }
        formats { $($format:ident [$($default:ident)*] [$($supported:ident)*],)+ }
    ) => {
        use weavon_ast::{keyword::Column, word_column};

        use crate::FormatId;

        /// A syntax extension that a format can enable or disable.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum Extension {
            $(
                #[doc = concat!("The `", $name, "` extension.")]
                $variant,
            )+
            $(
                #[doc = concat!("The native `", $native_name, "` extension: ", $summary, ".")]
                $native,
            )+
        }

        pub(crate) const PANDOC_NAMES: Column = word_column!([$($name),+]);
        pub(crate) const NATIVE_NAMES: Column = word_column!([$($native_name),+]);

        /// The extensions of [`ALL_EXTENSIONS`] without their names.
        pub(crate) static PANDOC_EXTENSIONS: [Extension; [$($name),+].len()] =
            [$(Extension::$variant),+];

        /// Each extension with its Pandoc name, in name order.
        pub const ALL_EXTENSIONS: [(Extension, &str); [$($name),+].len()] =
            [$((Extension::$variant, $name)),+];

        /// The extensions of one format.
        pub struct FormatExtensions {
            /// The format name.
            pub format: &'static str,
            /// The extensions that are on by default.
            pub default: &'static [Extension],
            /// The extensions that the format accepts.
            pub supported: &'static [Extension],
        }

        pub(crate) const FORMATS: [FormatId; [$(stringify!($format)),+].len()] =
            [$(FormatId::$format),+];

        /// The extension sets of each format, in format name order.
        pub const FORMAT_EXTENSIONS: [FormatExtensions; FORMATS.len()] = [$(
            FormatExtensions {
                format: FormatId::$format.as_str(),
                default: &[$(Extension::$default),*],
                supported: &[$(Extension::$supported),*],
            }
        ),+];
    };
}
pub(crate) use extension_tables;

const fn mask(extensions: &[Extension]) -> u128 {
    let mut mask = 0;
    let mut index = 0;
    while index < extensions.len() {
        mask |= extensions[index].bit();
        index += 1;
    }
    mask
}

/// The sets of all formats without repetition, the number of these sets, and
/// the positions of the default set and the supported set of each format.
type PackedSets = (
    [u128; 2 * FORMATS.len()],
    usize,
    [Option<[u8; 2]>; FormatId::ALL.len()],
);

const PACKED_SETS: PackedSets = {
    let mut sets = [0; 2 * FORMATS.len()];
    let mut len = 0;
    let mut formats = [None; FormatId::ALL.len()];
    let mut row = 0;
    while row < FORMATS.len() {
        let entry = &FORMAT_EXTENSIONS[row];
        let pair = [mask(entry.default), mask(entry.supported)];
        let mut places = [0; 2];
        let mut side = 0;
        while side < 2 {
            let mut place = 0;
            while place < len && sets[place] != pair[side] {
                place += 1;
            }
            if place == len {
                sets[len] = pair[side];
                len += 1;
            }
            places[side] = place as u8;
            side += 1;
        }
        formats[FORMATS[row] as usize] = Some(places);
        row += 1;
    }
    (sets, len, formats)
};

static EXTENSION_SETS: [u128; PACKED_SETS.1] = match PACKED_SETS.0.first_chunk() {
    Some(sets) => *sets,
    None => unreachable!(),
};

static FORMAT_SETS: [Option<[u8; 2]>; FormatId::ALL.len()] = PACKED_SETS.2;

/// The Weavon native-only extensions of ADR 34, in name order.
///
/// Only [`CompatMode::Native`] accepts them. [`crate::ALL_EXTENSIONS`] does not list
/// them, so it stays equal to the <!-- fact:extensions -->90<!-- /fact --> extensions of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
pub const NATIVE_EXTENSIONS: &[Extension] = &[
    Extension::XAlerts,
    Extension::XBlockRefs,
    Extension::XCallouts,
    Extension::XCharts,
    Extension::XCriticmarkup,
    Extension::XCrossref,
    Extension::XDiagrams,
    Extension::XEmbeds,
    Extension::XHidden,
    Extension::XInclude,
    Extension::XMdxSafe,
    Extension::XNotes,
    Extension::XTags,
];

/// Returns `true` for the formats of the Markdown family, which accept every
/// Markdown extension in native mode.
fn is_markdown_format(format: &str) -> bool {
    matches!(
        FormatId::from_name(format),
        Some(
            FormatId::Commonmark
                | FormatId::CommonmarkX
                | FormatId::Gfm
                | FormatId::Markdown
                | FormatId::MarkdownGithub
                | FormatId::MarkdownMmd
                | FormatId::MarkdownPhpextra
                | FormatId::MarkdownStrict
        )
    )
}

/// The native extensions that work on the document tree. In native mode
/// each format accepts them.
const TREE_NATIVE_EXTENSIONS: &[Extension] = &[
    Extension::XCharts,
    Extension::XCrossref,
    Extension::XDiagrams,
];

impl Extension {
    /// Returns the name of the extension, for example `smart` or `x_include`.
    pub fn name(self) -> &'static str {
        let index = self as usize;
        match index.checked_sub(PANDOC_EXTENSIONS.len()) {
            None => PANDOC_NAMES.get(index),
            Some(native) => NATIVE_NAMES.get(native),
        }
    }

    /// Returns `true` for a Weavon native-only extension, one of
    /// [`NATIVE_EXTENSIONS`].
    pub fn is_native_only(self) -> bool {
        self as usize >= PANDOC_EXTENSIONS.len()
    }

    /// Returns the extension with the given Pandoc name. A native `x_` name
    /// gives `None`, as in Pandoc.
    pub fn from_name(name: &str) -> Option<Extension> {
        PANDOC_EXTENSIONS.get(PANDOC_NAMES.find(name)?).copied()
    }

    /// Returns the extension with the given name in a mode. Native mode also
    /// knows the `x_` names of [`NATIVE_EXTENSIONS`].
    pub fn from_name_with_mode(name: &str, mode: CompatMode) -> Option<Extension> {
        Self::from_name(name).or_else(|| {
            if mode.is_native() {
                NATIVE_EXTENSIONS
                    .iter()
                    .copied()
                    .find(|extension| extension.name() == name)
            } else {
                None
            }
        })
    }

    const fn bit(self) -> u128 {
        1u128 << (self as u8)
    }
}

/// A set of extensions.
#[derive(Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Extensions(u128);

impl Extensions {
    /// Returns the empty set.
    pub const fn empty() -> Self {
        Extensions(0)
    }

    /// Makes a set from a list of extensions.
    pub fn from_list(extensions: &[Extension]) -> Self {
        let mut set = Extensions::empty();
        for extension in extensions {
            set.enable(*extension);
        }
        set
    }

    /// Returns `true` when the set includes `extension`.
    pub fn contains(self, extension: Extension) -> bool {
        self.0 & extension.bit() != 0
    }

    /// Adds `extension` to the set.
    pub fn enable(&mut self, extension: Extension) {
        self.0 |= extension.bit();
    }

    /// Removes `extension` from the set.
    pub fn disable(&mut self, extension: Extension) {
        self.0 &= !extension.bit();
    }

    /// Returns `true` when the set has no extension.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns the extensions of the set: the Pandoc extensions in name
    /// order, then the native extensions in name order.
    pub fn iter(self) -> impl Iterator<Item = Extension> {
        PANDOC_EXTENSIONS
            .iter()
            .chain(NATIVE_EXTENSIONS)
            .copied()
            .filter(move |extension| self.contains(*extension))
    }
}

impl fmt::Debug for Extensions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set()
            .entries(self.iter().map(Extension::name))
            .finish()
    }
}

impl FromIterator<Extension> for Extensions {
    fn from_iter<I: IntoIterator<Item = Extension>>(iter: I) -> Self {
        let mut set = Extensions::empty();
        for extension in iter {
            set.enable(extension);
        }
        set
    }
}

/// Returns the default and supported Pandoc extension sets of `format`, or
/// `None` for a format that Pandoc does not know.
pub fn format_extensions(format: &str) -> Option<(Extensions, Extensions)> {
    let places = FORMAT_SETS[FormatId::from_name(format)? as usize]?;
    Some(
        places
            .map(|place| Extensions(EXTENSION_SETS[usize::from(place)]))
            .into(),
    )
}

/// Returns the extensions that Pandoc enables by default for `format`.
///
/// The result is empty for a format that Pandoc does not know.
pub fn default_extensions(format: &str) -> Extensions {
    format_extensions(format).map_or(Extensions::empty(), |(default, _)| default)
}

/// Returns the extensions that Pandoc accepts for `format`.
///
/// The result is empty for a format that Pandoc does not know.
pub fn supported_extensions(format: &str) -> Extensions {
    format_extensions(format).map_or(Extensions::empty(), |(_, supported)| supported)
}

/// Returns the extensions that a format accepts in a mode.
///
/// Compat mode gives [`supported_extensions`]. Native mode adds
/// [`Extension::XCharts`], [`Extension::XCrossref`] and [`Extension::XDiagrams`]
/// for each known format. Markdown accepts all but the two PPTX extensions.
/// DOCX also accepts [`Extension::XCriticmarkup`]. The result is empty for a format
/// that Pandoc does not know.
pub fn supported_extensions_for_mode(format: &str, mode: CompatMode) -> Extensions {
    let Some((_, mut extensions)) = format_extensions(format) else {
        return Extensions::empty();
    };
    if mode.is_compat() {
        return extensions;
    }
    for extension in TREE_NATIVE_EXTENSIONS {
        extensions.enable(*extension);
    }
    if format == FormatId::Pptx {
        extensions.enable(Extension::XHidden);
        extensions.enable(Extension::XNotes);
    } else if format == FormatId::Docx {
        extensions.enable(Extension::XCriticmarkup);
    } else if is_markdown_format(format) {
        for extension in NATIVE_EXTENSIONS {
            if !matches!(extension, Extension::XHidden | Extension::XNotes) {
                extensions.enable(*extension);
            }
        }
    }
    extensions
}

/// A format name with extension changes, for example `markdown+smart-pipe_tables`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatSpec {
    /// The format name without extension changes.
    pub name: Text,
    /// The extension changes in source order. `true` enables the extension.
    pub changes: Vec<(bool, Text)>,
}

impl FormatSpec {
    /// Splits a format specification into the name and the extension changes.
    ///
    /// Letter case does not matter: Pandoc makes the specification lowercase
    /// first, and its error messages show the lowercase form. This function
    /// does not check the names.
    ///
    /// A name with a `.` is a file name, for example a custom script: it
    /// keeps its case, and it ends at the first `+` or `-` after the last
    /// `.`, as in Pandoc. `my-writer.lua+foo` is the script
    /// `my-writer.lua` with `+foo`, `x+y.lua` is the script `x+y.lua`, and
    /// `A-B.C` is the unknown format `A-B.C`.
    pub fn parse(spec: &str) -> FormatSpec {
        if let Some(file) = Self::parse_file_name(spec) {
            return file;
        }
        let spec = spec.to_lowercase();
        let name_end = spec.find(['+', '-']).unwrap_or(spec.len());
        let (name, rest) = spec.split_at_checked(name_end).unwrap_or((&spec, ""));
        FormatSpec {
            name: crate::shared::text_from(name),
            changes: parse_changes(rest),
        }
    }

    fn parse_file_name(spec: &str) -> Option<FormatSpec> {
        let extension = spec.rfind('.')? + 1;
        let name_end = spec
            .get(extension..)?
            .find(['+', '-'])
            .map_or(spec.len(), |end| extension + end);
        let (name, rest) = spec.split_at_checked(name_end)?;
        Some(FormatSpec {
            name: crate::shared::text_from(name),
            changes: parse_changes(rest),
        })
    }

    /// Splits a format specification and applies its extension changes in a
    /// mode, as [`FormatSpec::parse`] and [`FormatSpec::extensions_with_mode`]
    /// do.
    pub fn parse_with_mode(spec: &str, mode: CompatMode) -> Result<(FormatSpec, Extensions)> {
        let spec = Self::parse(spec);
        let extensions = spec.extensions_with_mode(mode)?;
        Ok((spec, extensions))
    }

    /// Applies the extension changes to the default extensions of the format.
    ///
    /// Fails with [`Error::UnsupportedExtension`] when the format does not
    /// accept an extension, as Pandoc does. An `x_` name fails too.
    pub fn extensions(&self) -> Result<Extensions> {
        self.extensions_with_mode(CompatMode::Pandoc)
    }

    /// Applies the extension changes in a mode. Compat mode gives the result
    /// of Pandoc. Native mode also accepts the extensions of
    /// [`supported_extensions_for_mode`].
    pub fn extensions_with_mode(&self, mode: CompatMode) -> Result<Extensions> {
        let supported = supported_extensions_for_mode(&self.name, mode);
        let mut extensions = default_extensions(&self.name);
        let mut to_disable = Extensions::empty();
        let mut to_enable = Extensions::empty();
        for (enable, name) in &self.changes {
            let known =
                Extension::from_name_with_mode(name, mode).filter(|ext| supported.contains(*ext));
            let Some(extension) = known else {
                return Err(Error::UnsupportedExtension {
                    extension: name.clone(),
                    format: self.name.clone(),
                });
            };
            if *enable {
                to_enable.enable(extension);
            } else {
                to_disable.enable(extension);
            }
        }
        // Pandoc applies disables before enables so `+ext-ext` leaves `ext` enabled.
        extensions.0 = (extensions.0 & !to_disable.0) | to_enable.0;
        Ok(extensions)
    }
}

/// The extension changes of `+a-b`, in source order.
fn parse_changes(mut rest: &str) -> Vec<(bool, Text)> {
    let mut changes = Vec::new();
    while let Some(sign) = rest.chars().next() {
        let body = rest.get(sign.len_utf8()..).unwrap_or("");
        let end = body.find(['+', '-']).unwrap_or(body.len());
        let (raw, tail) = body.split_at_checked(end).unwrap_or((body, ""));
        let name = match raw {
            "lhs" => "literate_haskell",
            other => other,
        };
        changes.push((sign == '+', crate::shared::text_from(name)));
        rest = tail;
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_for_every_extension() {
        for (extension, name) in ALL_EXTENSIONS {
            assert_eq!(extension.name(), name);
            assert_eq!(Extension::from_name(name), Some(extension));
        }
        assert_eq!(Extension::from_name("nosuch"), None);
    }

    #[test]
    fn each_extension_has_its_own_bit() {
        let all = Extensions::from_list(&ALL_EXTENSIONS.map(|(extension, _)| extension));
        assert_eq!(all.iter().count(), ALL_EXTENSIONS.len());
        for (extension, _) in ALL_EXTENSIONS {
            let mut one = Extensions::empty();
            one.enable(extension);
            assert_eq!(one.iter().collect::<Vec<_>>(), [extension]);
            let mut rest = all;
            rest.disable(extension);
            assert!(!rest.contains(extension));
            assert_eq!(rest.iter().count(), ALL_EXTENSIONS.len() - 1);
        }
    }

    #[test]
    fn markdown_defaults_match_pandoc() {
        // `pandoc --list-extensions=markdown` marks smart with + and emoji with -.
        let defaults = default_extensions("markdown");
        assert!(defaults.contains(Extension::Smart));
        assert!(defaults.contains(Extension::PipeTables));
        assert!(!defaults.contains(Extension::Emoji));
        assert!(supported_extensions("markdown").contains(Extension::Emoji));
        assert!(default_extensions("nosuch").is_empty());
        assert!(supported_extensions("nosuch").is_empty());
    }

    #[test]
    fn a_script_name_keeps_its_case_and_its_dashes() {
        let parse = |spec: &str| {
            let spec = FormatSpec::parse(spec);
            (spec.name, spec.changes)
        };
        assert_eq!(parse("My-Writer.lua"), ("My-Writer.lua".into(), vec![]));
        assert_eq!(
            parse("my-writer.lua-smart+Foo"),
            (
                "my-writer.lua".into(),
                vec![(false, "smart".into()), (true, "Foo".into())]
            )
        );
        assert_eq!(parse("x+y.lua"), ("x+y.lua".into(), vec![]));
        assert_eq!(parse("d.lua+smart.lua"), ("d.lua+smart.lua".into(), vec![]));
        assert_eq!(
            parse("e-f.lua+"),
            ("e-f.lua".into(), vec![(true, "".into())])
        );
        // Pandoc: `Unknown output format 'NOEXT.LUA'`, `'A-B.C'`,
        // `'Foo.Bar'` and `'markdown+foo.bar'`.
        assert_eq!(
            parse("NOEXT.LUA+smart"),
            ("NOEXT.LUA".into(), vec![(true, "smart".into())])
        );
        assert_eq!(parse("A-B.C"), ("A-B.C".into(), vec![]));
        assert_eq!(
            parse("Foo.Bar+Smart"),
            ("Foo.Bar".into(), vec![(true, "Smart".into())])
        );
        assert_eq!(
            parse("markdown+foo.bar"),
            ("markdown+foo.bar".into(), vec![])
        );
        assert_eq!(parse("Foo/Bar"), ("foo/bar".into(), vec![]));
    }

    #[test]
    fn parses_a_format_with_extension_changes() {
        let spec = FormatSpec::parse("markdown+emoji-smart+east_asian_line_breaks");
        assert_eq!(spec.name, "markdown");
        assert_eq!(
            spec.changes,
            [
                (true, "emoji".into()),
                (false, "smart".into()),
                (true, "east_asian_line_breaks".into())
            ]
        );
        let extensions = spec.extensions().unwrap();
        assert!(extensions.contains(Extension::Emoji));
        assert!(!extensions.contains(Extension::Smart));
        assert!(extensions.contains(Extension::EastAsianLineBreaks));
        assert!(extensions.contains(Extension::PipeTables));

        let plain = FormatSpec::parse("html");
        assert_eq!(plain.name, "html");
        assert!(plain.changes.is_empty());

        // Pandoc accepts `-f MARKDOWN+SMART` and prints `Unknown input format 'nosuch'` for `-f NOSUCH`.
        let upper = FormatSpec::parse("MARKDOWN+Smart-EMOJI");
        assert_eq!(upper.name, "markdown");
        assert_eq!(
            upper.changes,
            [(true, "smart".into()), (false, "emoji".into())]
        );
    }

    #[test]
    fn enable_overrides_disable_as_in_pandoc() {
        // Pandoc collects disables and enables into sets and applies
        // disables before enables, so `+ext-ext` leaves `ext` enabled.
        let extensions = FormatSpec::parse("markdown-smart+smart")
            .extensions()
            .unwrap();
        assert!(extensions.contains(Extension::Smart));
        let extensions = FormatSpec::parse("markdown+smart-smart")
            .extensions()
            .unwrap();
        assert!(extensions.contains(Extension::Smart));
        let extensions = FormatSpec::parse("markdown+emoji-emoji")
            .extensions()
            .unwrap();
        assert!(extensions.contains(Extension::Emoji));
        let extensions = FormatSpec::parse("markdown-smart").extensions().unwrap();
        assert!(!extensions.contains(Extension::Smart));
    }

    #[test]
    fn lhs_is_the_builtin_alias_for_literate_haskell() {
        for format in [
            "latex",
            "beamer",
            "html",
            "rst",
            "markdown",
            "markdown_strict",
        ] {
            for suffix in ["+lhs", "+LHS", "+lhs-lhs", "+literate_haskell-lhs"] {
                let spec = FormatSpec::parse(&format!("{format}{suffix}"));
                assert!(
                    spec.extensions()
                        .unwrap()
                        .contains(Extension::LiterateHaskell),
                    "{spec:?}"
                );
            }
            let spec = FormatSpec::parse(&format!("{format}-lhs"));
            assert!(
                !spec
                    .extensions()
                    .unwrap()
                    .contains(Extension::LiterateHaskell),
                "{spec:?}"
            );
        }
        assert_eq!(
            FormatSpec::parse("gfm+lhs").extensions(),
            Err(Error::UnsupportedExtension {
                extension: "literate_haskell".into(),
                format: "gfm".into(),
            })
        );
    }

    #[test]
    fn rejects_an_extension_that_the_format_does_not_accept() {
        // Pandoc: `pandoc -f json+smart` and `pandoc -f markdown+nosuch` exit with 23.
        let error = FormatSpec::parse("json+smart").extensions().unwrap_err();
        assert_eq!(
            error,
            Error::UnsupportedExtension {
                extension: "smart".into(),
                format: "json".into()
            }
        );
        let error = FormatSpec::parse("markdown-nosuch")
            .extensions()
            .unwrap_err();
        assert_eq!(error.exit_code(), 23);
    }

    #[test]
    fn all_extensions_stay_the_pandoc_list() {
        assert_eq!(ALL_EXTENSIONS.len(), 90);
        for (extension, name) in ALL_EXTENSIONS {
            assert!(!extension.is_native_only(), "{name}");
            assert!(!name.starts_with("x_"), "{name}");
        }
        for entry in &FORMAT_EXTENSIONS {
            for extension in entry.supported {
                assert!(!extension.is_native_only(), "{}", entry.format);
            }
            assert_eq!(
                format_extensions(entry.format),
                Some((
                    Extensions::from_list(entry.default),
                    Extensions::from_list(entry.supported),
                )),
                "{}",
                entry.format
            );
        }
    }

    #[test]
    fn native_extensions_have_x_names_and_own_bits() {
        assert_eq!(NATIVE_EXTENSIONS.len(), 13);
        let names: Vec<&str> = NATIVE_EXTENSIONS.iter().map(|ext| ext.name()).collect();
        assert_eq!(
            names,
            [
                "x_alerts",
                "x_block_refs",
                "x_callouts",
                "x_charts",
                "x_criticmarkup",
                "x_crossref",
                "x_diagrams",
                "x_embeds",
                "x_hidden",
                "x_include",
                "x_mdx_safe",
                "x_notes",
                "x_tags",
            ]
        );
        let mut all = Extensions::from_list(&ALL_EXTENSIONS.map(|(extension, _)| extension));
        for extension in NATIVE_EXTENSIONS {
            assert!(extension.is_native_only());
            assert!(!all.contains(*extension));
            all.enable(*extension);
            assert_eq!(Extension::from_name(extension.name()), None);
            assert_eq!(
                Extension::from_name_with_mode(extension.name(), CompatMode::Pandoc),
                None
            );
            assert_eq!(
                Extension::from_name_with_mode(extension.name(), CompatMode::Native),
                Some(*extension)
            );
        }
        assert_eq!(all.iter().count(), 103);
        assert_eq!(
            Extension::from_name_with_mode("smart", CompatMode::Pandoc),
            Some(Extension::Smart)
        );
        assert_eq!(
            Extension::from_name_with_mode("smart", CompatMode::Native),
            Some(Extension::Smart)
        );
        assert_eq!(
            Extension::from_name_with_mode("x_nosuch", CompatMode::Native),
            None
        );
    }

    #[test]
    fn compat_mode_rejects_x_extensions_as_pandoc_does() {
        for spec in [
            "markdown+x_include",
            "markdown-x_callouts",
            "html+x_crossref",
        ] {
            let error = FormatSpec::parse(spec).extensions().unwrap_err();
            assert_eq!(error.exit_code(), 23, "{spec}");
            assert_eq!(
                FormatSpec::parse_with_mode(spec, CompatMode::Pandoc).unwrap_err(),
                error
            );
        }
        for format in ["markdown", "html", "docx", "nosuch"] {
            assert_eq!(
                supported_extensions_for_mode(format, CompatMode::Pandoc),
                supported_extensions(format)
            );
        }
    }

    #[test]
    fn native_mode_accepts_x_extensions() {
        let (spec, extensions) =
            FormatSpec::parse_with_mode("markdown+x_include+x_callouts-smart", CompatMode::Native)
                .unwrap();
        assert_eq!(spec.name, "markdown");
        assert!(extensions.contains(Extension::XInclude));
        assert!(extensions.contains(Extension::XCallouts));
        assert!(!extensions.contains(Extension::Smart));
        assert!(extensions.contains(Extension::PipeTables));
        assert_eq!(
            format!(
                "{:?}",
                Extensions::from_list(&[Extension::XTags, Extension::Emoji])
            ),
            r#"{"emoji", "x_tags"}"#
        );

        let markdown = supported_extensions_for_mode("gfm", CompatMode::Native);
        for ext in NATIVE_EXTENSIONS {
            assert_eq!(
                markdown.contains(*ext),
                !matches!(ext, Extension::XHidden | Extension::XNotes)
            );
        }
        let html = supported_extensions_for_mode("html", CompatMode::Native);
        assert!(html.contains(Extension::XCharts));
        assert!(html.contains(Extension::XCrossref));
        assert!(html.contains(Extension::XDiagrams));
        assert!(!html.contains(Extension::XInclude));
        let docx = supported_extensions_for_mode("docx", CompatMode::Native);
        assert!(docx.contains(Extension::XCriticmarkup));
        assert!(supported_extensions_for_mode("nosuch", CompatMode::Native).is_empty());

        let error = FormatSpec::parse("html+x_include")
            .extensions_with_mode(CompatMode::Native)
            .unwrap_err();
        assert_eq!(
            error,
            Error::UnsupportedExtension {
                extension: "x_include".into(),
                format: "html".into(),
            }
        );
        // Native mode keeps the Pandoc result for Pandoc names.
        assert_eq!(
            FormatSpec::parse("markdown+emoji-smart").extensions_with_mode(CompatMode::Native),
            FormatSpec::parse("markdown+emoji-smart").extensions()
        );
    }

    #[test]
    fn debug_lists_extension_names() {
        let set = Extensions::from_list(&[Extension::Smart, Extension::Emoji]);
        assert_eq!(format!("{set:?}"), r#"{"emoji", "smart"}"#);
        assert!(Extensions::empty().is_empty());
        assert!(!set.is_empty());
        let collected: Extensions = [Extension::Smart].into_iter().collect();
        assert!(collected.contains(Extension::Smart));
    }
}
