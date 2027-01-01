use super::*;

struct SheetParser {
    sheet: Sheet,
    notes: Notes,
    selector_budget: usize,
    box_rule_count: usize,
    box_rule_order: usize,
    rule_count: usize,
}

pub(super) fn parse(css: &str, notes: Notes) -> (Sheet, Vec<CssWarning>) {
    parse_blocks(&[StyleBlock { media: None, css }], notes)
}

pub(super) fn parse_blocks(blocks: &[StyleBlock<'_>], notes: Notes) -> (Sheet, Vec<CssWarning>) {
    parse_cascade(blocks, false, None, notes)
}

#[inline(never)]
pub(super) fn parse_cascade(
    document: &[StyleBlock<'_>],
    document_truncated: bool,
    explicit: Option<&str>,
    notes: Notes,
) -> (Sheet, Vec<CssWarning>) {
    let mut parser = SheetParser {
        sheet: Sheet::default(),
        notes,
        selector_budget: MAX_SELECTORS,
        box_rule_count: 0,
        box_rule_order: 0,
        rule_count: 0,
    };
    parser.parse_block_group(document);
    if document_truncated {
        parser.notes.limit("style sheet byte");
    }
    if let Some(css) = explicit.filter(|css| !css.trim().is_empty()) {
        parser.selector_budget = MAX_SELECTORS;
        parser.box_rule_count = 0;
        parser.rule_count = 0;
        parser.parse_block_group(&[StyleBlock { media: None, css }]);
    }
    let mut sheet = parser.sheet;
    sheet.page_size = sheet.page.default.size;
    sheet.margin = sheet.page.default.margin_top;
    (sheet, parser.notes.warnings())
}

impl SheetParser {
    #[inline(never)]
    fn parse_block_group(&mut self, blocks: &[StyleBlock<'_>]) {
        let mut remaining_bytes = MAX_CSS_BYTES;
        for block in blocks {
            if let Some(media) = block.media.map(str::trim).filter(|m| !m.is_empty()) {
                match evaluate_media_query_list(media) {
                    MediaEval::Applies => {}
                    MediaEval::Skipped => continue,
                    MediaEval::Unsupported => {
                        let mut label = String::with_capacity(7 + media.len());
                        label.push_str("@media ");
                        label.push_str(media);
                        self.notes.rule(&label, block.css);
                        continue;
                    }
                }
            }
            if block.css.trim().is_empty() {
                continue;
            }
            if remaining_bytes == 0 {
                self.notes.limit("style sheet byte");
                break;
            }
            if block.css.len() > remaining_bytes {
                self.notes.limit("style sheet byte");
            }
            let slice = truncate_utf8(block.css, remaining_bytes);
            remaining_bytes = remaining_bytes.saturating_sub(slice.len());
            let cleaned = strip_comments(slice);
            self.parse_rules(&cleaned, 0);
        }
    }
    #[inline(never)]
    fn parse_rules(&mut self, mut rest: &str, depth: usize) {
        while !rest.trim_start().is_empty() {
            if self.rule_count == MAX_RULES {
                self.notes.limit("rule");
                break;
            }
            if self.selector_budget == 0 {
                self.notes.limit("selector");
                break;
            }
            let Some((selectors, body, after)) = next_block(rest) else {
                self.notes.rule(rest, "");
                break;
            };
            rest = after;
            self.rule_count += 1;
            if let Some(queries) = media_query_list(selectors) {
                match evaluate_media_query_list(queries) {
                    MediaEval::Applies if depth < MAX_MEDIA_DEPTH => {
                        self.parse_rules(body, depth + 1)
                    }
                    MediaEval::Applies => self.notes.limit("media nesting"),
                    MediaEval::Unsupported => self.notes.rule(selectors, body),
                    MediaEval::Skipped => {}
                }
            } else {
                self.parse_rule(selectors, body);
            }
        }
    }

    fn parse_rule(&mut self, selectors: &str, body: &str) {
        let notes = &mut self.notes;
        let rule_label = selectors.trim();
        let mut targets = Targets::default();
        if !parse_page_prelude(
            selectors,
            &mut self.selector_budget,
            &mut targets,
            notes,
            body,
        ) {
            for selector in split_top_level_commas(selectors) {
                if self.selector_budget == 0 {
                    notes.limit("selector");
                    break;
                }
                self.selector_budget -= 1;
                if !targets.add(selector) {
                    notes.rule(selector, body);
                }
            }
        }
        if !targets.any() {
            return;
        }
        if !targets.pages.is_empty() {
            let mut parsed = PageRule::default();
            parse_page_block(body, &mut parsed, notes, rule_label);
            self.sheet.page.insert(targets.pages, parsed);
        }

        let need_decls = targets.body
            || targets.para
            || targets.headings.contains(&true)
            || !targets.box_selectors.is_empty()
            || !targets.pseudos.is_empty();
        if need_decls {
            let paired = targets.para || targets.headings.contains(&true);
            let (decls, truncated) = declarations_with(body, notes);
            if truncated {
                notes.limit("declaration");
            }
            if targets.body {
                apply(&mut self.sheet.body, &decls, notes, rule_label, false);
            }
            if targets.para {
                apply(&mut self.sheet.para, &decls, notes, rule_label, true);
            }
            for (rule, set) in self.sheet.headings.iter_mut().zip(targets.headings) {
                if set {
                    apply(rule, &decls, notes, rule_label, true);
                }
            }
            if !targets.box_selectors.is_empty() {
                if self.box_rule_count >= MAX_BOX_RULES {
                    notes.limit("box rule");
                } else {
                    let mut box_rule = BoxRule::default();
                    if paired {
                        parse_box_declarations(&decls, &mut box_rule);
                    } else {
                        parse_box_declarations_with(&decls, &mut box_rule, notes, rule_label);
                    }
                    if !box_rule.is_empty() {
                        let box_rule = std::sync::Arc::new(box_rule);
                        for selector in targets.box_selectors {
                            if self.box_rule_count >= MAX_BOX_RULES {
                                notes.limit("box rule");
                                break;
                            }

                            self.box_rule_count += 1;
                            self.box_rule_order += 1;
                            self.sheet.insert_box_rule(
                                selector,
                                self.box_rule_order,
                                box_rule.clone(),
                            );
                        }
                    }
                }
            }
            if !targets.pseudos.is_empty()
                && let Some(style) = parse_pseudo_body(&decls, notes, rule_label, body)
            {
                let style = std::sync::Arc::new(style);
                for target in targets.pseudos {
                    if self.sheet.pseudos.len() >= MAX_PSEUDO_RULES {
                        notes.limit("pseudo-element rule");
                        break;
                    }
                    self.sheet.pseudos.push(PseudoRule {
                        target,
                        style: style.clone(),
                    });
                }
            }
        }
    }
}
