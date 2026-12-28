use crate::Wiki;

pub(super) fn wiki_url_start(wiki: Wiki, text: &str) -> bool {
    url_start(text)
        || matches!(wiki, Wiki::Media | Wiki::Creole)
            && matches_scheme(
                text,
                &[
                    "example:", "file:", "ssh:", "git:", "geo:", "urn:", "telnet:", "gopher:",
                    "sftp:", "svn:", "sip:", "xmpp:",
                ],
            )
}

pub(crate) fn url_start(text: &str) -> bool {
    matches_scheme(
        text,
        &[
            "http://", "https://", "ftp://", "mailto:", "irc://", "file://", "news:", "tel:",
            "ftps://",
        ],
    )
}

fn matches_scheme(text: &str, schemes: &[&str]) -> bool {
    let letters = (text.bytes().take(8))
        .take_while(u8::is_ascii_alphabetic)
        .count();
    if text.as_bytes().get(letters) != Some(&b':') {
        return false;
    }
    schemes.iter().any(|prefix| {
        text.split_at_checked(prefix.len())
            .is_some_and(|(start, tail)| {
                start.eq_ignore_ascii_case(prefix)
                    && tail.chars().next().is_some_and(|ch| !ch.is_whitespace())
            })
    })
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
