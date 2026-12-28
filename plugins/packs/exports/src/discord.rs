//! Discord data packages. A package is a ZIP archive with the names of the
//! channels in `messages/index.json`, and one folder `messages/c<ID>` for
//! each channel with the messages of the owner of the package in
//! `messages.json`.

use weavon_ast::{Attr, Inline, Target};
use weavon_plugin_kit::doc::{DocumentWriter, concat, copy, words};
use weavon_plugin_kit::json::{JsonKind, JsonValue};
use weavon_plugin_kit::text::{next_word, parse_number, position};
use weavon_plugin_kit::work::{Kept, collect, push, sort_by_name};
use weavon_plugin_kit::zip::Archive;
use weavon_plugin_sdk::{Failure, Output, fueled, proceed};

use crate::chat::{Chat, Edge, Message, Names, Style, Syntax, utc};
use crate::with_json;

pub(crate) const INDEX: &str = "messages/index.json";

const USER: &str = "account/user.json";

const SYNTAX: Syntax = Syntax {
    styles: &[
        ("**", Style::Strong, Edge::Any),
        ("__", Style::Underline, Edge::Any),
        ("~~", Style::Strike, Edge::Any),
        ("||", Style::Spoiler, Edge::Any),
        ("*", Style::Emph, Edge::Any),
        ("_", Style::Emph, Edge::Word),
    ],
    html_escaped: false,
    quote: ">",
    quote_rest: Some(">>>"),
    token,
};

const _: () = SYNTAX.check();

fn token(text: &str, _: &Names) -> Option<Vec<Inline>> {
    let digits = |id: &str| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
    if let Some(id) = text.strip_prefix("@&").filter(|id| digits(id)) {
        return Some(words(&concat(&["@role-", id])));
    }
    if let Some(id) = text
        .strip_prefix("@!")
        .or_else(|| text.strip_prefix('@'))
        .filter(|id| digits(id))
    {
        return Some(words(&concat(&["@", id])));
    }
    if let Some(id) = text.strip_prefix('#').filter(|id| digits(id)) {
        return Some(words(&concat(&["#", id])));
    }
    if let Some(time) = text.strip_prefix("t:") {
        let seconds = parse_number(time.split(':').next()?)?;
        let (day, time) = utc(seconds)?;
        return Some(words(&format!("{day} {time} UTC")));
    }
    let emoji = text.strip_prefix("a:").unwrap_or(text);
    if let Some((name, id)) = emoji
        .strip_prefix(':')
        .and_then(|rest| rest.split_once(':'))
        && digits(id)
    {
        return Some(words(&concat(&[":", name, ":"])));
    }
    if text.starts_with("https://") || text.starts_with("http://") {
        let link = Inline::link(Attr::default(), words(text), Target::new(copy(text), ""));
        return Some(vec![link]);
    }
    None
}

/// The text of the entry `name` of `object`, or an empty text.
fn text<'t>(object: JsonValue<'t>, name: &str) -> &'t str {
    object.lookup(name).map_or("", text_of)
}

fn text_of(value: JsonValue<'_>) -> &str {
    match value.kind() {
        JsonKind::String(text) | JsonKind::Number(text) => text,
        _ => "",
    }
}

fn owner(archive: &mut Archive<'_>) -> Result<String, Failure> {
    let Some(index) = archive.find(USER) else {
        return Ok(String::new());
    };
    with_json(archive, index, |root| {
        let names = ["global_name", "username"].map(|name| text(root, name));
        let name = names.into_iter().find(|name| !name.is_empty());
        Ok(copy(name.unwrap_or_default()))
    })
}

fn file_name(url: &str) -> &str {
    const UNITS_PER_BYTE: u64 = 40;
    if !proceed(url.len() as u64 * UNITS_PER_BYTE) {
        return "";
    }
    let end = position(url.as_bytes(), |byte| matches!(byte, b'?' | b'#'));
    let path = end.and_then(|end| url.get(..end)).unwrap_or(url);
    path.rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

fn write_channel(
    chat: &mut Chat<'_, '_>,
    author: &str,
    root: JsonValue<'_>,
) -> Result<(), Failure> {
    const UNITS_PER_ATTACHMENT_BYTE: u64 = 40;
    let mut messages = Vec::new();
    for message in root.items() {
        push(&mut messages, (text(message, "Timestamp"), message))?;
    }
    sort_by_name(&mut messages, |(time, _)| time);
    for (timestamp, message) in fueled(messages) {
        let (Some(day), Some(time)) = (timestamp.get(..10), timestamp.get(11..16)) else {
            continue;
        };
        let attachments = text(message, "Attachments");
        if !proceed(attachments.len() as u64 * UNITS_PER_ATTACHMENT_BYTE) {
            return Err(Failure::Limit);
        }
        let mut rest = attachments;
        let urls = std::iter::from_fn(|| {
            let (url, after) = next_word(rest)?;
            rest = after;
            Some(url)
        });
        let files = fueled(urls).map(|url| (file_name(url), url));
        let message = Message {
            day,
            time,
            author,
            text: text(message, "Contents"),
            files: collect(files.map(Ok))?,
            reply: false,
        };
        chat.message(&message, &Names::default())?;
    }
    Ok(())
}

pub(crate) fn write(archive: &mut Archive<'_>, output: &mut Output) -> Result<(), Failure> {
    let author = owner(archive)?;
    let index = archive.find(INDEX).ok_or(Failure::UnknownFormat)?;
    let channels: Vec<(String, String)> = with_json(archive, index, |root| {
        let channels = root.entries();
        let channels = channels.map(|(id, name)| (copy(id), copy(text_of(name))));
        collect(channels.map(Ok))
    })?;
    let channels = Kept::new(channels);
    let mut doc = DocumentWriter::start(output, Kept::default())?;
    let mut chat = Chat::new(&mut doc, &SYNTAX);
    for (id, name) in fueled(channels.iter()) {
        let Some(messages) = archive.find(&concat(&["messages/c", id, "/messages.json"])) else {
            continue;
        };
        let name = if name.is_empty() { id } else { name };
        chat.conversation(&concat(&["channel-", id]), name, "")?;
        with_json(archive, messages, |root| {
            write_channel(&mut chat, &author, root)
        })?;
    }
    doc.finish()
}
