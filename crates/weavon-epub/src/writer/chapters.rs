use std::collections::HashMap;

use crate::CrateResult as Result;
use weavon_archive::gather::{Gather as _, one};
use weavon_ast::slicing::EditExt as _;
use weavon_ast::walk::{query_blocks, walk_blocks_mut};
use weavon_ast::{Attr, Block, Inline, Text};
use weavon_core::WriterOptions;
use weavon_core::shared::{
    IdentifierSet, auto_identifier, chunks::rewrite_chunk_links, sections::make_sections, stringify,
};

use weavon_html::epub_identifier;

use super::metadata::Form;
use super::page::identifier;
use crate::tree;

pub(super) struct Chapter {
    pub blocks: Vec<Block>,
    pub matter: &'static str,
}

pub(super) struct Heading {
    pub level: i64,
    pub label: String,
    pub inlines: Vec<Inline>,
    pub number: Option<String>,
    pub href: String,
}

pub(super) fn name(index: usize) -> String {
    let mut out = String::from("ch");
    weavon_data::push_u64_padded(&mut out, (index + 1) as u64, 3);
    out.push_str(".xhtml");
    out
}

/// Splits the blocks into chapters at the headings of the split level.
/// When the blocks do not start with such a heading, compat mode inserts a
/// heading with the title, as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> does. Native mode starts the first
/// chapter with the blocks as they are and lists it with the title.
#[inline(never)]
pub(super) fn split(
    blocks: Vec<Block>,
    title: &[Inline],
    options: &WriterOptions,
    max_depth: usize,
    form: Form,
) -> Result<(Vec<Chapter>, Vec<Heading>)> {
    // A section `Div` takes the identifier of its heading.
    let mut identifiers = IdentifierSet::new();
    query_blocks(&blocks, |block| {
        if let Block::Header(b) = block
            && !b.1.id.is_empty()
        {
            identifiers.register(&b.1.id);
        }
    });
    let sections = make_sections(blocks, options.number_sections, None, max_depth)?;
    tree::inspect(&sections, None, max_depth)?;
    let split_level = options.split_level.clamp(1, 6);
    let mut blocks = Vec::new();
    flatten(sections, split_level, &mut blocks);
    let has_divs = blocks
        .iter()
        .any(|block| matches!(block, Block::Div(..)) && heading_of(block).is_some());
    if has_divs {
        set_div_heading_ids(&mut blocks, "", IN_DIV);
    }
    let mut complete = true;
    query_blocks(&blocks, |block| {
        if let Block::Header(b) = block {
            complete &= !b.1.id.is_empty();
        }
    });
    if !complete {
        walk_blocks_mut(&mut blocks, |block| {
            if let Block::Header(b) = block
                && b.1.id.is_empty()
            {
                b.1.id = identifiers.unique(&auto_identifier(&b.2, options.extensions));
            }
        });
    }
    if has_divs {
        set_div_heading_ids(&mut blocks, IN_DIV, "");
    }
    // Pandoc adds the identifier prefix to an identifier, but not to a link
    // to the identifier. The links of a native book work.
    let link_prefix = if form.native {
        options.identifier_prefix.as_str()
    } else {
        ""
    };
    let link_identifier = |id: &str| {
        let id = epub_identifier(link_prefix, id);
        if form.native {
            identifier(&id, form.modern)
        } else {
            id
        }
    };
    let starts_chapter =
        |block: &Block| heading_of(block).is_some_and(|(level, ..)| *level <= split_level);
    let mut chapters = Vec::new();
    let mut headings = Vec::new();
    if !blocks.first().is_some_and(starts_chapter) {
        if form.native {
            chapters.push(Chapter {
                blocks: Vec::new(),
                matter: "bodymatter",
            });
            if options.toc_depth >= 1 {
                headings.push(Heading {
                    level: 1,
                    label: stringify(title).into_string(),
                    inlines: title.to_vec(),
                    number: None,
                    href: weavon_data::concat2("text/", &name(0)),
                });
            }
        } else {
            let attr = Attr::new(
                identifiers.unique(&auto_identifier(title, options.extensions)),
                one(weavon_core::shared::text_from("unnumbered")),
                Vec::new(),
            );
            blocks.insert_at(0, Block::header(1, attr, title.to_vec()));
        }
    }
    // A link to a repeated identifier goes to its first chapter in Pandoc.
    let mut chapter_of = HashMap::new();
    // Pandoc gives the blocks after a section `Div` their own chapter.
    let mut after_div = false;
    for block in blocks {
        let is_div = matches!(block, Block::Div(..)) && heading_of(&block).is_some();
        if let Some((_, attr, _)) = heading_of(&block).filter(|_| starts_chapter(&block)) {
            chapters.push(Chapter {
                blocks: Vec::new(),
                matter: matter(attr),
            });
        } else if after_div && !form.native {
            chapters.push(Chapter {
                blocks: Vec::new(),
                matter: "bodymatter",
            });
        }
        after_div = is_div && starts_chapter(&block);
        let index = chapters.len().saturating_sub(1);
        each_heading(&block, &mut |level, attr, id, text| {
            if level > options.toc_depth || attr.has_class("unlisted") {
                return;
            }
            let index = if form.native {
                index
            } else {
                *chapter_of.entry(id.clone()).or_insert(index)
            };
            headings.push(Heading {
                level,
                label: stringify(text).into_string(),
                inlines: text.to_vec(),
                number: options
                    .number_sections
                    .then(|| attr.get("number").map(str::to_owned))
                    .flatten(),
                href: weavon_data::concat4("text/", &name(index), "#", &link_identifier(id)),
            });
        });
        if let Some(chapter) = chapters.last_mut() {
            chapter.blocks.push(block);
        }
    }
    let paths: Vec<_> = (0..chapters.len()).map(name).gather();
    rewrite_chunk_links(
        paths
            .iter()
            .zip(&mut chapters)
            .map(|(path, chapter)| (path.as_str(), &mut chapter.blocks)),
        |id| weavon_core::shared::text_owned(epub_identifier(link_prefix, id)),
    );
    Ok((chapters, headings))
}

pub(super) fn has_bibliography(blocks: &Vec<Block>) -> bool {
    let mut found = false;
    query_blocks(blocks, |block| {
        found |= matches!(block, Block::Div(div)
            if div.0.id == "refs" || div.0.has_class("csl-bib-body"));
    });
    found
}

/// Marks a heading without an identifier in a section `Div` that has one.
const IN_DIV: &str = "\0";

fn set_div_heading_ids(blocks: &mut Vec<Block>, from: &str, to: &str) {
    walk_blocks_mut(blocks, |block| {
        if let Block::Div(div) = block
            && is_section(&div.0)
            && !div.0.id.is_empty()
            && let Some(Block::Header(heading)) = div.1.first_mut()
            && heading.1.id == from
        {
            heading.1.id = weavon_core::shared::text_from(to);
        }
    });
}

/// Returns the heading that `block` is, or the heading of a section `Div`.
fn heading_of(block: &Block) -> Option<&(i64, Attr, Vec<Inline>)> {
    let block = match block {
        Block::Div(div) if is_section(&div.0) => div.1.first()?,
        block => block,
    };
    match block {
        Block::Header(heading) => Some(heading),
        _ => None,
    }
}

fn is_section(attr: &Attr) -> bool {
    attr.classes.first().is_some_and(|class| class == "section")
}

/// Calls `visit` with each heading of `block` that makes a section.
fn each_heading(block: &Block, visit: &mut impl FnMut(i64, &Attr, &Text, &[Inline])) {
    let Some((level, attr, text)) = heading_of(block) else {
        return;
    };
    if let Block::Div(div) = block {
        let id = if div.0.id.is_empty() {
            &attr.id
        } else {
            &div.0.id
        };
        visit(*level, &div.0, id, text);
        for block in div.1.iter().skip(1) {
            each_heading(block, visit);
        }
    } else {
        visit(*level, attr, &attr.id, text);
    }
}

/// Replaces the sections by their headings and blocks. A section that comes
/// from a `Div` with its own classes or attributes, or that other blocks follow,
/// stays a `Div` up to the first chapter in it.
fn flatten(sections: Vec<Block>, split_level: i64, output: &mut Vec<Block>) {
    let mut sections = sections.into_iter().peekable();
    while let Some(section) = sections.next() {
        let last = sections
            .peek()
            .is_none_or(|next| heading_of(next).is_some());
        match section {
            Block::Div(b) if is_section(&b.0) && matches!(b.1.first(), Some(Block::Header(..))) => {
                let (attr, items) = *b;
                let mut items = items.into_iter();
                let Some(Block::Header(b)) = items.next() else {
                    continue;
                };
                let (level, mut heading, text) = *b;
                if last
                    && (heading.id.is_empty() || heading.id == attr.id)
                    && attr.classes.iter().skip(1).eq(&heading.classes)
                    && attr.attributes == heading.attributes
                {
                    if heading.id.is_empty() {
                        heading.id = attr.id;
                    }
                    output.push(Block::header(level, heading, text));
                    flatten(items.gather(), split_level, output);
                    continue;
                }
                let mut blocks = one(Block::header(level, heading, text));
                let mut rest = Vec::new();
                for block in items {
                    if rest.is_empty()
                        && heading_of(&block).is_none_or(|(level, ..)| *level > split_level)
                    {
                        blocks.push(block);
                    } else {
                        rest.push(block);
                    }
                }
                output.push(Block::div(attr, blocks));
                flatten(rest, split_level, output);
            }
            other => output.push(other),
        }
    }
}

fn matter(attr: &Attr) -> &'static str {
    let mut types = attr.get("epub:type").unwrap_or_default().split_whitespace();
    for kind in &mut types {
        weavon_ast::match_name! { kind,
            "prologue" | "foreword" | "preface" | "dedication" | "acknowledgments"
            | "titlepage" | "toc" | "introduction" | "halftitlepage" | "copyright-page" => {
                return "frontmatter";
            },
            "appendix" | "afterword" | "bibliography" | "colophon" | "epilogue" | "glossary"
            | "index" => return "backmatter",
            _ => {}
        }
    }
    "bodymatter"
}
