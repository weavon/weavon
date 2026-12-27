use std::collections::BTreeMap;
use std::sync::Arc;

use super::builtin::{self, builtins, parse_builtin_lazy};
use super::{EMBEDDED_LAZY_SLOTS, EMBEDDED_REGISTRY, LazyBuiltin, Registry};
use crate::clean::{self, LazySyntax};
use crate::syntax::{
    self, Context, KeywordBudget, LIST_FLAG_ASCII_LOWER, LIST_FLAG_SORTED, ListSource,
    MAX_RESOLVED_WORDS, Syntax, WordSet,
};

struct ResolveListState<'a> {
    depth: usize,
    shared_budget: Option<&'a mut (usize, KeywordBudget)>,
    inflight: &'a mut [u64; 4],
}

impl Registry {
    pub(super) fn resolve_builtin_lazy(&self, idx: usize) -> Option<&LazyBuiltin> {
        let mut inflight = [0u64; 4];
        self.resolve_builtin_lazy_guarded(idx, &mut inflight)
    }

    pub(super) fn resolve_builtin_lazy_guarded(
        &self,
        idx: usize,
        inflight: &mut [u64; 4],
    ) -> Option<&LazyBuiltin> {
        let slots = self.builtin.as_ref()?.lazy_slots();
        let slot = slots.get(idx)?;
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
                self.resolve_builtin_keywords(&mut syntax, &lazy, inflight, MAX_RESOLVED_WORDS);
            }
            Box::new(LazyBuiltin { syntax, lazy })
        });
        if let Some(entry) = inflight.get_mut(word) {
            *entry &= !bit;
        }
        let _ = slot.set(resolved);
        slot.get()?.as_deref()
    }

    pub(crate) fn resolve_builtin_keywords(
        &self,
        syntax: &mut Syntax,
        lazy: &LazySyntax,
        inflight: &mut [u64; 4],
        word_limit: usize,
    ) {
        let mut shared = (word_limit, KeywordBudget::new());
        for context in syntax::contexts_by_name(&mut syntax.contexts) {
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
                        lazy,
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

    pub(super) fn resolve_builtin_full(&self, idx: usize) -> Option<&Syntax> {
        let slots = self.builtin.as_ref()?.full_slots();
        let slot = slots.get(idx)?;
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
            .and_then(|b| b.lazy_slots().get(syn_idx))
            .and_then(|s| s.get())
            .and_then(Option::as_deref)
            && std::ptr::eq(syntax, &entry.syntax)
        {
            (self, entry)
        } else if let Some(entry) = EMBEDDED_LAZY_SLOTS
            .get(syn_idx)
            .and_then(|s| s.get())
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

    pub(super) fn list_source<'a>(&'a self, name: &str, list: &str) -> Option<ListSource<'a>> {
        if let Some(entry) = self.overlays.get(name) {
            return entry
                .definition
                .lists
                .get(list)
                .map(|v| ListSource::Items(v.as_slice()));
        }
        if let Some(slots) = self.builtin.as_ref().map(super::BuiltinSlots::lazy_slots)
            && let Ok(idx) = builtins().binary_search_by_key(&name, |m| m.name())
        {
            if let Some(Some(entry)) = slots.get(idx).and_then(|s| s.get()) {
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
            .and_then(|b| b.lazy_slots().get(syn_idx))
            .and_then(|s| s.get())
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
}
