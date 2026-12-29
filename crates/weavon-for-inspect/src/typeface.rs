//! Names of typefaces, their families and their classes.

const WEIGHTS: &[&str] = &[
    "thin",
    "hairline",
    "extralight",
    "ultralight",
    "light",
    "semilight",
    "demilight",
    "regular",
    "normal",
    "book",
    "medium",
    "semibold",
    "demibold",
    "demi",
    "bold",
    "extrabold",
    "ultrabold",
    "heavy",
    "black",
];
/// Words that belong to the next word, for example `Semi Bold`.
const WEIGHT_PREFIXES: &[&str] = &["semi", "demi", "extra", "ultra"];
const SLANTS: &[&str] = &["italic", "oblique", "ital", "it"];

/// The family of a typeface name in a DOCX file.
///
/// Word lists each weight past bold as its own typeface, so `Aptos SemiBold` is the family
/// `Aptos`. A word such as `Narrow`, `Display` or `Mono` names a different design and stays. A
/// weight after a hyphen is a part of the family name, for example `HYSinMyeongJo-Medium`.
pub(crate) fn family(typeface: &str) -> String {
    let mut words: Vec<&str> = typeface.split_whitespace().collect();
    let has = |list: &[&str], word: &str| list.contains(&word.to_ascii_lowercase().as_str());
    while words.len() > 1
        && words
            .last()
            .is_some_and(|word| has(WEIGHTS, word) || has(SLANTS, word))
    {
        words.pop();
        if words.len() > 1 && words.last().is_some_and(|word| has(WEIGHT_PREFIXES, word)) {
            words.pop();
        }
    }
    words.join(" ")
}

/// The family of a PostScript font name, for example `Times New Roman` for
/// `TimesNewRomanPS-BoldMT`.
pub(crate) fn postscript_family(name: &str) -> String {
    let base = match name.split_once(['-', ',']) {
        Some((base, style)) if is_style(style) => base,
        _ => name,
    };
    let base = ["PSMT", "PS", "MT"]
        .iter()
        .find_map(|suffix| base.strip_suffix(suffix))
        .filter(|base| !base.is_empty())
        .unwrap_or(base);
    let known = base.to_ascii_lowercase();
    if FUSED.iter().any(|fused| known.starts_with(fused)) {
        return base.to_owned();
    }
    let mut spaced = String::with_capacity(base.len() + 4);
    let mut previous = ' ';
    let mut chars = base.chars().peekable();
    while let Some(c) = chars.next() {
        let starts_word = c.is_uppercase() && chars.peek().is_some_and(|next| next.is_lowercase());
        if starts_word && previous.is_lowercase() {
            spaced.push(' ');
        }
        spaced.push(c);
        previous = c;
    }
    family(&spaced)
}

pub(crate) fn without_subset_prefix(name: &str) -> (&str, bool) {
    match name.split_once('+') {
        Some((prefix, rest))
            if prefix.len() == 6 && prefix.bytes().all(|byte| byte.is_ascii_uppercase()) =>
        {
            (rest, true)
        }
        _ => (name, false),
    }
}

/// Family names in one word that have a capital inside.
const FUSED: &[&str] = &[
    "mingliu",
    "pmingliu",
    "simsun",
    "nsimsun",
    "simhei",
    "dengxian",
    "kaiti",
    "fangsong",
    "stixgeneral",
    "dejavu",
    "mathjax",
];

fn is_style(style: &str) -> bool {
    let style = style.to_ascii_lowercase();
    let style = style.trim_end_matches("mt").trim_end_matches("ps");
    let mut rest = style;
    while !rest.is_empty() {
        let Some(next) = WEIGHTS
            .iter()
            .chain(WEIGHT_PREFIXES)
            .chain(SLANTS)
            .chain(&["roman", "-", " "])
            .find_map(|word| rest.strip_prefix(word))
        else {
            return false;
        };
        rest = next;
    }
    true
}

/// Whether the letters of a well-known family have serifs.
pub(crate) fn is_serif(family: &str) -> Option<bool> {
    let name = letters(family);
    if is_listed(SANS, &name) {
        Some(false)
    } else if is_listed(SERIF, &name) {
        Some(true)
    } else {
        None
    }
}

/// Whether each character of a well-known family has the same width.
pub(crate) fn is_monospaced(family: &str) -> Option<bool> {
    let name = letters(family);
    if is_listed(MONOSPACED, &name) || name.contains("mono") {
        Some(true)
    } else {
        is_serif(family).map(|_| false)
    }
}

fn letters(family: &str) -> String {
    family
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_listed(families: &[&str], name: &str) -> bool {
    families.iter().any(|known| name.starts_with(known))
}

const MONOSPACED: &[&str] = &[
    "courier",
    "consolas",
    "cousine",
    "menlo",
    "monaco",
    "lucidaconsole",
    "lucidasanstypewriter",
    "inconsolata",
    "sourcecode",
    "cascadiacode",
    "firacode",
    "andale",
    "lettergothic",
    "cmtt",
    "texgyrecursor",
    "ocrb",
    "pragmata",
];

const SERIF: &[&str] = &[
    "times",
    "tinos",
    "liberationserif",
    "georgia",
    "garamond",
    "ebgaramond",
    "cambria",
    "caladea",
    "bookantiqua",
    "palatino",
    "bookman",
    "century",
    "newcentury",
    "charter",
    "baskerville",
    "constantia",
    "couriernew",
    "courier",
    "notoserif",
    "sourceserif",
    "lmroman",
    "cmr",
    "cmbx",
    "cmti",
    "sfrm",
    "texgyretermes",
    "texgyrepagella",
    "texgyreschola",
    "stix",
    "minion",
    "dejavuserif",
    "libertinus",
    "linuxlibertine",
    "equity",
    "ptserif",
];
const SANS: &[&str] = &[
    "arial",
    "arimo",
    "helvetica",
    "liberationsans",
    "calibri",
    "carlito",
    "aptos",
    "verdana",
    "tahoma",
    "trebuchet",
    "segoe",
    "centurygothic",
    "gillsans",
    "futura",
    "franklingothic",
    "lucidasans",
    "notosans",
    "opensans",
    "roboto",
    "lato",
    "sourcesans",
    "ptsans",
    "dejavusans",
    "lmsans",
    "cmss",
    "texgyreheros",
    "candara",
    "corbel",
    "bierstadt",
    "inter",
    "consolas",
    "cousine",
    "menlo",
    "monaco",
    "lucidaconsole",
    "liberationmono",
    "inconsolata",
    "sourcecode",
    "cascadia",
    "firacode",
    "jetbrainsmono",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_weight_is_not_part_of_a_docx_family() {
        for (name, expected) in [
            ("Aptos SemiBold", "Aptos"),
            ("Aptos Semi Bold", "Aptos"),
            ("Aptos ExtraBold Italic", "Aptos"),
            ("Aptos Display", "Aptos Display"),
            ("Aptos Narrow", "Aptos Narrow"),
            ("Calibri Light", "Calibri"),
            ("Arial Rounded MT Bold", "Arial Rounded MT"),
            ("HYSinMyeongJo-Medium", "HYSinMyeongJo-Medium"),
            ("Times New Roman", "Times New Roman"),
            ("Consolas", "Consolas"),
            ("Black", "Black"),
        ] {
            assert_eq!(family(name), expected);
        }
    }

    #[test]
    fn a_postscript_name_gives_the_family() {
        for (name, expected) in [
            ("TimesNewRomanPS-BoldMT", "Times New Roman"),
            ("TimesNewRomanPSMT", "Times New Roman"),
            ("ArialMT", "Arial"),
            ("Arial-BoldItalicMT", "Arial"),
            ("Arial,Bold", "Arial"),
            ("CourierNewPS-BoldItalicMT", "Courier New"),
            ("Cousine-Regular", "Cousine"),
            ("Aptos-SemiBold", "Aptos"),
            ("Times-Roman", "Times"),
            ("SimSun", "SimSun"),
            ("PMingLiU-ExtB", "PMingLiU-ExtB"),
            ("CMR10", "CMR10"),
        ] {
            assert_eq!(postscript_family(name), expected);
        }
    }

    #[test]
    fn a_known_family_has_a_class() {
        assert_eq!(is_serif("Times New Roman"), Some(true));
        assert_eq!(is_serif("Century Gothic"), Some(false));
        assert_eq!(is_serif("Century Schoolbook"), Some(true));
        assert_eq!(is_serif("A New Design"), None);
        assert_eq!(is_monospaced("Courier New"), Some(true));
        assert_eq!(is_monospaced("DejaVu Sans Mono"), Some(true));
        assert_eq!(is_monospaced("Times New Roman"), Some(false));
        assert_eq!(is_monospaced("A New Design"), None);
    }

    #[test]
    fn a_subset_prefix_has_six_capitals() {
        assert_eq!(without_subset_prefix("ABCDEF+Arimo"), ("Arimo", true));
        assert_eq!(without_subset_prefix("ABC+Arimo"), ("ABC+Arimo", false));
        assert_eq!(without_subset_prefix("Arimo"), ("Arimo", false));
    }
}
