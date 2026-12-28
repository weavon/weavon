use super::{Channel, ShieldFinding, ShieldSeverity, Site, tables};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rule(u8);

#[derive(Clone, Copy)]
enum Code {
    Injection,
    HiddenChannel,
    ActiveContent,
    Incomplete,
}

impl Code {
    const fn as_str(self) -> &'static str {
        match self {
            Code::Injection => "W_SHIELD_INJECTION",
            Code::HiddenChannel => "W_SHIELD_HIDDEN_CHANNEL",
            Code::ActiveContent => "W_SHIELD_ACTIVE_CONTENT",
            Code::Incomplete => "W_SHIELD_INCOMPLETE",
        }
    }
}

macro_rules! rules {
    ($($name:ident = $id:literal, $code:ident, $channel:ident, $subject:literal, $fix:literal;)*) => {
        #[allow(
            non_camel_case_types,
            clippy::upper_case_acronyms,
            reason = "each variant has the name of its rule constant"
        )]
        enum Index {
            $($name,)*
        }

        $(pub(crate) const $name: Rule = Rule(Index::$name as u8);)*

        pub(crate) const ALL: [Rule; [$($name),*].len()] = [$($name),*];

        #[cfg(test)]
        const TEXTS: [(&str, &str); ALL.len()] = [$(($id, $fix)),*];
        const CODES: [Code; ALL.len()] = [$(Code::$code),*];
        const CHANNELS: [Channel; ALL.len()] = [$(Channel::$channel),*];
    };
}

include!("../../data/shield/rules.rs");

pub(crate) const INCOMPLETE_CODE: &str = Code::Incomplete.as_str();

#[cfg(test)]
pub(crate) fn source_text(rule: Rule) -> (&'static str, &'static str) {
    TEXTS[rule.index()]
}

pub(crate) fn incomplete(site: &Site, snippet: String, message: String) -> ShieldFinding {
    INCOMPLETE.finding(ShieldSeverity::Low, site, snippet, message)
}

impl Rule {
    fn index(self) -> usize {
        usize::from(self.0)
    }

    pub(crate) fn id(self) -> &'static str {
        tables::rule_text(self.index()).0
    }

    pub(crate) fn code(self) -> &'static str {
        CODES
            .get(self.index())
            .map_or(Code::Incomplete, |&code| code)
            .as_str()
    }

    pub(crate) fn channel(self) -> Channel {
        CHANNELS
            .get(self.index())
            .map_or(Channel::IncompleteInspection, |&channel| channel)
    }

    pub(crate) fn subject(self) -> &'static str {
        tables::rule_text(self.index()).1
    }

    pub(crate) fn fix(self) -> &'static str {
        tables::rule_text(self.index()).2
    }

    pub(crate) fn finding(
        self,
        severity: ShieldSeverity,
        site: &Site,
        snippet: String,
        message: String,
    ) -> ShieldFinding {
        ShieldFinding {
            rule_id: self.id(),
            code: self.code(),
            severity,
            channel: self.channel(),
            part: site.part.clone(),
            locator: site.locator.clone(),
            byte_span: site.span,
            snippet,
            message,
            fix: self.fix().to_owned(),
        }
    }
}
