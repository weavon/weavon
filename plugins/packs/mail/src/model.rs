//! One message, as each reader gives it to the renderer.

use weavon_plugin_kit::doc::{concat, copy};
use weavon_plugin_kit::text::{find, trim_chars};
use weavon_plugin_kit::work::{Kept, push, push_text};
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::{MAX_ATTACHMENTS, MAX_RECIPIENTS};

#[derive(Debug, Default)]
pub(crate) struct Mail {
    pub(crate) subject: Option<String>,
    pub(crate) from: Option<String>,
    pub(crate) to: Option<String>,
    pub(crate) cc: Option<String>,
    pub(crate) date: Option<String>,
    pub(crate) message_id: Option<String>,
    pub(crate) body: Body,
    pub(crate) attachments: Kept<Vec<Attachment>>,
}

#[derive(Debug, Default)]
pub(crate) enum Body {
    #[default]
    Empty,
    Text(String),
    Html(String),
}

#[derive(Debug)]
pub(crate) struct Attachment {
    pub(crate) name: String,
    pub(crate) media_type: Option<String>,
    pub(crate) size: Option<u64>,
}

impl Mail {
    pub(crate) fn add_attachment(&mut self, attachment: Attachment) -> Result<(), Failure> {
        if self.attachments.len() == MAX_ATTACHMENTS {
            return Err(Failure::Limit);
        }
        push(&mut self.attachments, attachment)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecipientKind {
    To,
    Cc,
    Bcc,
}

impl RecipientKind {
    /// MS-OXOMSG section 2.2.3.1 puts the kind of `PidTagRecipientType` in the
    /// low bits, and combines it with resend flags in the high bits.
    pub(crate) fn from_mapi(value: u32) -> Option<Self> {
        match value & 0xF {
            1 => Some(RecipientKind::To),
            2 => Some(RecipientKind::Cc),
            3 => Some(RecipientKind::Bcc),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Recipients(Kept<Vec<(RecipientKind, String)>>);

impl Recipients {
    pub(crate) fn push(&mut self, kind: RecipientKind, mailbox: String) -> Result<(), Failure> {
        if self.0.len() == MAX_RECIPIENTS {
            return Err(Failure::Limit);
        }
        push(&mut self.0, (kind, mailbox))
    }

    pub(crate) fn list(&self, kind: RecipientKind) -> Option<String> {
        let mut list = String::new();
        for (_, mailbox) in fueled(self.0.iter()).filter(|(found, _)| *found == kind) {
            let separator = if list.is_empty() { "" } else { ", " };
            push_text(&mut list, separator).ok()?;
            push_text(&mut list, mailbox).ok()?;
        }
        clean(list)
    }
}

pub(crate) fn clean(text: impl AsRef<str>) -> Option<String> {
    let text = trim_chars(text.as_ref(), |c| c.is_whitespace() || c == '\0');
    (!text.is_empty()).then(|| copy(text))
}

/// An address is kept only when it has an `@`, so an Exchange directory
/// name such as `/O=ORG/OU=SITE/CN=NAME` does not appear as an address.
pub(crate) fn mailbox(name: Option<String>, address: Option<String>) -> Option<String> {
    const UNITS_PER_BYTE: u64 = 8;
    let address = address.filter(|address| find(address, "@").is_some());
    let is_equal = |name: &str, address: &str| {
        name.len() == address.len()
            && proceed(name.len() as u64 * UNITS_PER_BYTE)
            && name == address
    };
    match (name, address) {
        (Some(name), Some(address)) if is_equal(&name, &address) => Some(address),
        (Some(name), Some(address)) => Some(concat(&[&name, " <", &address, ">"])),
        (name, address) => name.or(address),
    }
}
