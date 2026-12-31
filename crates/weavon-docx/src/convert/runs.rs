use std::ops::Range;
use weavon_core::shared::{IntoText, text_from};

use crate::Result;
use weavon_ast::{Attr, Inline, MathType, Text};
use weavon_core::{Error, TrackChanges};

use super::fields::{has_any_field, has_whole_fields};
use super::formatting::char_style_span;
use super::join::Parts;
use super::parts::{NoteKind, PartScope, choose_alternate_content};
use super::{ChangeInfo, Converter, ParaExtra};
use crate::ns::DocxNs;
use crate::omml::omml_to_tex;
use crate::styles::{RunFlag, RunProps, first_fonts};
use crate::symbol::SymbolDecoder;
use crate::xml::{ElemRef, KnownTag};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LinkCoalesce {
    Off,
    Ready,
    Grouped,
}

#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub(super) enum RawInline {
    Run {
        props: RunProps,
        atoms: Range<usize>,
    },
    Inline(Inline),
    Joined(Parts),
    Tracked {
        class: &'static str,
        info: ChangeInfo,
        items: Vec<RawInline>,
    },
    Link {
        target: Text,
        title: Text,
        items: Vec<RawInline>,
        coalesce: LinkCoalesce,
    },
    Dir {
        dir: &'static str,
        items: Vec<RawInline>,
    },
    FldBegin,
    FldSeparate,
    FldEnd,
    FldInstr(Text),
    Group(Vec<RawInline>),
}

#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub(super) enum RunAtom {
    Text(Range<usize>),
    Tab,
    LineBreak,
    /// An image or a drawing: rare, so the box keeps each atom small.
    Inline(Box<Inline>),
}

#[derive(Clone, Copy, Default)]
pub(super) struct RunMode {
    pub(super) deleted: bool,
    pub(super) link: bool,
}

impl<'a, 'b> Converter<'a, 'b> {
    pub(super) fn charge_expanded_link_bytes(&mut self, bytes: usize) -> Result<()> {
        self.expanded_link_bytes_used = self.expanded_link_bytes_used.saturating_add(bytes as u64);
        if self.expanded_link_bytes_used > self.max_expanded_text_bytes {
            return Err(Error::Parse(
                weavon_data::wrap_u64(
                    "DOCX hyperlink target expansion exceeded limit of ",
                    self.max_expanded_text_bytes,
                    " bytes",
                )
                .into_text(),
            )
            .into());
        }
        Ok(())
    }

    pub(super) fn parse_inline_element(
        &mut self,
        el: ElemRef<'_>,
        scope: PartScope<'_>,
        mode: RunMode,
        out: &mut Vec<RawInline>,
        extra: &mut ParaExtra,
    ) -> Result<()> {
        if self.depth > self.context.limits.max_nesting_depth {
            return Err(self.nesting_error().into());
        }
        if self.in_expanded_note_or_comment() {
            self.charge_expanded_node()?;
        }

        let ns = scope.ns;
        if ns.in_w(el) {
            match el.known_tag() {
                KnownTag::R => self.parse_run(el, scope, mode, out, extra)?,
                KnownTag::Hyperlink => self.parse_hyperlink(el, scope, mode, out, extra)?,
                KnownTag::FldSimple => {
                    let instr = text_from(ns.w_attr(el, "instr").unwrap_or(""));
                    let is_hl = instr.trim().to_ascii_uppercase().starts_with("HYPERLINK ");
                    let mode = RunMode {
                        link: mode.link || is_hl,
                        ..mode
                    };
                    let mut inner = Vec::new();
                    self.parse_inline_children(el, scope, mode, &mut inner, extra)?;
                    if self.context.compat_mode().is_native()
                        && inner.is_empty()
                        && fld_simple_only_dropped_revisions(el, ns, self.options.track_changes)
                    {
                        return Ok(());
                    }
                    out.push(RawInline::FldBegin);
                    out.push(RawInline::FldInstr(instr));
                    out.push(RawInline::FldSeparate);
                    out.extend(inner);
                    out.push(RawInline::FldEnd);
                }
                KnownTag::BookmarkStart => {
                    if let Some(name) = ns.w_attr(el, "name")
                        && !name.is_empty()
                    {
                        if name.eq_ignore_ascii_case("_GoBack") {
                            out.push(RawInline::Group(Vec::new()));
                        } else {
                            self.has_anchors = true;
                            self.anchor_count += 1;
                            out.push(RawInline::Inline(Inline::span(
                                Attr::new(name, vec!["anchor".into_text()], vec![]),
                                Vec::new(),
                            )));
                        }
                    }
                }
                KnownTag::Ins | KnownTag::MoveTo => {
                    self.parse_tracked_change(el, scope, mode, false, out, extra)?;
                }
                KnownTag::Del | KnownTag::MoveFrom => {
                    self.parse_tracked_change(el, scope, mode, true, out, extra)?;
                }
                KnownTag::CommentRangeStart => {
                    if let Some(start) = self.comment_start(el, ns)? {
                        self.has_comments = true;
                        out.push(RawInline::Joined(start));
                    } else {
                        self.push_removed(out);
                    }
                }
                KnownTag::CommentRangeEnd => {
                    if let Some(span) = self.comment_end(el, ns) {
                        self.has_comments = true;
                        out.push(RawInline::Inline(span));
                    } else {
                        self.push_removed(out);
                    }
                }
                KnownTag::Sdt => self.parse_sdt_inline(el, scope, mode, out, extra)?,
                // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> drops a break outside a run. Word shows it.
                KnownTag::Br | KnownTag::Cr if self.context.compat_mode().is_native() => {
                    push_run_atom(
                        &mut self.run_atoms,
                        out,
                        &RunProps::default(),
                        RunAtom::LineBreak,
                    );
                }
                KnownTag::SmartTag | KnownTag::CustomXml => {
                    self.parse_inline_children(el, scope, mode, out, extra)?;
                }
                KnownTag::Other if matches!(el.local(), "dir" | "bdo") => {
                    let dir = match ns.w_attr(el, "val") {
                        Some("rtl") => Some("rtl"),
                        Some("ltr") => Some("ltr"),
                        _ => None,
                    };
                    if let Some(dir) = dir {
                        let mut inner = Vec::new();
                        self.parse_inline_children(el, scope, mode, &mut inner, extra)?;
                        out.push(RawInline::Dir { dir, items: inner });
                    } else {
                        self.parse_inline_children(el, scope, mode, out, extra)?;
                    }
                }
                _ => self.report_skipped_element(el, ns),
            }
        } else if el.known_tag() == KnownTag::OMath && ns.in_m(el) {
            let tex = omml_to_tex(el, ns, self.context.limits.max_nesting_depth);
            out.push(RawInline::Inline(Inline::Math(MathType::InlineMath, tex)));
        } else if el.known_tag() == KnownTag::OMathPara && ns.in_m(el) {
            for sub in el.elements() {
                if sub.known_tag() == KnownTag::OMath && ns.in_m(sub) {
                    let tex = omml_to_tex(sub, ns, self.context.limits.max_nesting_depth);
                    out.push(RawInline::Inline(Inline::Math(MathType::DisplayMath, tex)));
                }
            }
        } else if el.known_tag() == KnownTag::AlternateContent
            && ns.is_mc(el, "AlternateContent")
            && let Some(chosen) = choose_alternate_content(el, ns)
        {
            self.parse_inline_children(chosen, scope, mode, out, extra)?;
        } else {
            self.report_skipped_element(el, ns);
        }
        Ok(())
    }

    fn parse_inline_children(
        &mut self,
        parent: ElemRef<'_>,
        scope: PartScope<'_>,
        mode: RunMode,
        out: &mut Vec<RawInline>,
        extra: &mut ParaExtra,
    ) -> Result<()> {
        self.depth += 1;
        for c in parent.elements() {
            self.parse_inline_element(c, scope, mode, out, extra)?;
        }
        self.depth -= 1;
        Ok(())
    }

    fn parse_hyperlink(
        &mut self,
        el: ElemRef<'_>,
        scope: PartScope<'_>,
        mode: RunMode,
        out: &mut Vec<RawInline>,
        extra: &mut ParaExtra,
    ) -> Result<()> {
        let ns = scope.ns;
        let native = self.context.compat_mode().is_native();
        let rid = ns.r_attr(el, "id");
        let anchor = ns.w_attr(el, "anchor");
        // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> drops a hyperlink with neither attribute.
        if !native && rid.is_none() && anchor.is_none() {
            return Ok(());
        }
        let base_url = match rid {
            Some(rid) => scope
                .rels
                .get(rid, scope.path, self.archive, self.context)?
                .map(|r| r.target),
            None => None,
        };
        let tooltip = ns.w_attr(el, "tooltip").unwrap_or("");
        let mut inner = Vec::with_capacity(1);
        let mode = RunMode { link: true, ..mode };
        self.parse_inline_children(el, scope, mode, &mut inner, extra)?;
        let can_coalesce = !native && !has_any_field(&inner);
        if can_coalesce
            && let Some(RawInline::Link {
                target: prev_target,
                title: prev_title,
                items: prev_items,
                coalesce: prev_coalesce,
            }) = out.last_mut()
            && *prev_coalesce != LinkCoalesce::Off
            && prev_title.as_str() == tooltip
            && compat_link_target_matches(prev_target.as_str(), base_url, anchor, rid.is_some())
        {
            if *prev_coalesce == LinkCoalesce::Ready {
                let first = std::mem::take(prev_items);
                prev_items.push(RawInline::Group(first));
                *prev_coalesce = LinkCoalesce::Grouped;
            }
            prev_items.push(RawInline::Group(inner));
            return Ok(());
        }
        let target_len = match (base_url, anchor) {
            (Some(u), Some(a)) if !a.is_empty() => u.len() + 1 + a.len(),
            (Some(u), _) => u.len(),
            (None, _) if !native && rid.is_some() => 0,
            (None, Some(a)) if !native || !a.is_empty() => 1 + a.len(),
            _ => 0,
        };
        if target_len > 0 {
            self.charge_expanded_link_bytes(target_len)?;
        }
        let target = match (base_url, anchor) {
            (Some(u), Some(a)) if !a.is_empty() => {
                let mut out = text_from(u);
                out.push('#');
                out.push_str(a);
                out
            }
            (Some(u), _) => text_from(u),
            // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> keeps a link with an empty target when
            // the relationship is missing, and ignores the anchor.
            (None, _) if !native && rid.is_some() => Text::default(),
            (None, Some(a)) if !native || !a.is_empty() => {
                let mut out = Text::default();
                out.push('#');
                out.push_str(a);
                out
            }
            _ => Text::default(),
        };
        let title = text_from(tooltip);
        if native && target.is_empty() {
            out.extend(inner);
        } else {
            if target.starts_with('#') {
                self.has_hash_links = true;
            }
            out.push(RawInline::Link {
                target,
                title,
                items: inner,
                coalesce: if can_coalesce {
                    LinkCoalesce::Ready
                } else {
                    LinkCoalesce::Off
                },
            });
        }
        Ok(())
    }

    fn parse_tracked_change(
        &mut self,
        el: ElemRef<'_>,
        scope: PartScope<'_>,
        mode: RunMode,
        deleted: bool,
        out: &mut Vec<RawInline>,
        extra: &mut ParaExtra,
    ) -> Result<()> {
        let mode = RunMode { deleted, ..mode };
        let drop_when = if deleted {
            TrackChanges::AcceptChanges
        } else {
            TrackChanges::RejectChanges
        };
        if self.options.track_changes == drop_when {
            self.report_skipped_element(el, scope.ns);
            self.push_removed(out);
            return Ok(());
        }
        let mut inner = Vec::new();
        self.parse_inline_children(el, scope, mode, &mut inner, extra)?;
        if self.options.track_changes == TrackChanges::AllChanges {
            let info = parse_change_info(el, scope.ns);
            self.has_tracked_changes = true;
            out.push(RawInline::Tracked {
                class: if deleted { "deletion" } else { "insertion" },
                info,
                items: inner,
            });
        } else {
            if !deleted && !inner.iter().any(|r| matches!(r, RawInline::FldBegin)) {
                inner.retain(|r| !matches!(r, RawInline::FldInstr(_)));
            }
            self.push_kept(inner, out);
        }
        Ok(())
    }

    /// Adds the content of a change that the reader keeps. Compat mode joins it
    /// alone first, as Pandoc does. Native mode joins it as the text around it.
    fn push_kept(&self, inner: Vec<RawInline>, out: &mut Vec<RawInline>) {
        if self.context.compat_mode().is_native() || !has_whole_fields(&inner) {
            out.extend(inner);
        } else {
            out.push(RawInline::Group(inner));
        }
    }

    fn push_removed(&self, out: &mut Vec<RawInline>) {
        if !self.context.compat_mode().is_native() {
            out.push(RawInline::Group(Vec::new()));
        }
    }

    fn parse_sdt_inline(
        &mut self,
        el: ElemRef<'_>,
        scope: PartScope<'_>,
        mode: RunMode,
        out: &mut Vec<RawInline>,
        extra: &mut ParaExtra,
    ) -> Result<()> {
        let ns = scope.ns;
        let checkbox = ns
            .w_child_tag(el, KnownTag::SdtPr)
            .and_then(|pr| pr.elements().find(|&c| ns.is_w14(c, "checkbox")))
            .and_then(|cb| cb.elements().find(|&c| ns.is_w14(c, "checked")))
            .and_then(|ch| ch.attr_local("val"));
        if let Some(val) = checkbox {
            let sym = if matches!(val, "1" | "true") {
                "\u{2612}"
            } else {
                "\u{2610}"
            };
            let t_start = self.run_text_buf.len();
            self.run_text_buf.push_str(sym);
            let t_end = self.run_text_buf.len();
            let start = self.run_atoms.len();
            self.run_atoms.push(RunAtom::Text(t_start..t_end));
            out.push(RawInline::Run {
                props: RunProps::default(),
                atoms: start..self.run_atoms.len(),
            });
            return Ok(());
        }
        if let Some(content) = ns.w_child_tag(el, KnownTag::SdtContent) {
            self.parse_inline_children(content, scope, mode, out, extra)?;
        }
        Ok(())
    }

    fn parse_run(
        &mut self,
        el: ElemRef<'_>,
        scope: PartScope<'_>,
        mode: RunMode,
        out: &mut Vec<RawInline>,
        extra: &mut ParaExtra,
    ) -> Result<()> {
        let ns = scope.ns;
        let mut children = el.elements();
        let Some(first) = children.next() else {
            self.push_removed(out);
            return Ok(());
        };
        if ns.is_w_tag(first, KnownTag::T) && children.next().is_none() {
            if self.in_expanded_note_or_comment() {
                self.charge_expanded_node()?;
            }
            let props = RunProps::default();
            let raw_text = self.run_text(first)?;
            if raw_text.is_empty() {
                self.push_removed(out);
                return Ok(());
            }
            let text = self.symbols(None, ns, &props).text(&raw_text);
            push_run_plain_str(
                &mut self.run_atoms,
                &mut self.run_text_buf,
                out,
                &props,
                &text,
            );
            return Ok(());
        }
        if ns.is_w_tag(first, KnownTag::RPr)
            && let Some(second) = children.next()
            && ns.is_w_tag(second, KnownTag::T)
            && children.next().is_none()
        {
            if self.in_expanded_note_or_comment() {
                self.charge_expanded_node()?;
            }
            let raw_text = self.run_text(second)?;
            // `flatten_code_inlines` discards the `RunProps` of a `SourceCode` paragraph.
            // Resolve the styles only when the run has a symbol code or its own fonts.
            if self.in_code_para
                && !super::has_pua_char(&raw_text)
                && ns.w_child_tag(first, KnownTag::RFonts).is_none()
            {
                push_run_plain_str(
                    &mut self.run_atoms,
                    &mut self.run_text_buf,
                    out,
                    &RunProps::default(),
                    &raw_text,
                );
                return Ok(());
            }
            let props = self
                .styles
                .resolve_run_el(Some(first), ns, self.keep_styles(), mode.link);
            if raw_text.is_empty() {
                self.push_empty_run(props, out);
                return Ok(());
            }
            self.end_previous_run();
            let text = self.symbols(Some(first), ns, &props).text(&raw_text);
            push_run_plain_str(
                &mut self.run_atoms,
                &mut self.run_text_buf,
                out,
                &props,
                &text,
            );
            return Ok(());
        }

        // Pandoc reads a run that holds `mc:AlternateContent` as the
        // `mc:Fallback` of the first such element, one time: the other
        // children of the run and its properties do not count. Without that
        // fallback, the run is an ordinary run.
        let el = el
            .elements()
            .find(|&child| {
                child.known_tag() == KnownTag::AlternateContent
                    && ns.is_mc(child, "AlternateContent")
            })
            .and_then(|alternate| {
                alternate.elements().find(|&branch| {
                    branch.known_tag() == KnownTag::Fallback && ns.is_mc(branch, "Fallback")
                })
            })
            .unwrap_or(el);
        let r_pr = ns.w_child_tag(el, KnownTag::RPr);
        let props = self
            .styles
            .resolve_run_el(r_pr, ns, self.keep_styles(), mode.link);
        let symbols = self.symbols(r_pr, ns, &props);
        self.end_previous_run();
        let native = self.context.compat_mode().is_native();
        let before = (out.len(), self.run_atoms.len());

        for child in el.elements() {
            if !ns.in_w(child) {
                if !(child.known_tag() == KnownTag::AlternateContent
                    && ns.is_mc(child, "AlternateContent"))
                {
                    self.report_skipped_element(child, ns);
                }
                continue;
            }
            let tag = child.known_tag();
            if tag == KnownTag::RPr {
                continue;
            }
            if self.in_expanded_note_or_comment() {
                self.charge_expanded_node()?;
            }
            // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> reads `w:delText` in each run.
            if tag == KnownTag::T || (tag == KnownTag::DelText && (mode.deleted || !native)) {
                let raw_text = self.run_text(child)?;
                if !raw_text.is_empty() {
                    push_run_plain_str(
                        &mut self.run_atoms,
                        &mut self.run_text_buf,
                        out,
                        &props,
                        &symbols.text(&raw_text),
                    );
                }
                continue;
            }
            self.push_run_child(child, scope, mode, &props, out, extra)?;
        }
        if before == (out.len(), self.run_atoms.len()) {
            self.push_empty_run(props, out);
        }
        Ok(())
    }

    /// Adds a run with no content. Compat mode keeps its formatting, because
    /// it can join the runs around it, for example two bold runs.
    fn push_empty_run(&self, props: RunProps, out: &mut Vec<RawInline>) {
        if !self.context.compat_mode().is_native() {
            let end = self.run_atoms.len();
            out.push(RawInline::Run {
                props,
                atoms: end..end,
            });
        }
    }

    fn end_previous_run(&mut self) {
        if !self.context.compat_mode().is_native() {
            self.run_atoms.push(RunAtom::Text(0..0));
        }
    }

    /// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> uses only the fonts of
    /// the run itself. Word also uses the font of the character style.
    fn symbols(&self, r_pr: Option<ElemRef<'_>>, ns: &DocxNs, props: &RunProps) -> SymbolDecoder {
        if self.context.compat_mode().is_native() {
            return SymbolDecoder::native(props.font());
        }
        let direct = r_pr
            .filter(|_| props.font().is_some())
            .and_then(|r_pr| first_fonts(r_pr, ns))
            .and_then(|fonts| {
                ns.w_attr(fonts, "ascii")
                    .or_else(|| ns.w_attr(fonts, "hAnsi"))
            });
        SymbolDecoder::compat(direct)
    }

    fn push_run_child(
        &mut self,
        child: ElemRef<'_>,
        scope: PartScope<'_>,
        mode: RunMode,
        props: &RunProps,
        out: &mut Vec<RawInline>,
        extra: &mut ParaExtra,
    ) -> Result<()> {
        let ns = scope.ns;
        match child.known_tag() {
            KnownTag::Tab => {
                push_run_atom(&mut self.run_atoms, out, props, RunAtom::Tab);
            }
            KnownTag::Other if child.local() == "annotationRef" => {
                out.extend(
                    self.kept_char_style(props)
                        .map(|name| RawInline::Inline(char_style_span(name, Vec::new()))),
                );
            }
            KnownTag::Other
                if child.local() == "ptab" && self.context.compat_mode().is_native() =>
            {
                push_run_atom(&mut self.run_atoms, out, props, RunAtom::Tab);
            }
            KnownTag::Other if child.local() == "ruby" => {
                if self.context.compat_mode().is_native() {
                    if let Some(base) = ns.w_child(child, "rubyBase") {
                        self.parse_inline_children(base, scope, mode, out, extra)?;
                    }
                } else {
                    let mut combined = String::new();
                    if let Some(base) = ns.w_child(child, "rubyBase") {
                        self.collect_ruby_text(base, ns, &mut combined)?;
                    }
                    if let Some(rt) = ns.w_child(child, "rt") {
                        let mut rt_text = String::new();
                        self.collect_ruby_text(rt, ns, &mut rt_text)?;
                        if !rt_text.is_empty() {
                            combined.push('(');
                            combined.push_str(&rt_text);
                            combined.push(')');
                        }
                    }
                    if !combined.is_empty() {
                        push_run_plain_str(
                            &mut self.run_atoms,
                            &mut self.run_text_buf,
                            out,
                            props,
                            &combined,
                        );
                    }
                }
            }
            KnownTag::Br | KnownTag::Cr => {
                push_run_atom(&mut self.run_atoms, out, props, RunAtom::LineBreak);
            }
            KnownTag::SoftHyphen => {
                push_run_plain_str(
                    &mut self.run_atoms,
                    &mut self.run_text_buf,
                    out,
                    props,
                    "\u{00AD}",
                );
            }
            KnownTag::NoBreakHyphen => {
                push_run_plain_str(
                    &mut self.run_atoms,
                    &mut self.run_text_buf,
                    out,
                    props,
                    "\u{2011}",
                );
            }
            KnownTag::Sym => {
                let font = ns.w_attr(child, "font");
                let symbols = if self.context.compat_mode().is_native() {
                    SymbolDecoder::native(font)
                } else {
                    SymbolDecoder::compat(font)
                };
                if let Some(hex) = ns.w_attr(child, "char")
                    && let Some(decoded) = symbols.sym(hex)
                {
                    push_run_plain_str(
                        &mut self.run_atoms,
                        &mut self.run_text_buf,
                        out,
                        props,
                        decoded.encode_utf8(&mut [0; 4]),
                    );
                }
            }
            KnownTag::FldChar => match ns.w_attr(child, "fldCharType") {
                Some("begin") => out.push(RawInline::FldBegin),
                Some("separate") => out.push(RawInline::FldSeparate),
                Some("end") => out.push(RawInline::FldEnd),
                _ => {}
            },
            KnownTag::InstrText => {
                let text = self.run_text(child)?;
                out.push(RawInline::FldInstr(text_from(text.as_ref())));
            }
            KnownTag::DelInstrText
                if mode.deleted && self.options.track_changes != TrackChanges::AcceptChanges =>
            {
                let text = self.run_text(child)?;
                out.push(RawInline::FldInstr(text_from(text.as_ref())));
            }
            KnownTag::FootnoteReference => {
                if let Some(id) = ns.w_attr(child, "id") {
                    let note = self.expand_note(NoteKind::Footnote, id)?;
                    out.push(RawInline::Inline(note));
                }
            }
            KnownTag::EndnoteReference => {
                if let Some(id) = ns.w_attr(child, "id") {
                    let note = self.expand_note(NoteKind::Endnote, id)?;
                    out.push(RawInline::Inline(note));
                }
            }
            KnownTag::Drawing => {
                let mut drawing_atoms = Vec::new();
                self.parse_drawing(child, scope, &mut drawing_atoms, extra)?;
                for atom in drawing_atoms {
                    push_run_atom(&mut self.run_atoms, out, props, atom);
                }
            }
            KnownTag::Pict | KnownTag::Object => {
                let mut pict_atoms = Vec::new();
                self.parse_vml_pict(child, scope, &mut pict_atoms, extra)?;
                for atom in pict_atoms {
                    push_run_atom(&mut self.run_atoms, out, props, atom);
                }
            }
            _ => self.report_skipped_element(child, ns),
        }
        Ok(())
    }

    pub(super) fn report_skipped_element(&mut self, el: ElemRef<'_>, ns: &DocxNs) {
        if !self.context.records_info() {
            return;
        }
        let Some(preview) = collect_skipped_text(el, ns) else {
            return;
        };
        let content = if let Some(prefix) = el.prefix() {
            weavon_data::concat_slices(&[
                "<",
                prefix,
                ":",
                el.local(),
                "> containing \"",
                &preview,
                "\"",
            ])
        } else {
            weavon_data::concat_slices(&["<", el.local(), "> containing \"", &preview, "\""])
        };
        self.context.report(weavon_core::LogMessage::SkippedContent(
            content.into_text(),
            weavon_core::SourcePos::new("word/document.xml", 1, 1),
        ));
    }

    fn collect_ruby_text(
        &mut self,
        root: ElemRef<'_>,
        ns: &DocxNs,
        out: &mut String,
    ) -> Result<()> {
        let mut stack = vec![root];
        while let Some(el) = stack.pop() {
            if ns.is_w_tag(el, KnownTag::T) {
                out.push_str(&self.run_text(el)?);
                continue;
            }
            let start = stack.len();
            stack.extend(el.elements());
            stack[start..].reverse();
        }
        Ok(())
    }
}

fn collect_skipped_text(root: ElemRef<'_>, ns: &DocxNs) -> Option<String> {
    let mut stack = vec![root];
    let mut preview = String::new();
    let mut chars_collected = 0usize;
    let mut truncated = false;
    let mut has_non_ws = false;
    while let Some(el) = stack.pop() {
        if ns.is_w_tag(el, KnownTag::T) {
            let text = el.text_cow();
            for ch in text.chars() {
                if !ch.is_whitespace() {
                    has_non_ws = true;
                }
                if chars_collected < 40 {
                    preview.push(ch);
                    chars_collected += 1;
                } else {
                    truncated = true;
                    if has_non_ws {
                        preview.push_str("...");
                        return Some(preview);
                    }
                }
            }
            continue;
        }
        let start = stack.len();
        stack.extend(el.elements());
        stack[start..].reverse();
    }
    if !has_non_ws {
        return None;
    }
    if truncated {
        preview.push_str("...");
    }
    Some(preview)
}

fn push_run_atom(
    atoms: &mut Vec<RunAtom>,
    out: &mut Vec<RawInline>,
    props: &RunProps,
    atom: RunAtom,
) {
    let start = atoms.len();
    atoms.push(atom);
    if let Some(RawInline::Run {
        props: previous,
        atoms: range,
    }) = out.last_mut()
        && *previous == *props
        && range.end == start
    {
        range.end += 1;
    } else {
        out.push(RawInline::Run {
            props: props.clone(),
            atoms: start..atoms.len(),
        });
    }
}

#[inline]
pub(super) fn push_run_plain_str(
    atoms: &mut Vec<RunAtom>,
    text_buf: &mut String,
    out: &mut Vec<RawInline>,
    props: &RunProps,
    text: &str,
) {
    if let Some(RawInline::Run {
        props: previous,
        atoms: range,
    }) = out.last()
        && *previous == *props
        && range.end == atoms.len()
        && !range.is_empty()
        && let Some(RunAtom::Text(prev_range)) = atoms.last_mut()
        && prev_range.end == text_buf.len()
    {
        text_buf.push_str(text);
        prev_range.end = text_buf.len();
    } else {
        let start = text_buf.len();
        text_buf.push_str(text);
        let end = text_buf.len();
        push_run_atom(atoms, out, props, RunAtom::Text(start..end));
    }
}

pub(super) fn strip_hyperlink_underline(mut items: Vec<RawInline>) -> Vec<RawInline> {
    for item in &mut items {
        match item {
            RawInline::Run { props, .. } if props.is_hyperlink() => {
                props.set(RunFlag::Underline, None);
            }
            RawInline::Group(inner) | RawInline::Dir { items: inner, .. } => {
                *inner = strip_hyperlink_underline(std::mem::take(inner));
            }
            _ => {}
        }
    }
    items
}

pub(super) fn parse_change_info(el: ElemRef<'_>, ns: &DocxNs) -> ChangeInfo {
    ChangeInfo {
        author: text_from(ns.w_attr(el, "author").unwrap_or("")),
        date: text_from(ns.w_attr(el, "date").unwrap_or("")),
    }
}

pub(super) fn make_change_span(class: &str, info: &ChangeInfo, inner: Vec<Inline>) -> Inline {
    let mut kvs = Vec::new();
    if !info.author.is_empty() {
        kvs.push(("author".into_text(), info.author.clone()));
    }
    if !info.date.is_empty() {
        kvs.push(("date".into_text(), info.date.clone()));
    }
    Inline::span(Attr::new("", vec![class.into_text()], kvs), inner)
}

fn fld_simple_only_dropped_revisions(
    el: ElemRef<'_>,
    ns: &DocxNs,
    track_changes: TrackChanges,
) -> bool {
    let mut saw_child = false;
    for child in el.elements() {
        saw_child = true;
        if !ns.in_w(child) {
            return false;
        }
        let dropped = match track_changes {
            TrackChanges::RejectChanges => {
                matches!(child.known_tag(), KnownTag::Ins | KnownTag::MoveTo)
            }
            TrackChanges::AcceptChanges => {
                matches!(child.known_tag(), KnownTag::Del | KnownTag::MoveFrom)
            }
            TrackChanges::AllChanges => false,
        };
        if !dropped {
            return false;
        }
    }
    saw_child
}

fn compat_link_target_matches(
    prev: &str,
    base_url: Option<&str>,
    anchor: Option<&str>,
    has_rid: bool,
) -> bool {
    match (base_url, anchor) {
        (Some(u), Some(a)) if !a.is_empty() => {
            prev.len() == u.len() + 1 + a.len()
                && prev.starts_with(u)
                && prev.as_bytes()[u.len()] == b'#'
                && prev.ends_with(a)
        }
        (Some(u), _) => prev == u,
        (None, _) if has_rid => prev.is_empty(),
        (None, Some(a)) => prev.len() == 1 + a.len() && prev.starts_with('#') && prev.ends_with(a),
        _ => prev.is_empty(),
    }
}
