use super::*;

impl<'a, 'b> Converter<'a, 'b> {
    /// Merges adjacent paragraphs for tracked paragraph-mark changes (with a Space)
    /// and drop-cap frames (without a Space), in O(n).
    pub(super) fn merge_tracked_and_dropcap_paragraphs(
        &self,
        items: Vec<BodyItem>,
        mut origins: Option<&mut Vec<Option<Range<usize>>>>,
    ) -> Vec<BodyItem> {
        if !self.has_mergeable_para {
            if let Some(origins) = &mut origins {
                origins.extend((0..items.len()).map(|index| Some(index..index + 1)));
            }
            return items;
        }
        let needs_merge = items.iter().any(|item| match item {
            BodyItem::Para(p) => {
                p.props.drop_cap
                    || matches!(
                        (&self.options.track_changes, &p.mark_change),
                        (TrackChanges::RejectChanges, ParaMarkChange::Inserted(_))
                            | (TrackChanges::AcceptChanges, ParaMarkChange::Deleted(_))
                    )
            }
            _ => false,
        });
        if !needs_merge {
            if let Some(origins) = &mut origins {
                origins.extend((0..items.len()).map(|index| Some(index..index + 1)));
            }
            return items;
        }
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum MergeMode {
            None,
            WithSpace,
            Direct,
        }
        let mut out: Vec<BodyItem> = Vec::with_capacity(items.len());
        let mut mode = MergeMode::None;

        for (index, item) in items.into_iter().enumerate() {
            match item {
                BodyItem::Para(p) => {
                    let next_mode = if p.props.drop_cap {
                        MergeMode::Direct
                    } else {
                        match (&self.options.track_changes, &p.mark_change) {
                            (TrackChanges::RejectChanges, ParaMarkChange::Inserted(_))
                            | (TrackChanges::AcceptChanges, ParaMarkChange::Deleted(_)) => {
                                MergeMode::WithSpace
                            }
                            _ => MergeMode::None,
                        }
                    };
                    let mut drop_cap_rule = false;
                    let can_merge = match (mode, out.last()) {
                        (MergeMode::None, _) => false,
                        (MergeMode::Direct, Some(BodyItem::Para(_))) => true,
                        (MergeMode::WithSpace, Some(BodyItem::Para(prev))) => {
                            !((prev.style_names.is_heading() || p.style_names.is_heading())
                                && has_surviving_text(&prev.inlines))
                        }
                        _ => false,
                    };
                    if can_merge && let Some(BodyItem::Para(prev)) = out.last_mut() {
                        let prev_has_text = has_surviving_text(&prev.inlines);
                        if mode == MergeMode::WithSpace
                            && prev_has_text
                            && !p.inlines.is_empty()
                            && !prev.inlines.last().is_some_and(is_space)
                            && !p.inlines.first().is_some_and(is_space)
                        {
                            prev.inlines.push(Inline::Space);
                        }
                        if mode == MergeMode::Direct {
                            // Keep target paragraph's properties (dropcap inherits body para props).
                            // The rule of the target follows the merged block; the rule of the
                            // drop cap comes before it.
                            prev.props = p.props;
                            prev.style_names = p.style_names;
                            drop_cap_rule = std::mem::replace(&mut prev.rule, p.rule);
                        } else if mode == MergeMode::WithSpace && !prev_has_text {
                            // Only inherit the following paragraph's properties when the deleted
                            // paragraph has no surviving text.
                            prev.props = p.props;
                            prev.style_names = p.style_names;
                            prev.rule = p.rule;
                            prev.has_seq_any |= p.has_seq_any;
                            prev.is_bibl_start = p.is_bibl_start;
                            prev.is_bibl_end = p.is_bibl_end;
                        }
                        self.joiner().join_inlines(&mut prev.inlines, p.inlines);
                        prev.extend_extra(p.extra);
                        mode = next_mode;
                        if let Some(origins) = &mut origins
                            && let Some(origin) = origins.last_mut()
                        {
                            if drop_cap_rule {
                                *origin = None;
                                origins.push(None);
                            } else if let Some(origin) = origin {
                                origin.end = index + 1;
                            }
                        }
                        if drop_cap_rule {
                            out.insert(
                                out.len().saturating_sub(1),
                                BodyItem::Para(ParsedPara::rule_only()),
                            );
                        }
                    } else {
                        out.push(BodyItem::Para(p));
                        if let Some(origins) = &mut origins {
                            origins.push(Some(index..index + 1));
                        }
                        mode = next_mode;
                    }
                }
                other => {
                    pop_removed_empty(&mut out, &mut origins, mode == MergeMode::WithSpace);
                    mode = MergeMode::None;
                    out.push(other);
                    if let Some(origins) = &mut origins {
                        origins.push(Some(index..index + 1));
                    }
                }
            }
        }
        pop_removed_empty(&mut out, &mut origins, mode == MergeMode::WithSpace);
        out
    }
}

fn pop_removed_empty(
    out: &mut Vec<BodyItem>,
    origins: &mut Option<&mut Vec<Option<std::ops::Range<usize>>>>,
    removed_mark: bool,
) {
    if removed_mark
        && matches!(
            out.last(),
            Some(BodyItem::Para(prev))
                if !has_surviving_text(&prev.inlines)
                    && prev.extra.is_none()
                    && !prev.rule
                    && !prev.holds_moved_text
        )
    {
        out.pop();
        if let Some(origins) = origins.as_deref_mut() {
            origins.pop();
        }
    }
}
