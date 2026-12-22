//! The second layer: alias expansion, scalar checks and duplicate keys.
//!
//! Pandoc reports these errors after the whole text is read, in document
//! order. The duplicate keys of a mapping are checked after its entries.
//!
//! The composer first builds an arena of nodes. An alias is a second
//! reference to the node of its anchor, so an anchor costs no copy. The
//! last step builds the [`Node`] tree and copies a node at each alias; the
//! alias budget bounds these copies. That step reports each key that is a
//! collection and each pair of keys with the same text.

use std::collections::HashMap;

use crate::error::{LineIndex, Located, YamlError, is_printable};
use crate::parser::{Raw, RawDocument, RawKind, full_tag_size, node_name};
use crate::resolve::{Value, resolve};
use crate::{Kind, Limits, Mark, Node, Style};

type Result<T> = std::result::Result<T, YamlError>;

/// The tags of the core schema for scalars.
const SCALAR_TAGS: [&str; 5] = ["!!str", "!!int", "!!float", "!!bool", "!!null"];

/// A node in the arena.
struct Entry {
    mark: Mark,
    tag: Option<String>,
    kind: EntryKind,
    /// The number of its YAML value, for the duplicate check of keys.
    identity: Option<usize>,
}

enum EntryKind {
    Scalar { text: String, style: Style },
    Sequence(Vec<Use>),
    Mapping(Vec<(Use, Use)>),
}

/// A use of an arena node: in its own place, or at an alias.
#[derive(Clone, Copy)]
struct Use {
    id: usize,
    /// The position of an alias, which each node of the copy takes.
    alias: Option<Mark>,
}

/// A built node, its size in nodes and characters, and its height.
struct Built {
    used: Use,
    size: usize,
    height: usize,
}

struct Composer<'a, 'b> {
    lines: &'b LineIndex<'a>,
    limits: Limits,
    budget: usize,
    added: usize,
    arena: Vec<Entry>,
    /// The arena node, the size and the height of each complete anchor.
    anchors: Vec<Option<Built>>,
    path: Path,
    /// The number of each YAML value. Equal values have equal numbers.
    identities: HashMap<Identity, usize>,
}

/// The path of a node, for error messages.
#[derive(Default)]
struct Path {
    parts: Vec<Segment>,
    /// The number of parts that an error shows, inside a key or an alias.
    shown: Option<usize>,
}

impl Path {
    /// Keeps the shown path for the nodes below. Returns the value to restore.
    fn freeze(&mut self) -> Option<usize> {
        let outer = self.shown;
        self.shown = outer.or(Some(self.parts.len()));
        outer
    }
}

/// A part of the path of a node.
#[derive(Clone, Copy)]
enum Segment {
    Key(Use),
    Index(usize),
}

/// The errors of the last step.
#[derive(Default)]
struct Report {
    path: Path,
    errors: Vec<Located>,
    /// The size of the source lines in the errors.
    size: usize,
}

impl Report {
    /// The largest size of the source lines. More errors are not collected.
    const MAX_SIZE: usize = 1 << 24;

    fn is_full(&self) -> bool {
        self.size > Self::MAX_SIZE
    }

    fn add(&mut self, error: Located) {
        self.size = self.size.saturating_add(error.source.len());
        self.errors.push(error);
    }
}

pub(crate) fn compose(
    document: RawDocument,
    lines: &LineIndex<'_>,
    limits: Limits,
) -> Result<Node> {
    let own = own_size(&document.root, &document.anchor_name_lengths);
    let mut composer = Composer {
        lines,
        limits,
        budget: own.max(limits.alias_budget),
        added: 0,
        arena: Vec::new(),
        anchors: Vec::new(),
        path: Path::default(),
        identities: HashMap::new(),
    };
    composer
        .anchors
        .resize_with(document.anchor_name_lengths.len(), || None);
    let root = composer.walk(document.root, 0)?.used;
    let mut report = Report::default();
    let node = composer.build(root, None, &mut report);
    let mut errors = report.errors.into_iter();
    match errors.next() {
        None => Ok(node),
        Some(error) => Err(YamlError {
            error: Box::new(error),
            more: errors.collect(),
        }),
    }
}

/// The size of a node in the text, as the oracle counts it. It is one for
/// each node and alias, and one for each character of a scalar, an anchor
/// name and a full tag.
fn own_size(raw: &Raw, anchor_name_lengths: &[usize]) -> usize {
    let tag = raw.tag.as_deref().map_or(0, full_tag_size);
    let properties = raw
        .anchors
        .iter()
        .filter_map(|id| anchor_name_lengths.get(*id))
        .fold(tag, |sum, size| sum.saturating_add(*size));
    let content = match &raw.kind {
        RawKind::Scalar { text, .. } => text.chars().count(),
        RawKind::Alias { .. } => 0,
        RawKind::Sequence(items) => items.iter().fold(0, |sum: usize, item| {
            sum.saturating_add(own_size(item, anchor_name_lengths))
        }),
        RawKind::Mapping(entries) => entries.iter().fold(0, |sum: usize, (k, v)| {
            sum.saturating_add(own_size(k, anchor_name_lengths))
                .saturating_add(own_size(v, anchor_name_lengths))
        }),
    };
    properties.saturating_add(content).saturating_add(1)
}

/// The YAML value of a node: its type and its value.
#[derive(PartialEq, Eq, Hash)]
enum Identity {
    Null,
    Bool(bool),
    Integer(i64),
    Float(String),
    /// Each NaN is equal to each other NaN, and to no other value.
    NaN,
    String(String),
    /// A scalar with a tag that is not a tag of the core schema.
    Tagged(String, String),
    /// A sequence: its tag and the numbers of its items.
    Sequence(Option<String>, Vec<usize>),
    /// A mapping: its tag and the numbers of its entries, in number order.
    Mapping(Option<String>, Vec<(usize, usize)>),
}

/// The identity of a scalar. A negative zero float is not equal to a positive
/// zero.
fn scalar_identity(text: &str, style: Style, tag: Option<&str>) -> Identity {
    if let Some(tag) = local_tag(tag) {
        return Identity::Tagged(tag, text.to_string());
    }
    if crate::resolve::is_nan(text, style, tag) {
        return Identity::NaN;
    }
    match resolve(text, style, tag) {
        Ok(Value::Null) => Identity::Null,
        Ok(Value::Bool(b)) => Identity::Bool(b),
        Ok(Value::Integer(i)) => Identity::Integer(i),
        Ok(Value::Float(f)) if f == "0" && text.trim_start().starts_with('-') => {
            Identity::Float("-0".to_string())
        }
        Ok(Value::Float(f)) => Identity::Float(f),
        _ => Identity::String(text.to_string()),
    }
}

/// The tag when it is not the non-specific tag and not a core tag.
fn local_tag(tag: Option<&str>) -> Option<String> {
    tag.filter(|t| *t != "!" && !t.starts_with("!!"))
        .map(str::to_string)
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

/// Writes a scalar key as a part of a path. A key that can look like another
/// part of the path is in quotes.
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

impl Composer<'_, '_> {
    /// Writes a message with the path of its node in front, as Pandoc does:
    /// `a.b[0]: message`.
    fn path_message(&self, path: &Path, message: &str) -> String {
        let mut out = String::new();
        for part in path.parts.iter().take(path.shown.unwrap_or(usize::MAX)) {
            match part {
                Segment::Key(key) => {
                    if !out.is_empty() {
                        out.push('.');
                    }
                    match (key.alias, self.entry(*key).map(|e| &e.kind)) {
                        (Some(mark), _) => {
                            out.push('*');
                            out.push_str(self.alias_name(mark));
                        }
                        (None, Some(EntryKind::Scalar { text, .. })) => {
                            out.push_str(&path_key(text));
                        }
                        (None, _) => out.push('?'),
                    }
                }
                Segment::Index(i) => out.push_str(&format!("[{i}]")),
            }
        }
        if out.is_empty() {
            message.to_string()
        } else {
            format!("{out}: {message}")
        }
    }

    /// The name of the alias at a mark, without its `*`.
    fn alias_name(&self, mark: Mark) -> &str {
        let rest = self.lines.after(mark);
        node_name(rest.strip_prefix('*').unwrap_or(rest))
    }

    fn error(&self, pos: usize, message: &str) -> YamlError {
        self.lines
            .error(pos, self.path_message(&self.path, message))
    }

    fn entry(&self, used: Use) -> Option<&Entry> {
        self.arena.get(used.id)
    }

    fn push(&mut self, entry: Entry) -> Use {
        self.arena.push(entry);
        Use {
            id: self.arena.len() - 1,
            alias: None,
        }
    }

    fn walk(&mut self, raw: Raw, depth: usize) -> Result<Built> {
        let Raw {
            pos,
            tag,
            anchors,
            kind,
        } = raw;
        crate::steps::add(1);
        let mark = self.lines.mark(pos);
        if let Some(tag) = tag.as_deref() {
            let (what, allowed) = match &kind {
                RawKind::Scalar { .. } => ("scalar", !matches!(tag, "!!seq" | "!!map")),
                RawKind::Sequence(_) => ("sequence", !SCALAR_TAGS.contains(&tag) && tag != "!!map"),
                RawKind::Mapping(_) => ("mapping", !SCALAR_TAGS.contains(&tag) && tag != "!!seq"),
                RawKind::Alias { .. } => ("alias", true),
            };
            if !allowed {
                return Err(self.error(pos, &format!("the tag {tag} cannot be used on a {what}")));
            }
        }
        let built = match kind {
            RawKind::Scalar { text, style } => {
                if let Err(message) = resolve(&text, style, tag.as_deref()) {
                    return Err(self.error(pos, &message));
                }
                let size = text.chars().count().saturating_add(1);
                let used = self.push(Entry {
                    mark,
                    tag,
                    kind: EntryKind::Scalar { text, style },
                    identity: None,
                });
                Built {
                    used,
                    size,
                    height: 0,
                }
            }
            RawKind::Alias { name, target } => self.alias(pos, mark, &name, target, depth)?,
            RawKind::Sequence(items) => {
                let mut uses = Vec::with_capacity(items.len());
                let (mut size, mut height) = (1usize, 0usize);
                for (i, item) in items.into_iter().enumerate() {
                    self.path.parts.push(Segment::Index(i));
                    let child = self.walk(item, depth.saturating_add(1))?;
                    self.path.parts.pop();
                    size = size.saturating_add(child.size);
                    height = height.max(child.height.saturating_add(1));
                    uses.push(child.used);
                }
                let used = self.push(Entry {
                    mark,
                    tag,
                    kind: EntryKind::Sequence(uses),
                    identity: None,
                });
                Built { used, size, height }
            }
            RawKind::Mapping(entries) => {
                let mut pairs = Vec::with_capacity(entries.len());
                let (mut size, mut height) = (1usize, 0usize);
                for (key, value) in entries {
                    let outer = self.path.freeze();
                    let key = self.walk(key, depth.saturating_add(1))?;
                    self.path.shown = outer;
                    self.path.parts.push(Segment::Key(key.used));
                    let value = self.walk(value, depth.saturating_add(1))?;
                    self.path.parts.pop();
                    size = size.saturating_add(key.size).saturating_add(value.size);
                    height = height
                        .max(key.height.saturating_add(1))
                        .max(value.height.saturating_add(1));
                    pairs.push((key.used, value.used));
                }
                self.check_keys(&pairs)?;
                let used = self.push(Entry {
                    mark,
                    tag,
                    kind: EntryKind::Mapping(pairs),
                    identity: None,
                });
                Built { used, size, height }
            }
        };
        for id in anchors {
            if let Some(slot) = self.anchors.get_mut(id) {
                *slot = Some(Built {
                    used: built.used,
                    size: built.size,
                    height: built.height,
                });
            }
        }
        Ok(built)
    }

    fn alias(
        &mut self,
        pos: usize,
        mark: Mark,
        name: &str,
        target: Option<usize>,
        depth: usize,
    ) -> Result<Built> {
        let Some(id) = target else {
            return Err(self.error(pos, &format!("undefined alias *{name}")));
        };
        let Some(Some(anchor)) = self.anchors.get(id) else {
            return Err(self.error(
                pos,
                &format!("the alias *{name} refers to a node that contains it"),
            ));
        };
        let (target, size, height) = (anchor.used, anchor.size, anchor.height);
        if depth.saturating_add(height) > self.limits.max_depth {
            return Err(self
                .lines
                .error(pos, "the YAML metadata is nested too deeply"));
        }
        let added = self.added.saturating_add(size);
        if added > self.budget {
            return Err(self.error(
                pos,
                &format!(
                    "the aliases add more than {} nodes and characters",
                    self.budget
                ),
            ));
        }
        self.added = added;
        Ok(Built {
            used: Use {
                id: target.id,
                alias: Some(mark),
            },
            size,
            height,
        })
    }

    fn mark_of(&self, used: Use) -> Mark {
        used.alias
            .or_else(|| self.entry(used).map(|e| e.mark))
            .unwrap_or_default()
    }

    /// The number of the YAML value of a node.
    fn identity(&mut self, id: usize) -> usize {
        let Some(entry) = self.arena.get(id) else {
            return usize::MAX;
        };
        if let Some(known) = entry.identity {
            return known;
        }
        crate::steps::add(1);
        let tag = local_tag(entry.tag.as_deref());
        let identity = match &entry.kind {
            EntryKind::Scalar { text, style } => {
                scalar_identity(text, *style, entry.tag.as_deref())
            }
            EntryKind::Sequence(items) => {
                let items = items.clone();
                Identity::Sequence(tag, items.iter().map(|u| self.identity(u.id)).collect())
            }
            EntryKind::Mapping(pairs) => {
                let pairs = pairs.clone();
                let mut ids: Vec<(usize, usize)> = pairs
                    .iter()
                    .map(|(k, v)| (self.identity(k.id), self.identity(v.id)))
                    .collect();
                ids.sort_unstable();
                Identity::Mapping(tag, ids)
            }
        };
        let next = self.identities.len();
        let number = *self.identities.entry(identity).or_insert(next);
        if let Some(entry) = self.arena.get_mut(id) {
            entry.identity = Some(number);
        }
        number
    }

    /// Checks the keys of a mapping for equal YAML values.
    fn check_keys(&mut self, pairs: &[(Use, Use)]) -> Result<()> {
        let mut seen: HashMap<usize, Use> = HashMap::new();
        for &(key, _) in pairs {
            let Some(first) = seen.insert(self.identity(key.id), key) else {
                continue;
            };
            let (shown, first_shown) = (self.shown_key(key), self.shown_key(first));
            let message = if self.is_merge_key(key) {
                "duplicate key \"<<\", merge keys are not supported".to_string()
            } else if shown.is_empty() || first_shown.is_empty() || shown == first_shown {
                named("duplicate key", &shown)
            } else {
                format!("duplicate key {shown}, the same value as the first key")
            };
            let marks = (self.mark_of(key), self.mark_of(first));
            let [error, note] = self.duplicate(&self.path, marks, &message, &first_shown);
            return Err(YamlError {
                error: Box::new(error),
                more: vec![note],
            });
        }
        Ok(())
    }

    fn is_merge_key(&self, key: Use) -> bool {
        self.entry(key).is_some_and(|entry| {
            matches!(&entry.kind, EntryKind::Scalar { text, .. } if text == "<<")
                && local_tag(entry.tag.as_deref()).is_none()
        })
    }

    /// The text of a key in an error: an alias as in the source, a string in
    /// quotes, another scalar as in the source, and no text for a collection.
    fn shown_key(&self, key: Use) -> String {
        match key.alias {
            Some(mark) => format!("*{}", self.alias_name(mark)),
            None => self.shown_scalar(key),
        }
    }

    fn shown_scalar(&self, key: Use) -> String {
        let Some(entry) = self.entry(key) else {
            return String::new();
        };
        let EntryKind::Scalar { text, style } = &entry.kind else {
            return String::new();
        };
        match resolve(text, *style, entry.tag.as_deref()) {
            Ok(Value::String(_)) => quote_key(text),
            _ => text.clone(),
        }
    }

    /// The error at a second key and the note at the first key.
    fn duplicate(
        &self,
        path: &Path,
        (key, first): (Mark, Mark),
        message: &str,
        first_shown: &str,
    ) -> [Located; 2] {
        [
            self.located(path, key, message),
            self.located(path, first, &named("the first key", first_shown)),
        ]
    }

    fn located(&self, path: &Path, mark: Mark, message: &str) -> Located {
        self.lines
            .located(self.lines.position(mark), self.path_message(path, message))
    }

    /// Builds the tree of a use, and reports its keys that are collections or
    /// have the text of an earlier key. Each node of an alias copy has the
    /// position and the path of the alias. The depth checks of the walk bound
    /// the recursion.
    fn build(&self, used: Use, alias: Option<Mark>, report: &mut Report) -> Node {
        let outer = report.path.shown;
        if used.alias.is_some() {
            report.path.freeze();
        }
        let alias = alias.or(used.alias);
        let Some(entry) = self.entry(used) else {
            return Node {
                mark: Mark::default(),
                tag: None,
                kind: Kind::Scalar {
                    text: String::new(),
                    style: Style::Plain,
                },
            };
        };
        let kind = match &entry.kind {
            EntryKind::Scalar { text, style } => {
                crate::steps::add(text.len().saturating_add(1));
                Kind::Scalar {
                    text: text.clone(),
                    style: *style,
                }
            }
            EntryKind::Sequence(items) => {
                crate::steps::add(1);
                let mut nodes = Vec::with_capacity(items.len());
                for (i, item) in items.iter().enumerate() {
                    report.path.parts.push(Segment::Index(i));
                    nodes.push(self.build(*item, alias, report));
                    report.path.parts.pop();
                }
                Kind::Sequence(nodes)
            }
            EntryKind::Mapping(pairs) => {
                crate::steps::add(1);
                let mut texts = HashMap::new();
                let mut nodes = Vec::with_capacity(pairs.len());
                for (key, value) in pairs {
                    let errors = report.errors.len();
                    let scalar = self.report_collection_key(*key, alias, report);
                    report.path.parts.push(Segment::Key(*key));
                    let value = self.build(*value, alias, report);
                    report.path.parts.pop();
                    if report.errors.len() == errors {
                        self.report_same_text(*key, alias, &mut texts, report);
                    }
                    // Pandoc does not convert a collection key.
                    if scalar {
                        nodes.push((self.build(*key, alias, report), value));
                    }
                }
                Kind::Mapping(nodes)
            }
        };
        report.path.shown = outer;
        Node {
            mark: alias.unwrap_or(entry.mark),
            tag: entry.tag.clone(),
            kind,
        }
    }

    /// Reports a key that is not a scalar. Returns `true` for a scalar key.
    fn report_collection_key(&self, key: Use, alias: Option<Mark>, report: &mut Report) -> bool {
        let kind = match self.entry(key).map(|e| &e.kind) {
            Some(EntryKind::Sequence(_)) => "list",
            Some(EntryKind::Mapping(_)) => "mapping",
            Some(EntryKind::Scalar { .. }) | None => return true,
        };
        if !report.is_full() {
            let mark = alias.unwrap_or(self.mark_of(key));
            let message = format!("expected a scalar key, but got a {kind}");
            report.add(self.located(&report.path, mark, &message));
        }
        false
    }

    /// Reports a key with the text of an earlier key. `texts` has the keys
    /// without an error in their entry.
    fn report_same_text<'s>(
        &'s self,
        key: Use,
        alias: Option<Mark>,
        texts: &mut HashMap<&'s str, Use>,
        report: &mut Report,
    ) {
        let Some(EntryKind::Scalar { text, .. }) = self.entry(key).map(|e| &e.kind) else {
            return;
        };
        let Some(&first) = texts.get(text.as_str()) else {
            texts.insert(text, key);
            return;
        };
        if !report.is_full() {
            let message = named("duplicate key", &self.shown_scalar(key));
            let message = format!("{message} after conversion");
            let marks = [key, first].map(|used| alias.unwrap_or(self.mark_of(used)));
            let first_shown = self.shown_scalar(first);
            for error in self.duplicate(&report.path, marks.into(), &message, &first_shown) {
                report.add(error);
            }
        }
    }
}

/// Writes the shown text of a key after `label`. An empty key has no text.
fn named(label: &str, shown: &str) -> String {
    if shown.is_empty() {
        label.to_string()
    } else {
        format!("{label} {shown}")
    }
}
