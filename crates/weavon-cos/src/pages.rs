use std::collections::HashSet;

use weavon_core::byte_source::ByteSource;
use weavon_core::locator::PageNo;

use crate::document::CosDocument;
use crate::error::CosError;
use crate::object::{CosValue, Dict, ObjId};

/// One page with the attributes that it has or inherits, ISO 32000-1,
/// 7.7.3.4.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PageHandle {
    /// The identifier of the page object.
    pub obj_id: ObjId,
    /// The position of the page, counted from 0.
    pub index: u32,
    /// The entries of the page dictionary.
    pub dict: Dict,
    /// `/MediaBox` as lower-left x, lower-left y, upper-right x and
    /// upper-right y.
    pub media_box: Option<[f64; 4]>,
    /// `/CropBox`, in the same order as `media_box`.
    pub crop_box: Option<[f64; 4]>,
    /// `/Rotate`, as the file gives it, or 0.
    pub rotate: i64,
    /// `/Resources`.
    pub resources: Option<Dict>,
    /// The content streams of `/Contents`, in order.
    pub contents: Vec<ObjId>,
}

#[derive(Default)]
struct Inherited {
    media_box: Option<CosValue>,
    crop_box: Option<CosValue>,
    rotate: Option<CosValue>,
    resources: Option<CosValue>,
}

impl Inherited {
    fn take_from(&mut self, dict: &Dict) {
        let slots = [
            (&b"MediaBox"[..], &mut self.media_box),
            (b"CropBox", &mut self.crop_box),
            (b"Rotate", &mut self.rotate),
            (b"Resources", &mut self.resources),
        ];
        for (key, slot) in slots {
            if let Some(value) = dict.get(key) {
                *slot = Some(value.clone());
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Node {
    Page,
    Pages,
}

fn node_kind(id: ObjId, dict: &Dict) -> Result<Node, CosError> {
    match dict.get(&b"Type"[..]).and_then(CosValue::as_name) {
        Some(b"Page") => Ok(Node::Page),
        Some(b"Pages") => Ok(Node::Pages),
        None if dict.contains_key(&b"Kids"[..]) => Ok(Node::Pages),
        None => Ok(Node::Page),
        Some(_) => Err(CosError::malformed(format!(
            "page tree node {id} is neither a page nor a pages node"
        ))),
    }
}

impl<S: ByteSource> CosDocument<S> {
    /// Returns the number of pages. It reads `/Count` of the root, and
    /// counts the leaves when that value is missing.
    ///
    /// # Errors
    ///
    /// The errors of [`CosDocument::page`].
    pub fn page_count(&mut self) -> Result<u32, CosError> {
        let root = self.pages_root()?;
        let dict = self.node(root)?;
        match self.valid_count(&dict) {
            Some(count) => Ok(count),
            None => self.count_leaves(root),
        }
    }

    /// Returns the page at `index`, counted from 0.
    ///
    /// The walk reads the nodes on the path from the root and the children
    /// of each node on the path. It skips each subtree before the page by
    /// its `/Count`, so it reads no page of that subtree.
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::NotFound`](crate::CosErrorKind::NotFound) when the
    /// document has fewer pages, [`CosErrorKind::Cycle`](crate::CosErrorKind::Cycle)
    /// when the walk comes back to a node, and
    /// [`CosErrorKind::Limit`](crate::CosErrorKind::Limit) for a tree deeper
    /// than [`CosLimits::max_nesting_depth`](crate::CosLimits::max_nesting_depth).
    pub fn page(&mut self, index: u32) -> Result<PageHandle, CosError> {
        let mut id = self.pages_root()?;
        let mut dict = self.node(id)?;
        let mut remaining = index;
        let mut inherited = Inherited::default();
        let mut path = HashSet::from([id]);
        loop {
            inherited.take_from(&dict);
            if node_kind(id, &dict)? == Node::Page {
                return match remaining {
                    0 => self.handle(id, index, dict, inherited),
                    _ => Err(missing_page(index)),
                };
            }
            if path.len() > self.limits().max_nesting_depth {
                return Err(CosError::limit(format!(
                    "the page tree is deeper than max_nesting_depth, {}",
                    self.limits().max_nesting_depth
                )));
            }
            let mut next = None;
            for kid in self.kids(id, &dict)? {
                let kid_dict = self.node(kid)?;
                let size = match node_kind(kid, &kid_dict)? {
                    Node::Page => 1,
                    Node::Pages => match self.valid_count(&kid_dict) {
                        Some(count) => count,
                        None => self.count_leaves(kid)?,
                    },
                };
                if remaining < size {
                    next = Some((kid, kid_dict));
                    break;
                }
                remaining -= size;
            }
            let (kid, kid_dict) = next.ok_or_else(|| missing_page(index))?;
            if !path.insert(kid) {
                return Err(CosError::cycle(format!(
                    "the page tree comes back to node {kid}"
                )));
            }
            (id, dict) = (kid, kid_dict);
        }
    }

    /// Returns the page at the page position `page`, counted from 1.
    ///
    /// # Errors
    ///
    /// The errors of [`CosDocument::page`].
    pub fn page_by_no(&mut self, page: PageNo) -> Result<PageHandle, CosError> {
        self.page(page.get() - 1)
    }

    fn pages_root(&mut self) -> Result<ObjId, CosError> {
        let root = self
            .trailer()
            .get(&b"Root"[..])
            .cloned()
            .unwrap_or(CosValue::Null);
        let CosValue::Dict(catalog) = self.resolve(&root)? else {
            return Err(CosError::malformed("the trailer /Root is not a dictionary"));
        };
        catalog
            .get(&b"Pages"[..])
            .and_then(CosValue::as_ref)
            .ok_or_else(|| CosError::malformed("the catalog /Pages is not a reference"))
    }

    fn node(&mut self, id: ObjId) -> Result<Dict, CosError> {
        match self.get_object(id)? {
            CosValue::Dict(dict) => Ok(dict),
            _ => Err(CosError::malformed(format!(
                "page tree node {id} is not a dictionary"
            ))),
        }
    }

    fn kids(&mut self, id: ObjId, dict: &Dict) -> Result<Vec<ObjId>, CosError> {
        let kids = dict.get(&b"Kids"[..]).cloned().unwrap_or(CosValue::Null);
        match self.resolve(&kids)? {
            CosValue::Array(items) => items
                .iter()
                .map(|kid| {
                    kid.as_ref().ok_or_else(|| {
                        CosError::malformed(format!("a /Kids item of node {id} is not a reference"))
                    })
                })
                .collect(),
            CosValue::Null => Ok(Vec::new()),
            _ => Err(CosError::malformed(format!(
                "/Kids of node {id} is not an array"
            ))),
        }
    }

    fn valid_count(&self, dict: &Dict) -> Option<u32> {
        dict.get(&b"Count"[..])
            .and_then(CosValue::as_i64)
            .and_then(|count| u32::try_from(count).ok())
            .filter(|&count| count <= self.limits().max_objects)
    }

    fn count_leaves(&mut self, root: ObjId) -> Result<u32, CosError> {
        let mut seen = HashSet::new();
        let mut stack = vec![root];
        let mut count = 0u32;
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                return Err(CosError::cycle(format!(
                    "the page tree comes back to node {id}"
                )));
            }
            if seen.len() as u64 > u64::from(self.limits().max_objects) {
                return Err(CosError::limit(
                    "the page tree has more nodes than max_objects",
                ));
            }
            let dict = self.node(id)?;
            match node_kind(id, &dict)? {
                Node::Page => count = count.saturating_add(1),
                Node::Pages => {
                    let kids = self.kids(id, &dict)?;
                    stack.extend(kids.into_iter().rev());
                }
            }
        }
        Ok(count)
    }

    fn handle(
        &mut self,
        id: ObjId,
        index: u32,
        dict: Dict,
        inherited: Inherited,
    ) -> Result<PageHandle, CosError> {
        let media_box = self.rect(inherited.media_box)?;
        let crop_box = self.rect(inherited.crop_box)?;
        let rotate = match inherited.rotate {
            Some(value) => self
                .resolve(&value)?
                .as_f64()
                .map_or(0, |value| value as i64),
            None => 0,
        };
        let resources = match inherited.resources {
            Some(value) => match self.resolve(&value)? {
                CosValue::Dict(resources) => Some(resources),
                _ => None,
            },
            None => None,
        };
        let contents = self.contents(id, dict.get(&b"Contents"[..]))?;
        Ok(PageHandle {
            obj_id: id,
            index,
            dict,
            media_box,
            crop_box,
            rotate,
            resources,
            contents,
        })
    }

    fn rect(&mut self, value: Option<CosValue>) -> Result<Option<[f64; 4]>, CosError> {
        let Some(value) = value else {
            return Ok(None);
        };
        let CosValue::Array(items) = self.resolve(&value)? else {
            return Ok(None);
        };
        let mut rect = [0.0; 4];
        if items.len() != 4 {
            return Ok(None);
        }
        for (slot, item) in rect.iter_mut().zip(&items) {
            match self.resolve(item)?.as_f64() {
                Some(number) => *slot = number,
                None => return Ok(None),
            }
        }
        Ok(Some(rect))
    }

    fn contents(&mut self, id: ObjId, value: Option<&CosValue>) -> Result<Vec<ObjId>, CosError> {
        let items = match value {
            None | Some(CosValue::Null) => return Ok(Vec::new()),
            Some(CosValue::Ref(target)) => match self.get_object(*target)? {
                CosValue::Array(items) => items,
                _ => return Ok(vec![*target]),
            },
            Some(CosValue::Array(items)) => items.clone(),
            Some(_) => {
                return Err(CosError::malformed(format!(
                    "/Contents of page {id} is not a reference or an array"
                )));
            }
        };
        items
            .iter()
            .map(|item| {
                item.as_ref().ok_or_else(|| {
                    CosError::malformed(format!("a /Contents item of page {id} is not a reference"))
                })
            })
            .collect()
    }
}

fn missing_page(index: u32) -> CosError {
    CosError::not_found(format!("the document has no page at index {index}"))
}
