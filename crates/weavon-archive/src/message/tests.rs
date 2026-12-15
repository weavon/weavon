use crate::message::{Message, MessageLimits};

mod headers;
mod hostile;
mod mime;

fn parse_bytes(bytes: &[u8]) -> Message {
    Message::parse(bytes, MessageLimits::default()).unwrap()
}

fn parse(text: &str) -> Message {
    parse_bytes(text.as_bytes())
}

fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}
