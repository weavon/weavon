//! The second layer: alias expansion, scalar checks and duplicate keys.
//!
//! Pandoc reports these errors after the whole text is read, in document
//! order. The duplicate keys of a mapping are checked after its entries.

use std::collections::HashMap;

use crate::error::{Fault, LineIndex, Located, Result, YamlError, is_printable};
use crate::parser::{NodeId, Raw, RawDocument, RawKind, full_tag_size, node_name};
use crate::resolve::{Value, resolve};
use crate::{Kind, Limits, Mark, Node, Style};

#[derive(Clone, Default)]
struct Info {
    mark: Mark,
    target: Option<NodeId>,
    identity: Option<usize>,
}

/// The size of an anchor leaves out the anchor names of its own node.
#[derive(Clone, Copy)]
struct Built {
    size: usize,
    height: usize,
}

struct Composer<'a, 'b> {
    lines: &'b LineIndex<'a>,
    limits: Limits,
    budget: usize,
    added: usize,
    document: &'b RawDocument,
    info: Vec<Info>,
    anchors: Vec<Option<(NodeId, Built)>>,
    path: Path,
    identities: HashMap<String, usize>,
    seen: Vec<Option<(NodeId, NodeId)>>,
}

#[derive(Default)]
struct Path {
    parts: Vec<Segment>,
    shown: Option<usize>,
    rendered: String,
    rendered_ends: Vec<usize>,
}

impl Path {
    fn pop(&mut self) {
        self.parts.pop();
        self.rendered_ends.truncate(self.parts.len());
        self.rendered
            .truncate(self.rendered_ends.last().copied().unwrap_or(0));
    }

    fn freeze(&mut self) -> Option<usize> {
        let outer = self.shown;
        self.shown = outer.or(Some(self.parts.len()));
        outer
    }
}

#[derive(Clone, Copy)]
enum Segment {
    Key(NodeId),
    Index(usize),
}

#[derive(Default)]
struct Report {
    path: Path,
    errors: Vec<Located>,
    size: usize,
}

impl Report {
    const MAX_SIZE: usize = 1 << 24;

    fn is_full(&self) -> bool {
        self.size > Self::MAX_SIZE
    }

    fn add(&mut self, error: Located) {
        self.size = self
            .size
            .saturating_add(error.message.len())
            .saturating_add(error.source.len())
            .saturating_add(size_of::<Located>() * 2);
        if self.errors.is_empty() || !self.is_full() {
            self.errors.push(error);
        }
    }
}

pub(crate) fn compose(
    document: &RawDocument,
    lines: &LineIndex<'_>,
    limits: Limits,
) -> Result<Node> {
    let mut composer = Composer {
        lines,
        limits,
        budget: own_size(document).max(limits.alias_budget),
        added: 0,
        info: vec![Info::default(); document.nodes.len()],
        anchors: vec![None; document.anchor_name_lengths.len()],
        document,
        path: Path::default(),
        identities: HashMap::new(),
        seen: Vec::new(),
    };
    composer.walk(document.root, 0)?;
    let mut report = Report::default();
    let node = composer.build(document.root, None, &mut report);
    let mut errors = report.errors.into_iter();
    match errors.next() {
        None => Ok(node),
        Some(error) => Err(fault(error, errors.collect())),
    }
}

fn fault(error: Located, more: Vec<Located>) -> Fault {
    Box::new(YamlError {
        error: Box::new(error),
        more,
    })
}

/// The size of the document in the text, as the oracle counts it. It is one
/// for each node and alias, and one for each character of a scalar, an anchor
/// name and a full tag.
fn own_size(document: &RawDocument) -> usize {
    let names: usize = document.anchor_name_lengths.iter().sum();
    let nodes = document.nodes.iter().map(|raw| {
        let content = match &raw.kind {
            RawKind::Scalar { text, .. } => text.chars().count(),
            _ => 0,
        };
        content + tag_size(raw) + 1
    });
    nodes.fold(names, usize::saturating_add)
}

fn tag_size(raw: &Raw) -> usize {
    raw.tag.as_deref().map_or(0, full_tag_size)
}

fn local_tag(raw: &Raw) -> Option<&str> {
    raw.tag
        .as_deref()
        .filter(|t| *t != "!" && !t.starts_with("!!"))
}

/// A negative zero float is not equal to a positive zero. Each NaN is equal to
/// each other NaN, and to no other value.
fn scalar_identity(text: &str, style: Style, tag: Option<&str>) -> String {
    if crate::resolve::is_nan(text, style, tag) {
        return "nan".to_string();
    }
    match resolve(text, style, tag) {
        Ok(Value::Null) => "null".to_string(),
        Ok(Value::Bool(b)) => if b { "btrue" } else { "bfalse" }.to_string(),
        Ok(Value::Integer(i)) => weavon_ast::join_text!("i", i),
        Ok(Value::Float(f)) if f == "0" && text.trim_start().starts_with('-') => "f-0".to_string(),
        Ok(Value::Float(f)) => weavon_ast::join_text!("f", f),
        _ => weavon_ast::join_text!("s", text),
    }
}

/// Writes a key in double quotes, with the escapes that Pandoc uses.
fn quote_key(key: &str) -> String {
    let mut out = String::from("\"");
    for c in key.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if is_printable(c) => out.push(c),
            c => {
                let code = u32::from(c);
                out.push_str(&match code {
                    0..=0xff => format!("\\x{code:02x}"),
                    0x100..=0xffff => format!("\\u{code:04x}"),
                    _ => format!("\\U{code:08x}"),
                });
            }
        }
    }
    out.push('"');
    out
}

fn path_key(key: &str) -> String {
    let plain = !key.is_empty()
        && !key.starts_with(['*', '?'])
        && key.chars().all(|c| {
            is_printable(c) && !c.is_whitespace() && !matches!(c, '"' | '\\' | '.' | '[' | ']')
        });
    if plain {
        key.to_string()
    } else {
        quote_key(key)
    }
}

impl<'b> Composer<'_, 'b> {
    fn raw(&self, id: NodeId) -> &'b Raw {
        &self.document.nodes[id]
    }

    /// Writes a message with the path of its node in front, as Pandoc does:
    /// `a.b[0]: message`.
    fn path_message(&self, path: &mut Path, message: &str) -> String {
        let shown = path.shown.unwrap_or(usize::MAX).min(path.parts.len());
        for part in path.parts.iter().take(shown).skip(path.rendered_ends.len()) {
            self.write_part(*part, &mut path.rendered);
            path.rendered_ends.push(path.rendered.len());
        }
        let end = shown
            .checked_sub(1)
            .and_then(|last| path.rendered_ends.get(last));
        match end.and_then(|end| path.rendered.get(..*end)) {
            None | Some("") => message.to_string(),
            Some(text) => weavon_ast::join_text!(text, ": ", message),
        }
    }

    fn write_part(&self, part: Segment, out: &mut String) {
        let key = match part {
            Segment::Index(i) => return out.push_str(&weavon_ast::join_text!("[", i, "]")),
            Segment::Key(key) => key,
        };
        if !out.is_empty() {
            out.push('.');
        }
        match &self.raw(key).kind {
            RawKind::Alias(_) => out.push_str(&self.alias_name(key)),
            RawKind::Scalar { text, .. } => out.push_str(&path_key(text)),
            _ => out.push('?'),
        }
    }

    fn alias_name(&self, alias: NodeId) -> String {
        let name = self.lines.after(self.raw(alias).pos + 1);
        weavon_ast::join_text!("*", node_name(name))
    }

    fn error(&mut self, id: NodeId, message: &str) -> Fault {
        let mut path = std::mem::take(&mut self.path);
        let message = self.path_message(&mut path, message);
        self.lines.error(self.raw(id).pos, message)
    }

    fn target(&self, id: NodeId) -> NodeId {
        self.info[id].target.unwrap_or(id)
    }

    fn walk(&mut self, id: NodeId, depth: usize) -> Result<Built> {
        crate::steps::add(1);
        let raw = self.raw(id);
        self.info[id].mark = self.lines.mark(raw.pos);
        if let Some(tag) = raw.tag.as_deref() {
            let scalar = matches!(tag, "!!str" | "!!int" | "!!float" | "!!bool" | "!!null");
            let (what, allowed) = match &raw.kind {
                RawKind::Scalar { .. } => ("scalar", !matches!(tag, "!!seq" | "!!map")),
                RawKind::Sequence(_) => ("sequence", !scalar && tag != "!!map"),
                RawKind::Mapping(_) => ("mapping", !scalar && tag != "!!seq"),
                RawKind::Alias(_) => ("alias", true),
            };
            if !allowed {
                return Err(self.error(
                    id,
                    &weavon_ast::join_text!("the tag ", tag, " cannot be used on a ", what),
                ));
            }
        }
        let mut built = Built { size: 1, height: 0 };
        let child_depth = depth.saturating_add(1);
        match &raw.kind {
            RawKind::Scalar { text, style } => {
                if let Err(message) = resolve(text, *style, raw.tag.as_deref()) {
                    return Err(self.error(id, &message));
                }
                built.size = built.size.saturating_add(text.chars().count());
            }
            RawKind::Alias(target) => built = self.alias(id, *target, depth)?,
            RawKind::Sequence(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.path.parts.push(Segment::Index(i));
                    let child = self.walk(*item, child_depth)?;
                    self.path.pop();
                    built.add(child);
                }
            }
            RawKind::Mapping(entries) => {
                for &(key, value) in entries {
                    let outer = self.path.freeze();
                    let child = self.walk(key, child_depth)?;
                    self.path.shown = outer;
                    built.add(child);
                    self.path.parts.push(Segment::Key(key));
                    let child = self.walk(value, child_depth)?;
                    self.path.pop();
                    built.add(child);
                }
                self.check_keys(id, entries)?;
            }
        }
        built.size = built.size.saturating_add(tag_size(raw));
        let anchor = (self.target(id), built);
        for &number in &raw.anchors {
            self.anchors[number] = Some(anchor);
            let name = self.document.anchor_name_lengths[number];
            built.size = built.size.saturating_add(name);
        }
        Ok(built)
    }

    fn alias(&mut self, id: NodeId, target: Option<usize>, depth: usize) -> Result<Built> {
        let name = |composer: &Self| composer.alias_name(id);
        let Some(number) = target else {
            return Err(self.error(id, &weavon_ast::join_text!("undefined alias ", name(self))));
        };
        let Some((target, built)) = self.anchors[number] else {
            let message = weavon_ast::join_text!(
                "the alias ",
                name(self),
                " refers to a node that contains it"
            );
            return Err(self.error(id, &message));
        };
        if depth.saturating_add(built.height) > self.limits.max_depth {
            let pos = self.raw(id).pos;
            return Err(self
                .lines
                .error(pos, "the YAML metadata is nested too deeply"));
        }
        self.added = self.added.saturating_add(built.size);
        if self.added > self.budget {
            let message = weavon_ast::join_text!(
                "the aliases add more than ",
                self.budget,
                " nodes and characters"
            );
            return Err(self.error(id, &message));
        }
        self.info[id].target = Some(target);
        Ok(built)
    }

    fn identity(&mut self, id: NodeId) -> usize {
        let id = self.target(id);
        if let Some(known) = self.info[id].identity {
            return known;
        }
        crate::steps::add(1);
        let raw = self.raw(id);
        let tag = local_tag(raw).unwrap_or("");
        let mut parts = Vec::new();
        let (kind, text) = match &raw.kind {
            RawKind::Scalar { text, style } if tag.is_empty() => {
                return self.number(id, scalar_identity(text, *style, raw.tag.as_deref()));
            }
            RawKind::Scalar { text, .. } => ('t', text.as_str()),
            RawKind::Alias(_) => ('a', ""),
            RawKind::Sequence(items) => {
                parts.extend(items.iter().map(|item| self.identity(*item)));
                ('[', "")
            }
            RawKind::Mapping(entries) => {
                for &(key, value) in entries {
                    let pair =
                        weavon_ast::join_text!("p", self.identity(key), ",", self.identity(value));
                    parts.push(self.intern(pair));
                }
                sort_usize(&mut parts);
                ('{', "")
            }
        };
        let mut canonical = weavon_ast::join_text!(kind, "", tag.len(), ",");
        canonical.push_str(tag);
        canonical.push_str(text);
        for part in parts {
            canonical.push_str(&weavon_ast::join_text!(part, ","));
        }
        self.number(id, canonical)
    }

    fn number(&mut self, id: NodeId, canonical: String) -> usize {
        let number = self.intern(canonical);
        self.info[id].identity = Some(number);
        number
    }

    fn intern(&mut self, canonical: String) -> usize {
        let next = self.identities.len();
        *self.identities.entry(canonical).or_insert(next)
    }

    fn check_keys(&mut self, mapping: NodeId, entries: &[(NodeId, NodeId)]) -> Result<()> {
        for &(key, _) in entries {
            let identity = self.identity(key);
            if identity >= self.seen.len() {
                self.seen.resize(self.identities.len(), None);
            }
            let first = match self.seen[identity].replace((mapping, key)) {
                Some((last, first)) if last == mapping => first,
                _ => continue,
            };
            let (shown, first_shown) = (self.shown_key(key), self.shown_key(first));
            let message = if self.is_merge_key(key) {
                "duplicate key \"<<\", merge keys are not supported".to_string()
            } else if shown.is_empty() || first_shown.is_empty() || shown == first_shown {
                named("duplicate key", &shown)
            } else {
                weavon_ast::join_text!("duplicate key ", shown, ", the same value as the first key")
            };
            let mut path = std::mem::take(&mut self.path);
            let marks = [key, first].map(|key| self.info[key].mark);
            let [error, note] = self.duplicate(&mut path, marks, &message, &first_shown);
            return Err(fault(error, vec![note]));
        }
        Ok(())
    }

    fn is_merge_key(&self, key: NodeId) -> bool {
        let raw = self.raw(self.target(key));
        matches!(&raw.kind, RawKind::Scalar { text, .. } if text == "<<")
            && local_tag(raw).is_none()
    }

    fn shown_key(&self, key: NodeId) -> String {
        match self.info[key].target {
            Some(_) => self.alias_name(key),
            None => self.shown_scalar(key),
        }
    }

    fn shown_scalar(&self, key: NodeId) -> String {
        let raw = self.raw(self.target(key));
        let RawKind::Scalar { text, style } = &raw.kind else {
            return String::new();
        };
        match resolve(text, *style, raw.tag.as_deref()) {
            Ok(Value::String(_)) => quote_key(text),
            _ => text.clone(),
        }
    }

    fn duplicate(
        &self,
        path: &mut Path,
        [key, first]: [Mark; 2],
        message: &str,
        first_shown: &str,
    ) -> [Located; 2] {
        [
            self.located(path, key, message),
            self.located(path, first, &named("the first key", first_shown)),
        ]
    }

    fn located(&self, path: &mut Path, mark: Mark, message: &str) -> Located {
        self.lines
            .located(self.lines.position(mark), self.path_message(path, message))
    }

    /// Each node in the copy of an alias has the position of the outermost
    /// alias.
    fn build(&self, id: NodeId, alias: Option<Mark>, report: &mut Report) -> Node {
        let outer = report.path.shown;
        let target = self.target(id);
        let mark = alias.unwrap_or(self.info[id].mark);
        let mut alias = alias;
        if target != id {
            report.path.freeze();
            alias = Some(mark);
        }
        let raw = self.raw(target);
        let kind = match &raw.kind {
            RawKind::Alias(_) => Kind::Sequence(Vec::new()),
            RawKind::Scalar { text, style } => {
                crate::steps::add(text.len().saturating_add(1));
                Kind::Scalar {
                    text: text.clone(),
                    style: *style,
                }
            }
            RawKind::Sequence(items) => {
                crate::steps::add(1);
                let mut nodes = Vec::with_capacity(items.len());
                for (i, item) in items.iter().enumerate() {
                    report.path.parts.push(Segment::Index(i));
                    nodes.push(self.build(*item, alias, report));
                    report.path.pop();
                }
                Kind::Sequence(nodes)
            }
            RawKind::Mapping(entries) => {
                crate::steps::add(1);
                let mut texts = HashMap::new();
                let mut nodes = Vec::with_capacity(entries.len());
                for &(key, value) in entries {
                    let errors = report.errors.len();
                    let scalar = self.report_collection_key(key, alias, report);
                    report.path.parts.push(Segment::Key(key));
                    let value = self.build(value, alias, report);
                    report.path.pop();
                    if report.errors.len() == errors {
                        self.report_same_text(key, alias, &mut texts, report);
                    }
                    // Pandoc does not convert a collection key.
                    if scalar {
                        nodes.push((self.build(key, alias, report), value));
                    }
                }
                Kind::Mapping(nodes)
            }
        };
        report.path.shown = outer;
        Node {
            mark,
            tag: raw.tag.clone(),
            kind,
        }
    }

    fn report_collection_key(&self, key: NodeId, alias: Option<Mark>, report: &mut Report) -> bool {
        let kind = match &self.raw(self.target(key)).kind {
            RawKind::Sequence(_) => "list",
            RawKind::Mapping(_) => "mapping",
            RawKind::Scalar { .. } | RawKind::Alias(_) => return true,
        };
        if !report.is_full() {
            let mark = alias.unwrap_or(self.info[key].mark);
            let message = weavon_ast::join_text!("expected a scalar key, but got a ", kind);
            let error = self.located(&mut report.path, mark, &message);
            report.add(error);
        }
        false
    }

    fn report_same_text<'s>(
        &'s self,
        key: NodeId,
        alias: Option<Mark>,
        texts: &mut HashMap<&'s str, NodeId>,
        report: &mut Report,
    ) {
        let RawKind::Scalar { text, .. } = &self.raw(self.target(key)).kind else {
            return;
        };
        let Some(&first) = texts.get(text.as_str()) else {
            texts.insert(text, key);
            return;
        };
        if !report.is_full() {
            let message = weavon_ast::join_text!(
                named("duplicate key", &self.shown_scalar(key)),
                " after conversion"
            );
            let marks = [key, first].map(|key| alias.unwrap_or(self.info[key].mark));
            let first_shown = self.shown_scalar(first);
            for error in self.duplicate(&mut report.path, marks, &message, &first_shown) {
                report.add(error);
            }
        }
    }
}

impl Built {
    fn add(&mut self, child: Built) {
        self.size = self.size.saturating_add(child.size);
        self.height = self.height.max(child.height.saturating_add(1));
    }
}

fn named(label: &str, shown: &str) -> String {
    if shown.is_empty() {
        label.to_string()
    } else {
        weavon_ast::join_text!(label, " ", shown)
    }
}

#[inline(never)]
fn sort_usize(values: &mut [usize]) {
    let len = values.len();
    let sift = |items: &mut [usize], mut root: usize, end: usize| loop {
        let mut child = root * 2 + 1;
        if child >= end {
            break;
        }
        if child + 1 < end && items[child] < items[child + 1] {
            child += 1;
        }
        if items[root] >= items[child] {
            break;
        }
        items.swap(root, child);
        root = child;
    };
    for start in (0..len / 2).rev() {
        sift(values, start, len);
    }
    for end in (1..len).rev() {
        values.swap(0, end);
        sift(values, 0, end);
    }
}
