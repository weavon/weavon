//! The changes that one operation makes to the objects of a source file.
//!
//! An [`Overlay`] reads each object of the source through its changes. Two
//! writers take the changes, as ADR 0008 chooses by the operation. The
//! incremental update keeps each source byte (`EditOverlay`), and the full
//! rewrite writes only the objects that the catalog reaches
//! (`WholeDocument`).

use crate::gather::one;
use std::io::{self, Write};
use std::sync::Arc;

use weavon_core::byte_source::SliceSource;

use crate::cursor::read_range;
use crate::doc::CosDoc;
use crate::error::{CosError, Fault, Result, skip_damage};
use crate::incremental::IncrementalWriter;
use crate::limits::{CosLimits, Limit};
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, Indirect, ObjRef, Object, StreamRef};
use crate::output::{Layout, Trailer};
use crate::rewrite::{Copier, Destinations, Source, Unreadable};
use crate::stream::{self, Codec, Step};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    Object(Object),
    Stream(Stream),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stream {
    pub(crate) dict: Dict,
    pub(crate) data: Data,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Data {
    Source { offset: u64, len: u64 },
    Owned(Arc<[u8]>),
}

impl Stream {
    #[inline(never)]
    pub(crate) fn owned(dict: Dict, data: Vec<u8>) -> Stream {
        Stream {
            dict,
            data: Data::Owned(data.into()),
        }
    }
}

impl Node {
    pub(crate) fn dict(&self) -> Option<&Dict> {
        match self {
            Node::Object(object) => object.as_dict(),
            Node::Stream(stream) => Some(&stream.dict),
        }
    }
}

pub(crate) struct Rewrite {
    pub(crate) layout: Layout,
    pub(crate) redirects: Vec<(ObjRef, ObjRef)>,
    pub(crate) keep_id: bool,
}

pub(crate) struct Overlay<'d, 's> {
    doc: &'d CosDoc<'s>,
    changes: CosMap<ObjRef, Node>,
    info: Option<Object>,
    next_num: u32,
}

impl<'d, 's> Overlay<'d, 's> {
    pub(crate) fn new(doc: &'d CosDoc<'s>) -> Self {
        Overlay {
            doc,
            changes: CosMap::new(),
            info: doc.trailer().get(b"Info").cloned(),
            next_num: doc.size().max(1),
        }
    }

    pub(crate) fn doc(&self) -> &'d CosDoc<'s> {
        self.doc
    }

    pub(crate) fn limits(&self) -> &'d CosLimits {
        self.doc.limits()
    }

    pub(crate) fn root(&self) -> Result<ObjRef> {
        self.doc
            .root()
            .ok_or_else(|| Fault::malformed(0, cold!("the trailer names no catalog dictionary")))
    }

    pub(crate) fn info(&self) -> Option<&Object> {
        self.info.as_ref()
    }

    pub(crate) fn set_info(&mut self, info: Option<Object>) {
        self.info = info;
    }

    #[inline(never)]
    pub(crate) fn get(&self, r: ObjRef) -> Result<Node> {
        if let Some(node) = self.changes.get(&r) {
            return Ok(node.clone());
        }
        Ok(node_of(self.doc.load_object(r)?))
    }

    #[inline(never)]
    pub(crate) fn resolve(&self, object: &Object) -> Result<Node> {
        let mut current = object.clone();
        let mut seen = Vec::new();
        loop {
            let Object::Ref(r) = current else {
                return Ok(Node::Object(current));
            };
            if seen.contains(&r) {
                return Err(CosError::Cycle(r).into());
            }
            if seen.len() == self.limits().max_ref_depth {
                return Err(Fault::limit(Limit::RefDepth));
            }
            seen.push(r);
            match self.get(r)? {
                Node::Object(next) => current = next,
                stream @ Node::Stream(_) => return Ok(stream),
            }
        }
    }

    #[inline(never)]
    pub(crate) fn object(&self, value: Option<&Object>) -> Result<Option<Object>> {
        let Some(value) = value else {
            return Ok(None);
        };
        Ok(match skip_damage(self.resolve(value))? {
            Some(Node::Object(Object::Null)) | Some(Node::Stream(_)) | None => None,
            Some(Node::Object(object)) => Some(object),
        })
    }

    #[inline(never)]
    pub(crate) fn dict(&self, value: Option<&Object>) -> Result<Option<Dict>> {
        Ok(match self.object(value)? {
            Some(Object::Dict(dict)) => Some(dict),
            _ => None,
        })
    }

    #[inline(never)]
    pub(crate) fn dict_at(&self, r: ObjRef) -> Result<Dict> {
        Ok(self.dict(Some(&Object::Ref(r)))?.unwrap_or_default())
    }

    #[inline(never)]
    pub(crate) fn set_entry(&mut self, r: ObjRef, key: &str, value: Object) -> Result<()> {
        if let Some(mut dict) = self.dict(Some(&Object::Ref(r)))? {
            dict.insert(key, value);
            self.set_object(r, Object::Dict(dict));
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn array(&self, value: Option<&Object>) -> Result<Option<Vec<Object>>> {
        Ok(match self.object(value)? {
            Some(Object::Array(items)) => Some(items),
            _ => None,
        })
    }

    #[inline(never)]
    pub(crate) fn stream(&self, value: Option<&Object>) -> Result<Option<(ObjRef, Stream)>> {
        let Some(Object::Ref(r)) = value else {
            return Ok(None);
        };
        Ok(match skip_damage(self.resolve(&Object::Ref(*r)))? {
            Some(Node::Stream(stream)) => Some((*r, stream)),
            _ => None,
        })
    }

    #[inline(never)]
    pub(crate) fn set(&mut self, r: ObjRef, node: Node) {
        self.changes.insert(r, node);
    }

    #[inline(never)]
    pub(crate) fn set_object(&mut self, r: ObjRef, object: Object) {
        self.set(r, Node::Object(object));
    }

    #[inline(never)]
    pub(crate) fn add(&mut self, node: Node) -> Result<ObjRef> {
        self.limits().check()?;
        if self.next_num >= self.limits().max_objects {
            return Err(Fault::limit(Limit::Objects));
        }
        let r = ObjRef::new(self.next_num, 0);
        self.next_num += 1;
        self.changes.insert(r, node);
        Ok(r)
    }

    pub(crate) fn changed(&self, r: ObjRef) -> Option<&Node> {
        self.changes.get(&r)
    }

    pub(crate) fn decode(&self, stream: &Stream) -> Result<Vec<u8>> {
        match &stream.data {
            Data::Source { offset, len } => self.doc.stream_data(&StreamRef {
                dict: stream.dict.clone(),
                data_offset: *offset,
                data_len: *len,
            }),
            Data::Owned(data) => {
                let chain = stream::filter_chain(&stream.dict, 0, &mut self.filter_value())?;
                self.decode_owned(data, &chain)
            }
        }
    }

    pub(crate) fn decode_to_codec(&self, stream: &Stream) -> Result<(Vec<u8>, Codec)> {
        match &stream.data {
            Data::Source { offset, len } => self.doc.decode_to_codec(&StreamRef {
                dict: stream.dict.clone(),
                data_offset: *offset,
                data_len: *len,
            }),
            Data::Owned(data) => {
                let (steps, codec) =
                    stream::split_at_image_codec(&stream.dict, 0, &mut self.filter_value())?;
                Ok((self.decode_owned(data, &steps)?, codec))
            }
        }
    }

    fn filter_value(&self) -> impl FnMut(&Object) -> Result<Object> {
        |object| match self.resolve(object)? {
            Node::Object(object) => Ok(object),
            Node::Stream(_) => Err(Fault::malformed(0, cold!("a filter value is a stream"))),
        }
    }

    fn decode_owned(&self, data: &[u8], steps: &[Step]) -> Result<Vec<u8>> {
        stream::decode_data(
            &SliceSource(data),
            0,
            data.len() as u64,
            steps,
            self.limits(),
        )
    }

    pub(crate) fn raw(&self, stream: &Stream) -> Result<Vec<u8>> {
        match &stream.data {
            Data::Source { offset, len } => {
                let len = usize::try_from(*len)
                    .map_err(|_| Fault::overflow(cold!("a stream is longer than the memory")))?;
                read_range(self.doc.source(), *offset, len)
            }
            Data::Owned(data) => Ok(data.to_vec()),
        }
    }

    pub(crate) fn reachable(&self) -> Result<Vec<ObjRef>> {
        self.visit_reachable(&mut |_| {})
    }

    pub(crate) fn visit_reachable(&self, visit: &mut dyn FnMut(&Object)) -> Result<Vec<ObjRef>> {
        let mut seen = CosSet::new();
        let mut refs = one(self.root()?);
        if let Some(info) = &self.info {
            collect_refs(info, &mut refs);
        }
        while let Some(r) = refs.pop() {
            self.limits().check()?;
            if !seen.insert(r) {
                continue;
            }
            if seen.len() > self.limits().max_objects as usize {
                return Err(Fault::limit(Limit::Objects));
            }
            let object = match self.get(r)? {
                Node::Object(object) => object,
                Node::Stream(stream) => Object::Dict(stream.dict),
            };
            visit(&object);
            collect_refs(&object, &mut refs);
        }
        Ok(seen.into_sorted_vec())
    }

    pub(crate) fn write_update(&self, out: &mut dyn Write) -> Result<()> {
        let mut writer = IncrementalWriter::new(self.doc)?;
        for (&r, node) in self.changes.sorted_refs() {
            self.limits().check()?;
            match node {
                Node::Object(object) => writer.set_object(r, object.clone()),
                Node::Stream(stream) => {
                    writer.set_stream(r, stream.dict.clone(), self.raw(stream)?);
                }
            }
        }
        if self.info != self.doc.trailer().get(b"Info").cloned()
            && let Some(Object::Ref(info)) = self.info
        {
            writer.set_info_ref(info);
        }
        Ok(writer.write_to(out)?)
    }

    pub(crate) fn write_rewrite(&self, rewrite: &Rewrite, out: &mut dyn Write) -> Result<Written> {
        let limits = self.limits();
        let source = Source {
            index: 0,
            doc: self.doc,
            overlay: Some(self),
        };
        let mut copier = Copier::new(limits, Unreadable::Error, Destinations::Keep);
        for &(from, to) in &rewrite.redirects {
            let target = copier.enqueue(source, to)?;
            copier.redirect(source, from, Object::Ref(target));
        }
        let root = copier.enqueue(source, self.root()?)?;
        let info = copier.copy_info(source, self.info.as_ref())?;
        let first_id = rewrite
            .keep_id
            .then(|| self.doc.id().map(|(first, _)| first.clone()))
            .flatten();
        let trailer = Trailer {
            root,
            info,
            first_id,
        };
        let mut counted = Counted { out, len: 0 };
        let objects = copier.write(self.doc.version(), &trailer, rewrite.layout, &mut counted)?;
        Ok(Written {
            objects,
            bytes: counted.len,
        })
    }
}

pub(crate) struct Written {
    pub(crate) objects: u64,
    pub(crate) bytes: u64,
}

pub(crate) fn node_of(found: Indirect) -> Node {
    match found {
        Indirect::Object(object) => Node::Object(object),
        Indirect::Stream(stream) => Node::Stream(Stream {
            dict: stream.dict,
            data: Data::Source {
                offset: stream.data_offset,
                len: stream.data_len,
            },
        }),
    }
}

pub(crate) fn collect_refs(object: &Object, refs: &mut Vec<ObjRef>) {
    match object {
        Object::Ref(r) => refs.push(*r),
        Object::Array(items) => items.iter().for_each(|item| collect_refs(item, refs)),
        Object::Dict(dict) => dict.iter().for_each(|(_, value)| collect_refs(value, refs)),
        _ => {}
    }
}

struct Counted<'o> {
    out: &'o mut dyn Write,
    len: u64,
}

impl Write for Counted<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let count = self.out.write(buf)?;
        self.len += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}
