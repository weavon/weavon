//! The set of known syntax definitions and the language lookup.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use weavon_ast::slicing::CopyExt as _;
use weavon_ast::slicing::SliceExt as _;

use crate::clean::{self, LazySyntax};
use crate::syntax::{
    self, Context, KeywordBudget, LIST_FLAG_ASCII_LOWER, LIST_FLAG_SORTED, ListSource,
    MAX_RESOLVED_WORDS, Syntax, WordSet,
};
use crate::token::{SourceLine, TokenType};
use crate::tokenizer::HighlightError;
use crate::xml;

mod builtin;

#[cfg(test)]
use builtin::parse_builtin;
use builtin::{BuiltinMeta, builtin_index, builtins, parse_builtin_lazy};

include!(concat!(env!("OUT_DIR"), "/syntax-index.rs"));

#[derive(Debug)]
struct LazyBuiltin {
    syntax: Syntax,
    lazy: LazySyntax,
}

#[derive(Debug)]
struct BuiltinSlot {
    lazy: OnceLock<Option<Box<LazyBuiltin>>>,
    full: OnceLock<Option<Box<Syntax>>>,
}

impl BuiltinSlot {
    const fn new() -> Self {
        Self {
            lazy: OnceLock::new(),
            full: OnceLock::new(),
        }
    }
}

struct ResolveListState<'a> {
    depth: usize,
    shared_budget: Option<&'a mut (usize, KeywordBudget)>,
    inflight: &'a mut [u64; 4],
}

static EMBEDDED_SLOTS: [BuiltinSlot; BUILTIN_COUNT] = [const { BuiltinSlot::new() }; BUILTIN_COUNT];

static EMBEDDED_REGISTRY: Registry = Registry {
    builtin: Some(BuiltinSlots::Static(&EMBEDDED_SLOTS)),
    overlays: BTreeMap::new(),
};

/// The result of [`Registry::highlight_classes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightedCode {
    /// The lower-case short name of the syntax, or empty for code without
    /// a syntax. Pass it to [`FormatOptions::from_attr`](crate::FormatOptions::from_attr).
    pub language: String,
    /// The highlighted lines.
    pub lines: Vec<SourceLine>,
}

/// A set of syntax definitions, keyed by the full syntax name.
#[derive(Debug, Clone, Default)]
pub struct Registry {
    /// Lazy cache for built-in definitions when this registry includes them.
    builtin: Option<BuiltinSlots>,
    /// User-added syntax definitions keyed by full syntax name. Empty for
    /// [`Registry::embedded`] and [`Registry::new`].
    overlays: BTreeMap<String, OverlayEntry>,
}

/// Storage for lazily resolved built-in syntaxes, indexed by [`BUILTIN_INDEX`].
#[derive(Debug, Clone)]
enum BuiltinSlots {
    Static(&'static [BuiltinSlot]),
    Owned(Arc<[BuiltinSlot]>),
}

impl BuiltinSlots {
    fn new_owned() -> Self {
        let slots: Vec<BuiltinSlot> = (0..BUILTIN_COUNT).map(|_| BuiltinSlot::new()).collect();
        Self::Owned(Arc::from(slots))
    }

    fn as_slice(&self) -> &[BuiltinSlot] {
        match self {
            Self::Static(slots) => slots,
            Self::Owned(slots) => slots,
        }
    }
}

/// A user-added definition and its keyword lists as this registry resolves them.
#[derive(Debug, Clone)]
struct OverlayEntry {
    definition: Arc<Syntax>,
    /// The definition with its keyword lists resolved against the lists of
    /// the whole registry. Clones of a registry share the lock while they
    /// hold the same definitions. [`Registry::insert_all`] gives each entry
    /// a new lock, because a new definition can change the lists that an
    /// `include` reaches.
    resolved: Arc<OnceLock<Option<Syntax>>>,
}

impl OverlayEntry {
    fn new(syntax: Syntax) -> Self {
        Self {
            definition: Arc::new(syntax),
            resolved: Arc::default(),
        }
    }

    fn resolved(&self) -> Option<&Syntax> {
        self.resolved.get()?.as_ref()
    }

    fn resolve(&self, registry: &Registry, budget: &mut KeywordBudget) -> Option<Syntax> {
        let mut syntax = (*self.definition).clone();
        syntax::resolve_syntax_keywords(
            &mut syntax,
            &|name, list| registry.list_source(name, list),
            budget,
        );
        Some(syntax)
    }
}

#[cfg(test)]
pub(crate) fn clean_definitions() -> impl Iterator<Item = Syntax> {
    builtins()
        .iter()
        .filter(|meta| meta.path().is_empty())
        .map(|meta| {
            parse_builtin(meta).unwrap_or_else(|| unreachable!("cannot decode {}", meta.name()))
        })
}

enum MergedRef<'a> {
    Builtin(usize, &'static BuiltinMeta),
    Overlay(&'a str, &'a OverlayEntry),
}

impl<'a> MergedRef<'a> {
    fn name(&self) -> &'a str {
        match self {
            Self::Builtin(_, meta) => meta.name(),
            Self::Overlay(name, _) => name,
        }
    }

    fn short_name(&self) -> &'a str {
        match self {
            Self::Builtin(_, meta) => meta.short_name(),
            Self::Overlay(_, entry) => &entry.definition.short_name,
        }
    }

    fn matches_extension(&self, file: &str) -> bool {
        match self {
            Self::Builtin(_, meta) => meta.extensions().any(|glob| match_glob(glob, file)),
            Self::Overlay(_, entry) => entry
                .definition
                .extensions
                .iter()
                .any(|glob| match_glob(glob, file)),
        }
    }

    fn resolved(&self, registry: &'a Registry, lazy: bool) -> Option<&'a Syntax> {
        match self {
            Self::Builtin(idx, _) => {
                if lazy {
                    registry.resolve_builtin_lazy(*idx).map(|e| &e.syntax)
                } else {
                    registry.resolve_builtin_full(*idx)
                }
            }
            Self::Overlay(_, entry) => entry.resolved(),
        }
    }
}

struct MergedEntries<'a> {
    builtin_idx: usize,
    builtin_len: usize,
    overlays: std::iter::Peekable<std::collections::btree_map::Iter<'a, String, OverlayEntry>>,
}

impl<'a> Iterator for MergedEntries<'a> {
    type Item = MergedRef<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let builtin = (self.builtin_idx < self.builtin_len)
            .then(|| builtins().get(self.builtin_idx))
            .flatten();
        match (builtin, self.overlays.peek()) {
            (Some(b), Some(&(o_name, _))) => match b.name().cmp(o_name.as_str()) {
                std::cmp::Ordering::Less => {
                    let idx = self.builtin_idx;
                    self.builtin_idx += 1;
                    Some(MergedRef::Builtin(idx, b))
                }
                std::cmp::Ordering::Equal => {
                    self.builtin_idx += 1;
                    let (name, entry) = self.overlays.next()?;
                    Some(MergedRef::Overlay(name.as_str(), entry))
                }
                std::cmp::Ordering::Greater => {
                    let (name, entry) = self.overlays.next()?;
                    Some(MergedRef::Overlay(name.as_str(), entry))
                }
            },
            (Some(b), None) => {
                let idx = self.builtin_idx;
                self.builtin_idx += 1;
                Some(MergedRef::Builtin(idx, b))
            }
            (None, Some(_)) => {
                let (name, entry) = self.overlays.next()?;
                Some(MergedRef::Overlay(name.as_str(), entry))
            }
            (None, None) => None,
        }
    }
}

/// Compares the lower case of `text` with `lower`.
fn cmp_lower(text: &str, lower: &str) -> std::cmp::Ordering {
    if text.is_ascii() {
        text.bytes()
            .map(|b| b.to_ascii_lowercase())
            .cmp(lower.bytes())
    } else {
        text.to_lowercase().as_str().cmp(lower)
    }
}

fn eq_ignore_case(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b || a.to_lowercase() == b.to_lowercase()
    }
}

/// The most definition files that [`Registry::load_dir`] reads from one
/// directory. Skylighting has 200.
pub const MAX_DEFINITION_FILES: usize = 4096;

/// The largest definition file that [`Registry::load_dir`] reads. The
/// largest file of skylighting has about 300 KB.
pub const MAX_DEFINITION_BYTES: usize = 16 * 1024 * 1024;

/// The largest cumulative raw byte size across all syntax definition files
/// loaded into one registry (64 MiB).
pub const MAX_TOTAL_DEFINITION_BYTES: usize = 64 * 1024 * 1024;

/// The sorted paths in `dir` of the `.xml` names of `names`, without `._`
/// names.
fn definition_files(dir: &str, names: Vec<String>) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    for name in names {
        let wanted =
            Path::new(&name).extension().is_some_and(|x| x == "xml") && !name.starts_with("._");
        if wanted {
            if files.len() == MAX_DEFINITION_FILES {
                return Err(weavon_ast::join_text!(
                    dir,
                    ": more than ",
                    MAX_DEFINITION_FILES,
                    " syntax definitions"
                ));
            }
            let sep = if dir.contains('\\') && !dir.contains('/') {
                "\\"
            } else {
                "/"
            };
            files.push(format!("{}{sep}{name}", dir.trim_end_matches(['/', '\\'])));
        }
    }
    weavon_ast::SortCold::sort_cold(files.as_mut_slice());
    Ok(files)
}

impl Registry {
    // Callers in many crates inline the highlight functions, so the registry
    // becomes a trait object here and the program keeps one method table.
    #[inline(never)]
    pub(crate) fn as_lookup(&self) -> &dyn weavon_highlight_core::SyntaxLookup {
        self
    }
}

impl weavon_highlight_core::SyntaxLookup for Registry {
    fn get(&self, name: &str) -> Option<&Syntax> {
        Registry::get(self, name)
    }

    fn context<'a>(&'a self, syntax: &'a Syntax, name: &str) -> Option<&'a Context> {
        Registry::resolve_context(self, syntax, name)
    }

    fn uses_embedded_cross_masks(&self) -> bool {
        self.builtin.is_some() && self.overlays.is_empty()
    }

    fn cross_include_mask(&self, syntax: &str, context: &str) -> Option<(u128, bool)> {
        if !self.uses_embedded_cross_masks() {
            return None;
        }
        builtin::cross_include_mask(syntax, context)
    }
}

impl Registry {
    /// An empty registry.
    ///
    /// ```
    /// let registry = weavon_highlight::Registry::new();
    /// assert!(registry.lookup("rust").is_none());
    /// ```
    pub fn new() -> Registry {
        Registry::default()
    }

    /// The registry of the embedded definitions and the clean-room
    /// languages of the crate. Definitions load on demand.
    ///
    /// ```
    /// let registry = weavon_highlight::Registry::embedded();
    /// assert_eq!(registry.lookup("rs").map(|s| s.name()), Some("Rust"));
    /// assert_eq!(registry.lookup("js").map(|s| s.name()), Some("JavaScript"));
    /// ```
    pub fn embedded() -> &'static Registry {
        &EMBEDDED_REGISTRY
    }

    #[cfg(test)]
    fn index_embedded() -> Self {
        Registry {
            builtin: Some(BuiltinSlots::new_owned()),
            overlays: BTreeMap::new(),
        }
    }

    fn merged_entries(&self) -> MergedEntries<'_> {
        MergedEntries {
            builtin_idx: 0,
            builtin_len: if self.builtin.is_some() {
                BUILTIN_COUNT
            } else {
                0
            },
            overlays: self.overlays.iter().peekable(),
        }
    }

    fn resolve_builtin_lazy(&self, idx: usize) -> Option<&LazyBuiltin> {
        let mut inflight = [0u64; 4];
        self.resolve_builtin_lazy_guarded(idx, &mut inflight)
    }

    fn resolve_builtin_lazy_guarded(
        &self,
        idx: usize,
        inflight: &mut [u64; 4],
    ) -> Option<&LazyBuiltin> {
        let slots = self.builtin.as_ref()?.as_slice();
        let slot = &slots.get(idx)?.lazy;
        if let Some(cached) = slot.get() {
            return cached.as_deref();
        }
        let word = idx / 64;
        let bit = 1u64 << (idx % 64);
        if let Some(entry) = inflight.get(word)
            && (*entry & bit) != 0
        {
            return None;
        }
        if let Some(entry) = inflight.get_mut(word) {
            *entry |= bit;
        }
        let meta = builtins().get(idx)?;
        let resolved = parse_builtin_lazy(meta).map(|(mut syntax, lazy)| {
            if lazy.contexts.is_none() {
                let mut shared = (MAX_RESOLVED_WORDS, KeywordBudget::new());
                for context in syntax.contexts.values_mut() {
                    for rule in &mut context.rules {
                        let syntax::Matcher::Keyword(attr, list) = &mut rule.matcher else {
                            continue;
                        };
                        let syntax::KeywordList::Unresolved(list_name) = list else {
                            continue;
                        };
                        if let Some(list_idx) = lazy.find_list(list_name)
                            && let Some(words) = self.resolve_lazy_list(
                                &syntax.name,
                                &lazy,
                                list_idx,
                                attr.case_sensitive,
                                ResolveListState {
                                    depth: 0,
                                    shared_budget: Some(&mut shared),
                                    inflight,
                                },
                            )
                        {
                            *list = syntax::KeywordList::Resolved(words);
                        }
                    }
                }
            }
            Box::new(LazyBuiltin { syntax, lazy })
        });
        if let Some(entry) = inflight.get_mut(word) {
            *entry &= !bit;
        }
        let _ = slot.set(resolved);
        slot.get()?.as_deref()
    }

    fn resolve_builtin_full(&self, idx: usize) -> Option<&Syntax> {
        let slots = self.builtin.as_ref()?.as_slice();
        let slot = &slots.get(idx)?.full;
        if let Some(cached) = slot.get() {
            return cached.as_deref();
        }
        let mut inflight = [0u64; 4];
        let entry = self.resolve_builtin_lazy_guarded(idx, &mut inflight)?;
        let mut lists = BTreeMap::new();
        for (&name, &raw) in entry
            .lazy
            .list_names
            .iter()
            .zip(entry.lazy.list_raws.iter())
        {
            let items = clean::decode_list_items(raw)?;
            lists.insert(name.to_owned(), items);
        }
        let contexts = if let Some(lazy_ctxs) = entry.lazy.contexts.as_ref() {
            let mut contexts = syntax::NameMap::default();
            if let Some(word) = inflight.get_mut(idx / 64) {
                *word |= 1u64 << (idx % 64);
            }
            for (ctx_idx, &ctx_name) in lazy_ctxs.names.iter().enumerate() {
                let ctx_slot = lazy_ctxs.slots.get(ctx_idx)?;
                if ctx_slot.get().is_none() {
                    let decoded = clean::decode_lazy_context(
                        &entry.syntax.name,
                        &entry.lazy,
                        lazy_ctxs,
                        ctx_idx,
                        &mut |list_idx, cs| {
                            self.resolve_lazy_list(
                                &entry.syntax.name,
                                &entry.lazy,
                                list_idx,
                                cs,
                                ResolveListState {
                                    depth: 0,
                                    shared_budget: None,
                                    inflight: &mut inflight,
                                },
                            )
                        },
                    )
                    .map(Box::new);
                    let _ = ctx_slot.set(decoded);
                }
                if let Some(ctx) = ctx_slot.get().and_then(Option::as_deref) {
                    contexts.insert(ctx_name.to_owned(), ctx.clone());
                }
            }
            contexts
        } else {
            entry.syntax.contexts.clone()
        };
        let full = Box::new(Syntax {
            name: entry.syntax.name.clone(),
            filename: entry.syntax.filename.clone(),
            short_name: entry.syntax.short_name.clone(),
            lists,
            contexts,
            author: entry.syntax.author.clone(),
            version: entry.syntax.version.clone(),
            license: entry.syntax.license.clone(),
            extensions: entry.syntax.extensions.clone(),
            starting_context: entry.syntax.starting_context.clone(),
        });
        let _ = slot.set(Some(full));
        slot.get()?.as_deref()
    }

    pub(crate) fn resolve_context<'a>(
        &'a self,
        syntax: &'a Syntax,
        name: &str,
    ) -> Option<&'a Context> {
        if !syntax.contexts.is_empty() {
            return if name.is_empty() {
                if syntax.starting_context.is_empty() {
                    None
                } else {
                    syntax.contexts.get(&syntax.starting_context)
                }
            } else {
                syntax.contexts.get(name)
            };
        }
        let syn_idx = builtins()
            .binary_search_by_key(&syntax.name.as_str(), |m| m.name())
            .ok()?;
        let (owner, entry) = if let Some(entry) = self
            .builtin
            .as_ref()
            .and_then(|b| b.as_slice().get(syn_idx))
            .and_then(|s| s.lazy.get())
            .and_then(Option::as_deref)
            && std::ptr::eq(syntax, &entry.syntax)
        {
            (self, entry)
        } else if let Some(entry) = EMBEDDED_SLOTS
            .get(syn_idx)
            .and_then(|s| s.lazy.get())
            .and_then(Option::as_deref)
            && std::ptr::eq(syntax, &entry.syntax)
        {
            (&EMBEDDED_REGISTRY, entry)
        } else {
            return None;
        };
        let lazy_ctxs = entry.lazy.contexts.as_ref()?;
        let idx = lazy_ctxs.find(name)?;
        let slot = lazy_ctxs.slots.get(idx)?;
        if let Some(cached) = slot.get() {
            return cached.as_deref();
        }
        let mut inflight = [0u64; 4];
        if let Some(word) = inflight.get_mut(syn_idx / 64) {
            *word |= 1u64 << (syn_idx % 64);
        }
        let decoded = clean::decode_lazy_context(
            &entry.syntax.name,
            &entry.lazy,
            lazy_ctxs,
            idx,
            &mut |list_idx, cs| {
                owner.resolve_lazy_list(
                    &entry.syntax.name,
                    &entry.lazy,
                    list_idx,
                    cs,
                    ResolveListState {
                        depth: 0,
                        shared_budget: None,
                        inflight: &mut inflight,
                    },
                )
            },
        )
        .map(Box::new);
        let _ = slot.set(decoded);
        slot.get()?.as_deref()
    }

    fn resolve_lazy_list(
        &self,
        syntax_name: &str,
        lazy: &LazySyntax,
        list_idx: usize,
        case_sensitive: bool,
        mut state: ResolveListState<'_>,
    ) -> Option<Arc<WordSet>> {
        let slot = lazy.list_cache.get(list_idx)?.slot(case_sensitive);
        if let Some(cached) = slot.get() {
            return Some(Arc::clone(cached));
        }
        let flags = *lazy.list_flags.get(list_idx)?;
        let raw = *lazy.list_raws.get(list_idx)?;
        let resolved = if (flags & LIST_FLAG_SORTED) != 0
            && (case_sensitive || (flags & LIST_FLAG_ASCII_LOWER) != 0)
        {
            Arc::new(WordSet::from_packed(
                raw,
                !case_sensitive,
                syntax::promote_packed_words,
            ))
        } else if state.depth < 8
            && let Some((target_syn, target_list)) = clean::single_included_list(raw)
            && let Some(shared) = if target_syn == syntax_name {
                lazy.find_list(target_list)
                    .filter(|&other_idx| other_idx != list_idx)
                    .and_then(|other_idx| {
                        self.resolve_lazy_list(
                            syntax_name,
                            lazy,
                            other_idx,
                            case_sensitive,
                            ResolveListState {
                                depth: state.depth + 1,
                                shared_budget: state.shared_budget.as_deref_mut(),
                                inflight: state.inflight,
                            },
                        )
                    })
            } else if self.overlays.is_empty()
                && let Ok(other_syn_idx) =
                    builtins().binary_search_by_key(&target_syn, |m| m.name())
            {
                self.resolve_builtin_lazy_guarded(other_syn_idx, state.inflight)
                    .and_then(|other| {
                        let other_idx = other.lazy.find_list(target_list)?;
                        self.resolve_lazy_list(
                            target_syn,
                            &other.lazy,
                            other_idx,
                            case_sensitive,
                            ResolveListState {
                                depth: state.depth + 1,
                                shared_budget: None,
                                inflight: state.inflight,
                            },
                        )
                    })
            } else {
                None
            }
        {
            shared
        } else {
            let list_name = *lazy.list_names.get(list_idx)?;
            let lookup = |syn: &str, lst: &str| {
                if syn == syntax_name {
                    lazy.find_list(lst)
                        .and_then(|i| lazy.list_raws.get(i).copied())
                        .map(ListSource::Packed)
                } else {
                    self.list_source(syn, lst)
                }
            };
            if let Some((word_budget, budget)) = state.shared_budget {
                syntax::build_resolved_word_set(
                    syntax_name,
                    list_name,
                    &lookup,
                    case_sensitive,
                    word_budget,
                    budget,
                )
            } else {
                let mut guard = lazy
                    .list_budget
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let (mut word_budget, words_bytes, read_bytes) = *guard;
                let mut budget = KeywordBudget::from_parts(words_bytes, read_bytes);
                let set = syntax::build_resolved_word_set(
                    syntax_name,
                    list_name,
                    &lookup,
                    case_sensitive,
                    &mut word_budget,
                    &mut budget,
                );
                let (words_bytes, read_bytes) = budget.into_parts();
                *guard = (word_budget, words_bytes, read_bytes);
                set
            }
        };
        let _ = slot.set(resolved);
        slot.get().map(Arc::clone)
    }

    fn list_source<'a>(&'a self, name: &str, list: &str) -> Option<ListSource<'a>> {
        if let Some(entry) = self.overlays.get(name) {
            return entry
                .definition
                .lists
                .get(list)
                .map(|v| ListSource::Items(v.as_slice()));
        }
        if let Some(slots) = self.builtin.as_ref().map(BuiltinSlots::as_slice)
            && let Ok(idx) = builtins().binary_search_by_key(&name, |m| m.name())
        {
            if let Some(Some(entry)) = slots.get(idx).and_then(|s| s.lazy.get()) {
                return entry
                    .lazy
                    .find_list(list)
                    .and_then(|i| entry.lazy.list_raws.get(i).copied())
                    .map(ListSource::Packed);
            }
            return builtins()
                .get(idx)
                .and_then(|meta| builtin::builtin_list_raw(meta, list))
                .map(ListSource::Packed);
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn all_contexts<'a>(&'a self, syntax: &'a Syntax) -> Vec<&'a Context> {
        if !syntax.contexts.is_empty() {
            return syntax.contexts.values().collect();
        }
        let Some(syn_idx) = builtins()
            .binary_search_by_key(&syntax.name.as_str(), |m| m.name())
            .ok()
        else {
            return Vec::new();
        };
        let Some(entry) = self
            .builtin
            .as_ref()
            .and_then(|b| b.as_slice().get(syn_idx))
            .and_then(|s| s.lazy.get())
            .and_then(Option::as_deref)
            .filter(|e| std::ptr::eq(syntax, &e.syntax))
        else {
            return Vec::new();
        };
        if let Some(lazy_ctxs) = entry.lazy.contexts.as_ref() {
            lazy_ctxs
                .names
                .iter()
                .filter_map(|name| self.resolve_context(syntax, name))
                .collect()
        } else {
            syntax.contexts.values().collect()
        }
    }

    /// Adds one definition from the text of its XML file. A definition with
    /// the same full name replaces the earlier one.
    ///
    /// ```
    /// let mut registry = weavon_highlight::Registry::new();
    /// let xml = r#"<language name="Tiny" extensions="*.tiny"><highlighting>
    ///   <contexts><context name="Normal" attribute="Normal Text"/></contexts>
    ///   <itemDatas><itemData name="Normal Text" defStyleNum="dsNormal"/></itemDatas>
    ///   </highlighting></language>"#;
    /// registry.add_definition("tiny.xml", xml).unwrap();
    /// assert_eq!(registry.lookup("x.tiny").map(|s| s.name()), Some("Tiny"));
    /// assert_eq!(registry.lookup("tiny").map(|s| s.name()), Some("Tiny"));
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the parse error of the file, with the path, as skylighting
    /// gives it.
    pub fn add_definition(&mut self, path: &str, text: &str) -> Result<(), String> {
        let s = parse_definition(path, text)
            .map_err(|e| format!("Error parsing file {}: {e}", haskell_show(path)))?;
        self.insert_all(vec![s]);
        Ok(())
    }

    /// Adds each `.xml` file of the directory `dir`. `names` are the names
    /// of the entries of `dir`, and `read` reads one file. A writer passes
    /// the result of `Host::list_directory` (via `Context`) and the file read of its
    /// `Context`, so that the sandbox rules apply. Names that start with
    /// `._` are skipped. The files are added in name order.
    ///
    /// ```
    /// use weavon_highlight::Registry;
    /// let mut registry = Registry::new();
    /// let loaded = registry.load_dir("defs", vec!["notes.txt".to_string()], |_| Ok(Vec::new()));
    /// assert_eq!(loaded, Ok(()));
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the first read or parse error. A directory with more than
    /// [`MAX_DEFINITION_FILES`] definition files, or a file larger than
    /// [`MAX_DEFINITION_BYTES`], is an error.
    pub fn load_dir(
        &mut self,
        dir: &str,
        names: Vec<String>,
        mut read: impl FnMut(&str) -> Result<Vec<u8>, String>,
    ) -> Result<(), String> {
        let files = definition_files(dir, names)?;
        let mut parsed = Vec::with_capacity(files.len());
        let mut total_bytes: usize = 0;
        for path in &files {
            let bytes = read(path)?;
            total_bytes = total_bytes.saturating_add(bytes.len());
            if total_bytes > MAX_TOTAL_DEFINITION_BYTES {
                return Err(weavon_ast::join_text!(
                    dir,
                    ": syntax definitions exceed ",
                    MAX_TOTAL_DEFINITION_BYTES,
                    " bytes"
                ));
            }
            let syntax = parse_bytes(path, &bytes)
                .map_err(|e| format!("Error parsing file {}: {e}", haskell_show(path)))?;
            parsed.push(syntax);
        }
        self.insert_all(parsed);
        Ok(())
    }

    /// Adds definition files that the caller has read: each one is a path
    /// and the bytes of the file, in the order of the command line. A
    /// definition with the same full name as an earlier one replaces it.
    ///
    /// ```
    /// use weavon_highlight::Registry;
    /// let mut registry = Registry::new();
    /// let xml = r#"<language name="Tiny" extensions="*.tiny"><highlighting>
    ///   <contexts><context name="Normal" attribute="Normal Text"/></contexts>
    ///   <itemDatas><itemData name="Normal Text" defStyleNum="dsNormal"/></itemDatas>
    ///   </highlighting></language>"#;
    /// assert_eq!(registry.add_definitions([("tiny.xml", xml.as_bytes())]), Ok(()));
    /// assert_eq!(registry.lookup("tiny").map(|s| s.name()), Some("Tiny"));
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the first parse error without the path, as Pandoc reports it
    /// for `--syntax-definition`, or an error for more than
    /// [`MAX_DEFINITION_FILES`] files, a file larger than
    /// [`MAX_DEFINITION_BYTES`] or a file that is not UTF-8. On an error,
    /// the registry does not change.
    pub fn add_definitions<'a>(
        &mut self,
        files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    ) -> Result<(), String> {
        let mut parsed = Vec::new();
        let mut total_bytes: usize = 0;
        for (path, bytes) in files {
            if parsed.len() == MAX_DEFINITION_FILES {
                return Err(weavon_ast::join_text!(
                    "more than ",
                    MAX_DEFINITION_FILES,
                    " syntax definitions"
                ));
            }
            total_bytes = total_bytes.saturating_add(bytes.len());
            if total_bytes > MAX_TOTAL_DEFINITION_BYTES {
                return Err(weavon_ast::join_text!(
                    "syntax definitions exceed ",
                    MAX_TOTAL_DEFINITION_BYTES,
                    " bytes"
                ));
            }
            parsed.push(parse_bytes(path, bytes)?);
        }
        self.insert_all(parsed);
        Ok(())
    }

    /// Adds `parsed` and resolves the keyword lists of each added
    /// definition, with one budget for all of them. The built-in
    /// definitions resolve again on demand, because an added definition can
    /// change the lists that their `include` items reach.
    fn insert_all(&mut self, parsed: Vec<Syntax>) {
        for syntax in parsed {
            let name = syntax.name.clone();
            self.overlays.insert(name, OverlayEntry::new(syntax));
        }
        for entry in self.overlays.values_mut() {
            entry.resolved = Arc::default();
        }
        if self.builtin.is_some() {
            self.builtin = Some(BuiltinSlots::new_owned());
        }
        let mut budget = KeywordBudget::new();
        for entry in self.overlays.values() {
            let syntax = entry.resolve(self, &mut budget);
            let _ = entry.resolved.set(syntax);
        }
    }

    /// Finds a syntax by its full name, by its short name (both without
    /// case) or by a file extension, in this order, as skylighting's
    /// `lookupSyntax` does.
    ///
    /// ```
    /// let registry = weavon_highlight::Registry::embedded();
    /// assert_eq!(registry.lookup("RUST").map(|s| s.name()), Some("Rust"));
    /// assert_eq!(registry.lookup("javascriptreact").map(|s| s.name()), Some("JavaScript React (JSX)"));
    /// assert_eq!(registry.lookup("RS"), None);
    /// ```
    pub fn lookup(&self, lang: &str) -> Option<&Syntax> {
        self.lookup_with(lang, false)
    }

    fn lookup_lazy(&self, lang: &str) -> Option<&Syntax> {
        self.lookup_with(lang, true)
    }

    fn lookup_with(&self, lang: &str, lazy: bool) -> Option<&Syntax> {
        match lang {
            "csharp" => return self.lookup_with("cs", lazy),
            "fortran" => return self.lookup_with("for", lazy),
            _ => {}
        }
        if self.builtin.is_none() && self.overlays.is_empty() {
            return None;
        }
        // Two names are the same when their lower case is the same; for
        // ASCII names that is a comparison without case.
        let exact = if lazy {
            self.get(lang)
        } else {
            self.get_full(lang)
        };
        if let Some(syntax) = exact {
            return Some(syntax);
        }
        if self.overlays.is_empty() {
            // The sorted tables of the build give the same entries, in the
            // same order, as the scans below.
            let mut buf = [0u8; 64];
            let owned;
            let lower = match buf.get_mut(..lang.len()) {
                Some(bytes) if lang.is_ascii() => {
                    bytes.copy_all(lang.as_bytes());
                    bytes.make_ascii_lowercase();
                    std::str::from_utf8(bytes).unwrap_or_default()
                }
                _ => {
                    owned = lang.to_lowercase();
                    owned.as_str()
                }
            };
            let index = builtin_index();
            if let Some(syntax) = self
                .builtin_by_lower(&index.by_name, BuiltinMeta::name, lower, lazy)
                .or_else(|| {
                    self.builtin_by_lower(
                        &index.by_short_name,
                        BuiltinMeta::short_name,
                        lower,
                        lazy,
                    )
                })
            {
                return Some(syntax);
            }
        } else {
            if let Some(syntax) = self
                .merged_entries()
                .filter(|entry| eq_ignore_case(entry.name(), lang))
                .find_map(|entry| entry.resolved(self, lazy))
            {
                return Some(syntax);
            }
            if let Some(syntax) = self
                .merged_entries()
                .filter(|entry| eq_ignore_case(entry.short_name(), lang))
                .find_map(|entry| entry.resolved(self, lazy))
            {
                return Some(syntax);
            }
        }
        let mut stack_buf = [0u8; 64];
        let owned;
        let file = if lang.len() + 2 <= stack_buf.len() {
            stack_buf[0] = b'*';
            stack_buf[1] = b'.';
            stack_buf
                .at_mut(2..2 + lang.len())
                .copy_all(lang.as_bytes());
            std::str::from_utf8(&stack_buf[..2 + lang.len()]).unwrap_or_default()
        } else {
            owned = weavon_ast::join_text!("*.", lang);
            owned.as_str()
        };
        self.merged_entries()
            .filter(|entry| entry.matches_extension(file))
            .find_map(|entry| entry.resolved(self, lazy))
    }

    /// The first built-in definition in index order whose `key` has the
    /// lower case `lower`. `table` holds the indexes in the order of the
    /// lower-case keys.
    fn builtin_by_lower(
        &self,
        table: &[usize],
        key: fn(&BuiltinMeta) -> &'static str,
        lower: &str,
        lazy: bool,
    ) -> Option<&Syntax> {
        let metas = builtins();
        let order = |i: &usize| {
            metas
                .get(*i)
                .map_or(std::cmp::Ordering::Less, |meta| cmp_lower(key(meta), lower))
        };
        let start = table.partition_point(|i| order(i).is_lt());
        table
            .get(start..)?
            .iter()
            .take_while(|i| order(i).is_eq())
            .find_map(|i| {
                if lazy {
                    self.resolve_builtin_lazy(*i).map(|e| &e.syntax)
                } else {
                    self.resolve_builtin_full(*i)
                }
            })
    }

    /// Finds the syntax of the first class that names a language, as
    /// Pandoc chooses the language of a code element.
    ///
    /// ```
    /// let registry = weavon_highlight::Registry::embedded();
    /// let classes = ["numberLines".to_string(), "zig".to_string()];
    /// assert_eq!(registry.lookup_classes(&classes).map(|s| s.name()), Some("Zig"));
    /// ```
    pub fn lookup_classes<S: AsRef<str>>(&self, classes: &[S]) -> Option<&Syntax> {
        classes.iter().find_map(|c| self.lookup_lazy(c.as_ref()))
    }

    /// Highlights the code of a `CodeBlock` or `Code` element with the
    /// classes `classes`, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does. `max_depth` is the largest
    /// size of the context stack.
    ///
    /// - The first class that names a language selects the syntax. The
    ///   language of the result is its lower-case short name.
    /// - Without a syntax, the class `numberLines` or `number-lines` gives
    ///   each line as one `Normal` token, with an empty language.
    /// - Otherwise the result is `None`: the writer gives plain code.
    ///
    /// ```
    /// use weavon_highlight::{Registry, TokenType};
    /// let registry = Registry::embedded();
    /// let classes = ["rs".to_string()];
    /// let code = registry.highlight_classes(&classes, "let x;", 64);
    /// assert_eq!(code.and_then(Result::ok).map(|c| c.language), Some("rust".to_string()));
    /// let classes = ["nosuch".to_string(), "numberLines".to_string()];
    /// let code = registry.highlight_classes(&classes, "a\nb", 64).and_then(Result::ok);
    /// let lines = code.map(|c| c.lines);
    /// assert_eq!(lines, Some(vec![
    ///     vec![(TokenType::Normal, "a".to_string())],
    ///     vec![(TokenType::Normal, "b".to_string())],
    /// ]));
    /// assert!(registry.highlight_classes(&["nosuch".to_string()], "a", 64).is_none());
    /// ```
    ///
    /// # Errors
    ///
    /// The inner result is the error of [`highlight`](crate::highlight).
    /// Pandoc then reports `Could not highlight code block` and gives plain
    /// code.
    pub fn highlight_classes<S: AsRef<str>>(
        &self,
        classes: &[S],
        code: &str,
        max_depth: usize,
    ) -> Option<Result<HighlightedCode, String>> {
        self.highlight_classes_with_deadline(classes, code, max_depth, None)
            .map(|result| result.map_err(|error| error.to_string()))
    }

    /// Highlights code as [`highlight_classes`](Self::highlight_classes)
    /// does, and stops when `deadline` passes, as
    /// [`highlight_with_deadline`](crate::highlight_with_deadline) does.
    ///
    /// ```
    /// use std::time::Instant;
    /// use weavon_highlight::{HighlightError, Registry};
    /// let registry = Registry::embedded();
    /// let classes = ["rs".to_string()];
    /// let code = registry.highlight_classes_with_deadline(&classes, "let x;", 64, Some(Instant::now()));
    /// assert_eq!(code, Some(Err(HighlightError::DeadlinePassed)));
    /// ```
    ///
    /// # Errors
    ///
    /// The inner result is the error of
    /// [`highlight_with_deadline`](crate::highlight_with_deadline).
    pub fn highlight_classes_with_deadline<S: AsRef<str>>(
        &self,
        classes: &[S],
        code: &str,
        max_depth: usize,
        deadline: Option<Instant>,
    ) -> Option<Result<HighlightedCode, HighlightError>> {
        match self.lookup_classes(classes) {
            Some(syntax) => Some(
                crate::highlight_with_deadline(self, syntax, code, max_depth, deadline).map(
                    |lines| HighlightedCode {
                        language: syntax.short_name.to_lowercase(),
                        lines,
                    },
                ),
            ),
            None if classes
                .iter()
                .any(|class| matches!(class.as_ref(), "numberLines" | "number-lines")) =>
            {
                Some(Ok(HighlightedCode {
                    language: String::new(),
                    lines: code
                        .split_terminator('\n')
                        .map(|line| vec![(TokenType::Normal, line.to_string())])
                        .collect(),
                }))
            }
            None => None,
        }
    }

    /// The names that `--list-highlight-languages` prints: the lower-case
    /// short names, sorted. <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> leaves out `alert` (the `Alerts`
    /// syntax), although a code block with the class `alert` highlights;
    /// the list does the same.
    ///
    /// ```
    /// let names = weavon_highlight::Registry::embedded().language_names();
    /// assert!(names.contains(&"rust".to_string()));
    /// assert!(!names.contains(&"alert".to_string()));
    /// ```
    pub fn language_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .merged_entries()
            .map(|entry| entry.short_name().to_lowercase())
            .filter(|name| name != "alert")
            .collect();
        weavon_ast::SortCold::sort_cold(names.as_mut_slice());
        names.dedup();
        names
    }

    /// Each syntax, in the order of the full names.
    pub fn syntaxes(&self) -> impl Iterator<Item = &Syntax> {
        self.merged_entries()
            .filter_map(|entry| entry.resolved(self, false))
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Syntax> {
        if let Some(entry) = self.overlays.get(name) {
            return entry.resolved();
        }
        if self.builtin.is_some()
            && let Ok(idx) = builtins().binary_search_by_key(&name, |m| m.name())
        {
            return self.resolve_builtin_lazy(idx).map(|e| &e.syntax);
        }
        None
    }

    pub(crate) fn get_full(&self, name: &str) -> Option<&Syntax> {
        if let Some(entry) = self.overlays.get(name) {
            return entry.resolved();
        }
        if self.builtin.is_some()
            && let Ok(idx) = builtins().binary_search_by_key(&name, |m| m.name())
        {
            return self.resolve_builtin_full(idx);
        }
        None
    }
}

/// Parses one definition file. The size limit applies first, then the
/// UTF-8 check: Pandoc stops for a byte that is not UTF-8 also in a comment.
fn parse_bytes(path: &str, bytes: &[u8]) -> Result<Syntax, String> {
    if bytes.len() > MAX_DEFINITION_BYTES {
        return Err(weavon_ast::join_text!(
            path,
            ": a syntax definition is larger than ",
            MAX_DEFINITION_BYTES,
            " bytes"
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|error| utf8_message(bytes, &error))?;
    parse_definition(path, text)
}

/// Returns the embedded definitions with the syntax definition files of
/// `options` added. The result is `None` when `options` has no highlight
/// style or no syntax definition file.
///
/// # Errors
///
/// Gives `Error::SyntaxMap` when a definition file is not valid.
pub fn load_registry(
    options: &weavon_core::WriterOptions,
) -> weavon_core::Result<Option<Registry>> {
    if options.highlight_style.is_none() || options.syntax_definitions.is_empty() {
        return Ok(None);
    }
    let mut registry = Registry::embedded().clone();
    registry
        .add_definitions(
            options
                .syntax_definitions
                .iter()
                .map(|file| (file.path.as_str(), &*file.bytes)),
        )
        .map_err(|e| weavon_core::Error::SyntaxMap(e.into()))?;
    Ok(Some(registry))
}

/// The message of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for a definition file that is not UTF-8.
///
/// ```text
/// Cannot decode byte '\xff': Data.Text.Internal.Encoding: Invalid UTF-8 stream
/// ```
pub fn utf8_message(bytes: &[u8], error: &std::str::Utf8Error) -> String {
    let byte = bytes.get(error.valid_up_to()).copied().unwrap_or(0);
    format!("Cannot decode byte '\\x{byte:x}': Data.Text.Internal.Encoding: Invalid UTF-8 stream")
}

fn parse_definition(path: &str, text: &str) -> Result<Syntax, String> {
    let root = xml::parse_definition(text)?;
    syntax::document_to_syntax(path, &root)
}

/// Matches a file name with a glob that has `*` wildcards.
fn match_glob(glob: &str, name: &str) -> bool {
    let mut parts = glob.split('*');
    let Some(first) = parts.next() else {
        return name.is_empty();
    };
    let Some(mut remaining) = name.strip_prefix(first) else {
        return false;
    };
    let Some(last) = parts.next_back() else {
        return remaining.is_empty();
    };
    for part in parts {
        match remaining.find(part) {
            Some(i) => remaining = remaining.at(i + part.len()..),
            None => return false,
        }
    }
    remaining.len() >= last.len() && remaining.ends_with(last)
}

/// The text of a string as Haskell's `show` gives it, for error messages.
fn haskell_show(s: &str) -> String {
    weavon_ast::json::show_string(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY: &str = r#"<language name="Tiny" extensions="*.tiny"><highlighting>
        <contexts><context name="Normal" attribute="Normal Text"/></contexts>
        <itemDatas><itemData name="Normal Text" defStyleNum="dsNormal"/></itemDatas>
        </highlighting></language>"#;

    fn names(list: &str) -> Vec<String> {
        list.split(' ').map(String::from).collect()
    }

    #[test]
    fn haskell_show_delegates_to_weavon_ast_show_string() {
        assert_eq!(haskell_show("\x7f"), "\"\\DEL\"");
        assert_eq!(haskell_show("\u{000e}H"), "\"\\SO\\&H\"");
        assert_eq!(haskell_show("\u{001f}0"), "\"\\US0\"");
        assert_eq!(haskell_show("a\"b\\c\n\t"), "\"a\\\"b\\\\c\\n\\t\"");
    }

    /// `load_dir` reads only the `.xml` names that the caller lists, with
    /// the function of the caller, and rejects a file above the size limit.
    #[test]
    fn load_dir_reads_through_the_caller() {
        let mut read_paths = Vec::new();
        let mut registry = Registry::new();
        let listed = names("tiny.xml ._tiny.xml notes.txt xml");
        let loaded = registry.load_dir("defs", listed, |p| {
            read_paths.push(p.to_string());
            Ok(TINY.as_bytes().to_vec())
        });
        assert_eq!(loaded, Ok(()));
        assert_eq!(read_paths, ["defs/tiny.xml"]);
        assert!(registry.lookup("tiny").is_some());
        let too_large = Registry::new().load_dir("defs", names("tiny.xml"), |_| {
            Ok(vec![b' '; MAX_DEFINITION_BYTES + 1])
        });
        assert!(too_large.is_err_and(|e| e.contains("larger than")));
    }

    /// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> stops for a byte that is not UTF-8, also in a comment.
    #[test]
    fn a_definition_must_be_utf8() {
        let mut bad = b"<!-- \xff -->\n".to_vec();
        bad.extend_from_slice(TINY.as_bytes());
        let mut registry = Registry::new();
        assert_eq!(
            registry.add_definitions([("bad.xml", bad.as_slice())]),
            Err(
                "Cannot decode byte '\\xff': Data.Text.Internal.Encoding: Invalid UTF-8 stream"
                    .into()
            )
        );
        assert!(registry.lookup("tiny").is_none());
        let good = format!("\u{feff}<?xml version=\"1.0\"?>\n<!-- é -->\n{TINY}");
        assert_eq!(
            registry.add_definitions([("ok.xml", good.as_bytes())]),
            Ok(())
        );
        assert!(registry.lookup("tiny").is_some());
    }

    #[test]
    fn load_dir_rejects_too_many_definition_files() {
        let listed = (0..=MAX_DEFINITION_FILES)
            .map(|i| format!("{i}.xml"))
            .collect();
        let loaded = Registry::new().load_dir("defs", listed, |_| Ok(Vec::new()));
        assert!(loaded.is_err_and(|e| e.contains("more than")));
    }

    /// The full names of the XML definitions that `registry` has parsed.
    fn parsed_xml(registry: &Registry) -> Vec<&str> {
        let Some(slots) = registry.builtin.as_ref().map(BuiltinSlots::as_slice) else {
            return Vec::new();
        };
        builtins()
            .iter()
            .zip(slots)
            .filter_map(|(meta, slot)| {
                (!meta.path().is_empty()
                    && (slot.lazy.get().is_some() || slot.full.get().is_some()))
                .then_some(meta.name())
            })
            .collect()
    }

    /// The token type of the first token `word` when `classes` highlights
    /// `code`.
    fn kind_of(registry: &Registry, classes: &str, code: &str, word: &str) -> Option<TokenType> {
        let code = registry
            .highlight_classes(&names(classes), code, 64)?
            .ok()?;
        code.lines
            .into_iter()
            .flatten()
            .find_map(|(kind, text)| (text == word).then_some(kind))
    }

    #[test]
    fn cold_highlight_loads_only_one_xml_definition() {
        let registry = Registry::index_embedded();
        assert!(registry.language_names().contains(&"cabal".to_string()));
        assert!(parsed_xml(&registry).is_empty());
        let result = registry.highlight_classes(&names("cabal"), "name: test", 64);
        assert!(
            matches!(result, Some(Ok(code)) if code.language == "cabal" && !code.lines.is_empty())
        );
        assert_eq!(parsed_xml(&registry), ["Cabal"]);
    }

    #[test]
    fn adding_a_definition_parses_no_embedded_xml_definition() {
        let mut registry = Registry::index_embedded();
        registry.add_definition("tiny.xml", TINY).unwrap();
        assert!(registry.lookup("tiny").is_some());
        assert!(parsed_xml(&registry).is_empty());
    }

    /// `SASS` includes keyword lists of `SCSS`. An added `SCSS` changes
    /// them in that registry only.
    #[test]
    fn an_added_scss_changes_the_lists_of_sass_in_one_registry() {
        const SCSS: &str = r#"<language name="SCSS" extensions="*.scss"><highlighting>
            <list name="properties"><item>probe</item></list>
            <contexts><context name="Normal" attribute="Normal Text"/></contexts>
            <itemDatas><itemData name="Normal Text" defStyleNum="dsNormal"/></itemDatas>
            </highlighting></language>"#;
        let code = "a\n  margin: 1px\n  probe: 1px";
        let embedded = Registry::embedded();
        assert_eq!(
            kind_of(embedded, "sass", code, "margin"),
            Some(TokenType::Keyword)
        );
        let mut custom = embedded.clone();
        custom.add_definition("scss.xml", SCSS).unwrap();
        assert_eq!(
            kind_of(&custom, "sass", code, "probe"),
            Some(TokenType::Keyword)
        );
        assert_ne!(
            kind_of(&custom, "sass", code, "margin"),
            Some(TokenType::Keyword)
        );
        assert_eq!(
            kind_of(embedded, "sass", code, "margin"),
            Some(TokenType::Keyword)
        );
        assert_ne!(
            kind_of(embedded, "sass", code, "probe"),
            Some(TokenType::Keyword)
        );
    }

    #[test]
    fn cyclic_overlay_keyword_includes_terminate() {
        const SCSS: &str = r##"<language name="SCSS" extensions="*.zz"><highlighting><list name="properties"><item>foo</item><include>unixcommands##Zsh</include></list><contexts><context name="N" attribute="N"><keyword String="properties" attribute="N" context="#stay"/></context></contexts><itemDatas><itemData name="N" defStyleNum="dsKeyword"/></itemDatas></highlighting></language>"##;
        const BASH: &str = r##"<language name="Bash" extensions="*.zz"><highlighting><list name="unixcommands"><item>foo</item><include>properties##SASS</include></list><contexts><context name="N" attribute="N"><keyword String="unixcommands" attribute="N" context="#stay"/></context></contexts><itemDatas><itemData name="N" defStyleNum="dsKeyword"/></itemDatas></highlighting></language>"##;
        let mut custom = Registry::embedded().clone();
        assert_eq!(
            custom.add_definitions([("scss.xml", SCSS.as_bytes()), ("bash.xml", BASH.as_bytes()),]),
            Ok(())
        );
        assert_eq!(
            kind_of(&custom, "sass", "a\n  foo: bar\n", "foo"),
            Some(TokenType::Keyword)
        );
        assert_eq!(
            kind_of(Registry::embedded(), "zsh", "foo bar", "foo"),
            Some(TokenType::Extension)
        );
        assert_eq!(
            kind_of(&custom, "zsh", "foo bar", "foo"),
            Some(TokenType::Function)
        );
    }

    #[test]
    fn custom_cpp_overlay_preserves_iso_cpp_keywords() {
        const CPP: &str = r###"<?xml version="1.0" encoding="UTF-8"?>
<language name="C++" section="Sources" extensions="*.cpp;*.h" casesensitive="1"><highlighting>
<list name="MyQt"><item>QString</item><item>Q_OBJECT</item></list>
<contexts><context name="Main" attribute="Normal Text" lineEndContext="#stay">
<keyword attribute="Qt" context="#stay" String="MyQt"/>
<IncludeRules context="##ISO C++"/></context></contexts>
<itemDatas><itemData name="Normal Text" defStyleNum="dsNormal"/><itemData name="Qt" defStyleNum="dsExtension"/></itemDatas></highlighting></language>"###;
        let mut custom = Registry::embedded().clone();
        assert_eq!(custom.add_definition("cpp.xml", CPP), Ok(()));
        let code = "int main() { return QString; }";
        assert_eq!(
            kind_of(&custom, "cpp", code, "int"),
            Some(TokenType::DataType)
        );
        assert_eq!(
            kind_of(&custom, "cpp", code, "return"),
            Some(TokenType::ControlFlow)
        );
        assert_eq!(
            kind_of(&custom, "cpp", code, "QString"),
            Some(TokenType::Extension)
        );
    }

    #[test]
    fn builtin_keyword_lists_share_one_budget_per_syntax() {
        let big = "w".repeat(4 * 1024 * 1024);
        let list_names = [
            "properties",
            "sub-properties",
            "special values",
            "value keywords",
            "values",
            "colors",
            "functions",
            "media types",
            "media features",
            "pseudo-elements",
            "pseudo-classes",
            "@page pseudo-classes",
            "at-rules",
            "media operators",
            "operators",
            "annotations",
        ];
        let includes: String = list_names
            .iter()
            .map(|name| format!("<list name=\"{name}\"><include>big##SCSS</include></list>"))
            .collect();
        let scss = format!(
            r#"<language name="SCSS" extensions="*.zz"><highlighting><list name="big"><item>{big}</item></list>{includes}<contexts><context name="N" attribute="N"/></contexts><itemDatas><itemData name="N" defStyleNum="dsKeyword"/></itemDatas></highlighting></language>"#
        );
        let mut custom = Registry::embedded().clone();
        assert_eq!(custom.add_definition("scss.xml", &scss), Ok(()));
        let sass = custom.get("SASS").expect("SASS resolves");
        let populated = custom
            .all_contexts(sass)
            .into_iter()
            .flat_map(|ctx| &ctx.rules)
            .filter(|rule| match &rule.matcher {
                syntax::Matcher::Keyword(_, syntax::KeywordList::Resolved(words)) => {
                    words.contains(&big)
                }
                _ => false,
            })
            .count();
        assert!(
            populated <= 8,
            "SASS resolved {populated} copies of a 4 MiB word, exceeding the 32 MiB per-syntax budget"
        );
    }

    /// A definition that the caller adds later changes the lists that an
    /// earlier added definition includes.
    #[test]
    fn a_later_definition_changes_the_lists_of_an_earlier_one() {
        const A: &str = r#"<language name="A" extensions="*.a"><highlighting>
            <list name="kw"><include>words##B</include></list>
            <contexts><context name="N" attribute="Normal"><keyword String="kw" attribute="K"/></context></contexts>
            <itemDatas><itemData name="Normal" defStyleNum="dsNormal"/>
            <itemData name="K" defStyleNum="dsKeyword"/></itemDatas>
            </highlighting></language>"#;
        const B: &str = r#"<language name="B" extensions="*.b"><highlighting>
            <list name="words"><item>late</item></list>
            <contexts><context name="N" attribute="Normal"/></contexts>
            <itemDatas><itemData name="Normal" defStyleNum="dsNormal"/></itemDatas>
            </highlighting></language>"#;
        let mut registry = Registry::new();
        registry.add_definition("a.xml", A).unwrap();
        assert_eq!(
            kind_of(&registry, "a", "late", "late"),
            Some(TokenType::Normal)
        );
        registry.add_definition("b.xml", B).unwrap();
        assert_eq!(
            kind_of(&registry, "a", "late", "late"),
            Some(TokenType::Keyword)
        );
    }

    #[test]
    fn packed_xml_preserves_every_embedded_definition() {
        let source = include_str!("../data/syntax-definitions.txt");
        let mut count = 0;
        for (path, text) in source
            .split('\u{c}')
            .filter_map(|part| part.split_once('\n'))
        {
            let original = parse_definition(path, text).unwrap();
            let meta = builtins().iter().find(|meta| meta.path() == path).unwrap();
            let compact = parse_builtin(meta).unwrap();
            assert!(original == compact, "{path}");
            count += 1;
        }
        assert_eq!(
            count,
            builtins()
                .iter()
                .filter(|meta| !meta.path().is_empty())
                .count()
        );
    }

    #[test]
    fn embedded_definitions_match_eager_resolution() {
        let registry = Registry::embedded();
        let all = builtins();
        assert!(all.windows(2).all(|w| w[0].name() < w[1].name()));
        let mut parsed: Vec<_> = all.iter().filter_map(parse_builtin).collect();
        assert_eq!(parsed.len(), all.len());
        syntax::resolve_keywords(&mut parsed);
        for (resolved, eager) in registry.syntaxes().zip(&parsed) {
            assert!(
                resolved == eager,
                "keyword resolution differs for {}",
                resolved.name()
            );
        }
        for (meta, syntax) in all.iter().zip(&parsed) {
            assert_eq!(meta.name(), syntax.name());
            assert_eq!(meta.short_name(), syntax.short_name());
            let expected_exts: Vec<&str> = syntax.extensions().iter().map(String::as_str).collect();
            assert!(meta.extensions().eq(expected_exts));
        }
    }

    #[test]
    fn embeds_context_dependencies_only_when_used() {
        let registry = Registry::index_embedded();
        let registry = &registry;
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    let code = registry
                        .highlight_classes(&names("literatehaskell"), "> import Data.List", 64)
                        .unwrap()
                        .unwrap();
                    assert!(
                        code.lines.iter().flatten().any(|(kind, text)| {
                            *kind == TokenType::Keyword && text == "import"
                        }),
                        "{:?}",
                        code.lines
                    );
                });
            }
        });
        let haskell_idx = builtins()
            .binary_search_by_key(&"Haskell", |m| m.name())
            .unwrap();
        assert!(
            registry.builtin.as_ref().unwrap().as_slice()[haskell_idx]
                .lazy
                .get()
                .is_some()
        );
        assert!(!parsed_xml(registry).contains(&"Cabal"));
    }

    #[test]
    fn syntax_public_fields_match_v03_layout_and_lookup_populates_python() {
        let registry = Registry::embedded();
        let py = registry.lookup("python").expect("python syntax");
        let Syntax {
            name,
            filename,
            short_name,
            lists,
            contexts,
            author,
            version,
            license,
            extensions,
            starting_context,
        } = py;
        assert_eq!(name, "Python");
        assert_eq!(short_name, "python");
        assert!(!filename.is_empty());
        assert!(!author.is_empty());
        assert!(!version.is_empty());
        assert!(!license.is_empty());
        assert!(!extensions.is_empty());
        assert_eq!(contexts.len(), 77);
        assert_eq!(lists.len(), 8);
        assert!(py.context(starting_context).is_some());
        assert!(lists.contains_key("keywords"));
        assert!(lists.contains_key("builtins"));

        let code = "def add(a, b=1):\n    return f\"{a + b}\"\n";
        let from_lookup = crate::highlight(registry, py, code, 64).unwrap();
        let from_classes = registry
            .highlight_classes(&["python"], code, 64)
            .unwrap()
            .unwrap()
            .lines;
        assert_eq!(from_lookup, from_classes);

        let lazy_py = registry.lookup_classes(&["python"]).unwrap();
        let mut custom = registry.clone();
        custom.add_definition("tiny.xml", TINY).unwrap();
        let from_custom = crate::highlight(&custom, lazy_py, code, 64).unwrap();
        assert_eq!(from_custom, from_classes);
        assert_eq!(
            crate::highlight(&Registry::new(), lazy_py, code, 64),
            crate::highlight(&Registry::new(), py, code, 64),
        );

        for lang in [
            "cpp",
            "c",
            "python",
            "rust",
            "javascript",
            "typescript",
            "bash",
            "json",
            "yaml",
            "sql",
            "go",
            "java",
            "html",
            "css",
            "cs",
            "kotlin",
            "swift",
            "ruby",
            "php",
        ] {
            let syntax = registry.lookup(lang).unwrap_or_else(|| panic!("{lang}"));
            assert!(!syntax.contexts.is_empty(), "{lang} contexts empty");
            assert!(
                syntax.context(&syntax.starting_context).is_some(),
                "{lang} starting context missing"
            );
            let meta = builtins()
                .iter()
                .find(|m| m.name() == syntax.name())
                .unwrap();
            let eager = parse_builtin(meta).unwrap();
            assert_eq!(syntax.contexts.len(), eager.contexts.len(), "{lang}");
            assert_eq!(syntax.lists.len(), eager.lists.len(), "{lang}");
        }
    }

    #[test]
    fn embedded_regexes_all_compile() {
        let registry = Registry::embedded();
        let mut failures = Vec::new();
        for s in registry.syntaxes() {
            for c in registry.all_contexts(s) {
                let mut stack: Vec<&syntax::Rule> = c.rules.iter().collect();
                while let Some(r) = stack.pop() {
                    if let syntax::Matcher::RegExpr(re) = &r.matcher
                        && let Err(e) = re.compiled_with(crate::regex::compile)
                    {
                        failures.push(format!("{} {}: {}: {e}", s.name, c.name, re.source));
                    }
                    stack.extend(r.children.iter());
                }
            }
        }
        assert_eq!(failures, Vec::<String>::new());
    }

    /// The sorted tables give the first entry of the scans in index order.
    #[test]
    fn name_tables_match_the_scans() {
        let registry = Registry::index_embedded();
        let index = builtin_index();
        let scan = |lang: &str, key: fn(&BuiltinMeta) -> &'static str| {
            index
                .metas
                .iter()
                .position(|meta| eq_ignore_case(key(meta), lang))
        };
        let mut langs: Vec<String> = Vec::new();
        for meta in index.metas.iter() {
            for name in [meta.name(), meta.short_name()] {
                langs.push(name.to_owned());
                langs.push(name.to_uppercase());
                langs.push(name.to_lowercase());
                langs.push(format!("{name}x"));
            }
        }
        langs.extend(["", "Ǆ", "ǅ", "\u{212a}", "c++", "nosuch"].map(str::to_owned));
        for lang in &langs {
            let lower = lang.to_lowercase();
            for (table, key) in [
                (
                    &index.by_name,
                    BuiltinMeta::name as fn(&BuiltinMeta) -> &'static str,
                ),
                (&index.by_short_name, BuiltinMeta::short_name),
            ] {
                let found = registry
                    .builtin_by_lower(table, key, &lower, true)
                    .map(|syntax| syntax.name.clone());
                let expected = scan(lang, key).map(|i| index.metas[i].name().to_owned());
                assert_eq!(found, expected, "{lang:?}");
            }
        }
    }

    #[test]
    fn globs() {
        assert!(match_glob("*.rs", "*.rs"));
        assert!(match_glob("*", "*.x"));
        assert!(!match_glob("Dockerfile*", "*.Dockerfile"));
        assert!(match_glob("*.a*b", "*.axxb"));
        assert!(!match_glob("*.ab", "*.a"));
        assert!(match_glob("x", "x"));
        assert!(!match_glob("x", "xy"));
    }

    #[test]
    fn file_extension_classes_name_the_languages_of_the_oracle() {
        for (short_name, classes) in [
            ("ada", "a"),
            ("coldfusion", "dbm"),
            ("context", "mklx mkvi"),
            ("cpp", "H cppm h++ hcc inl ixx moc mpp pde"),
            ("cs", "ashx"),
            ("diff", "rej dispatch"),
            ("djangotemplate", "htm"),
            ("fasm", "inc"),
            ("gap", "gd"),
            ("gdscript", "godot"),
            ("glsl", "gs tcs tes vs"),
            ("haskell", "chs"),
            ("html", "aspx"),
            ("isocpp", "cu cuh ino"),
            ("json", "cast theme"),
            ("mandoc", "1 1m 3x 8 tmac"),
            ("matlab", "M"),
            ("maxima", "DEM dem"),
            ("noweb", "w"),
            ("prolog", "dcg"),
            ("python", "sage"),
            ("sql", "DDL"),
            ("stata", "DO doh"),
            ("toml", "cf"),
            ("verilog", "V"),
            ("xml", "brd dae daml fb2"),
            ("yacc", "ypp"),
            (
                "",
                "ascx ctp dpr jspf lidr man mata mc mdoc mkii nr php3 phtml pmod",
            ),
            ("", "sgm tr txi wiki wl wls wml wxm"),
        ] {
            for class in classes.split(' ') {
                let found = Registry::embedded()
                    .lookup(class)
                    .map_or(String::new(), |s| s.short_name().to_lowercase());
                assert_eq!(found, short_name, "{class}");
            }
        }
    }

    #[test]
    fn lookups() {
        let r = Registry::embedded();
        let name = |l: &str| r.lookup(l).map(|s| s.name().to_string());
        assert_eq!(name("Rust").as_deref(), Some("Rust"));
        assert_eq!(name("zig").as_deref(), Some("Zig"));
        assert_eq!(name("jsx").as_deref(), Some("JavaScript React (JSX)"));
        assert_eq!(name("JavaScript-React"), None);
        assert_eq!(name("RS"), None);
        assert_eq!(name("nope"), None);
        assert_eq!(name("csharp").as_deref(), Some("C#"));
        assert_eq!(
            r.lookup("fortran")
                .map(|syntax| syntax.short_name().to_lowercase())
                .as_deref(),
            Some("fortranfixed")
        );
        assert_eq!(name("c#").as_deref(), Some("C#"));
        assert_eq!(name("ddl").as_deref(), Some("SQL"));
        assert_eq!(name("pm").as_deref(), Some("Perl"));
        assert_eq!(name("golang"), None);
    }

    #[test]
    fn show_escapes() {
        assert_eq!(haskell_show("a\"b\\c\né"), "\"a\\\"b\\\\c\\n\\233\"");
    }

    #[test]
    fn add_definitions_enforces_cumulative_byte_limit() {
        let mut registry = Registry::new();
        let pad = "a".repeat(10 * 1024 * 1024);
        let doc = format!(
            r#"<language name="Tiny" extensions="*.tiny"><!--{pad}--><highlighting><contexts><context name="N" attribute="N"/></contexts><itemDatas><itemData name="N" defStyleNum="dsNormal"/></itemDatas></highlighting></language>"#
        );
        let files: Vec<(&str, &[u8])> = (0..8).map(|_| ("big.xml", doc.as_bytes())).collect();
        let err = registry.add_definitions(files).unwrap_err();
        assert!(err.contains("exceed"), "unexpected error: {err}");
    }

    #[test]
    fn static_regex_prefix_is_sound_for_all_embedded_regexes() {
        let registry = Registry::embedded();
        let mut total = 0usize;
        let mut covered = 0usize;
        for s in registry.syntaxes() {
            for c in registry.all_contexts(s) {
                let mut stack: Vec<&syntax::Rule> = c.rules.iter().collect();
                while let Some(r) = stack.pop() {
                    if let syntax::Matcher::RegExpr(re) = &r.matcher
                        && !r.dynamic
                    {
                        total += 1;
                        if let Some((first, allow_non_ascii, second)) =
                            crate::tokenizer::static_prefix::static_regex_prefix_full(
                                &re.source,
                                re.case_sensitive,
                            )
                        {
                            covered += 1;
                            let compiled = re
                                .compiled_with(crate::regex::compile)
                                .as_ref()
                                .unwrap_or_else(|e| panic!("{} {}: {e}", s.name, re.source));
                            let exact_first = compiled.ascii_start_mask();
                            assert_eq!(
                                exact_first & !first,
                                0,
                                "first-byte miss on {} {} {:?}: exact={exact_first:#x} static={first:#x}",
                                s.name,
                                c.name,
                                re.source
                            );
                            if !allow_non_ascii {
                                for non_ascii in [
                                    '\u{e9}', '\u{130}', '\u{131}', '\u{17f}', '\u{212a}',
                                    '\u{3b1}', '\u{4e2d}',
                                ] {
                                    assert!(
                                        !compiled.can_start_with(non_ascii),
                                        "non-ASCII miss on {} {} {:?} for {non_ascii:?}",
                                        s.name,
                                        c.name,
                                        re.source
                                    );
                                }
                            }
                            if let Some((exact_sec, exact_wide)) = compiled.second {
                                assert_eq!(
                                    exact_sec & !second.ascii,
                                    0,
                                    "second-byte miss on {} {} {:?}: exact={exact_sec:#x} static={:#x}",
                                    s.name,
                                    c.name,
                                    re.source,
                                    second.ascii
                                );
                                if exact_wide {
                                    assert!(
                                        second.allow_other,
                                        "second-wide miss on {} {} {:?}",
                                        s.name, c.name, re.source
                                    );
                                }
                            } else if re.case_sensitive && !re.source.contains("(?") {
                                assert!(
                                    second.ascii == u128::MAX && second.allow_other,
                                    "over-restricted second filter on {} {} {:?}",
                                    s.name,
                                    c.name,
                                    re.source
                                );
                            }
                        }
                    }
                    stack.extend(r.children.iter());
                }
            }
        }
        assert!(covered * 100 / total >= 95, "covered {covered}/{total}");
    }

    #[test]
    fn packed_word_sets_match_owned_across_all_builtins_and_promotion() {
        let registry = Registry::embedded();
        let mut packed_lists = 0usize;
        for syn_idx in 0..builtins().len() {
            let Some(entry) = registry.resolve_builtin_lazy(syn_idx) else {
                continue;
            };
            let s = &entry.syntax;
            let lazy = &entry.lazy;
            for idx in 0..lazy.list_names.len() {
                let flags = lazy.list_flags[idx];
                if flags & LIST_FLAG_SORTED == 0 {
                    continue;
                }
                packed_lists += 1;
                let raw = lazy.list_raws[idx];
                let items = clean::decode_list_items(raw).unwrap();
                let words: Vec<String> = items
                    .into_iter()
                    .filter_map(|i| match i {
                        syntax::ListItem::Item(w) => Some(w),
                        syntax::ListItem::IncludeList(_, _) => None,
                    })
                    .collect();
                let folded = flags & LIST_FLAG_ASCII_LOWER != 0;
                for is_folded in if folded {
                    &[false, true][..]
                } else {
                    &[false][..]
                } {
                    let packed =
                        WordSet::from_packed(raw, *is_folded, syntax::promote_packed_words);
                    let owned = if *is_folded {
                        syntax::word_set_case_insensitive(&words)
                    } else {
                        syntax::word_set_case_sensitive(&words)
                    };
                    assert_eq!(
                        packed.len(),
                        owned.len(),
                        "{} {}",
                        s.name,
                        lazy.list_names[idx]
                    );
                    assert_eq!(
                        packed.first_ascii_mask(),
                        owned.first_ascii_mask(),
                        "{} {}",
                        s.name,
                        lazy.list_names[idx]
                    );
                    for round in 0..2 {
                        for w in &words {
                            assert!(
                                packed.contains(w),
                                "round {round}: missing {w:?} in {} {}",
                                s.name,
                                lazy.list_names[idx]
                            );
                            if *is_folded && w.is_ascii() {
                                assert!(packed.contains(&w.to_ascii_uppercase()));
                            }
                        }
                        for probe in ["", "\x20", "0", "ZZZZZZ", "aaaaaaa", "___nonexistent___"] {
                            assert_eq!(
                                packed.contains(probe),
                                owned.contains(probe),
                                "round {round}: mismatch {probe:?} in {} {}",
                                s.name,
                                lazy.list_names[idx]
                            );
                        }
                    }
                    assert_eq!(packed, owned);
                }
            }
        }
        assert!(packed_lists >= 300, "only {packed_lists} packed lists");
    }

    #[test]
    fn cross_start_masks_are_sound_for_all_embedded_syntaxes() {
        let registry = Registry::embedded();
        assert!(!CROSS_MASK_SYN.is_empty());
        let ctxs: Vec<&str> = CROSS_MASK_CTXS.split('\0').collect();
        assert_eq!(ctxs.len(), CROSS_MASK_SYN.len());
        assert!(
            (0..CROSS_MASK_SYN.len())
                .collect::<Vec<_>>()
                .windows(2)
                .all(|w| (CROSS_MASK_SYN[w[0]], ctxs[w[0]]) < (CROSS_MASK_SYN[w[1]], ctxs[w[1]]))
        );
        fn exact_context_mask(
            registry: &Registry,
            syn_name: &str,
            ctx_name: &str,
            visiting: &mut std::collections::HashSet<(String, String)>,
        ) -> (u128, bool) {
            let syn = registry
                .get(syn_name)
                .unwrap_or_else(|| panic!("missing syntax {syn_name}"));
            let ctx = registry
                .resolve_context(syn, ctx_name)
                .unwrap_or_else(|| panic!("missing context {ctx_name}##{syn_name}"));
            if !visiting.insert((ctx.syntax.clone(), ctx.name.clone())) {
                return (0, false);
            }
            let mut ascii = 0u128;
            let mut non_ascii = false;
            for rule in &ctx.rules {
                match &rule.matcher {
                    syntax::Matcher::IncludeRules((s, c)) => {
                        let (a, na) = exact_context_mask(registry, s, c, visiting);
                        ascii |= a;
                        non_ascii |= na;
                    }
                    syntax::Matcher::DetectChar(c) | syntax::Matcher::Detect2Chars(c, _) => {
                        if rule.dynamic && c.is_ascii_digit() {
                            ascii = u128::MAX;
                            non_ascii = true;
                        } else if c.is_ascii() {
                            ascii |= 1u128 << (*c as u8);
                        } else {
                            non_ascii = true;
                        }
                    }
                    syntax::Matcher::LineContinue(c) | syntax::Matcher::RangeDetect(c, _) => {
                        if c.is_ascii() {
                            ascii |= 1u128 << (*c as u8);
                        } else {
                            non_ascii = true;
                        }
                    }
                    syntax::Matcher::AnyChar(set) => {
                        ascii |= set.ascii_mask();
                        non_ascii |= set.has_non_ascii();
                    }
                    syntax::Matcher::StringDetect(s) => {
                        if rule.dynamic || !rule.case_sensitive || s.is_empty() {
                            ascii = u128::MAX;
                            non_ascii = true;
                        } else if s.as_bytes()[0] < 128 {
                            ascii |= 1u128 << s.as_bytes()[0];
                        } else {
                            non_ascii = true;
                        }
                    }
                    syntax::Matcher::WordDetect(s) => {
                        if !rule.case_sensitive || s.is_empty() {
                            ascii = u128::MAX;
                            non_ascii = true;
                        } else if s.as_bytes()[0] < 128 {
                            ascii |= 1u128 << s.as_bytes()[0];
                        } else {
                            non_ascii = true;
                        }
                    }
                    syntax::Matcher::RegExpr(re) => {
                        if rule.dynamic {
                            ascii = u128::MAX;
                            non_ascii = true;
                        } else {
                            let compiled =
                                re.compiled_with(crate::regex::compile).as_ref().unwrap();
                            ascii |= compiled.ascii_start_mask();
                            for ch in [
                                '\u{e9}', '\u{130}', '\u{131}', '\u{17f}', '\u{212a}', '\u{3b1}',
                                '\u{4e2d}',
                            ] {
                                if compiled.can_start_with(ch) {
                                    non_ascii = true;
                                }
                            }
                        }
                    }
                    syntax::Matcher::Keyword(attr, syntax::KeywordList::Resolved(words)) => {
                        ascii |= !attr.delims.ascii_mask() & words.first_ascii_mask();
                        words.for_each_word(|w| {
                            if let Some(&b0) = w.as_bytes().first()
                                && (b0 >= 128
                                    || (words.is_folded()
                                        && matches!(b0.to_ascii_lowercase(), b'i' | b'k' | b's')))
                            {
                                non_ascii = true;
                            }
                        });
                    }
                    syntax::Matcher::Keyword(_, syntax::KeywordList::Unresolved(_)) => {
                        panic!(
                            "unresolved keyword in CROSS_START_MASKS target {ctx_name}##{syn_name}"
                        );
                    }
                    syntax::Matcher::Int => ascii |= 0x03ffu128 << b'0',
                    syntax::Matcher::Float => ascii |= (0x03ffu128 << b'0') | (1u128 << b'.'),
                    syntax::Matcher::HlCOct | syntax::Matcher::HlCHex => ascii |= 1u128 << b'0',
                    syntax::Matcher::HlCStringChar => ascii |= 1u128 << b'\\',
                    syntax::Matcher::HlCChar => ascii |= 1u128 << b'\'',
                    syntax::Matcher::DetectSpaces => {
                        ascii |= (1u128 << 9)
                            | (1u128 << 10)
                            | (1u128 << 11)
                            | (1u128 << 12)
                            | (1u128 << 13)
                            | (1u128 << 32);
                    }
                    syntax::Matcher::DetectIdentifier => {
                        ascii |=
                            (0x03ff_ffffu128 << b'A') | (0x03ff_ffffu128 << b'a') | (1u128 << b'_');
                    }
                }
            }
            visiting.remove(&(ctx.syntax.clone(), ctx.name.clone()));
            (ascii, non_ascii)
        }
        let metas = builtins();
        for (i, &ctx) in ctxs.iter().enumerate() {
            let syn = metas[usize::from(CROSS_MASK_SYN[i])].name();
            let mask = CROSS_MASK_ASCII[i];
            let allow_other = (CROSS_MASK_NON_ASCII >> i) & 1 != 0;
            let mut visiting = std::collections::HashSet::new();
            let (exact_ascii, exact_other) = exact_context_mask(registry, syn, ctx, &mut visiting);
            assert_eq!(
                exact_ascii & !mask,
                0,
                "CROSS_MASK ASCII miss for {ctx}##{syn}: exact={exact_ascii:#x} table={mask:#x}"
            );
            if exact_other {
                assert!(allow_other, "CROSS_MASK non-ASCII miss for {ctx}##{syn}");
            }
        }
        let dox = builtin::cross_include_mask("Doxygen", "").expect("Doxygen mask");
        assert_eq!(dox, (1u128 << b'/', false));
        let comments = builtin::cross_include_mask("Comments", "").expect("Comments mask");
        assert_eq!((comments.0 >> b's') & 1, 0);
        assert_eq!((comments.0 >> b' ') & 1, 0);
    }
}
