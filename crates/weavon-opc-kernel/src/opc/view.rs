use super::xml_text;
use crate::{
    Fuel, Result, Session,
    xml_ns::XmlDoc,
    zip::{Index, Member, cmp},
};
use alloc::{borrow::Cow, string::String, vec::Vec};
use core::{cmp::Ordering, iter, ops::Deref};
use weavon_base::hash::{Digest32, Sha256};

/// New content for an entry. An entry with no content is removed.
#[derive(Debug)]
pub(super) struct Change {
    pub(super) name: String,
    pub(super) data: Option<Vec<u8>>,
}

pub(super) fn find_change<'c>(changes: &'c [Change], name: &str) -> Option<&'c Change> {
    let i = changes.binary_search_by(|c| cmp(&c.name, name)).ok()?;
    Some(&changes[i])
}

#[derive(Debug, Clone, Copy)]
enum Body<'p> {
    Source(Member<'p>),
    Changed(&'p [u8]),
}

/// An entry of a package, from the source or from an edit.
#[derive(Debug, Clone, Copy)]
pub struct Entry<'p> {
    name: &'p str,
    body: Body<'p>,
}

impl<'p> Entry<'p> {
    fn changed(change: &'p Change) -> Option<Self> {
        Some(Self {
            name: &change.name,
            body: Body::Changed(change.data.as_deref()?),
        })
    }

    fn source(member: Member<'p>) -> Self {
        Self {
            name: member.name(),
            body: Body::Source(member),
        }
    }

    /// Returns the path in the archive.
    pub fn name(self) -> &'p str {
        self.name
    }

    /// Returns the size of the content.
    pub fn len(self) -> u64 {
        match self.body {
            Body::Source(member) => member.len(),
            Body::Changed(data) => data.len() as u64,
        }
    }

    /// Returns `true` when there is no content.
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// Returns the content. An entry of the source is decoded and checked each time,
    /// and the budget pays for each copy.
    pub fn read(self, s: &mut Session<'_>) -> Result<PartBytes<'p>> {
        Ok(PartBytes(match self.body {
            Body::Source(member) => Cow::Owned(member.read(s)?),
            Body::Changed(data) => Cow::Borrowed(data),
        }))
    }

    fn visit(
        self,
        s: &mut Session<'_>,
        visit: &mut dyn FnMut(&[u8], &mut Fuel) -> Result<()>,
    ) -> Result<()> {
        match self.body {
            Body::Source(member) => member.decode(s, visit),
            Body::Changed(data) => visit(data, &mut s.fuel),
        }
    }

    /// Returns the SHA-256 digest of the content, and keeps no copy of it.
    pub fn digest_sha256(self, s: &mut Session<'_>) -> Result<Digest32> {
        let mut hash = Sha256::new();
        self.visit(s, &mut |chunk, fuel| {
            fuel.step(chunk.len())?;
            hash.update(chunk);
            Ok(())
        })?;
        Ok(hash.finalize())
    }

    pub(super) fn has_content(self, mut bytes: &[u8], s: &mut Session<'_>) -> Result<bool> {
        if self.len() != bytes.len() as u64 {
            return Ok(false);
        }
        let mut same = true;
        self.visit(s, &mut |chunk, fuel| {
            fuel.step(chunk.len())?;
            let (head, rest) = bytes.split_at(chunk.len());
            same &= head == chunk;
            bytes = rest;
            Ok(())
        })?;
        Ok(same)
    }
}

/// An entry with a content type.
#[derive(Debug, Clone, Copy)]
pub struct Part<'a> {
    /// The entry.
    pub entry: Entry<'a>,
    /// The content type from `[Content_Types].xml`.
    pub content_type: &'a str,
}

impl<'a> Part<'a> {
    /// Returns the path of the part.
    pub fn name(self) -> &'a str {
        self.entry.name()
    }

    /// Returns the content in the same way as [`Entry::read`].
    pub fn read(self, s: &mut Session<'_>) -> Result<PartBytes<'a>> {
        self.entry.read(s)
    }
}

/// The content of a part, borrowed from an edit or decoded from the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartBytes<'p>(Cow<'p, [u8]>);

impl Deref for PartBytes<'_> {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl PartBytes<'_> {
    /// Returns the text of an XML part in UTF-8. It accepts UTF-8, and UTF-16 with a
    /// byte order mark.
    pub fn xml_text(&self, fuel: &mut Fuel) -> Result<Cow<'_, str>> {
        xml_text(self, fuel)
    }

    /// Parses UTF-8 bytes. For UTF-16, parse the result of [`PartBytes::xml_text`].
    pub fn xml(&self, fuel: &mut Fuel) -> Result<XmlDoc<'_>> {
        XmlDoc::parse(self, fuel)
    }
}

/// The entries of the source with the changes of the package, and then with the
/// changes of an edit that is not complete. Both lists are in the order of the names.
#[derive(Clone, Copy)]
pub(super) struct View<'v> {
    pub(super) index: Option<&'v Index<'v>>,
    pub(super) changes: &'v [Change],
    pub(super) staged: &'v [Change],
}

impl<'v> View<'v> {
    /// The most entries that the view can have, for the cost of a search.
    pub(super) fn len(self) -> usize {
        self.index.map_or(0, Index::len) + self.changes.len() + self.staged.len()
    }

    pub(super) fn find(self, name: &str) -> Option<Entry<'v>> {
        match find_change(self.staged, name).or_else(|| find_change(self.changes, name)) {
            Some(change) => Entry::changed(change),
            None => self.index?.member(name).map(Entry::source),
        }
    }

    pub(super) fn entries(self) -> impl Iterator<Item = Entry<'v>> {
        let source = self
            .index
            .into_iter()
            .flat_map(Index::sorted)
            .map(|member| (member.name(), Some(Entry::source(member))));
        overlay(overlay(source, self.changes), self.staged).filter_map(|(_, entry)| entry)
    }
}

/// An entry, or the name of a removed one.
type Slot<'v> = (&'v str, Option<Entry<'v>>);

fn overlay<'v>(
    base: impl Iterator<Item = Slot<'v>>,
    changes: &'v [Change],
) -> impl Iterator<Item = Slot<'v>> {
    let mut base = base.peekable();
    let mut changes = changes.iter().peekable();
    iter::from_fn(move || {
        let Some(change) = changes.peek() else {
            return base.next();
        };
        let order = base
            .peek()
            .map_or(Ordering::Greater, |(name, _)| cmp(name, &change.name));
        if order.is_lt() {
            return base.next();
        }
        if order.is_eq() {
            base.next();
        }
        let change = changes.next()?;
        Some((change.name.as_str(), Entry::changed(change)))
    })
}
