//! Resolve the font and the size that a reader shows for each paragraph and
//! table style, by the style hierarchy of ECMA-376 Part 1 section 17.7.2.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::process::{Command, Stdio};

use weavon_archive::xml::{XmlElement, XmlLimits, XmlOptions, parse};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_core::{CompatMode, Context, Output, ReaderOptions, WriterOptions, default_extensions};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

const SAMPLE: &str = r#"---
title: Title
subtitle: Subtitle
author: Author
date: 2026-12-09
abstract: Abstract text.
---

# One

## Two

### Three

#### Four

##### Five

###### Six

First paragraph.

Body text with a note.[^1]

[^1]: Note text.

    > Quote in a note.

- item one
- item two

> Block quote.

```
code
```

Term
:   Definition.

| Style | Points |
|-------|-------:|
| Body  | 11     |

: Table caption

![Figure caption](data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7)

::: {#refs .references .csl-bib-body}
::: {#ref-a .csl-entry}
Smith, J. 2020.
:::
:::
"#;

/// A value is `None` when no level of the hierarchy sets it. The standard
/// then lets the reader use any font and any size, and Word uses 10 points.
#[derive(Clone, Debug, Default, PartialEq)]
struct Shown {
    font: Option<String>,
    half_points: Option<u32>,
}

impl Shown {
    fn or(self, lower: &Shown) -> Shown {
        Shown {
            font: self.font.or_else(|| lower.font.clone()),
            half_points: self.half_points.or(lower.half_points),
        }
    }
}

struct Style {
    kind: String,
    own: Shown,
    based_on: Option<String>,
}

struct Package {
    styles: HashMap<String, Style>,
    doc_defaults: Shown,
    used: BTreeSet<String>,
}

fn element(bytes: &[u8]) -> XmlElement {
    parse(
        std::str::from_utf8(bytes).unwrap(),
        &XmlLimits::default(),
        XmlOptions::default(),
    )
    .unwrap()
    .root
}

fn descendants<'a>(element: &'a XmlElement, out: &mut Vec<&'a XmlElement>) {
    out.push(element);
    for child in element.elements() {
        descendants(child, out);
    }
}

/// A theme attribute names the major or the minor font of the theme, and it
/// replaces `w:ascii`.
fn run(rpr: Option<&XmlElement>, theme: &BTreeMap<&str, String>) -> Shown {
    let Some(rpr) = rpr else {
        return Shown::default();
    };
    let fonts = rpr.child(W, "rFonts");
    let font = match fonts.and_then(|fonts| fonts.attr(W, "asciiTheme")) {
        Some(name) if name.starts_with("major") => theme.get("major").cloned(),
        Some(_) => theme.get("minor").cloned(),
        None => fonts
            .and_then(|fonts| fonts.attr(W, "ascii"))
            .map(str::to_owned),
    };
    let half_points = rpr
        .child(W, "sz")
        .and_then(|size| size.attr(W, "val"))
        .and_then(|value| value.parse().ok());
    Shown { font, half_points }
}

fn package(docx: &[u8]) -> Package {
    let mut archive = Archive::open(docx, ArchiveLimits::default()).unwrap();
    let mut part = |name: &str| archive.read(name).unwrap();
    let theme_root = part("word/theme/theme1.xml").map(|bytes| element(&bytes));
    let mut theme = BTreeMap::new();
    if let Some(root) = &theme_root {
        let mut all = Vec::new();
        descendants(root, &mut all);
        for (kind, local) in [("major", "majorFont"), ("minor", "minorFont")] {
            let typeface = all
                .iter()
                .find(|element| element.name.local == local)
                .and_then(|font| font.child(A, "latin"))
                .and_then(|latin| latin.attr_unqualified("typeface"));
            if let Some(typeface) = typeface {
                theme.insert(kind, typeface.to_owned());
            }
        }
    }
    let root = element(&part("word/styles.xml").unwrap());
    let doc_defaults = run(
        root.child(W, "docDefaults")
            .and_then(|defaults| defaults.child(W, "rPrDefault"))
            .and_then(|default| default.child(W, "rPr")),
        &theme,
    );
    let styles = root
        .children_local("style")
        .filter_map(|style| {
            let id = style.attr(W, "styleId")?.to_owned();
            let definition = Style {
                kind: style.attr(W, "type").unwrap_or("paragraph").to_owned(),
                own: run(style.child(W, "rPr"), &theme),
                based_on: style
                    .child(W, "basedOn")
                    .and_then(|based_on| based_on.attr(W, "val"))
                    .map(str::to_owned),
            };
            Some((id, definition))
        })
        .collect();
    let mut used = BTreeSet::new();
    for name in ["word/document.xml", "word/footnotes.xml"] {
        let Some(bytes) = part(name) else { continue };
        let root = element(&bytes);
        let mut all = Vec::new();
        descendants(&root, &mut all);
        for element in all {
            if (element.name.local == "pStyle" || element.name.local == "tblStyle")
                && let Some(id) = element.attr(W, "val")
            {
                used.insert(id.to_owned());
            }
        }
    }
    Package {
        styles,
        doc_defaults,
        used,
    }
}

impl Package {
    /// The values of the style and of its `w:basedOn` chain. A parent that is
    /// missing or of another type ends the chain, as the standard says.
    fn chain(&self, id: &str) -> Shown {
        let mut shown = Shown::default();
        let mut seen = BTreeSet::new();
        let mut current = self.styles.get(id);
        let kind = current.map(|style| style.kind.as_str());
        while let Some(style) = current {
            if Some(style.kind.as_str()) != kind {
                break;
            }
            shown = shown.or(&style.own);
            current = style
                .based_on
                .as_deref()
                .filter(|parent| seen.insert(parent.to_owned()) && *parent != id)
                .and_then(|parent| self.styles.get(parent));
        }
        shown
    }

    fn shown(&self, id: &str) -> Shown {
        self.chain(id).or(&self.doc_defaults)
    }

    fn paragraph_and_table_styles(&self) -> BTreeSet<String> {
        self.styles
            .iter()
            .filter(|(_, style)| matches!(style.kind.as_str(), "paragraph" | "table"))
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn undefined(&self) -> Vec<&String> {
        self.used
            .iter()
            .filter(|id| !self.styles.contains_key(*id))
            .collect()
    }
}

fn weavon(mode: CompatMode) -> Vec<u8> {
    let mut context = Context::pure();
    context.set_compat_mode(mode);
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    options.standalone = true;
    let doc = weavon_markdown::read_markdown(SAMPLE, "", &options, &mut context).unwrap();
    let writer = weavon_docx::writer("docx").unwrap();
    let Output::Binary(bytes) = writer
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap()
    else {
        panic!("Expected DOCX bytes.");
    };
    bytes
}

fn oracle() -> Vec<u8> {
    let executable = std::env::var_os("WEAVON_ORACLE_PANDOC").expect("Set WEAVON_ORACLE_PANDOC.");
    let mut process = Command::new(executable)
        .args(["-f", "markdown", "-t", "docx", "-o", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(SAMPLE.as_bytes())
        .unwrap();
    let result = process.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}

/// In native mode, a style that sets no font or size shows those of the
/// native body text, the `Normal` style.
#[test]
fn native_styles_show_their_own_font_and_size_or_those_of_the_body_text() {
    let package = package(&weavon(CompatMode::Native));
    assert!(package.undefined().is_empty(), "{:?}", package.undefined());
    let body = &package.styles["Normal"].own;
    assert!(
        body.font.is_some() && body.half_points.is_some(),
        "{body:?}"
    );
    let mut differences = Vec::new();
    for id in package.paragraph_and_table_styles() {
        let expected = package.chain(&id).or(body);
        let shown = package.shown(&id);
        if shown != expected {
            differences.push(format!("{id}: expected {expected:?}, shown {shown:?}"));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
#[ignore = "needs WEAVON_ORACLE_PANDOC"]
fn compat_styles_show_the_font_and_size_of_the_oracle() {
    let actual = package(&weavon(CompatMode::Pandoc));
    let expected = package(&oracle());
    assert!(actual.undefined().is_empty(), "{:?}", actual.undefined());
    let mut ids = expected.paragraph_and_table_styles();
    ids.extend(actual.paragraph_and_table_styles());
    ids.extend(expected.used.iter().cloned());
    let mut differences = Vec::new();
    for id in &ids {
        if !actual.styles.contains_key(id) {
            differences.push(format!("{id}: not defined"));
            continue;
        }
        let (shown, oracle) = (actual.shown(id), expected.shown(id));
        if shown != oracle {
            differences.push(format!("{id}: Pandoc {oracle:?}, Weavon {shown:?}"));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
