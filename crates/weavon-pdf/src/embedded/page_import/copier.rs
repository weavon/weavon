use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CopyMode {
    Normal,
    ResourcesDict,
    ResourceMap,
    Annotation,
}

/// Copies an object graph with local reference numbers.
pub(super) struct Copier<'s, 'a> {
    pub(super) source: &'s mut Source<'a>,
    pub(super) locals: HashMap<u32, usize>,
    pub(super) queue: VecDeque<u32>,
    pub(super) objects: Vec<Copied>,
    pub(super) max_objects: usize,
    pub(super) page_obj_to_index: HashMap<u32, usize>,
    pub(super) resources_dict_refs: HashSet<u32>,
    pub(super) resource_map_refs: HashSet<u32>,
    pub(super) annot_refs: HashSet<u32>,
}

impl<'s, 'a> Copier<'s, 'a> {
    pub(super) fn new(
        source: &'s mut Source<'a>,
        max_objects: usize,
        page_obj_to_index: HashMap<u32, usize>,
    ) -> Self {
        Self {
            source,
            locals: HashMap::new(),
            queue: VecDeque::new(),
            objects: Vec::new(),
            max_objects,
            page_obj_to_index,
            resources_dict_refs: HashSet::new(),
            resource_map_refs: HashSet::new(),
            annot_refs: HashSet::new(),
        }
    }

    pub(super) fn copy_resources(&mut self, obj: Option<&Obj>) -> IResult<Obj> {
        let Some(obj) = obj else {
            return Ok(Obj::Dict(Vec::new()));
        };
        if let Obj::Ref(number) = obj {
            self.resources_dict_refs.insert(*number);
        }
        self.copy_inner(obj, 0, CopyMode::ResourcesDict)
    }

    pub(super) fn copy_annots(&mut self, obj: &Obj) -> IResult<Obj> {
        match obj {
            Obj::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    if let Obj::Ref(number) = item {
                        self.annot_refs.insert(*number);
                    }
                    out.push(self.copy_inner(item, 1, CopyMode::Annotation)?);
                }
                Ok(Obj::Array(out))
            }
            other => self.copy_inner(other, 0, CopyMode::Annotation),
        }
    }

    pub(super) fn is_annot_or_struct_dict(entries: &[(Vec<u8>, Obj)], mode: CopyMode) -> bool {
        if mode == CopyMode::Annotation {
            return true;
        }
        let mut has_subtype = false;
        let mut has_rect = false;
        for (key, value) in entries {
            if key == b"Type" && (value.is_name("Annot") || value.is_name("StructElem")) {
                return true;
            }
            if key == b"Subtype" {
                has_subtype = true;
            } else if key == b"Rect" {
                has_rect = true;
            }
        }
        has_subtype && has_rect
    }

    pub(super) fn copy_inner(&mut self, obj: &Obj, depth: usize, mode: CopyMode) -> IResult<Obj> {
        if depth > MAX_DEPTH {
            return Err(cold!("the objects nest too deeply").into());
        }
        Ok(match obj {
            Obj::Ref(number) => {
                if let Some(&page_idx) = self.page_obj_to_index.get(number) {
                    return Ok(Obj::PageRef(page_idx));
                }
                if let Some(&local) = self.locals.get(number) {
                    return Ok(Obj::Ref(local as u32));
                }
                if self.locals.len() >= self.max_objects {
                    return Err(cold!("the page uses too many objects").into());
                }
                let local = self.locals.len();
                self.locals.insert(*number, local);
                self.queue.push_back(*number);
                Obj::Ref(local as u32)
            }
            Obj::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.copy_inner(item, depth + 1, CopyMode::Normal)?);
                }
                Obj::Array(out)
            }
            Obj::Dict(entries) => {
                let mut out = Vec::with_capacity(entries.len());
                if mode == CopyMode::ResourceMap {
                    // Keys inside `/Font`, `/XObject`, `/ExtGState`, etc. are resource names
                    // and must never be stripped (including `/P`).
                    for (key, value) in entries {
                        out.push((
                            key.clone(),
                            self.copy_inner(value, depth + 1, CopyMode::Normal)?,
                        ));
                    }
                    return Ok(Obj::Dict(out));
                }
                let skip_parent_p = Self::is_annot_or_struct_dict(entries, mode);
                let is_resources_dict = mode == CopyMode::ResourcesDict;
                for (key, value) in entries {
                    if SKIPPED.contains(&key.as_slice()) {
                        continue;
                    }
                    if skip_parent_p && key == b"P" {
                        continue;
                    }
                    let child_mode =
                        if is_resources_dict && RESOURCE_SUBDICTS.contains(&key.as_slice()) {
                            if let Obj::Ref(num) = value {
                                self.resource_map_refs.insert(*num);
                            }
                            CopyMode::ResourceMap
                        } else if key == b"Resources" {
                            if let Obj::Ref(num) = value {
                                self.resources_dict_refs.insert(*num);
                            }
                            CopyMode::ResourcesDict
                        } else {
                            CopyMode::Normal
                        };
                    out.push((key.clone(), self.copy_inner(value, depth + 1, child_mode)?));
                }
                Obj::Dict(out)
            }
            other => other.clone(),
        })
    }

    pub(super) fn drain(&mut self) -> IResult<()> {
        while let Some(number) = self.queue.pop_front() {
            if !self.source.contains(number) {
                // Per ISO 32000-1 §7.3.10, a reference to an absent/free object evaluates to null.
                self.objects.push(Copied {
                    value: Obj::Null,
                    stream: None,
                });
                continue;
            }
            let (value, raw) = self.source.get(number)?;
            let stream = match raw {
                Some(raw) => {
                    self.source.charge(raw.len())?;
                    Some(raw.to_vec())
                }
                None => None,
            };
            let mode = if self.resource_map_refs.contains(&number) {
                CopyMode::ResourceMap
            } else if self.resources_dict_refs.contains(&number) {
                CopyMode::ResourcesDict
            } else if self.annot_refs.contains(&number) {
                CopyMode::Annotation
            } else {
                CopyMode::Normal
            };
            let value = self.copy_inner(&value, 0, mode)?;
            self.objects.push(Copied { value, stream });
        }
        Ok(())
    }
}
