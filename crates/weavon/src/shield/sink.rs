use super::rules::{self, Rule};
use super::{ShieldFinding, ShieldOptions, ShieldSeverity, intent, unicode};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Site {
    pub(crate) part: Option<String>,
    pub(crate) locator: Option<String>,
    pub(crate) span: Option<(usize, usize)>,
    pub(crate) hidden_part: Option<Rule>,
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

type FindingKey = (Rule, Option<String>, Option<(usize, usize)>, String);

pub(crate) struct Sink<'a> {
    pub(crate) options: &'a ShieldOptions,
    pub(super) findings: Vec<ShieldFinding>,
    seen: Vec<FindingKey>,
    pub(super) truncated: bool,
    pub(crate) decoded_left: u64,
    pub(super) mail_blocks: Option<Vec<String>>,
    /// The scan reads the values of citation data, which can be titles.
    pub(super) in_value: bool,
}

impl<'a> Sink<'a> {
    pub(super) fn new(options: &'a ShieldOptions) -> Self {
        Sink {
            options,
            findings: Vec::new(),
            seen: Vec::new(),
            truncated: false,
            decoded_left: options.limits.max_embedded_size,
            mail_blocks: None,
            in_value: false,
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
        if let Some((site, snippet, message)) = self.admit(rule, site, snippet, message) {
            self.findings
                .push(rule.finding(severity, &site, snippet, message));
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn active(
        &mut self,
        rule: Rule,
        site: &Site,
        snippet: &str,
        message: super::Message,
    ) {
        self.push(
            rule,
            ShieldSeverity::High,
            site,
            snippet,
            message.text().to_owned(),
        );
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn incomplete(&mut self, site: &Site, message: String) {
        self.push(rules::INCOMPLETE, ShieldSeverity::Low, site, "", message);
    }

    /// Reports that the scan could not do `what`, because of `error`.
    #[cold]
    #[inline(never)]
    pub(super) fn failed(&mut self, site: &Site, what: &str, error: &dyn std::fmt::Display) {
        self.incomplete(
            site,
            weavon_ast::join_text!("The scan could not ", what, ", because ", error, "."),
        );
    }

    #[cold]
    #[inline(never)]
    pub(super) fn note(&mut self, site: &Site, message: super::Message) {
        self.incomplete(site, message.text().to_owned());
    }

    fn admit(
        &mut self,
        rule: Rule,
        site: &Site,
        snippet: &str,
        message: String,
    ) -> Option<(Site, String, String)> {
        if self.truncated {
            return None;
        }
        let snippet = unicode::sanitize_snippet(snippet);
        let key = (rule, site.part.clone(), site.span, snippet.clone());
        if self.seen.contains(&key) {
            return None;
        }
        if self.findings.len() >= self.options.max_findings {
            self.truncated = true;
            self.findings.push(rules::incomplete(
                &Site::default(),
                String::new(),
                weavon_ast::join_text!(
                    "The scan found more than ",
                    self.options.max_findings,
                    " findings and kept only the first ",
                    self.options.max_findings,
                    "."
                ),
            ));
            return None;
        }
        self.seen.push(key);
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
            hidden_part: site.hidden_part,
        };
        Some((site, snippet, unicode::escape_text(&message).into_owned()))
    }

    pub(crate) fn found(&self, rule: Rule) -> bool {
        self.seen.iter().any(|key| key.0 == rule)
    }

    pub(crate) fn hidden_text(&mut self, rule: Rule, site: &Site, text: &str) {
        intent::hidden_text(self, rule, site, text);
    }

    pub(crate) fn visible_text(&mut self, site: &Site, text: &str) {
        if let Some(rule) = site.hidden_part {
            self.hidden_text(rule, site, text);
        } else {
            if let Some(blocks) = &mut self.mail_blocks {
                blocks.push(text.to_owned());
            }
            intent::visible_text(self, site, text);
        }
    }

    pub(crate) fn code_text(&mut self, site: &Site, text: &str) {
        if self.options.check_visible_directives {
            intent::code_text(self, site, text);
        }
    }

    pub(crate) fn unicode(&mut self, site: &Site, text: &str) {
        unicode::report(self, site, text, true);
    }

    pub(crate) fn unicode_decoded(&mut self, site: &Site, text: &str) {
        unicode::report(self, site, text, false);
    }

    pub(crate) fn hidden(&mut self, rule: Rule, site: &Site, text: &str) {
        self.unicode(site, text);
        self.hidden_text(rule, site, text);
    }

    pub(crate) fn visible(&mut self, site: &Site, text: &str) {
        self.unicode(site, text);
        self.visible_text(site, text);
    }
}
