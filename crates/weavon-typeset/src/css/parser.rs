use super::*;

struct SheetParser {
    sheet: Sheet,
    notes: Notes,
    selector_budget: usize,
    box_rule_count: usize,
    rule_count: usize,
}

pub(super) fn parse(css: &str, mut notes: Notes) -> (Sheet, Vec<CssWarning>) {
    if css.len() > MAX_CSS_BYTES {
        notes.limit("style sheet byte");
    }
    let css = strip_comments(truncate_utf8(css, MAX_CSS_BYTES));
    let mut parser = SheetParser {
        sheet: Sheet::default(),
        notes,
        selector_budget: MAX_SELECTORS,
        box_rule_count: 0,
        rule_count: 0,
    };
    parser.parse_rules(&css, 0);
    let mut sheet = parser.sheet;
    sheet.page_size = sheet.page.default.size;
    sheet.margin = sheet.page.default.margin_top;
    (sheet, parser.notes.warnings())
}

impl SheetParser {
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
            for target in &targets.pages {
                let page = &mut self.sheet.page;
                let slot = match target {
                    PageTarget::Named(None) => &mut page.default,
                    PageTarget::Named(Some(name)) => &mut page.named_rule_mut(name).base,
                    PageTarget::Pseudo(None, PagePseudo::First) => &mut page.first,
                    PageTarget::Pseudo(None, PagePseudo::Left) => &mut page.left,
                    PageTarget::Pseudo(None, PagePseudo::Right) => &mut page.right,
                    PageTarget::Pseudo(None, PagePseudo::Nth(nth, of_name)) => {
                        page.nth.push((*nth, Some(of_name.clone()), parsed.clone()));
                        continue;
                    }
                    PageTarget::Pseudo(Some(name), pseudo) => {
                        let named = page.named_rule_mut(name);
                        match pseudo {
                            PagePseudo::First => &mut named.first,
                            PagePseudo::Left => &mut named.left,
                            PagePseudo::Right => &mut named.right,
                            PagePseudo::Nth(nth, _) => {
                                named.nth.push((*nth, parsed.clone()));
                                continue;
                            }
                        }
                    }
                };
                slot.merge(&parsed);
            }
        }

        let need_decls = targets.body
            || targets.para
            || targets.headings.contains(&true)
            || !targets.box_selectors.is_empty()
            || !targets.link_pseudos.is_empty();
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
                        for selector in targets.box_selectors {
                            if self.box_rule_count >= MAX_BOX_RULES {
                                notes.limit("box rule");
                                break;
                            }

                            self.box_rule_count += 1;
                            self.sheet.insert_box_rule(
                                selector,
                                self.box_rule_count,
                                box_rule.clone(),
                            );
                        }
                    }
                }
            }
            if !targets.link_pseudos.is_empty() {
                if self.sheet.link_pseudo.len() >= MAX_LINK_PSEUDO_RULES {
                    notes.limit("link pseudoelement rule");
                } else if let Some(lp_style) = parse_link_pseudo_body(&decls, notes, rule_label) {
                    for target in targets.link_pseudos {
                        if self.sheet.link_pseudo.len() >= MAX_LINK_PSEUDO_RULES {
                            notes.limit("link pseudoelement rule");
                            break;
                        }
                        self.sheet.link_pseudo.push(LinkPseudoRule {
                            target,
                            leader: match lp_style.content.first() {
                                Some(ContentItem::Leader(kind)) => Some(*kind),
                                _ => None,
                            },
                            content: lp_style.content.clone(),
                            color: lp_style.color,
                            bold: lp_style.bold,
                            italic: lp_style.italic,
                            font_size: lp_style.font_size,
                        });
                    }
                }
            }
        }
    }
}
