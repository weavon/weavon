//! Which definition a contract term means in each clause.

use super::{
    Symbol,
    input::{Clause, ClauseKind, Documents, Role, acyclic},
    types::{Listing, Names},
};
use crate::{
    Error, R, V,
    grammar::{item_id, line, require},
    json::closed,
    text::term_key,
    wire::names,
};
use weavon_base::Fuel;

names! {
    /// Wider scopes come first.
    ScopeKind {
        Document = "document_wide",
        Exhibit = "exhibit_scoped",
        Article = "article_scoped",
        Section = "section_scoped",
    }
    Unresolved {
        Undefined = "undefined_term",
        Ambiguous = "ambiguous_shadow",
        OutOfScope = "out_of_scope",
    }
}

struct Term {
    kind: ScopeKind,
    node: Symbol,
    definition: usize,
    shadows: Option<usize>,
    key: V<u32>,
}

/// The clauses and documents that decide where a definition applies.
pub(super) struct Scopes<'a> {
    pub(super) names: &'a Names,
    pub(super) documents: &'a Documents,
    pub(super) clause_ids: &'a [Symbol],
    pub(super) clauses: &'a [Clause],
}

impl Scopes<'_> {
    /// Check each definition and require each reference to name its nearest one.
    pub(super) fn check(
        &self,
        terms: &Listing<'_>,
        references: &Listing<'_>,
        f: &mut Fuel,
    ) -> R<()> {
        let mut all = V::new();
        for &node in terms.nodes.iter() {
            let required = [
                "term_id",
                "canonical_term",
                "scope_kind",
                "scope_node_id",
                "definition_clause_id",
            ];
            let o = closed(node, &required, &["shadows_term_id"], f)?;
            let (text, node) = (o.text("canonical_term")?, o.text("scope_node_id")?);
            require(line(text) && item_id(node))?;
            let id = o.text("definition_clause_id")?;
            let definition = self.names.index(self.clause_ids, id, f)?;
            require(self.clauses[definition].kind != ClauseKind::Structural)?;
            let shadows = match o.find("shadows_term_id") {
                Some(id) => Some(self.names.index(&terms.ids, crate::json::text(id)?, f)?),
                None => None,
            };
            let term = Term {
                kind: ScopeKind::read(o.at("scope_kind")?)?,
                node: self.names.find(node, f)?,
                definition,
                shadows,
                key: term_key(text, f)?,
            };
            all.push(term, f)?;
        }
        let mut edges = V::new();
        for (at, term) in all.iter().enumerate() {
            let Some(shadowed) = term.shadows else {
                continue;
            };
            f.step(term.key.len())?;
            require(shadowed != at && *term.key == *all[shadowed].key)?;
            edges.push((at, shadowed), f)?;
        }
        acyclic(all.len(), edges, f)?;

        for &node in references.nodes.iter() {
            let target = if node.get("resolved_term_id").is_some() {
                "resolved_term_id"
            } else {
                "unresolved_reason"
            };
            let o = closed(
                node,
                &["ref_id", "clause_id", "surface_text", target],
                &[],
                f,
            )?;
            require(line(o.text("surface_text")?))?;
            let clause = self.names.index(self.clause_ids, o.text("clause_id")?, f)?;
            if target == "unresolved_reason" {
                Unresolved::read(o.at(target)?)?;
                continue;
            }
            let at = self.names.index(&terms.ids, o.text(target)?, f)?;
            if !self.applies(&all[at], clause) {
                return Err(Error::Inventory);
            }
            for other in 0..all.len() {
                f.step(
                    all[at].key.len() + self.documents.all.len() + self.clauses[clause].scope.len(),
                )?;
                if other != at
                    && *all[other].key == *all[at].key
                    && self.applies(&all[other], clause)
                    && self.narrower(&all, other, at, clause, f)?
                {
                    return Err(Error::Inventory);
                }
            }
        }
        Ok(())
    }

    fn applies(&self, term: &Term, clause: usize) -> bool {
        let own = &self.clauses[clause];
        if clause == term.definition {
            return true;
        }
        // A path can name any node, so it cannot widen a document-wide term.
        if term.kind != ScopeKind::Document && own.scope.contains(&term.node) {
            return true;
        }
        if !matches!(term.kind, ScopeKind::Document | ScopeKind::Exhibit) {
            return false;
        }
        let home = self.clauses[term.definition].document;
        if own.document == home || self.documents.replaces(own.document, home) {
            return true;
        }
        let role = |at: usize| self.documents.all[at].role;
        let peers = self.documents.all.iter().filter(|x| x.role == role(home));
        let owns = peers.count() == 1 || self.documents.base == Some(home);
        let attached = matches!(
            role(own.document),
            Role::Exhibit | Role::Schedule | Role::Rider
        );
        term.kind == ScopeKind::Document
            && owns
            && match role(home) {
                Role::MainAgreement | Role::Regulation => attached,
                Role::Statute => attached || role(own.document) == Role::Regulation,
                _ => false,
            }
    }

    /// Whether term `a` is a nearer definition than term `b` in one clause.
    fn narrower(&self, all: &[Term], a: usize, b: usize, clause: usize, f: &mut Fuel) -> R<bool> {
        let mut shadows = |from: usize, to: usize| {
            let mut at = all[from].shadows;
            while let Some(next) = at {
                f.step(1)?;
                if next == to {
                    return Ok(true);
                }
                at = all[next].shadows;
            }
            Ok::<_, Error>(false)
        };
        if shadows(a, b)? {
            return Ok(true);
        }
        if shadows(b, a)? {
            return Ok(false);
        }
        let (a, b) = (&all[a], &all[b]);
        if a.kind != b.kind {
            return Ok(a.kind > b.kind);
        }
        let home = |term: &Term| self.clauses[term.definition].document;
        let (from_a, from_b) = (home(a), home(b));
        if self.documents.replaces(from_a, from_b) {
            return Ok(true);
        }
        if self.documents.replaces(from_b, from_a) {
            return Ok(false);
        }
        let own = &self.clauses[clause];
        if (from_a == own.document) != (from_b == own.document) {
            return Ok(from_a == own.document);
        }
        let depth = |term: &Term| own.scope.iter().position(|x| *x == term.node);
        Ok(matches!((depth(a), depth(b)), (Some(a), Some(b)) if a > b))
    }
}
