use crate::gather::Put as _;
use std::collections::VecDeque;
use std::io::Write;

use crate::dests::{NamedDests, Target};
use crate::doc::{CosDoc, resolve_readable};
use crate::error::{Fault, Result, skip_damage};
use crate::limits::{CosLimits, Limit};
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, ObjRef, Object};
use crate::output::{Body, Layout, StreamBytes, Trailer, write_file};
use crate::overlay::{Data, Node, Overlay, Stream, node_of};
use crate::serialize::{TooLong, write_capped, write_dict_capped};
use crate::xref::Version;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unreadable {
    Null,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Destinations {
    Keep,
    Rewrite,
}

#[derive(Clone, Copy)]
pub(crate) struct Source<'a, 's> {
    pub(crate) index: usize,
    pub(crate) doc: &'a CosDoc<'s>,
    pub(crate) overlay: Option<&'a Overlay<'a, 's>>,
}

impl<'a, 's> Source<'a, 's> {
    pub(crate) fn plain(index: usize, doc: &'a CosDoc<'s>) -> Self {
        Source {
            index,
            doc,
            overlay: None,
        }
    }

    fn get(self, r: ObjRef) -> Result<Node> {
        match self.overlay {
            Some(overlay) => overlay.get(r),
            None => Ok(node_of(self.doc.load_object(r)?)),
        }
    }
}

pub(crate) struct Copier<'a, 's> {
    limits: &'a CosLimits,
    unreadable: Unreadable,
    destinations: Destinations,
    redirects: CosMap<(usize, ObjRef), Object>,
    pages: CosMap<(usize, ObjRef), Option<ObjRef>>,
    parent_keys: CosMap<(usize, ObjRef), (&'static str, i64)>,
    dropped: CosSet<(usize, ObjRef)>,
    stand_ins: CosMap<(usize, ObjRef), ObjRef>,
    lender: Option<Source<'a, 's>>,
    copied: CosMap<(usize, ObjRef), ObjRef>,
    queue: VecDeque<(Source<'a, 's>, ObjRef, ObjRef)>,
    bodies: Vec<Body<'s>>,
    planned_len: u64,
    dests: Vec<Option<NamedDests>>,
}

impl<'a, 's> Copier<'a, 's> {
    #[inline(never)]
    pub(crate) fn new(
        limits: &'a CosLimits,
        unreadable: Unreadable,
        destinations: Destinations,
    ) -> Self {
        Copier {
            limits,
            unreadable,
            destinations,
            redirects: CosMap::new(),
            pages: CosMap::new(),
            parent_keys: CosMap::new(),
            dropped: CosSet::new(),
            stand_ins: CosMap::new(),
            lender: None,
            copied: CosMap::new(),
            queue: VecDeque::new(),
            bodies: Vec::new(),
            planned_len: 0,
            dests: Vec::new(),
        }
    }

    pub(crate) fn reserve(&mut self) -> Result<ObjRef> {
        self.limits.check()?;
        let num = u32::try_from(self.bodies.len() + 1)
            .ok()
            .filter(|&num| num < self.limits.max_objects)
            .ok_or_else(|| Fault::limit(Limit::Objects))?;
        let r = ObjRef::new(num, 0);
        let bytes = self.object_bytes(r, &Object::Null)?;
        let body = Body::Object(bytes);
        let added = body.len(num);
        self.bodies.put(body);
        self.planned_len = self.planned_len.saturating_add(added);
        if self.planned_len > self.limits.max_output_len {
            return Err(Fault::limit(Limit::OutputLen));
        }
        Ok(r)
    }

    pub(crate) fn put(&mut self, r: ObjRef, object: &Object) -> Result<()> {
        let bytes = self.object_bytes(r, object)?;
        self.set_body(r.num, Body::Object(bytes))
    }

    fn object_bytes(&self, r: ObjRef, object: &Object) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        write_capped(object, &mut out, self.room(r.num)).map_err(output_len)?;
        Ok(out)
    }

    fn room(&self, num: u32) -> usize {
        let replaced = self
            .bodies
            .get((num - 1) as usize)
            .map_or(0, |body| body.len(num));
        let used = self.planned_len.saturating_sub(replaced);
        let room = self.limits.max_output_len.saturating_sub(used);
        usize::try_from(room).unwrap_or(usize::MAX)
    }

    fn set_body(&mut self, num: u32, body: Body<'s>) -> Result<()> {
        let added = body.len(num);
        let slot = &mut self.bodies[(num - 1) as usize];
        let replaced = std::mem::replace(slot, body).len(num);
        self.planned_len = self
            .planned_len
            .saturating_sub(replaced)
            .saturating_add(added);
        if self.planned_len > self.limits.max_output_len {
            return Err(Fault::limit(Limit::OutputLen));
        }
        Ok(())
    }

    pub(crate) fn redirect(&mut self, source: Source<'a, 's>, from: ObjRef, to: Object) {
        self.redirects.insert((source.index, from), to);
    }

    pub(crate) fn map_page(&mut self, source: Source<'a, 's>, from: ObjRef, to: Option<ObjRef>) {
        self.pages.insert((source.index, from), to);
    }

    pub(crate) fn check(&self) -> Result<()> {
        self.limits.check()
    }

    pub(crate) fn has_page(&self, source: Source<'a, 's>, r: ObjRef) -> bool {
        self.pages.contains_key(&(source.index, r))
    }

    pub(crate) fn selected(&self, source: Source<'a, 's>, page: ObjRef) -> Result<bool> {
        self.pages
            .get(&(source.index, page))
            .map(Option::is_some)
            .ok_or_else(|| Fault::malformed(0, cold!("a structure element names an unknown page")))
    }

    pub(crate) fn omitted(&self, source: Source<'a, 's>, r: ObjRef) -> bool {
        let key = (source.index, r);
        match self.lender {
            Some(lender) if lender.index != source.index => !self.stand_ins.contains_key(&key),
            _ => self.dropped.contains(&key),
        }
    }

    pub(crate) fn lend_from(&mut self, source: Source<'a, 's>) {
        self.lender = Some(source);
    }

    pub(crate) fn stand_in(&mut self, source: Source<'a, 's>, from: ObjRef, to: ObjRef) -> bool {
        let key = (source.index, from);
        if self.stand_ins.contains_key(&key) {
            return false;
        }
        self.stand_ins.insert(key, to);
        true
    }

    fn stand_in_of(
        &self,
        source: Source<'a, 's>,
        from: ObjRef,
    ) -> Option<(Source<'a, 's>, ObjRef)> {
        Some((self.lender?, *self.stand_ins.get(&(source.index, from))?))
    }

    /// Returns the stream of the new file that holds the marked content of
    /// `page`, when the content is in a form XObject and not in the page.
    pub(crate) fn content_form(
        &mut self,
        source: Source<'a, 's>,
        page: ObjRef,
    ) -> Result<Option<ObjRef>> {
        match self.stand_in_of(source, page) {
            Some((lender, to)) if !self.has_page(lender, to) => self.enqueue(lender, to).map(Some),
            _ => Ok(None),
        }
    }

    pub(crate) fn parent_key(
        &mut self,
        source: Source<'a, 's>,
        from: ObjRef,
        name: &'static str,
    ) -> Result<i64> {
        let (source, from) = self.stand_in_of(source, from).unwrap_or((source, from));
        let next = self.parent_keys.len() as i64;
        let (kind, key) = *self
            .parent_keys
            .get_or_insert((source.index, from), (name, next));
        if kind != name {
            return Err(Fault::malformed(
                0,
                cold!("an object has both kinds of structure parent"),
            ));
        }
        Ok(key)
    }

    pub(crate) fn set_parent_key(&self, source: Source<'a, 's>, from: ObjRef, dict: &mut Dict) {
        if self.destinations == Destinations::Rewrite {
            dict.remove(b"StructParent");
            dict.remove(b"StructParents");
            if let Some(&(name, key)) = self.parent_keys.get(&(source.index, from)) {
                dict.insert(name, Object::Int(key));
            }
        }
    }

    pub(crate) fn drop_annotation(&mut self, source: Source<'a, 's>, from: ObjRef) {
        self.dropped.insert((source.index, from));
    }

    pub(crate) fn copied(
        &mut self,
        source: Source<'a, 's>,
        from: ObjRef,
    ) -> Result<Option<ObjRef>> {
        self.drain()?;
        Ok(self.copied.get(&(source.index, from)).copied())
    }

    pub(crate) fn enqueue(&mut self, source: Source<'a, 's>, from: ObjRef) -> Result<ObjRef> {
        if let Some(&to) = self.copied.get(&(source.index, from)) {
            return Ok(to);
        }
        let to = self.reserve()?;
        self.copied.insert((source.index, from), to);
        self.queue.push_back((source, from, to));
        Ok(to)
    }

    pub(crate) fn remap(&mut self, source: Source<'a, 's>, object: &Object) -> Result<Object> {
        self.remap_in(source, object, 0)
    }

    pub(crate) fn remap_dict(&mut self, source: Source<'a, 's>, dict: &Dict) -> Result<Dict> {
        self.remap_dict_in(source, dict, 0)
    }

    fn remap_in(
        &mut self,
        source: Source<'a, 's>,
        object: &Object,
        depth: usize,
    ) -> Result<Object> {
        Ok(match object {
            Object::Ref(r) => self.remap_ref(source, *r)?,
            Object::Array(items) => {
                self.enter(depth)?;
                let mut copy = Vec::with_capacity(items.len());
                for item in items {
                    copy.push(self.remap_in(source, item, depth + 1)?);
                }
                Object::Array(copy)
            }
            Object::Dict(dict) => Object::Dict(self.remap_dict_in(source, dict, depth)?),
            other => other.clone(),
        })
    }

    fn remap_ref(&mut self, source: Source<'a, 's>, r: ObjRef) -> Result<Object> {
        if let Some(page) = self.pages.get(&(source.index, r)) {
            return Ok(page.map_or(Object::Null, Object::Ref));
        }
        if let Some(to) = self.redirects.get(&(source.index, r)) {
            return Ok(to.clone());
        }
        if self.dropped.contains(&(source.index, r)) {
            return Ok(Object::Null);
        }
        let (source, r) = self.stand_in_of(source, r).unwrap_or((source, r));
        Ok(Object::Ref(self.enqueue(source, r)?))
    }

    fn remap_dict_in(&mut self, source: Source<'a, 's>, dict: &Dict, depth: usize) -> Result<Dict> {
        self.enter(depth)?;
        let go_to = is_go_to(source.doc, dict)?;
        let mut copy = Vec::with_capacity(dict.len());
        for (key, value) in dict.iter() {
            let value = match (self.destinations, key.as_bytes()) {
                (Destinations::Rewrite, b"Dest") => self.destination(source, value)?,
                (Destinations::Rewrite, b"D") if go_to => self.destination(source, value)?,
                (Destinations::Rewrite, b"A") if self.is_dead_go_to(source, value)? => None,
                (_, b"Kids") => {
                    let kids = self.without_dropped(source, value);
                    Some(self.remap_in(source, &kids, depth + 1)?)
                }
                _ => Some(self.remap_in(source, value, depth + 1)?),
            };
            if let Some(value) = value {
                copy.push((key.clone(), value));
            }
        }
        Ok(copy.into_iter().collect())
    }

    fn without_dropped(&self, source: Source<'a, 's>, kids: &Object) -> Object {
        let Object::Array(kids) = kids else {
            return kids.clone();
        };
        let dropped = |kid: &&Object| {
            kid.as_reference()
                .is_some_and(|r| self.dropped.contains(&(source.index, r)))
        };
        Object::Array(kids.iter().filter(|kid| !dropped(kid)).cloned().collect())
    }

    fn enter(&self, depth: usize) -> Result<()> {
        self.limits.check()?;
        if depth >= self.limits.max_depth {
            return Err(Fault::limit(Limit::Depth));
        }
        Ok(())
    }

    /// Returns the explicit destination that `value` is, refers to, or names,
    /// with the page of the new file in it. A name can lead to a dictionary
    /// whose `/D` entry holds the destination (ISO 32000-1, 12.3.2.2 and
    /// 12.3.2.3). Returns `None` for a destination that is not valid or
    /// whose page the new file does not have.
    fn destination(&mut self, source: Source<'a, 's>, value: &Object) -> Result<Option<Object>> {
        let mut found = resolve_readable(source.doc, Some(value))?;
        if let Some(name @ (Object::Name(_) | Object::String(_))) = &found {
            if self.dests.len() <= source.index {
                self.dests.resize_with(source.index + 1, || None);
            }
            if self.dests[source.index].is_none() {
                self.dests[source.index] = Some(NamedDests::read(source.doc, self.limits)?);
            }
            let named = self.dests[source.index]
                .as_ref()
                .and_then(|dests| dests.get(name))
                .cloned();
            found = match resolve_readable(source.doc, named.as_ref())? {
                Some(Object::Dict(dict)) => resolve_readable(source.doc, dict.get(b"D"))?,
                other => other,
            };
        }
        let Some(target) = found.as_ref().and_then(Target::parse) else {
            return Ok(None);
        };
        Ok(match self.pages.get(&(source.index, target.page)) {
            Some(Some(page)) => Some(target.with_page(*page)),
            _ => None,
        })
    }

    fn is_dead_go_to(&mut self, source: Source<'a, 's>, action: &Object) -> Result<bool> {
        let Some(Object::Dict(action)) = resolve_readable(source.doc, Some(action))? else {
            return Ok(false);
        };
        if !is_go_to(source.doc, &action)? {
            return Ok(false);
        }
        Ok(match action.get(b"D") {
            Some(dest) => self.destination(source, dest)?.is_none(),
            None => true,
        })
    }

    pub(crate) fn copy_info(
        &mut self,
        source: Source<'a, 's>,
        info: Option<&Object>,
    ) -> Result<Option<ObjRef>> {
        match info {
            Some(Object::Ref(r)) => self.enqueue(source, *r).map(Some),
            Some(info @ Object::Dict(_)) => {
                let r = self.reserve()?;
                let info = self.remap(source, info)?;
                self.put(r, &info)?;
                Ok(Some(r))
            }
            _ => Ok(None),
        }
    }

    fn drain(&mut self) -> Result<()> {
        while let Some((source, from, to)) = self.queue.pop_front() {
            self.limits.check()?;
            let found = match self.unreadable {
                Unreadable::Null => skip_damage(source.get(from))?,
                Unreadable::Error => Some(source.get(from)?),
            };
            let body = match found {
                Some(Node::Object(mut object))
                    if !self.is_annot_of_dropped_page(source, &object) =>
                {
                    if let Object::Dict(dict) = &mut object {
                        self.set_parent_key(source, from, dict);
                    }
                    let object = self.remap(source, &object)?;
                    Body::Object(self.object_bytes(to, &object)?)
                }
                Some(Node::Stream(mut stream)) if !is_file_structure(&stream.dict) => {
                    self.set_parent_key(source, from, &mut stream.dict);
                    self.stream_body(source, to, stream)?
                }
                _ => Body::Object(self.object_bytes(to, &Object::Null)?),
            };
            self.set_body(to.num, body)?;
        }
        Ok(())
    }

    fn stream_body(
        &mut self,
        source: Source<'a, 's>,
        to: ObjRef,
        stream: Stream,
    ) -> Result<Body<'s>> {
        let data = match stream.data {
            Data::Source { offset, len } => StreamBytes::Source {
                src: source.doc.source(),
                offset,
                len,
            },
            Data::Owned(data) => StreamBytes::Owned(data),
        };
        let len = match &data {
            StreamBytes::Source { len, .. } => *len,
            StreamBytes::Owned(data) => data.len() as u64,
        };
        let len = i64::try_from(len)
            .map_err(|_| Fault::overflow(cold!("a stream is longer than an integer")))?;
        let mut dict = stream.dict;
        dict.set("Length", Object::Int(len));
        let dict = self.remap_dict(source, &dict)?;
        let mut head = Vec::new();
        write_dict_capped(&dict, &mut head, self.room(to.num)).map_err(output_len)?;
        Ok(Body::Stream { dict: head, data })
    }

    fn is_annot_of_dropped_page(&self, source: Source<'a, 's>, object: &Object) -> bool {
        let Object::Dict(dict) = object else {
            return false;
        };
        let dropped = |page| self.pages.get(&(source.index, page)) == Some(&None);
        dict.get(b"Subtype").is_some()
            && dict.get(b"Rect").is_some()
            && dict.get_ref(b"P").is_some_and(dropped)
    }

    pub(crate) fn add_metadata(
        &mut self,
        source: Source<'a, 's>,
        packet: Vec<u8>,
    ) -> Result<Object> {
        let r = self.reserve()?;
        let mut dict = Dict::new();
        dict.insert_name("Type", "Metadata");
        dict.insert_name("Subtype", "XML");
        let body = self.stream_body(source, r, Stream::owned(dict, packet))?;
        self.set_body(r.num, body)?;
        Ok(Object::Ref(r))
    }

    pub(crate) fn write(
        mut self,
        version: Version,
        trailer: &Trailer,
        layout: Layout,
        out: &mut dyn Write,
    ) -> Result<u64> {
        self.drain()?;
        write_file(&self.bodies, version, trailer, layout, self.limits, out)?;
        Ok(self.bodies.len() as u64)
    }
}

/// The `/S` entry of an action can be a reference to its name (ISO
/// 32000-1, 7.3.10).
fn is_go_to(doc: &CosDoc<'_>, action: &Dict) -> Result<bool> {
    let kind = resolve_readable(doc, action.get(b"S"))?;
    Ok(kind
        .as_ref()
        .and_then(Object::as_name)
        .is_some_and(|name| name.as_bytes() == b"GoTo"))
}

fn output_len(_: TooLong) -> Fault {
    Fault::limit(Limit::OutputLen)
}

fn is_file_structure(dict: &Dict) -> bool {
    dict.has_name(b"Type", b"XRef") || dict.has_name(b"Type", b"ObjStm")
}
