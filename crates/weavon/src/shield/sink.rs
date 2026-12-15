use std::collections::HashSet;

use super::intent::{Decoded, Directive, Intent, Kind};
use super::markup::{css, html};
use super::rules::{self, Rule};
use super::stages::Stage;
use super::{ScanStages, ShieldFinding, ShieldOptions, ShieldSeverity, unicode};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Site {
    pub(crate) part: Option<String>,
    pub(crate) locator: Option<String>,
    pub(crate) span: Option<(usize, usize)>,
}

impl Site {
    pub(crate) fn part(part: impl Into<String>) -> Self {
        Site {
            part: Some(part.into()),
            ..Site::default()
        }
    }

    pub(crate) fn span(start: usize, end: usize) -> Self {
        Site {
            span: Some((start, end)),
            ..Site::default()
        }
    }

    #[must_use]
    pub(crate) fn with_locator(mut self, locator: Option<String>) -> Self {
        self.locator = locator;
        self
    }

    pub(crate) fn sub(&self, start: usize, end: usize) -> Site {
        Site {
            span: self.span.map(|(base, _)| (base + start, base + end)),
            ..self.clone()
        }
    }
}

type FindingKey = (&'static str, Option<String>, Option<(usize, usize)>, String);

pub(crate) struct Sink<'a> {
    pub(crate) options: &'a ShieldOptions,
    pub(crate) stages: &'a ScanStages,
    pub(super) findings: Vec<ShieldFinding>,
    seen: HashSet<FindingKey>,
    pub(super) truncated: bool,
    decoded_left: u64,
    missing: u16,
}

impl<'a> Sink<'a> {
    pub(super) fn new(options: &'a ShieldOptions, stages: &'a ScanStages) -> Self {
        Sink {
            options,
            stages,
            findings: Vec::new(),
            seen: HashSet::new(),
            truncated: false,
            decoded_left: options.limits.max_embedded_size,
            missing: 0,
        }
    }

    /// Records, once for each stage, that the part at `site` needs `stage`
    /// and that the scan runs without it.
    #[cold]
    #[inline(never)]
    pub(crate) fn missing(&mut self, stage: Stage, site: &Site) {
        let bit = 1 << stage as u16;
        if self.missing & bit == 0 {
            self.missing |= bit;
            self.push(
                rules::INCOMPLETE,
                ShieldSeverity::Low,
                site,
                stage.name(),
                format!(
                    "The scan runs without its {} stage, so it did not read the parts that need that stage.",
                    stage.name()
                ),
            );
        }
    }

    pub(crate) fn push(
        &mut self,
        rule: Rule,
        severity: ShieldSeverity,
        site: &Site,
        snippet: &str,
        message: String,
    ) {
        if self.truncated {
            return;
        }
        let snippet = unicode::sanitize_snippet(snippet);
        let key = (rule.id(), site.part.clone(), site.span, snippet.clone());
        if self.findings.len() >= self.options.max_findings {
            if !self.seen.contains(&key) {
                self.truncated = true;
                self.findings.push(rules::INCOMPLETE.finding(
                    ShieldSeverity::Low,
                    &Site::default(),
                    String::new(),
                    format!(
                        "The scan found more than {} findings and kept only the first {}.",
                        self.options.max_findings, self.options.max_findings
                    ),
                ));
            }
            return;
        }
        if !self.seen.insert(key) {
            return;
        }
        let site = Site {
            part: site
                .part
                .as_deref()
                .map(|part| unicode::escape_text(part).into_owned()),
            locator: site
                .locator
                .as_deref()
                .map(|locator| unicode::escape_text(locator).into_owned()),
            span: site.span,
        };
        let message = unicode::escape_text(&message).into_owned();
        self.findings
            .push(rule.finding(severity, &site, snippet, message));
    }

    pub(crate) fn found(&self, rule: Rule) -> bool {
        self.seen.iter().any(|key| key.0 == rule.id())
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn incomplete(&mut self, site: &Site, message: String) {
        self.push(rules::INCOMPLETE, ShieldSeverity::Low, site, "", message);
    }

    pub(crate) fn hidden_text(&mut self, rule: Rule, site: &Site, text: &str) {
        let Some(intent) = self.stages.intent else {
            return self.missing(Stage::Intent, site);
        };
        if let Some(directive) = (intent.hidden)(text) {
            self.push(
                rule,
                ShieldSeverity::High,
                site,
                &directive.snippet,
                format!("{} {}.", rule.subject(), directive.kind.predicate()),
            );
        } else {
            self.encoded(intent, site, text);
        }
    }

    pub(crate) fn visible_text(&mut self, site: &Site, text: &str) {
        let Some(intent) = self.stages.intent else {
            return self.missing(Stage::Intent, site);
        };
        if self.options.check_visible_directives
            && let Some(directive) = (intent.visible)(text)
        {
            self.push_role(site, &directive);
        } else {
            self.encoded(intent, site, text);
        }
    }

    pub(crate) fn code_text(&mut self, site: &Site, text: &str) {
        if !self.options.check_visible_directives {
            return;
        }
        let Some(intent) = self.stages.intent else {
            return self.missing(Stage::Intent, site);
        };
        if let Some(directive) = (intent.visible)(text)
            && directive.kind == Kind::RoleToken
        {
            self.push_role(site, &directive);
        }
    }

    fn push_role(&mut self, site: &Site, directive: &Directive) {
        self.push(
            rules::ROLE_OVERRIDE,
            ShieldSeverity::High,
            site,
            &directive.snippet,
            format!("The visible text {}.", directive.kind.visible_predicate()),
        );
    }

    fn encoded(&mut self, intent: Intent, site: &Site, text: &str) {
        match (intent.encoded)(text, &mut self.decoded_left) {
            Some(Decoded::Instruction(directive, encoding)) => self.push(
                rules::ENCODED_PAYLOAD,
                ShieldSeverity::High,
                site,
                &directive.snippet,
                format!("Text in {encoding} decodes to {}.", directive.kind.noun()),
            ),
            Some(Decoded::OverBudget) => self.incomplete(
                site,
                "The decoded base64 and hexadecimal text reached the limit of the scan, so the scan did not decode the rest.".to_owned(),
            ),
            None => {}
        }
    }

    pub(crate) fn unicode(&mut self, site: &Site, text: &str) {
        self.unicode_hits(site, text, true);
    }

    pub(crate) fn unicode_decoded(&mut self, site: &Site, text: &str) {
        self.unicode_hits(site, text, false);
    }

    fn unicode_hits(&mut self, site: &Site, text: &str, spans: bool) {
        let Some(scan) = self.stages.unicode else {
            return self.missing(Stage::Unicode, site);
        };
        let scan = scan(text);
        for hit in scan.hits {
            let place = if spans {
                site.sub(hit.start, hit.end)
            } else {
                site.clone()
            };
            self.push(hit.rule, hit.severity, &place, &hit.snippet, hit.message);
        }
        if scan.truncated {
            self.incomplete(
                site,
                "The text has more hidden Unicode runs than the scan reports, so the scan did not check the rest of the text.".to_owned(),
            );
        }
    }

    pub(crate) fn hidden(&mut self, rule: Rule, site: &Site, text: &str) {
        self.unicode(site, text);
        self.hidden_text(rule, site, text);
    }

    #[cfg(any(feature = "format-html", feature = "format-office"))]
    pub(crate) fn visible(&mut self, site: &Site, text: &str) {
        self.unicode(site, text);
        self.visible_text(site, text);
    }

    pub(crate) fn html(&mut self, text: &str, mode: html::Mode, sheet: &css::Sheet, site: &Site) {
        match self.stages.markup_html_css {
            Some(html) => (html.scan)(self, text, mode, sheet, site),
            None => self.missing(Stage::MarkupHtmlCss, site),
        }
    }

    #[cfg(any(feature = "format-html", feature = "format-office"))]
    pub(crate) fn style(&self, sheet: &mut css::Sheet, text: &str) {
        if let Some(html) = self.stages.markup_html_css {
            (html.style)(sheet, text);
        }
    }
}
