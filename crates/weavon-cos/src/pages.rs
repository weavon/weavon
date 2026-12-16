use std::collections::BTreeSet;

use crate::doc::CosDoc;
use crate::error::{CosError, Result};
use crate::limits::{CosLimits, Limit};
use crate::object::{Dict, Indirect, ObjRef, Object};

/// The page attributes that a page takes from its ancestors when its own
/// dictionary does not set them (ISO 32000-1, 7.7.3.4).
const INHERITABLE: [&str; 4] = ["Resources", "MediaBox", "CropBox", "Rotate"];

/// A page of the page tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The reference of the page object.
    pub r: ObjRef,
    /// The dictionary of the page object, as the file stores it.
    pub dict: Dict,
    /// The values of `/Resources`, `/MediaBox`, `/CropBox` and `/Rotate`
    /// that the page takes from its nearest ancestor that sets them,
    /// because [`Page::dict`] does not set them. A `null` value counts as
    /// absent (ISO 32000-1, 7.3.9), so a page with `/Rotate null` takes the
    /// `/Rotate` of its ancestor.
    pub inherited: Dict,
}

impl Page {
    /// Returns the value of `key` on the page or, for an inheritable key,
    /// on its nearest ancestor that sets it.
    pub fn get(&self, key: &[u8]) -> Option<&Object> {
        self.dict.get(key).or_else(|| self.inherited.get(key))
    }

    /// Returns the page dictionary with the inherited values in it, so the
    /// page keeps its attributes under another parent.
    pub fn materialized(&self) -> Dict {
        let mut dict = self.dict.clone();
        for (key, value) in self.inherited.iter() {
            dict.insert(key.clone(), value.clone());
        }
        dict
    }
}

pub(crate) struct PageTree {
    pub(crate) pages: Vec<Page>,
    pub(crate) nodes: Vec<ObjRef>,
}

impl CosDoc<'_> {
    /// Returns the pages of the document in page order.
    ///
    /// # Errors
    ///
    /// [`CosError::Cycle`] when a node of the page tree is its own
    /// ancestor, [`CosError::Limit`] when the tree has more than
    /// [`CosLimits::max_depth`](crate::CosLimits::max_depth) levels, and
    /// [`CosError::Malformed`] when the catalog has no `/Pages`, a `/Kids`
    /// value is not an array of references to dictionaries, or a node occurs
    /// two times.
    pub fn pages(&self) -> Result<Vec<Page>> {
        Ok(self.page_tree(self.limits())?.pages)
    }

    pub(crate) fn page_tree(&self, walk_limits: &CosLimits) -> Result<PageTree> {
        let root = self
            .catalog()?
            .get_ref(b"Pages")
            .ok_or_else(|| CosError::malformed(0, "the catalog has no /Pages reference"))?;
        let mut walk = Walk {
            doc: self,
            walk_limits,
            path: Vec::new(),
            seen: BTreeSet::new(),
            tree: PageTree {
                pages: Vec::new(),
                nodes: Vec::new(),
            },
        };
        walk.node(root, &Dict::new())?;
        walk_limits.check()?;
        Ok(walk.tree)
    }
}

struct Walk<'d, 's> {
    doc: &'d CosDoc<'s>,
    walk_limits: &'d CosLimits,
    path: Vec<ObjRef>,
    seen: BTreeSet<ObjRef>,
    tree: PageTree,
}

impl Walk<'_, '_> {
    fn node(&mut self, r: ObjRef, inherited: &Dict) -> Result<()> {
        self.walk_limits.check()?;
        if self.path.contains(&r) {
            return Err(CosError::Cycle(r));
        }
        if self.path.len() >= self.walk_limits.max_depth {
            return Err(CosError::Limit(Limit::Depth));
        }
        if !self.seen.insert(r) {
            return Err(CosError::malformed(0, "a page tree node occurs two times"));
        }
        let Indirect::Object(Object::Dict(dict)) = self.doc.get_object(r)? else {
            return Err(CosError::malformed(
                0,
                "a /Kids item is not a reference to a dictionary",
            ));
        };
        let is_node = match dict.get_name(b"Type") {
            Some(name) => name.as_bytes() == b"Pages",
            None => dict.get(b"Kids").is_some(),
        };
        if !is_node {
            let inherited = INHERITABLE
                .iter()
                .filter(|key| dict.get(key.as_bytes()).is_none())
                .filter_map(|key| Some(((*key).into(), inherited.get(key.as_bytes())?.clone())))
                .collect();
            self.tree.pages.push(Page { r, dict, inherited });
            return Ok(());
        }
        let mut passed = inherited.clone();
        for key in INHERITABLE {
            if let Some(value) = dict.get(key.as_bytes()) {
                passed.insert(key, value.clone());
            }
        }
        let kids = match dict
            .get(b"Kids")
            .map(|kids| self.doc.resolve(kids))
            .transpose()?
        {
            Some(Indirect::Object(Object::Array(kids))) => kids,
            None => Vec::new(),
            Some(_) => return Err(CosError::malformed(0, "a /Kids value is not an array")),
        };
        self.tree.nodes.push(r);
        self.path.push(r);
        for kid in kids {
            let Object::Ref(kid) = kid else {
                return Err(CosError::malformed(
                    0,
                    "a /Kids item is not a reference to a dictionary",
                ));
            };
            self.node(kid, &passed)?;
        }
        self.path.pop();
        Ok(())
    }
}
