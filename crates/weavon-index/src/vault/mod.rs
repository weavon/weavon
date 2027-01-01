//! A search vault: static HTML, JavaScript and JSON files that search a
//! corpus in a browser with no server and no network.

#[cfg(test)]
mod pages;

use std::collections::HashMap;
use std::sync::OnceLock;

use weavon_ast::SortCold as _;
use weavon_ast::json::JsonWriter;

use crate::analyze::{CharClass, char_class};
use crate::document::BlockKind;
use crate::error::IndexError;
use crate::fold::fold;
use crate::index::{CorpusIndex, DocumentInfo};
use crate::limits::Interrupt;

static ASSETS_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vault.lzma"));
static ASSETS: OnceLock<String> = OnceLock::new();
fn page_policy() -> &'static str {
    cold!("default-src 'none'; style-src 'unsafe-inline'")
}
fn search_policy() -> &'static str {
    cold!("default-src 'none'; script-src 'self' file:; style-src 'unsafe-inline'")
}
const MAX_TOKEN_BYTES: usize = 64;
const MAX_BLOCKS_PER_POSTING: usize = 8;
const LEAD_CHARS: usize = 200;
const FNV_OFFSET_BASIS: u32 = 0x811C_9DC5;
const FNV_PRIME: u32 = 0x0100_0193;

/// The settings of [`Vault::build`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultOptions {
    /// The title of the search page.
    pub title: String,
    /// The number of terms in each shard of the inverted index. The browser
    /// loads only the shards of the query terms.
    pub terms_per_shard: usize,
}

impl Default for VaultOptions {
    fn default() -> Self {
        VaultOptions {
            title: "Search".to_owned(),
            terms_per_shard: 2048,
        }
    }
}

/// One file of a vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultFile {
    /// The path in the vault folder, with `/` between its parts.
    pub path: String,
    /// The content.
    pub bytes: Vec<u8>,
}

/// The files of an offline search vault of a corpus.
///
/// - `index.html` is the search page. It reads the query from its form or
///   from `?q=` in its address.
/// - `vault.js` folds and splits the query as the vault does, finds the
///   shard of each term with the FNV-1a hash, and ranks the documents that
///   hold each term by TF-IDF.
/// - `data/meta.js` lists the documents, and the folding and the character
///   class of each character of the corpus that is not ASCII, so the
///   script splits a query of corpus text as the builder does.
/// - `data/s/NNNN.js` are the shards of the inverted index.
/// - `docs/NNNNN.html` are the document pages, with an anchor `kN` for
///   block `N`, and no script.
///
/// No file loads anything from the network. Each text of the corpus is
/// escaped for HTML in the pages, and in the data files `<`, `>`, `&`,
/// U+2028 and U+2029 are escaped too. The script writes text to the page
/// with `textContent` only.
///
/// ```
/// use weavon_index::{IndexBuilder, IndexConfig, Interrupt, Vault, VaultOptions};
///
/// let index = IndexBuilder::new(IndexConfig::default()).build(&Interrupt::none())?;
/// let vault = Vault::build(&index, &VaultOptions::default(), &Interrupt::none())?;
/// let paths: Vec<&str> = vault.files.iter().map(|file| file.path.as_str()).collect();
/// assert_eq!(paths, ["index.html", "vault.js", "data/meta.js", "data/s/0000.js"]);
/// # Ok::<(), weavon_index::IndexError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vault {
    /// The files, in a fixed order.
    pub files: Vec<VaultFile>,
}

struct Posting {
    document: u32,
    count: u32,
    blocks: Vec<u32>,
}

struct NonAsciiSet(Vec<u64>);

impl NonAsciiSet {
    fn new() -> Self {
        NonAsciiSet(Vec::new())
    }

    fn add(&mut self, text: &str) {
        for c in text.chars() {
            if !c.is_ascii() {
                let word = c as usize / 64;
                if word >= self.0.len() {
                    self.0.resize(word + 1, 0);
                }
                self.0[word] |= 1 << (c as u32 % 64);
            }
        }
    }

    fn iter(&self) -> impl Iterator<Item = char> + '_ {
        (0u32..).step_by(64).zip(&self.0).flat_map(|(base, &word)| {
            let mut left = word;
            std::iter::from_fn(move || {
                while left != 0 {
                    let bit = left.trailing_zeros();
                    left &= left - 1;
                    if let Some(c) = char::from_u32(base + bit) {
                        return Some(c);
                    }
                }
                None
            })
        })
    }
}

impl Vault {
    /// Builds the vault of the documents of `index`.
    ///
    /// # Errors
    ///
    /// [`IndexError::Cancelled`] or [`IndexError::Timeout`] from `interrupt`.
    pub fn build(
        index: &CorpusIndex,
        options: &VaultOptions,
        interrupt: &Interrupt,
    ) -> Result<Self, IndexError> {
        let mut postings: Vec<(String, Vec<Posting>)> = Vec::new();
        let mut places: HashMap<String, usize> = HashMap::new();
        let [mut raw_chars, mut folded_chars] = [NonAsciiSet::new(), NonAsciiSet::new()];
        let mut files = Vec::new();
        let mut documents = Vec::new();
        for (number, info) in (0u32..).zip(index.documents()) {
            interrupt.poll()?;
            let mut add = |block: u32, part: &str| {
                raw_chars.add(part);
                let folded = fold(part);
                folded_chars.add(&folded);
                for term in terms(&folded) {
                    let place = match places.get(&term) {
                        Some(&place) => place,
                        None => {
                            places.insert(term.clone(), postings.len());
                            postings.push((term, Vec::new()));
                            postings.len() - 1
                        }
                    };
                    let documents = &mut postings[place].1;
                    if documents.last().is_none_or(|last| last.document != number) {
                        documents.push(Posting {
                            document: number,
                            count: 0,
                            blocks: Vec::new(),
                        });
                    }
                    let Some(posting) = documents.last_mut() else {
                        continue;
                    };
                    posting.count = posting.count.saturating_add(1);
                    if posting.blocks.last() != Some(&block)
                        && posting.blocks.len() < MAX_BLOCKS_PER_POSTING
                    {
                        posting.blocks.push(block);
                    }
                }
            };
            add(0, info.title());
            for (block, (_, _, text, _)) in (1u32..).zip(info.blocks()) {
                add(block, text);
            }
            files.push(VaultFile {
                path: page_path(number),
                bytes: page(&options.title, info).into_bytes(),
            });
            documents.push((info.path().to_owned(), info.title().to_owned(), lead(info)));
        }
        let shard_count = postings
            .len()
            .div_ceil(options.terms_per_shard.max(1))
            .max(1);
        postings.sort_cold_by(|a, b| a.0.cmp(&b.0));
        let mut shards: Vec<Vec<&(String, Vec<Posting>)>> = vec![Vec::new(); shard_count];
        for entry in &postings {
            shards[shard_of(&entry.0, shard_count)].push(entry);
        }
        let mut out = vec![
            VaultFile {
                path: "index.html".to_owned(),
                bytes: search_page(&options.title).into_bytes(),
            },
            VaultFile {
                path: "vault.js".to_owned(),
                bytes: asset(Asset::Script).as_bytes().to_vec(),
            },
            VaultFile {
                path: "data/meta.js".to_owned(),
                bytes: meta(shard_count, &documents, &raw_chars, &folded_chars).into_bytes(),
            },
        ];
        for (number, terms) in shards.iter().enumerate() {
            interrupt.poll()?;
            let mut path = String::from("data/s/");
            weavon_data::push_u64_padded(&mut path, number as u64, 4);
            path.push_str(".js");
            out.push(VaultFile {
                path,
                bytes: shard(number, terms).into_bytes(),
            });
        }
        out.extend(files);
        Ok(Vault { files: out })
    }
}

fn terms(folded: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut run: Vec<char> = Vec::new();
    let flush_word = |word: &mut String, out: &mut Vec<String>| {
        if !word.is_empty() && word.len() <= MAX_TOKEN_BYTES {
            out.push(std::mem::take(word));
        }
        word.clear();
    };
    let flush_run = |run: &mut Vec<char>, out: &mut Vec<String>| {
        out.extend(run.iter().map(char::to_string));
        out.extend(run.windows(2).map(|pair| pair.iter().collect::<String>()));
        run.clear();
    };
    for c in folded.chars() {
        match char_class(c) {
            CharClass::Word => {
                flush_run(&mut run, &mut out);
                word.push(c);
            }
            CharClass::Mark => {
                if !word.is_empty() {
                    word.push(c);
                }
            }
            CharClass::Cjk => {
                flush_word(&mut word, &mut out);
                run.push(c);
            }
            CharClass::Gap => {
                flush_word(&mut word, &mut out);
                flush_run(&mut run, &mut out);
            }
        }
    }
    flush_word(&mut word, &mut out);
    flush_run(&mut run, &mut out);
    out
}

fn shard_of(term: &str, shard_count: usize) -> usize {
    let mut hash = FNV_OFFSET_BASIS;
    for &byte in term.as_bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash as usize % shard_count
}

fn page_path(number: u32) -> String {
    let mut out = String::from("docs/");
    weavon_data::push_u64_padded(&mut out, u64::from(number) + 1, 5);
    out.push_str(".html");
    out
}

fn lead(info: DocumentInfo<'_>) -> String {
    let body = info
        .blocks()
        .find(|(kind, _, _, _)| *kind == BlockKind::Body)
        .map_or("", |(_, _, text, _)| text);
    body.chars().take(LEAD_CHARS).collect()
}

fn push_html(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

fn html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    push_html(&mut out, text);
    out
}

/// Makes JSON safe to place in a script file or in HTML. These characters
/// can only be in strings, so their escapes keep the same value.
fn push_hardened(out: &mut String, json: &str) {
    for c in json.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
fn harden(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    push_hardened(&mut out, json);
    out
}

enum Asset {
    Script,
    Head,
    Search,
}

fn asset(asset: Asset) -> &'static str {
    let texts = weavon_data::lzma_str_once(&ASSETS, ASSETS_BLOB, usize::MAX);
    texts.split('\0').nth(asset as usize).unwrap_or_default()
}

fn head(title: &str, policy: &str) -> String {
    asset(Asset::Head)
        .replace("{policy}", policy)
        .replace("{title}", &html(title))
}

fn search_page(title: &str) -> String {
    head(title, search_policy()) + &asset(Asset::Search).replace("{title}", &html(title))
}

fn page(vault_title: &str, info: DocumentInfo<'_>) -> String {
    let path = info.path();
    let title = if info.title().is_empty() {
        path
    } else {
        info.title()
    };
    let mut out = head(title, page_policy());
    out.push_str("<body>\n<main>\n<p><a href=\"../index.html\">");
    push_html(&mut out, vault_title);
    out.push_str("</a></p>\n<section id=\"k0\"><h1>");
    push_html(&mut out, title);
    out.push_str("</h1><p class=\"path\">");
    push_html(&mut out, path);
    out.push_str("</p></section>\n");
    for (number, (kind, _, text, _)) in (1u32..).zip(info.blocks()) {
        let tag = if kind == BlockKind::Heading {
            "h2"
        } else {
            "p"
        };
        out.push_str("<section id=\"k");
        weavon_data::push_u64(&mut out, u64::from(number));
        weavon_data::push_slices(&mut out, &["\"><", tag, ">"]);
        push_html(&mut out, text);
        weavon_data::push_slices(&mut out, &["</", tag, "></section>\n"]);
    }
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

fn meta(
    shard_count: usize,
    documents: &[(String, String, String)],
    raw_chars: &NonAsciiSet,
    folded_chars: &NonAsciiSet,
) -> String {
    let mut out = JsonWriter::new();
    out.object(|out| {
        out.field_u64("version", 1);
        out.field_usize("shards", shard_count);
        out.field_usize("maxTokenBytes", MAX_TOKEN_BYTES);
        out.field("fold", |out| {
            out.object(|out| {
                let mut buf = [0u8; 4];
                for c in raw_chars.iter() {
                    let key = c.encode_utf8(&mut buf);
                    out.field_str(key, &fold(key));
                }
            });
        });
        out.field("classes", |out| {
            out.object(|out| {
                let mut buf = [0u8; 4];
                for c in folded_chars.iter() {
                    let class = match char_class(c) {
                        CharClass::Word => "w",
                        CharClass::Mark => "m",
                        CharClass::Cjk => "c",
                        CharClass::Gap => "g",
                    };
                    out.field_str(c.encode_utf8(&mut buf), class);
                }
            });
        });
        out.field("docs", |out| {
            out.array(|out| {
                for (number, (path, title, lead)) in (0u32..).zip(documents) {
                    out.item(|out| {
                        out.object(|out| {
                            out.field_str("path", path);
                            out.field_str("title", title);
                            out.field_str("page", &page_path(number));
                            out.field_str("lead", lead);
                        });
                    });
                }
            });
        });
    });
    let mut js = String::from("window.WEAVON_VAULT_META = ");
    push_hardened(&mut js, out.as_str());
    js.push_str(";\n");
    js
}

fn shard(number: usize, terms: &[&(String, Vec<Posting>)]) -> String {
    let mut out = JsonWriter::new();
    out.object(|out| {
        for (term, documents) in terms {
            out.field(term, |out| {
                out.array(|out| {
                    for posting in documents {
                        out.item(|out| {
                            out.array(|out| {
                                numbers(out, &[posting.document, posting.count]);
                                out.item(|out| {
                                    out.array(|out| numbers(out, &posting.blocks));
                                });
                            });
                        });
                    }
                });
            });
        }
    });
    let mut js = String::from("WEAVON_VAULT_SHARD(");
    weavon_data::push_usize(&mut js, number);
    js.push_str(", ");
    push_hardened(&mut js, out.as_str());
    js.push_str(");\n");
    js
}

fn numbers(out: &mut JsonWriter, values: &[u32]) {
    for &value in values {
        out.item_u64(value.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_asset_is_its_source_file() {
        assert_eq!(asset(Asset::Script), include_str!("vault.js"));
        assert_eq!(asset(Asset::Head), pages::HEAD);
        assert_eq!(asset(Asset::Search), pages::SEARCH);
    }

    #[test]
    fn terms_split_words_and_cjk_runs() {
        assert_eq!(
            terms("payment terms, net-30"),
            ["payment", "terms", "net", "30"]
        );
        assert_eq!(
            terms("合同期限"),
            ["合", "同", "期", "限", "合同", "同期", "期限"]
        );
        assert_eq!(terms("e\u{301}te"), ["e\u{301}te"]);
        assert!(terms(&"a".repeat(65)).is_empty());
    }

    #[test]
    fn shards_use_fnv_1a() {
        assert_eq!(shard_of("", 1 << 31), FNV_OFFSET_BASIS as usize % (1 << 31));
        assert_eq!(shard_of("a", usize::MAX), 0xE40C_292C);
    }

    #[test]
    fn escapes_cover_html_and_script_text() {
        assert_eq!(
            html("<a href='x'>&\"</a>"),
            "&lt;a href=&#39;x&#39;&gt;&amp;&quot;&lt;/a&gt;"
        );
        assert_eq!(
            harden("\"</script>\u{2028}&\""),
            "\"\\u003c/script\\u003e\\u2028\\u0026\""
        );
    }
}
