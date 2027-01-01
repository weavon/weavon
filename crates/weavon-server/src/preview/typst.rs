//! Finds the Typst code that changes the meaning of later text.
//!
//! In the Typst reader, only these operations change a variable or a rule for
//! later text:
//! - `let` and `import`
//! - `set` and `show`
//! - an assignment
//! - a method that changes an array or a dictionary
//!
//! A block keeps its definitions and rules. An assignment in a block can change
//! a variable outside the block. A function cannot change a variable of its
//! caller. A `set` or `show` rule of a function stays after the call when the
//! rule is not in a block.
//!
//! The search also reports `include`, so that the render of a later edit reads
//! the file again.
//!
//! The functions here do not parse the text. They can report an operation that
//! is only in a comment or in a string.

use weavon_ast::slicing::SliceExt as _;

const RAW: &str = "```";

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// Returns whether the text has an operation that changes later text. It does
/// not find a call of a function that has a rule.
pub(super) fn changes_state(text: &str) -> bool {
    if !text.contains('#') {
        return false;
    }
    let text = without_raw(text);
    text.contains('#')
        && (has_assignment(&text)
            || has_changing_method(&text)
            || keywords(&text, &["import", "include", "let", "set", "show"])
                .any(|at| is_outside_block(text.at(..at))))
}

/// Returns whether the text can define a function that leaves a rule. A call of
/// the function, or a `show` rule that uses it, then changes later text.
pub(super) fn has_rule_in_function(text: &str) -> bool {
    keywords(text, &["set", "show"]).any(|at| {
        let before = text.at(..at);
        is_outside_block(before) && !before.ends_with('#') && !is_shown_rule(before)
    })
}

/// Returns whether a rule after `before` belongs to a statement such as
/// `show heading: set text(blue)`. The statement applies the rule at once.
fn is_shown_rule(before: &str) -> bool {
    let Some(before) = before.trim_end().strip_suffix(':') else {
        return false;
    };
    let start = before.rfind(['#', '{', ';', '\n']).map_or(0, |at| at + 1);
    let statement = before.at(start..).trim_start();
    statement.starts_with("show") && !statement.contains("=>")
}

/// Removes each raw block before the first string, comment, escape, equation or
/// inline raw text. Later backticks can be a part of one of these.
fn without_raw(text: &str) -> String {
    let mut code = String::new();
    let mut rest = text;
    while let Some((before, raw)) = rest.split_once(RAW) {
        if before.contains(['"', '/', '`', '\\', '$']) {
            break;
        }
        let more = raw.len() - raw.trim_start_matches('`').len();
        let end = "`".repeat(RAW.len() + more);
        let Some((_, after)) = raw.at(more..).split_once(&end) else {
            break;
        };
        code.push_str(before);
        code.push_str("\"\"");
        rest = after;
    }
    code + rest
}

fn has_assignment(text: &str) -> bool {
    // An expression does not continue on a line that starts with `=`.
    text.lines()
        .any(|line| line.trim_start().trim_start_matches('=').contains('='))
}

fn has_changing_method(text: &str) -> bool {
    text.match_indices('.').any(|(at, _)| {
        let name = text.at(at + 1..).split(|c| !is_name(c)).next();
        name.is_some_and(|name| ["insert", "pop", "push", "remove"].contains(&name))
    })
}

fn keywords(text: &str, names: &'static [&str]) -> impl Iterator<Item = usize> {
    let mut end = 0;
    text.split(|c| !is_name(c)).filter_map(move |word| {
        let start = end;
        end += word.len();
        end += text.at(end..).chars().next().map_or(0, char::len_utf8);
        // In `1-set`, the hyphen is an operator.
        let is_one_name = word.starts_with(|c: char| c.is_alphabetic() || c == '_');
        let name = match word.rsplit_once('-') {
            Some((_, last)) if !is_one_name => last,
            _ => word,
        };
        names
            .contains(&name)
            .then(|| start + word.len() - name.len())
    })
}

/// Returns whether a rule after `before` is not a statement of a block. A block
/// keeps its rules.
fn is_outside_block(mut before: &str) -> bool {
    loop {
        before = before.trim_end();
        if ends_in_expression(before) {
            return true;
        }
        let start = before.rfind('\n').map_or(0, |at| at + 1);
        let line = before.at(start..);
        let mut comments = line.match_indices("//").map(|(at, _)| line.at(..at));
        if comments.any(|code| ends_in_expression(code.trim_end())) {
            return true;
        }
        if !line.trim_start().starts_with("//") {
            return false;
        }
        before = before.at(..start);
    }
}

fn ends_in_expression(before: &str) -> bool {
    const OPERATORS: [char; 11] = ['#', '=', '>', '(', ',', ':', '+', '-', '*', '/', '<'];
    const WORDS: &[&str] = &["and", "context", "if", "in", "not", "or", "return", "while"];
    let word = before.rsplit(|c| !is_name(c)).next().unwrap_or_default();
    weavon_ast::is_name!(word, in WORDS) || (before.ends_with(OPERATORS) && !before.ends_with("//"))
}
