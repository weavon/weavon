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
//! are comments, escapes, verbatim text and addresses. The search stops at a mark
//! that does not end the last open group, and at text that the reader can read in
//! a different way. It then reports an open group, and it reports each definition
//! as a definition in a group. After a stop in a preamble, the search starts
//! again at `\begin{document}`, and it reports no group of the preamble as open.
//! The reader shows no text from a preamble without that command.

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
    let mut is_preamble = starts_with_preamble(text);
    let mut has_document = false;
    let mut has_definition = false;
    let mut is_unsure = false;
    let mut rest = text;
    loop {
        if is_unsure {
            let document = rest.find("\\begin{document}").filter(|_| is_preamble);
            let unread = rest.at(..document.unwrap_or(rest.len()));
            has_definition |= definitions(unread).next().is_some();
            found.hold_definition |= has_definition;
            let Some(document) = document else {
                found.stay_open = true;
                return found;
            };
            rest = rest.at(document..);
            is_unsure = false;
        }
        let Some(at) = rest.find(['\\', '{', '}', '%', '\n']) else {
            break;
        };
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
                is_unsure = open.pop() != Some((mark, ""));
                continue;
            }
        };
        rest = rest.at(name.len()..);
        // `MAX_ARGUMENT` can be in the middle of a character of UTF-8 text.
        let argument = (0..4).find_map(|less| rest.get(..MAX_ARGUMENT - less));
        let argument = argument.unwrap_or(rest);
        // After `\makeatletter`, `@` is a part of the name. After `\ExplSyntaxOn`,
        // `:` and `_` are parts of the name.
        let has_unsure_name = rest.starts_with(['@', ':', '_']);
        match name {
            "" => {
                let escaped = rest.chars().next().filter(|c| *c != '\n');
                rest = rest.at(escaped.map_or(0, char::len_utf8)..);
            }
            "begin" => match environment_name(argument) {
                Some("document") if is_preamble => {
                    found.hold_definition |= has_definition && !open.is_empty();
                    open.clear();
                    (is_preamble, has_document) = (false, true);
                    found.stay_open = false;
                }
                Some("document") if open.is_empty() && !has_document => has_document = true,
                Some(name) if is_verbatim(name) => {
                    let end = weavon_ast::join_text!("\\end{", name, "}");
                    match rest.split_once(end.as_str()) {
                        Some((_, after)) => rest = after,
                        None => is_unsure = true,
                    }
                }
                Some(name) => open.push(("end", name)),
                None => is_unsure = true,
            },
            "begingroup" => open.push(("endgroup", "")),
            "bgroup" => open.push(("egroup", "")),
            "egroup" | "endgroup" => {
                is_unsure = has_unsure_name || open.pop() != Some((name, ""));
            }
            "end" => {
                is_unsure = environment_name(argument)
                    .is_none_or(|environment| open.pop() != Some((name, environment)));
            }
            "href" | "lstinline" | "mintinline" | "nolinkurl" | "url" | "verb" => {
                match after_verbatim(name, argument) {
                    Some(after) if !has_unsure_name => {
                        rest = rest.at(argument.len() - after.len()..);
                    }
                    _ => is_unsure = true,
                }
            }
            _ => {
                is_unsure = (is_condition(name) && !open.is_empty())
                    || (name.ends_with("DocumentCommand") && has_verbatim_argument(argument));
                if is_definition(name) {
                    has_definition = true;
                    found.hold_definition |= !open.is_empty();
                }
            }
        }
    }
    found.stay_open |= !open.is_empty();
    found
}

/// Returns whether the reader reads `\documentclass` as the start of a preamble.
/// The command can have a different effect after other text, for example in
/// verbatim text or in a condition. The LaTeX output of Pandoc has
/// `\PassOptionsToPackage` before it.
fn starts_with_preamble(text: &str) -> bool {
    let is = |line: &str, names: &[&str]| {
        let command = line.strip_prefix('\\');
        command.is_some_and(|command| names.contains(&command_name(command)))
    };
    let is_package = |line: &str| {
        is(line, &["PassOptionsToPackage", "RequirePackage"])
            && line.ends_with('}')
            && line.matches('{').count() == line.matches('}').count()
            && !line.at(1..).contains(['\\', '%', '$'])
    };
    text.lines()
        .map(str::trim)
        .find(|line| !(line.is_empty() || line.starts_with('%') || is_package(line)))
        .is_some_and(|line| is(line, &["documentclass"]))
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

/// Returns the text after the argument of a command whose argument has no
/// groups, comments or commands. The rules are the rules of the tokenizer in
/// `weavon-latex-reader-core`, in `src/tokens/verbatim.rs`.
fn after_verbatim<'t>(name: &str, text: &'t str) -> Option<&'t str> {
    let text = text.strip_prefix('*').unwrap_or(text);
    match name {
        "verb" => {
            let is_text = |c: char| c.is_alphabetic() || c == ' ' || c == '\n';
            delimited(text).filter(|_| !text.starts_with(is_text))
        }
        "lstinline" | "mintinline" => {
            let has_language = name == "mintinline";
            let mut code = text.trim_start_matches([' ', '\t']);
            let options = if has_language {
                skip_spaces_and_single_newline(code)
            } else {
                code
            };
            if let Some(options) = options.strip_prefix('[') {
                code = skip_spaces_and_single_newline(after_options(options)?);
            }
            if has_language {
                code = braced(code)?.1;
            }
            if code.starts_with('{') {
                return braced(code).map(|(_, after)| after);
            }
            let is_text = |c: char| c.is_alphanumeric() || c.is_whitespace();
            delimited(code).filter(|_| !code.starts_with(is_text))
        }
        _ => braced(text.trim_start_matches(' ')).map(|(_, after)| after),
    }
}

fn skip_spaces_and_single_newline(text: &str) -> &str {
    let text = text.trim_start_matches([' ', '\t']);
    let next = text.strip_prefix('\n');
    let next = next.map(|next| next.trim_start_matches([' ', '\t']));
    next.filter(|next| !next.starts_with('\n')).unwrap_or(text)
}

/// Returns the text after the `]` that ends the options on the same line. A `]`
/// in braces does not end them.
fn after_options(text: &str) -> Option<&str> {
    let mut depth = 0_usize;
    for (at, mark) in text.match_indices(['{', '}', ']', '\n']) {
        match mark {
            "{" => depth += 1,
            "}" => depth = depth.saturating_sub(1),
            "]" if depth == 0 => return Some(text.at(at + 1..)),
            "]" => {}
            _ => return None,
        }
    }
    None
}

/// For a text that starts with a delimiter, returns the text after the next
/// delimiter on the same line.
fn delimited(text: &str) -> Option<&str> {
    let delimiter = text.chars().next()?;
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
    let end = text.find(|c: char| !c.is_alphabetic());
    text.at(..end.unwrap_or(text.len()))
}
