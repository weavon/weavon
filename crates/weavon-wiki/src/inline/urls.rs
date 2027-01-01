use crate::Wiki;

pub(super) fn wiki_url_start(wiki: Wiki, text: &str) -> bool {
    url_start(text)
        || matches!(wiki, Wiki::Media | Wiki::Creole)
            && starts_with_scheme(text, |name, _| {
                weavon_ast::is_name!(
                    name,
                    "example"
                        | "file"
                        | "ssh"
                        | "git"
                        | "geo"
                        | "urn"
                        | "telnet"
                        | "gopher"
                        | "sftp"
                        | "svn"
                        | "sip"
                        | "xmpp"
                )
                .then_some(0)
            })
}

pub(crate) fn url_start(text: &str) -> bool {
    starts_with_scheme(text, |name, tail| {
        weavon_ast::match_name! { name,
            "http" | "https" | "ftp" | "ftps" | "irc" | "file" => tail.starts_with("//").then_some(2),
            "mailto" | "news" | "tel" => Some(0),
            _ => None,
        }
    })
}

/// Tests the scheme at the start of `text`. `slashes` gets the name in lower
/// case and the text after the colon. It returns the number of slashes that
/// the scheme needs, and white space cannot follow them.
fn starts_with_scheme(text: &str, slashes: fn(&str, &str) -> Option<usize>) -> bool {
    let length = (text.bytes().take(8))
        .take_while(u8::is_ascii_alphabetic)
        .count();
    if text.as_bytes().get(length) != Some(&b':') {
        return false;
    }
    let (Some(name), Some(tail)) = (text.get(..length), text.get(length + 1..)) else {
        return false;
    };
    let mut lower = [0; 8];
    for (slot, byte) in lower.iter_mut().zip(name.bytes()) {
        *slot = byte.to_ascii_lowercase();
    }
    lower
        .get(..length)
        .and_then(|name| std::str::from_utf8(name).ok())
        .and_then(|name| slashes(name, tail))
        .and_then(|slashes| tail.get(slashes..)?.chars().next())
        .is_some_and(|next| !next.is_whitespace())
}

pub(super) fn url_end(text: &str) -> usize {
    url_end_with_pipe(text, false)
}

pub(super) fn url_end_with_pipe(text: &str, allow_pipe: bool) -> usize {
    let mut end = 0;
    let mut parentheses = 0usize;
    for (at, c) in text.char_indices() {
        if c.is_whitespace()
            || matches!(c, '<' | '>' | '[' | ']' | '"' | '\'' | '{' | '}')
            || c == '|' && !allow_pipe
        {
            break;
        }
        if c == '(' {
            parentheses += 1;
        }
        if c == ')' {
            if parentheses == 0 {
                break;
            }
            parentheses -= 1;
        }
        end = at + c.len_utf8();
    }
    weavon_core::shared::str_to(text, end)
        .trim_end_matches(['.', ',', ':', ';', '!', '?', '|'])
        .len()
}
