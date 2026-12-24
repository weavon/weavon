//! Finds the LaTeX definitions, and the groups that can end their effect.
//!
//! A local definition stops at the end of its group. An environment is also a
//! group. A part of a page starts after an empty line, so a group can hold a
//! different part only when it has an empty line. The search reports each such
//! group and does not look for its end in later text. Later text can have a `}`
//! that ends no group, for example in the argument of a command that the user
//! defines.
//!
//! The search skips the text in which the LaTeX reader finds no group. Examples
//! are comments, escapes, verbatim text and addresses. When the search cannot
//! know what ends a group, it reports an open group. It does not report an
//! open group from before `\begin{document}`.

use weavon_ast::slicing::SliceExt as _;

/// The search looks for the end of an argument only in this number of bytes.
const MAX_ARGUMENT: usize = 8192;

#[derive(Default)]
pub(super) struct Groups {
    /// A definition is or can be in a group, for example in the text of a command.
    pub hold_definition: bool,
    /// Later text can be in a group of this text.
    pub stay_open: bool,
}

pub(super) fn groups(text: &str) -> Groups {
    let mut found = Groups::default();
    let mut open = Vec::new();
    let mut is_unsure = false;
    let mut rest = text;
    while let Some(at) = rest.find(['\\', '{', '}', '%', '\n']) {
        let mark = rest.at(at..=at);
        rest = rest.at(at + 1..);
        let name = match mark {
            "\\" => command_name(rest),
            "%" => {
                rest = rest.at(rest.find('\n').unwrap_or(rest.len())..);
                continue;
            }
            "\n" => {
                let is_empty_line = rest.trim_start_matches([' ', '\t']).starts_with('\n');
                found.stay_open |= is_empty_line && !open.is_empty();
                continue;
            }
            "{" => {
                open.push(("}", ""));
                continue;
            }
            _ => {
                is_unsure |= open.pop() != Some((mark, ""));
                continue;
            }
        };
        rest = rest.at(name.len()..);
        // `MAX_ARGUMENT` can be in the middle of a character of UTF-8 text.
        let argument = (0..4).find_map(|less| rest.get(..MAX_ARGUMENT - less));
        let argument = argument.unwrap_or(rest);
        match name {
            "" => {
                let escaped = rest.chars().next().filter(|c| *c != '\n');
                rest = rest.at(escaped.map_or(0, char::len_utf8)..);
            }
            "begin" => match environment_name(argument) {
                Some("document") => {
                    open.clear();
                    (is_unsure, found.stay_open) = (false, false);
                }
                Some(name) if is_verbatim(name) => {
                    let end = weavon_ast::join_text!("\\end{", name, "}");
                    let after = rest.split_once(end.as_str());
                    is_unsure |= after.is_none();
                    rest = after.map_or("", |(_, after)| after);
                }
                Some(name) => open.push(("end", name)),
                None => is_unsure = true,
            },
            "begingroup" => open.push(("endgroup", "")),
            "bgroup" => open.push(("egroup", "")),
            "egroup" | "endgroup" => is_unsure |= open.pop() != Some((name, "")),
            "end" => {
                is_unsure |= environment_name(argument)
                    .is_some_and(|environment| open.pop() != Some((name, environment)));
            }
            _ => {
                if let Some(after) = after_verbatim(name, argument) {
                    // After `\makeatletter`, `@` is a part of the name. After
                    // `\ExplSyntaxOn`, `:` and `_` are parts of the name.
                    is_unsure |= argument.starts_with(['@', ':', '_']);
                    rest = rest.at(argument.len() - after.len()..);
                } else if has_verbatim_text(name) {
                    // The end can be after the text that the search reads.
                    is_unsure |= argument.len() < rest.len();
                }
                is_unsure |= is_condition(name) && !open.is_empty();
                is_unsure |= name.ends_with("DocumentCommand") && has_verbatim_argument(argument);
                found.hold_definition |= is_definition(name) && (is_unsure || !open.is_empty());
            }
        }
    }
    found.stay_open |= is_unsure || !open.is_empty();
    found
}

fn is_verbatim(environment: &str) -> bool {
    [
        "Verbatim",
        "comment",
        "filecontents",
        "filecontents*",
        "lstlisting",
        "minted",
        "verbatim",
    ]
    .contains(&environment)
}

fn is_condition(name: &str) -> bool {
    ["else", "fi", "or"].contains(&name) || (name.starts_with("if") && name != "iff")
}

fn environment_name(text: &str) -> Option<&str> {
    let name = text.trim_start_matches(' ').strip_prefix('{')?;
    let (name, _) = name.split_once('}')?;
    (!name.contains('\n')).then_some(name)
}

fn has_verbatim_text(command: &str) -> bool {
    [
        "href",
        "lstinline",
        "mintinline",
        "nolinkurl",
        "url",
        "verb",
    ]
    .contains(&command)
}

/// Returns the text after the argument of a command whose argument has no
/// groups, comments or commands.
fn after_verbatim<'t>(name: &str, text: &'t str) -> Option<&'t str> {
    let text = text.strip_prefix('*').unwrap_or(text);
    let argument = text.trim_start_matches(' ');
    match name {
        "verb" => delimited(text),
        "href" | "nolinkurl" | "url" => braced(argument).map(|(_, after)| after),
        "lstinline" | "mintinline" => {
            let mut code = argument;
            if let Some(options) = code.trim_start().strip_prefix('[') {
                code = options.split_once(']')?.1.trim_start();
            }
            if name == "mintinline" {
                code = braced(code)?.1;
            }
            match code.chars().next()? {
                '{' => braced(code).map(|(_, after)| after),
                c if c.is_numeric() => None,
                _ => delimited(code),
            }
        }
        _ => None,
    }
}

fn delimited(text: &str) -> Option<&str> {
    let delimiter = text.chars().next()?;
    if delimiter.is_alphabetic() || delimiter.is_whitespace() {
        return None;
    }
    let text = text.at(delimiter.len_utf8()..);
    let end = text.find([delimiter, '\n'])?;
    text.at(end..).strip_prefix(delimiter)
}

/// For a text that starts with `{`, returns the text before its `}` on the same
/// line, and the text after the `}`.
fn braced(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix('{')?;
    let mut depth = 0_usize;
    for (at, mark) in text.match_indices(['{', '}', '\n']) {
        match mark {
            "{" => depth += 1,
            "}" if depth == 0 => return Some((text.at(..at), text.at(at + 1..))),
            "}" => depth -= 1,
            _ => return None,
        }
    }
    None
}

/// Returns whether `\NewDocumentCommand` or a similar command can define a
/// command with a verbatim argument.
fn has_verbatim_argument(text: &str) -> bool {
    let text = text.trim_start();
    let after_name = match text.strip_prefix('\\') {
        Some(name) => Some(name.at(command_name(name).len()..)),
        None => braced(text).map(|(_, after)| after),
    };
    let arguments = after_name.and_then(|text| braced(text.trim_start()));
    arguments.is_none_or(|(arguments, _)| arguments.contains('v'))
}

fn is_definition(name: &str) -> bool {
    const STARTS: [&str; 17] = [
        "Declare",
        "ExplSyntax",
        "New",
        "Provide",
        "Renew",
        "catcode",
        "csname",
        "def",
        "edef",
        "gdef",
        "global",
        "let",
        "makeat",
        "new",
        "provide",
        "renew",
        "xdef",
    ];
    STARTS.iter().any(|start| name.starts_with(start)) && !["newline", "newpage"].contains(&name)
}

pub(super) fn definitions(text: &str) -> impl Iterator<Item = usize> {
    text.match_indices('\\')
        .map(|(at, _)| at)
        .filter(|at| is_definition(command_name(text.at(at + 1..))))
}

pub(super) fn command_name(text: &str) -> &str {
    let len = text.bytes().take_while(u8::is_ascii_alphabetic).count();
    text.at(..len)
}
