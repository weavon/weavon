use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// A qualified name, for example `us-gaap:Revenues`.
///
/// Two names are equal when the namespace and the local part are equal. The
/// prefix is only for display.
#[derive(Debug, Clone)]
pub struct Name {
    prefix: String,
    namespace: Arc<str>,
    local: String,
}

impl Name {
    pub(crate) fn new(prefix: &str, namespace: Arc<str>, local: &str) -> Self {
        Name {
            prefix: prefix.to_owned(),
            namespace,
            local: local.to_owned(),
        }
    }

    /// The prefix that the document uses. It is empty for the default
    /// namespace.
    #[must_use]
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// The namespace name. It is empty for a name in no namespace.
    #[must_use]
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// The part after the prefix.
    #[must_use]
    pub fn local(&self) -> &str {
        &self.local
    }

    fn key(&self) -> (&str, &str) {
        (&self.namespace, &self.local)
    }
}

impl PartialEq for Name {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for Name {}

impl PartialOrd for Name {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Name {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

impl Hash for Name {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.prefix.is_empty() {
            write!(f, "{}:", self.prefix)?;
        }
        f.write_str(&self.local)
    }
}
