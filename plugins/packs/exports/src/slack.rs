use std::collections::BTreeMap;

use weavon_ast::{Attr, Inline, Target};
use weavon_plugin_kit::doc::{DocumentWriter, concat, copy, words};
use weavon_plugin_kit::json::JsonValue;
use weavon_plugin_kit::work::{Kept, append, can_find_name, can_sort, collect};
use weavon_plugin_kit::zip::Archive;
use weavon_plugin_sdk::{Failure, Output, fueled, has_room, proceed};

use crate::chat::{Chat, Edge, Message, Names, Style, Syntax, decode, utc};
use crate::with_json;

/// The lists of the public channels, the private channels, the group
/// messages, and the direct messages of an export.
const LISTS: [&str; 4] = ["channels.json", "groups.json", "mpims.json", "dms.json"];

const USERS: &str = "users.json";

const SYNTAX: Syntax = Syntax {
    styles: &[
        ("*", Style::Strong, Edge::Word),
        ("_", Style::Emph, Edge::Word),
        ("~", Style::Strike, Edge::Word),
    ],
    html_escaped: true,
    quote: "&gt;",
    quote_rest: None,
    token,
};

const _: () = SYNTAX.check();

pub(crate) fn is_export(archive: &Archive<'_>) -> bool {
    LISTS
        .iter()
        .chain([&USERS])
        .any(|name| archive.find(name).is_some())
}

fn str_at<'t>(value: JsonValue<'t>, path: &[&str]) -> &'t str {
    path.iter()
        .try_fold(value, |value, key| value.lookup(key))
        .and_then(|value| value.as_str())
        .unwrap_or_default()
}

fn token(text: &str, names: &Names) -> Option<Vec<Inline>> {
    let (target, label) = text.split_once('|').unwrap_or((text, ""));
    let label = decode(label);
    let named = |id: &str| {
        if label.is_empty() {
            copy(names.get(id).unwrap_or(id))
        } else {
            copy(&label)
        }
    };
    let shown = match target.as_bytes().first() {
        Some(b'@') => concat(&["@", &named(&target[1..])]),
        Some(b'#') => concat(&["#", &named(&target[1..])]),
        Some(b'!') if label.is_empty() => concat(&["@", &target[1..]]),
        Some(b'!') => label.into_owned(),
        _ => {
            let url = decode(target);
            let text = if label.is_empty() { &url } else { &label };
            let link = Inline::link(Attr::default(), words(text), Target::new(copy(&url), ""));
            return Some(vec![link]);
        }
    };
    Some(words(&shown))
}

struct Conversation {
    id: String,
    folder: String,
    name: String,
    about: String,
}

fn conversations(
    archive: &mut Archive<'_>,
    list: &str,
    names: &Names,
) -> Result<Vec<Conversation>, Failure> {
    let Some(index) = archive.find(list) else {
        return Ok(Vec::new());
    };
    with_json(archive, index, |root| {
        collect(root.items().map(|item| {
            let id = copy(str_at(item, &["id"]));
            let name = str_at(item, &["name"]);
            let (folder, name) = if list == "dms.json" {
                (copy(&id), members(item, names))
            } else if list == "channels.json" {
                (copy(name), concat(&["#", name]))
            } else {
                (copy(name), copy(name))
            };
            let about = [
                str_at(item, &["topic", "value"]),
                str_at(item, &["purpose", "value"]),
            ]
            .into_iter()
            .find(|text| !text.is_empty())
            .unwrap_or_default();
            Ok(Conversation {
                id,
                folder,
                name,
                about: copy(about),
            })
        }))
    })
}

/// The names of the members of a direct message, with commas.
fn members(conversation: JsonValue<'_>, names: &Names) -> String {
    let mut all = String::new();
    let members = conversation.lookup("members");
    let members = members.iter().flat_map(JsonValue::items);
    let members = members.filter_map(|member| member.as_str());
    for (at, member) in members.enumerate() {
        all.push_str(if at == 0 { "" } else { ", " });
        let name = names.get(member).unwrap_or(member);
        if has_room(all.try_reserve(name.len())) {
            all.push_str(name);
        }
    }
    all
}

fn users(archive: &mut Archive<'_>) -> Result<Names, Failure> {
    let Some(index) = archive.find(USERS) else {
        return Ok(Names::default());
    };
    with_json(archive, index, |root| {
        let names = root.items().map(|user| {
            let shown = [
                str_at(user, &["profile", "display_name"]),
                str_at(user, &["profile", "real_name"]),
                str_at(user, &["real_name"]),
                str_at(user, &["name"]),
            ];
            let name = shown
                .into_iter()
                .find(|name| !name.is_empty())
                .unwrap_or_default();
            (copy(str_at(user, &["id"])), copy(name))
        });
        Ok(Names::read(names))
    })
}

/// The days of each folder, with the entry of each day.
type Days = BTreeMap<String, Vec<(String, usize)>>;

fn days(archive: &Archive<'_>) -> Kept<Days> {
    const UNITS_PER_COMPARED_DAY: u64 = 150;
    let mut folders = Kept::new(Days::new());
    for (index, entry) in fueled(archive.entries()).enumerate() {
        let Some((folder, file)) = entry.name.rsplit_once('/') else {
            continue;
        };
        let Some(day) = file.strip_suffix(".json") else {
            continue;
        };
        let is_day = day.len() == 10
            && day.bytes().enumerate().all(|(at, byte)| {
                if at == 4 || at == 7 {
                    byte == b'-'
                } else {
                    byte.is_ascii_digit()
                }
            });
        if is_day && can_find_name(folder.len()) {
            folders
                .entry(folder.to_owned())
                .or_default()
                .push((day.to_owned(), index));
        }
    }
    for files in folders.values_mut() {
        if can_sort(files, UNITS_PER_COMPARED_DAY) {
            files.sort();
        }
    }
    folders
}

/// The measured fuel to read one digit of a time.
const UNITS_PER_TIME_BYTE: u64 = 120;

fn write_day(chat: &mut Chat<'_, '_>, names: &Names, root: JsonValue<'_>) -> Result<(), Failure> {
    for item in root.items() {
        let kind = str_at(item, &["type"]);
        if !kind.is_empty() && kind != "message" {
            continue;
        }
        let ts = str_at(item, &["ts"]);
        if !proceed(ts.len() as u64 * UNITS_PER_TIME_BYTE) {
            break;
        }
        let seconds = ts
            .split('.')
            .next()
            .and_then(|whole| whole.parse::<i64>().ok());
        let Some((day, time)) = seconds.and_then(utc) else {
            continue;
        };
        let user = str_at(item, &["user"]);
        let author = names
            .get(user)
            .into_iter()
            .chain([
                str_at(item, &["user_profile", "real_name"]),
                str_at(item, &["username"]),
                user,
            ])
            .find(|name| !name.is_empty())
            .unwrap_or_default();
        let thread = str_at(item, &["thread_ts"]);
        let files = item.lookup("files");
        let files = files.iter().flat_map(JsonValue::items).map(|file| {
            let name = [str_at(file, &["title"]), str_at(file, &["name"])]
                .into_iter()
                .find(|name| !name.is_empty())
                .unwrap_or_default();
            (name, str_at(file, &["url_private"]))
        });
        let message = Message {
            day: &day,
            time: &time,
            author,
            text: str_at(item, &["text"]),
            files: collect(files.map(Ok))?,
            reply: !thread.is_empty() && thread != ts,
        };
        chat.message(&message, names)?;
    }
    Ok(())
}

pub(crate) fn write(archive: &mut Archive<'_>, output: &mut Output) -> Result<(), Failure> {
    let names = users(archive)?;
    let mut all = Kept::new(Vec::new());
    for list in LISTS {
        append(&mut all, conversations(archive, list, &names)?)?;
    }
    let days = days(archive);
    let mut doc = DocumentWriter::start(output, Kept::default())?;
    let mut chat = Chat::new(&mut doc, &SYNTAX);
    for conversation in all.iter() {
        chat.conversation(&conversation.id, &conversation.name, &conversation.about)?;
        let can_find = can_find_name(conversation.folder.len());
        let days = can_find.then(|| days.get(&conversation.folder));
        for (_, index) in days.into_iter().flatten().flatten() {
            with_json(archive, *index, |root| write_day(&mut chat, &names, root))?;
        }
    }
    doc.finish()
}
