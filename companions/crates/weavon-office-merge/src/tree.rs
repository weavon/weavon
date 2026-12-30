use super::*;
use weavon_base::xml::XmlWriter;

pub(crate) const BOOK: &str = "xl/workbook.xml";
pub(crate) const WORD: &str = "word/document.xml";
pub(crate) const SST: &str = "xl/sharedStrings.xml";
pub(crate) const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const STRICT_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
type Text = Rc<str>;
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct Skin {
    pub head: Text,
    pub tail: Text,
    pub attrs: Vec<(Text, Text)>,
    pub name: Text,
    pub text: Text,
    pub binary: Option<Rc<[u8]>>,
    pub ty: Text,
    pub fingerprint: Option<Digest32>,
    pub deleted_target: bool,
}
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    pub key: Text,
    pub kind: &'static str,
    pub tag: Text,
    pub skin: Skin,
    pub kids: Vec<Block>,
    pub ambiguous: bool,
}
impl Block {
    pub fn get(&self, attr: &str) -> Option<&str> {
        self.skin
            .attrs
            .iter()
            .find(|(k, _)| k.as_ref() == attr)
            .map(|a| a.1.as_ref())
    }
    pub fn attr(&mut self, k: &str, v: Option<&str>, f: &mut Fuel) -> Result<()> {
        if self.get(k) == v {
            return Ok(());
        }
        self.skin.attrs.retain(|(name, _)| name.as_ref() != k);
        if let Some(value) = v {
            self.skin.attrs.push((k.into(), value.into()))
        }
        self.retag(f)
    }
    pub fn retag(&mut self, f: &mut Fuel) -> Result<()> {
        let attrs: Vec<_> = self
            .skin
            .attrs
            .iter()
            .map(|(k, v)| (k.as_ref(), v.as_ref()))
            .collect();
        let name = &self.skin.name;
        let mut w = XmlWriter::new(f);
        w.start(name, &attrs)?;
        if !self.skin.text.is_empty() {
            w.text(&self.skin.text)?;
        }
        w.end(name)?;
        let s = w.finish()?;
        if self.skin.text.is_empty() {
            let (h, t) = s.split_at(s.len() - name.len() - 3);
            self.skin.head = h.into();
            self.skin.tail = t.into();
        } else {
            self.skin.head = s.into();
            self.skin.tail = "".into();
        }
        Ok(())
    }
    pub fn set_text(&mut self, s: &str, f: &mut Fuel) -> Result<()> {
        if self.skin.text.as_ref() == s && !self.skin.head.is_empty() {
            return Ok(());
        }
        self.skin.text = s.into();
        self.retag(f)
    }
    pub fn sort_items<K: Ord>(&mut self, tag: &str, key: impl Fn(&Block) -> K) {
        let relevant = |b: &&Block| b.tag.as_ref() == tag;
        if self.kids.iter().filter(relevant).is_sorted_by_key(&key) {
            return;
        }
        let mut items: Vec<_> = self
            .kids
            .iter_mut()
            .enumerate()
            .filter(|(_, n)| n.tag.as_ref() == tag)
            .map(|(i, n)| (i, std::mem::take(n)))
            .collect();
        let slots: Vec<_> = items.iter().map(|(i, _)| *i).collect();
        items.sort_by_key(|(_, n)| key(n));
        for (i, (_, n)) in slots.into_iter().zip(items) {
            self.kids[i] = n;
        }
    }
    pub fn child(&self, tag: &str) -> Option<&Self> {
        self.kids.iter().find(|n| n.tag.as_ref() == tag)
    }
    pub fn child_mut(&mut self, tag: &str) -> Option<&mut Self> {
        self.kids.iter_mut().find(|n| n.tag.as_ref() == tag)
    }
    pub fn by_key(&self, key: &str) -> Option<&Self> {
        self.kids.iter().find(|n| n.key.as_ref() == key)
    }
    pub fn by_key_mut(&mut self, key: &str) -> Option<&mut Self> {
        self.kids.iter_mut().find(|n| n.key.as_ref() == key)
    }
    pub fn value(&self, tag: &str) -> Option<&str> {
        self.child(tag).map(|n| n.skin.text.as_ref())
    }
    pub fn render(&self, out: &mut weavon_base::BoundedBuf, f: &mut Fuel) -> Result<()> {
        if let Some(data) = &self.skin.binary {
            out.extend_from_slice(data, f)?;
            return Ok(());
        }
        if !self.kids.is_empty() && self.skin.head.ends_with("/>") && !self.skin.name.is_empty() {
            let mut shell = Block {
                skin: self.skin.clone(),
                ..Block::default()
            };
            shell.retag(f)?;
            out.extend_from_slice(shell.skin.head.as_bytes(), f)?;
            for k in &self.kids {
                k.render(out, f)?
            }
            out.extend_from_slice(shell.skin.tail.as_bytes(), f)?;
            return Ok(());
        }
        out.extend_from_slice(self.skin.head.as_bytes(), f)?;
        for k in &self.kids {
            k.render(out, f)?
        }
        out.extend_from_slice(self.skin.tail.as_bytes(), f)?;
        Ok(())
    }
    pub fn bytes(&self, f: &mut Fuel) -> Result<Vec<u8>> {
        let mut out = weavon_base::BoundedBuf::new();
        self.render(&mut out, f)?;
        Ok(out.into_vec())
    }
    pub fn id(&self, path: &str) -> StableIdentity {
        let kind = if self.kind.is_empty() {
            "package_part"
        } else {
            self.kind
        };
        let key = if self.key.is_empty() { path } else { &self.key };
        StableIdentity::new(kind, key, Some(path))
    }
    fn same_skin(&self, b: &Self) -> bool {
        if let Some(a) = self.skin.fingerprint {
            return Some(a) == b.skin.fingerprint && self.skin.ty == b.skin.ty;
        }
        if matches!(self.tag.as_ref(), "row" | "c" | "sheetData" | "col") && self.tag == b.tag {
            return self.skin.attrs.len() == b.skin.attrs.len()
                && self.skin.attrs.iter().all(|(k, v)| b.get(k) == Some(v));
        }
        self.skin == b.skin
    }
    pub fn same(&self, b: &Self) -> bool {
        if self.tag.as_ref() == "c" && self.child("f").is_some() && b.child("f").is_some() {
            return self.same_skin(b)
                && self
                    .kids
                    .iter()
                    .filter(|n| n.tag.as_ref() != "v")
                    .eq(b.kids.iter().filter(|n| n.tag.as_ref() != "v"));
        }
        self.same_skin(b)
            && self.kids.len() == b.kids.len()
            && self
                .kids
                .iter()
                .zip(&b.kids)
                .all(|(a, b)| a.key == b.key && a.same(b))
    }
    pub fn charge(&self, f: &mut Fuel) -> Result<()> {
        f.reserve(size_of::<Self>() + self.skin.attrs.len() * size_of::<(Text, Text)>())?;
        f.step(1)?;
        for k in &self.kids {
            k.charge(f)?
        }
        Ok(())
    }
}

fn text_of(doc: &XmlDoc<'_>, id: NodeId) -> String {
    let mut result = String::new();
    let mut skip = 0;
    for n in doc.subtree(id) {
        if n.span.start < skip {
            continue;
        }
        match &n.kind {
            Kind::Element(e) if e.expanded.local == "rPh" => skip = n.span.end,
            Kind::Text(t) | Kind::Cdata(t) => result.push_str(t),
            _ => {}
        }
    }
    result
}

pub(crate) struct Reader<'a, 'b> {
    pub doc: &'a XmlDoc<'b>,
    pub ids: Map<NodeId, &'a StableId<'a>>,
    pub base_keys: Set<&'a str>,
    pub side: Option<Side>,
    pub word: bool,
}

impl Reader<'_, '_> {
    pub fn read(&self, n: &Node<'_>, fallback: String, f: &mut Fuel) -> Result<Block> {
        f.step(1)?;
        f.reserve(2 * size_of::<Block>() + fallback.len())?;
        let raw = self.doc.raw(n.id).ok_or(Invalid)?;
        let mut b = Block {
            key: fallback.into(),
            ..Block::default()
        };
        let Some(e) = n.element() else {
            b.skin.head = raw.into();
            return Ok(b);
        };
        let tag = e.expanded.local;
        b.tag = tag.into();
        b.skin.name = e.name.raw.into();
        let id = self.ids.get(&n.id);
        if let Some(id) = id {
            b.key = id.id.as_str().into();
            b.kind = id.rfc9().kind;
            if let Some(side) = self.side
                && (id.origin == Origin::Inserted
                    || id.origin == Origin::Ambiguous
                    || id.origin == Origin::Native && !self.base_keys.contains(id.id.as_str()))
            {
                b.key = format!("{}:{}", side.prefix(), id.id).into();
            }
            b.ambiguous = id.origin == Origin::Ambiguous;
        }
        let container = if self.word {
            matches!(
                tag,
                "document"
                    | "body"
                    | "hdr"
                    | "ftr"
                    | "tbl"
                    | "tr"
                    | "tc"
                    | "comments"
                    | "commentsEx"
                    | "footnotes"
                    | "endnotes"
                    | "styles"
                    | "sdt"
                    | "sdtContent"
            )
        } else {
            matches!(
                tag,
                "workbook"
                    | "sheets"
                    | "definedNames"
                    | "worksheet"
                    | "sheetData"
                    | "row"
                    | "c"
                    | "sst"
                    | "cols"
                    | "conditionalFormatting"
                    | "cfRule"
                    | "mergeCells"
                    | "hyperlinks"
            )
        };
        if !self.word || container {
            f.reserve(e.attributes.len().saturating_mul(80))?;
            b.skin.attrs = e
                .attributes
                .iter()
                .map(|a| (a.name.raw.into(), a.value.as_ref().into()))
                .collect();
        }
        if !container {
            b.skin.head = raw.into();
            if self.word {
                let ns = &e.expanded.namespace;
                let numeric = e.attr(ns, "id");
                let key = match tag {
                    "bookmarkEnd" | "footnote" | "endnote" | "comment" => numeric,
                    "commentEx" => e.attr(ns, "paraId"),
                    _ => None,
                };
                if let Some(value) = key {
                    b.key = format!("{tag}:{value}").into();
                    b.ambiguous = false;
                }
                if let Some(alignment) = id.and_then(|i| i.fingerprint) {
                    b.skin.fingerprint = Some(word::semantic_digest(self.doc, n.id, alignment, f)?);
                }
            } else if matches!(tag, "f" | "v" | "si" | "is" | "definedName" | "formula") {
                b.skin.text = text_of(self.doc, n.id).into()
            }
            return Ok(b);
        }
        let span = n.content_span();
        b.skin.head = self.doc.source()[n.span.start..span.start].into();
        b.skin.tail = self.doc.source()[span.end..n.span.end].into();
        let mut seen = Map::<&str, usize>::new();
        for child in self.doc.children(n.id) {
            let local = child.element().map_or("raw", |e| e.name.raw);
            let count = seen.entry(local).or_default();
            *count += 1;
            let mut item = self.read(child, format!("node:{local}:{count}"), f)?;
            if !self.word && item.tag.as_ref() == "si" {
                item.key = format!("si:{count}").into()
            }
            b.kids.push(item);
        }
        Ok(b)
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Operation {
    Open(Block, Option<Text>),
    Put(Block, Option<Text>),
    Delete,
    Skin(Skin),
    Move(Option<Text>),
}
#[derive(Clone, Debug)]
pub(crate) struct Edit {
    pub trail: Vec<Text>,
    pub op: Operation,
    pub target: StableIdentity,
    pub change: &'static str,
}
impl Edit {
    fn new(trail: &[Text], node: &Block, op: Operation, change: &'static str) -> Self {
        let mut trail = trail.to_vec();
        trail.push(node.key.clone());
        let path = &trail[0];
        let target = node.id(path);
        Self {
            trail,
            op,
            target,
            change,
        }
    }
    pub fn apply(&self, root: &mut Block, f: &mut Fuel) -> Result<()> {
        let (key, ancestors) = self.trail.split_last().ok_or(Invalid)?;
        let mut p = root;
        for name in ancestors {
            f.step(p.kids.len())?;
            p = p.by_key_mut(name).ok_or(Error::Conflict(DeletedTarget))?;
        }
        f.step(p.kids.len())?;
        let index = p.kids.iter().position(|k| k.key == *key);
        match &self.op {
            Operation::Skin(s) => {
                p.kids[index.ok_or(Error::Conflict(DeletedTarget))?].skin = s.clone()
            }
            Operation::Delete => {
                if let Some(i) = index {
                    p.kids.remove(i);
                }
            }
            Operation::Open(node, anchor) => {
                if let Some(i) = index {
                    if !p.kids[i].same_skin(node) {
                        return Err(Error::Conflict(MoveAnchorCollision));
                    }
                } else {
                    node.charge(f)?;
                    insert(p, node.clone(), anchor)?
                }
            }
            Operation::Put(node, anchor) => {
                node.charge(f)?;
                if let Some(i) = index {
                    p.kids[i] = node.clone();
                } else {
                    insert(p, node.clone(), anchor)?
                }
            }
            Operation::Move(anchor) => {
                let node = p.kids.remove(index.ok_or(Error::Conflict(DeletedTarget))?);
                insert(p, node, anchor)?;
            }
        }
        Ok(())
    }
}
fn insert(parent: &mut Block, node: Block, anchor: &Option<Text>) -> Result<()> {
    let at = match anchor {
        Some(a) => {
            parent
                .kids
                .iter()
                .position(|k| k.key == *a)
                .ok_or(Error::Conflict(MoveAnchorCollision))?
                + 1
        }
        None => 0,
    };
    parent.kids.insert(at, node);
    Ok(())
}

#[derive(Default)]
pub(crate) struct Delta {
    pub edits: Vec<Edit>,
    pub ambiguous: bool,
}
impl Delta {
    pub fn diff(
        &mut self,
        base: &Block,
        branch: &Block,
        path: &mut Vec<Text>,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(base.kids.len() + branch.kids.len())?;
        f.reserve((base.kids.len() + branch.kids.len()).saturating_mul(96))?;
        let left: Map<_, _> = base
            .kids
            .iter()
            .enumerate()
            .map(|(i, n)| (&n.key, (i, n)))
            .collect();
        let right: Set<_> = branch.kids.iter().map(|n| &n.key).collect();
        if left.len() != base.kids.len() || right.len() != branch.kids.len() {
            return Err(Invalid);
        }
        let mut prior = None;
        let sorted = matches!(
            base.tag.as_ref(),
            "sheetData"
                | "row"
                | "sst"
                | "package"
                | "comments"
                | "commentsEx"
                | "footnotes"
                | "endnotes"
                | "styles"
                | "definedNames"
        );
        let mut in_order = Set::new();
        if !sorted {
            let mut tails = vec![];
            let mut prev = Map::new();
            for b in &branch.kids {
                if let Some(&(i, _)) = left.get(&b.key) {
                    let pos = tails.partition_point(|t| *t < i);
                    if pos != 0 {
                        prev.insert(i, tails[pos - 1]);
                    }
                    if pos == tails.len() {
                        tails.push(i)
                    } else {
                        tails[pos] = i
                    }
                }
            }
            let mut tail = tails.last();
            while let Some(i) = tail {
                in_order.insert(*i);
                tail = prev.get(i);
            }
        }
        for b in &branch.kids {
            if b.ambiguous {
                self.ambiguous = true;
            }
            let anchor = if sorted { None } else { prior.clone() };
            if let Some(&(i, a)) = left.get(&b.key) {
                if !sorted && !in_order.contains(&i) {
                    self.edits
                        .push(Edit::new(path, b, Operation::Move(anchor.clone()), "move"));
                }
                if !a.same(b) {
                    if matches!(
                        b.tag.as_ref(),
                        "c" | "p" | "style" | "comment" | "footnote" | "endnote"
                    ) || a.kids.is_empty() && b.kids.is_empty()
                    {
                        let change = match b.tag.as_ref() {
                            "style" | "sheet" | "definedName" => "style_rename",
                            "comment" => "comment",
                            "c" if b.child("f").is_some() => "formula",
                            "p" if b.skin.head.contains(":ins") || b.skin.head.contains(":del") => {
                                "track"
                            }
                            _ => "replace",
                        };
                        self.edits.push(Edit::new(
                            path,
                            b,
                            Operation::Put(b.clone(), anchor),
                            change,
                        ));
                    } else {
                        if !a.same_skin(b) {
                            self.edits.push(Edit::new(
                                path,
                                b,
                                Operation::Skin(b.skin.clone()),
                                "format",
                            ))
                        }
                        path.push(b.key.clone());
                        self.diff(a, b, path, f)?;
                        path.pop();
                    }
                }
            } else if matches!(
                b.tag.as_ref(),
                "row"
                    | "definedNames"
                    | "comments"
                    | "commentsEx"
                    | "endnotes"
                    | "footnotes"
                    | "sst"
            ) || matches!(
                b.key.as_ref(),
                "word/comments.xml"
                    | "word/commentsExtended.xml"
                    | "word/footnotes.xml"
                    | "word/endnotes.xml"
                    | SST
            ) {
                let empty = Block {
                    key: b.key.clone(),
                    kind: b.kind,
                    tag: b.tag.clone(),
                    skin: b.skin.clone(),
                    ..Block::default()
                };
                self.edits.push(Edit::new(
                    path,
                    b,
                    Operation::Open(empty.clone(), anchor),
                    "insert",
                ));
                path.push(b.key.clone());
                self.diff(&empty, b, path, f)?;
                path.pop();
            } else {
                let change = if b.tag.as_ref() == "c" && b.child("f").is_some() {
                    "formula"
                } else {
                    "insert"
                };
                self.edits.push(Edit::new(
                    path,
                    b,
                    Operation::Put(b.clone(), anchor),
                    change,
                ));
            }
            prior = Some(b.key.clone());
        }
        for a in &base.kids {
            if !right.contains(&a.key) {
                self.edits
                    .push(Edit::new(path, a, Operation::Delete, "delete"))
            }
        }
        Ok(())
    }
}
