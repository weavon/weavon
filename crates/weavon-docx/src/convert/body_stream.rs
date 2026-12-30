use super::*;
use weavon_core::shared::IntoText;

pub(super) struct BodyStream<'c, 'a, 'b> {
    pub(super) conv: &'c mut Converter<'a, 'b>,
    pub(super) ns: DocxNs,
    pub(super) page_width: f64,
    pub(super) raw_items: Vec<BodyItem>,
    pub(super) streamed_blocks: Vec<Block>,
    pub(super) list_counters: ListCounters,
    pub(super) raw_xml: Option<Vec<Option<Arc<str>>>>,
    pub(super) scene: Option<SceneFill>,
    pub(super) review_meta: Option<&'c mut ReviewMetaCollector>,
    pub(super) doc_rels: &'c parts::RelsIndex,
    pub(super) rels_part: &'c str,
}

impl BodySink for BodyStream<'_, '_, '_> {
    type Error = weavon_core::error::BoxError;

    fn root(&mut self, root: ElemRef<'_>, arena: &Arena) -> Result<SymId> {
        let main_ns = DocxNs::from_arena(arena);
        if main_ns.w_uri == 0 || !main_ns.is_w(root, "document") || root.prefix() != Some("w") {
            return Err(Error::Some(doc_error().into_text()).into());
        }
        self.ns = main_ns;
        Ok(main_ns.w_uri)
    }

    fn sect_pr(&mut self, sect: ElemRef<'_>) {
        self.page_width = extract_page_width_from_sect(sect, &self.ns);
    }

    fn try_fast_para(&mut self, view: FastParaView<'_>) -> Result<bool> {
        if self.scene.is_some() || self.review_meta.is_some() {
            return Ok(false);
        }
        self.conv.page_width = self.page_width;
        self.conv.depth = 1;
        let direct = if self.raw_xml.is_none() {
            Some((&mut self.streamed_blocks, &mut self.list_counters))
        } else {
            None
        };
        let res = self
            .conv
            .try_fast_paragraph(view, self.doc_rels, &mut self.raw_items, direct);
        self.conv.depth = 0;
        let handled = res?;
        if handled && let Some(raw) = self.raw_xml.as_mut() {
            let para = view.para;
            raw.push(Some(Arc::<str>::from(
                view.text.source.at(para.raw_start..para.raw_end),
            )));
        }
        Ok(handled)
    }

    fn try_fast_table(&mut self, view: FastTableView<'_>) -> Result<bool> {
        if self.keeps_raw_items() {
            return Ok(false);
        }
        self.conv.page_width = self.page_width;
        self.conv.depth = 1;
        let res = self
            .conv
            .try_fast_table(view, self.doc_rels, &mut self.raw_items);
        self.conv.depth = 0;
        res
    }

    fn body_child(&mut self, child: ElemRef<'_>) -> Result<()> {
        let keeps_raw_items = self.keeps_raw_items();
        let ns = &self.ns;
        let raw_items = &mut self.raw_items;
        let empty = !keeps_raw_items
            && ns.is_w(child, "p")
            && !child.has_element_children()
            && self.conv.drops_empty_paragraph();
        if empty && raw_items.is_empty() {
            return Ok(());
        }
        self.conv.page_width = self.page_width;
        self.conv.depth = 1;
        let start = raw_items.len();
        let res = self.conv.parse_body_element(
            child,
            ns,
            self.rels_part,
            PartRels::Loaded(self.doc_rels),
            false,
            raw_items,
        );
        self.conv.depth = 0;
        if empty
            && let [.., before, last] = raw_items.as_slice()
            && raw_items.len() == start + 1
            && repeats_empty_paragraph(before, last)
        {
            raw_items.pop();
        }
        if let Some(raw) = self.raw_xml.as_mut() {
            if raw_items.len() == start + 1 && (ns.is_w(child, "p") || ns.is_w(child, "tbl")) {
                raw.push(child.raw_xml().map(Arc::<str>::from));
            } else {
                raw.resize(raw_items.len(), None);
            }
        }
        if let Some(scene) = self.scene.as_mut() {
            let added = raw_items.get(start..).unwrap_or_default();
            let images = std::mem::take(&mut self.conv.body_images);
            scene.body_child(ns, child, added, images, self.doc_rels, self.rels_part);
        }
        if let Some(collector) = self.review_meta.as_deref_mut() {
            record_review_meta(collector, child, raw_items.len() - start);
        }
        res
    }
}

impl BodyStream<'_, '_, '_> {
    pub(super) fn keeps_raw_items(&self) -> bool {
        self.raw_xml.is_some() || self.scene.is_some() || self.review_meta.is_some()
    }
}

fn scan_element_review_meta(root: ElemRef<'_>) -> ItemReviewMeta {
    let mut meta = ItemReviewMeta {
        para_id: None,
        revs: Vec::new(),
        comment_ids: Vec::new(),
    };
    let mut stack = vec![root];
    while let Some(el) = stack.pop() {
        match el.local() {
            "p" if meta.para_id.is_none() => {
                meta.para_id = el
                    .attr_local("paraId")
                    .and_then(|v| u32::from_str_radix(v, 16).ok());
            }
            "ins" | "del" => {
                if let Some(id) = el.attr_local("id").and_then(|v| v.parse::<u32>().ok())
                    && !meta.revs.contains(&id)
                {
                    meta.revs.push(id);
                }
            }
            "commentRangeStart" | "commentReference" => {
                if let Some(id) = el.attr_local("id")
                    && !meta.comment_ids.iter().any(|seen| seen == id)
                {
                    meta.comment_ids.push(id.to_owned());
                }
            }
            _ => {}
        }
        let children: Vec<_> = el.elements().collect();
        for child in children.into_iter().rev() {
            stack.push(child);
        }
    }
    meta
}

fn collect_container_leaves<'a>(root: ElemRef<'a>, out: &mut Vec<ElemRef<'a>>) {
    for child in root.elements() {
        match child.local() {
            "p" | "tbl" => out.push(child),
            "sdt" => {
                for inner in child.elements() {
                    if inner.local() == "sdtContent" {
                        collect_container_leaves(inner, out);
                    }
                }
            }
            "customXml" => collect_container_leaves(child, out),
            _ => {}
        }
    }
}

fn record_review_meta(collector: &mut ReviewMetaCollector, child: ElemRef<'_>, added: usize) {
    let local = child.local();
    if matches!(
        local,
        "sectPr" | "bookmarkStart" | "bookmarkEnd" | "commentRangeEnd"
    ) {
        for _ in 0..added {
            collector.items.push(ItemReviewMeta {
                para_id: None,
                revs: Vec::new(),
                comment_ids: Vec::new(),
            });
        }
        return;
    }
    if local == "commentRangeStart" {
        if let Some(id) = child.attr_local("id")
            && !collector.pending_comments.iter().any(|seen| seen == id)
        {
            collector.pending_comments.push(id.to_owned());
        }
        return;
    }
    let mut whole = scan_element_review_meta(child);
    collector.has_revisions |= !whole.revs.is_empty();
    let mut pending = std::mem::take(&mut collector.pending_comments);
    if added == 0 {
        return;
    }
    if added == 1 {
        for id in whole.comment_ids {
            if !pending.iter().any(|seen| seen == &id) {
                pending.push(id);
            }
        }
        whole.comment_ids = pending;
        collector.items.push(whole);
        return;
    }
    if matches!(local, "sdt" | "customXml") {
        let mut leaves = Vec::new();
        if local == "sdt" {
            for inner in child.elements() {
                if inner.local() == "sdtContent" {
                    collect_container_leaves(inner, &mut leaves);
                }
            }
        } else {
            collect_container_leaves(child, &mut leaves);
        }
        if leaves.len() == added {
            for (idx, leaf) in leaves.into_iter().enumerate() {
                let mut leaf_meta = scan_element_review_meta(leaf);
                if idx == 0 {
                    for id in leaf_meta.comment_ids {
                        if !pending.iter().any(|seen| seen == &id) {
                            pending.push(id);
                        }
                    }
                    leaf_meta.comment_ids = std::mem::take(&mut pending);
                }
                collector.items.push(leaf_meta);
            }
            return;
        }
        for _ in 0..added {
            collector.items.push(ItemReviewMeta {
                para_id: None,
                revs: Vec::new(),
                comment_ids: Vec::new(),
            });
        }
        return;
    }
    for id in whole.comment_ids {
        if !pending.iter().any(|seen| seen == &id) {
            pending.push(id);
        }
    }
    whole.comment_ids = pending;
    collector.items.push(whole);
    for _ in 1..added {
        collector.items.push(ItemReviewMeta {
            para_id: None,
            revs: Vec::new(),
            comment_ids: Vec::new(),
        });
    }
}
