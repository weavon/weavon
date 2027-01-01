use super::box_rule::DeferredDecl;
use super::*;

struct SheetParser {
    sheet: Sheet,
    notes: Notes,
    selector_budget: usize,
    box_rule_count: usize,
    rule_count: usize,
    pending: Vec<PendingEntry>,
}

const EMPTY_UNRESOLVED: &[DeferredDecl] = &[];

struct PendingEntry {
    scope: u8,
    label: String,
    var: PendingVar,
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
        pending: Vec::new(),
    };
    parser.parse_rules(&css, 0);
    let mut sheet = parser.sheet;
    sheet.page_size = sheet.page.default.size;
    sheet.margin = sheet.page.default.margin_top;
    let root = sheet.root_vars();
    let body_unresolved = sheet.body.resolve_deferred(&root);
    let para_env = resolve_custom_props(&root, &sheet.para.custom_props);
    let para_unresolved = sheet.para.resolve_deferred(&para_env);
    let mut heading_unresolved = Vec::with_capacity(sheet.headings.len());
    for rule in &mut sheet.headings {
        let env = resolve_custom_props(&root, &rule.custom_props);
        heading_unresolved.push(rule.resolve_deferred(&env));
    }
    let pending = std::mem::take(&mut parser.pending);
    for entry in pending {
        let Some(slot) = entry.var.slot else {
            continue;
        };
        let unresolved = if entry.scope == 0 {
            &body_unresolved
        } else if entry.scope == 1 {
            &para_unresolved
        } else {
            heading_unresolved
                .get(usize::from(entry.scope - 2))
                .map_or(EMPTY_UNRESOLVED, Vec::as_slice)
        };
        let flag = unresolved
            .iter()
            .any(|decl| decl.name == entry.var.name && decl.value == entry.var.value);
        parser
            .notes
            .settle_value(slot, &entry.label, &entry.var.name, &entry.var.value, flag);
    }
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
                let mut vars = Vec::new();
                apply(
                    &mut self.sheet.body,
                    &decls,
                    notes,
                    rule_label,
                    false,
                    &mut vars,
                );
                self.pending
                    .extend(vars.into_iter().map(|var| PendingEntry {
                        scope: 0,
                        label: rule_label.to_owned(),
                        var,
                    }));
            }
            if targets.para {
                let mut vars = Vec::new();
                apply(
                    &mut self.sheet.para,
                    &decls,
                    notes,
                    rule_label,
                    true,
                    &mut vars,
                );
                self.pending
                    .extend(vars.into_iter().map(|var| PendingEntry {
                        scope: 1,
                        label: rule_label.to_owned(),
                        var,
                    }));
            }
            for (index, (rule, set)) in self
                .sheet
                .headings
                .iter_mut()
                .zip(targets.headings)
                .enumerate()
            {
                if set {
                    let mut vars = Vec::new();
                    apply(rule, &decls, notes, rule_label, true, &mut vars);
                    self.pending
                        .extend(vars.into_iter().map(|var| PendingEntry {
                            scope: index as u8 + 2,
                            label: rule_label.to_owned(),
                            var,
                        }));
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
                            self.sheet.insert_box_rule(
                                selector,
                                self.box_rule_count,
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
                        order: self.rule_count,
                    });
                }
            }
        }
    }
}
