//! Cold HTML post-processing helpers: `<main>` extraction and non-canonical tag
//! canonicalization.

use weavon_ast::slicing::SliceExt as _;

use weavon_ast::Block;
use weavon_ast::walk::{query_blocks, walk_blocks_mut};
use weavon_tagsoup::{CompactKind, CompactTokens};

/// The limit on the blocks of repeated main elements, for each block of the
/// document. The outermost main elements always stay.
const MAX_REPEATED_BLOCKS_PER_BLOCK: usize = 8;

/// Returns the main content of the document. When the tree has `Div`
/// elements with the role `main`, Pandoc keeps only them: the content of one
/// such element that has no identifier and no class, or the elements. An
/// element in another one comes in it and again after it.
pub fn main_content(mut blocks: Vec<Block>) -> Vec<Block> {
    let (mut count, mut total) = (0usize, 0usize);
    query_blocks(&blocks, |block| {
        count += usize::from(is_main(block));
        total += 1;
    });
    if count > 1 {
        let mut mains = Vec::new();
        let mut repeat_budget = total.saturating_mul(MAX_REPEATED_BLOCKS_PER_BLOCK);
        let mut left_in_outermost = 0usize;
        query_blocks(&blocks, |block| {
            let is_repeat = left_in_outermost > 0;
            left_in_outermost = left_in_outermost.saturating_sub(1);
            if !is_main(block) || is_repeat && repeat_budget == 0 {
                return;
            }
            let mut size = 0usize;
            query_blocks(block, |_| size += 1);
            if is_repeat {
                repeat_budget = repeat_budget.saturating_sub(size);
            } else {
                left_in_outermost = size.saturating_sub(1);
            }
            mains.push(block.clone());
        });
        return mains;
    }
    let mut main = None;
    walk_blocks_mut(&mut blocks, |block| {
        if is_main(block) {
            main = Some(std::mem::replace(block, Block::HorizontalRule));
        }
    });
    match main {
        Some(Block::Div(b)) if b.0.id.is_empty() && b.0.classes.is_empty() => b.1,
        Some(main) => vec![main],
        None => blocks,
    }
}

fn is_main(block: &Block) -> bool {
    matches!(block, Block::Div(b) if b.0.get("role") == Some("main"))
}

/// Makes the names of tags and attributes canonical, as Pandoc does: lower
/// case, a declaration name in upper case, and no namespace prefix on a tag.
pub fn canonicalize_compact(input: &str, tokens: &mut CompactTokens) {
    // The simple lower case of Unicode, as `toLower` of Haskell. U+0130 is
    // the one letter whose full lower case has two characters.
    let lower = |text: &str| -> String {
        text.chars()
            .map(|c| {
                let mut lowered = c.to_lowercase();
                match (lowered.next(), lowered.next()) {
                    (Some(single), None) => single,
                    _ if c == '\u{130}' => 'i',
                    _ => c,
                }
            })
            .collect()
    };
    let canonical = |text: &str| text.bytes().all(|b| b < 128 && !b.is_ascii_uppercase());
    let canonical_tag = |name: &str| {
        name.bytes()
            .all(|b| b < 128 && !b.is_ascii_uppercase() && b != b':')
    };
    let tok_len = tokens.tokens.len();
    for i in 0..tok_len {
        let tok = tokens.tokens.copy_at(i);
        match tok.kind() {
            CompactKind::Open => {
                let name = tokens.resolve(input, tok.text);
                if let Some(declaration) = name.strip_prefix('!') {
                    if !declaration
                        .bytes()
                        .all(|b| b.is_ascii() && !b.is_ascii_lowercase())
                    {
                        let upper = weavon_ast::join_text!("!", declaration.to_uppercase());
                        tokens.tokens[i].text = tokens.push_arena(&upper);
                    }
                } else {
                    if !canonical_tag(name) {
                        let lowered = lower(name);
                        let target = match lowered.rsplit_once(':') {
                            Some((_, local)) => local,
                            None => lowered.as_str(),
                        };
                        tokens.tokens[i].text = tokens.push_arena(target);
                    }
                    let range = tok.attr_range().as_range();
                    for j in range {
                        if let Some(attr) = tokens.attrs.get(j).copied() {
                            let key = tokens.resolve(input, attr.key);
                            if !canonical(key) {
                                let lowered = lower(key);
                                tokens.attrs[j].key = tokens.push_arena(&lowered);
                            }
                        }
                    }
                }
            }
            CompactKind::Close => {
                let name = tokens.resolve(input, tok.text);
                if !canonical_tag(name) {
                    let lowered = lower(name);
                    let target = match lowered.rsplit_once(':') {
                        Some((_, local)) => local,
                        None => lowered.as_str(),
                    };
                    tokens.tokens[i].text = tokens.push_arena(target);
                }
            }
            CompactKind::Text | CompactKind::Comment => {}
        }
    }
}
