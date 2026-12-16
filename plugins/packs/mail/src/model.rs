//! One message, as each reader gives it to the renderer.

use crate::{MAX_ATTACHMENTS, MAX_RECIPIENTS, MailError};

/// A message from any container. Each text field is trimmed and is `None`
/// when it is empty.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Mail {
    pub(crate) subject: Option<String>,
    pub(crate) from: Option<String>,
    pub(crate) to: Option<String>,
    pub(crate) cc: Option<String>,
    /// An ISO 8601 date, or the text of the source when it does not parse.
    pub(crate) date: Option<String>,
    pub(crate) message_id: Option<String>,
    pub(crate) body: Body,
    pub(crate) attachments: Vec<Attachment>,
}

/// The body of a message. A reader takes the plain text body when it
/// exists, and the HTML body otherwise.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    #[default]
    Empty,
    Text(String),
    Html(String),
}

/// One attachment: its file name, media type and size in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attachment {
    pub(crate) name: String,
    pub(crate) media_type: Option<String>,
    pub(crate) size: Option<u64>,
}

impl Mail {
    pub(crate) fn add_attachment(&mut self, attachment: Attachment) -> Result<(), MailError> {
        if self.attachments.len() == MAX_ATTACHMENTS {
            return Err(MailError::Limit);
        }
        self.attachments.push(attachment);
        Ok(())
    }
}

/// The kind of a recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecipientKind {
    To,
    Cc,
    Bcc,
}

impl RecipientKind {
    /// Returns the kind of the MAPI recipient type (`PidTagRecipientType`).
    /// The low four bits hold the kind, and the other bits are flags.
    pub(crate) fn from_mapi(value: u32) -> Option<Self> {
        match value & 0xF {
            1 => Some(RecipientKind::To),
            2 => Some(RecipientKind::Cc),
            3 => Some(RecipientKind::Bcc),
            _ => None,
        }
    }
}

/// The recipients of a message, in their order.
#[derive(Debug, Default)]
pub(crate) struct Recipients(Vec<(RecipientKind, String)>);

impl Recipients {
    pub(crate) fn push(&mut self, kind: RecipientKind, mailbox: String) -> Result<(), MailError> {
        if self.0.len() == MAX_RECIPIENTS {
            return Err(MailError::Limit);
        }
        self.0.push((kind, mailbox));
        Ok(())
    }

    /// Returns the mailboxes of `kind` joined with `, `.
    pub(crate) fn list(&self, kind: RecipientKind) -> Option<String> {
        let names: Vec<&str> = self
            .0
            .iter()
            .filter(|(found, _)| *found == kind)
            .map(|(_, mailbox)| mailbox.as_str())
            .collect();
        clean(names.join(", "))
    }
}

/// Returns `text` trimmed, or `None` when nothing remains.
pub(crate) fn clean(text: impl AsRef<str>) -> Option<String> {
    let text = text
        .as_ref()
        .trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!text.is_empty()).then(|| text.to_owned())
}

/// Returns `Name <address>`, or the one of the two that exists. An address
/// is kept only when it has an `@`, so an Exchange directory name such as
/// `/O=ORG/OU=SITE/CN=NAME` does not appear as an address.
pub(crate) fn mailbox(name: Option<String>, address: Option<String>) -> Option<String> {
    let address = address.filter(|address| address.contains('@'));
    match (name, address) {
        (Some(name), Some(address)) if name == address => Some(address),
        (Some(name), Some(address)) => Some(format!("{name} <{address}>")),
        (name, address) => name.or(address),
    }
}
