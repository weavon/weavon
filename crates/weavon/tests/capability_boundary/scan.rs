use std::mem;

/// The standard modules that reach out of the process.
const AMBIENT: &[&str] = &["env", "fs", "net", "process"];

/// The parts of these modules that hold data and do not reach out.
const PURE: &[&str] = &[
    "std::env::consts",
    "std::net::IpAddr",
    "std::net::Ipv4Addr",
    "std::net::Ipv6Addr",
];

/// The methods of `Path` and of `ToSocketAddrs` that reach the file system or
/// the network. None of them has a parameter. A method of a different type with
/// the same name, for example `metadata(map)`, usually has one.
pub(crate) const AMBIENT_METHODS: &[&str] = &[
    "canonicalize",
    "exists",
    "is_dir",
    "is_file",
    "is_symlink",
    "metadata",
    "read_dir",
    "read_link",
    "symlink_metadata",
    "to_socket_addrs",
    "try_exists",
];

const ITEMS: &[&str] = &[
    "async", "const", "enum", "extern", "fn", "impl", "mod", "pub", "static", "struct", "trait",
    "type", "unsafe", "use",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    /// A name. It keeps its `r#` only when the word is in `ITEMS`, because
    /// `type` can start an item and `r#type` cannot.
    Ident(&'a str),
    Text(&'a str),
    PathSep,
    Mark(char),
}

type Tokens<'a> = [(usize, Token<'a>)];

/// Splits Rust source into tokens with their lines. Comments go away.
fn tokens(source: &str) -> Vec<(usize, Token<'_>)> {
    let mut found = Vec::new();
    let mut line = 1;
    let mut rest = source;
    while let Some(first) = rest.chars().next() {
        let (len, token) = token(rest, first);
        if let Some(token) = token {
            found.push((line, token));
        }
        let (read, tail) = rest.split_at(len);
        line += read.matches('\n').count();
        rest = tail;
    }
    found
}

fn token(rest: &str, first: char) -> (usize, Option<Token<'_>>) {
    if first.is_whitespace() {
        return (rest.len() - rest.trim_start().len(), None);
    }
    if rest.starts_with("//") {
        return (rest.find('\n').unwrap_or(rest.len()), None);
    }
    if rest.starts_with("/*") {
        return (block_comment_len(rest), None);
    }
    if rest.starts_with("::") {
        return (2, Some(Token::PathSep));
    }
    if let Some((len, text)) = string(rest) {
        return (len, Some(Token::Text(text)));
    }
    if first == '\'' {
        return (quote_len(rest), None);
    }
    let raw = rest.strip_prefix("r#").unwrap_or(rest);
    let word = raw
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(raw.len());
    if word > 0 {
        let len = rest.len() - raw.len() + word;
        let name = &raw[..word];
        let name = if ITEMS.contains(&name) {
            &rest[..len]
        } else {
            name
        };
        return (len, Some(Token::Ident(name)));
    }
    (first.len_utf8(), Some(Token::Mark(first)))
}

fn block_comment_len(rest: &str) -> usize {
    let mut depth = 0;
    let mut at = 0;
    while at < rest.len() {
        if rest.as_bytes()[at..].starts_with(b"/*") {
            depth += 1;
            at += 2;
        } else if rest.as_bytes()[at..].starts_with(b"*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                break;
            }
        } else {
            at += 1;
        }
    }
    at
}

/// Reads a string literal of any kind. Gives its length and its text.
fn string(rest: &str) -> Option<(usize, &str)> {
    let marked = rest.trim_start_matches(['b', 'c', 'r']);
    let quoted = marked.trim_start_matches('#');
    let kind = &rest[..rest.len() - marked.len()];
    let hashes = &marked[..marked.len() - quoted.len()];
    let body = quoted.strip_prefix('"')?;
    let len = if kind.ends_with('r') {
        body.find(&format!("\"{hashes}"))?
    } else {
        let mut escaped = false;
        body.find(|c| {
            let end = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            end
        })?
    };
    let end = rest.len() - body.len() + len + 1 + hashes.len();
    Some((end, &body[..len]))
}

/// The length of a character literal, or of the quote of a lifetime.
fn quote_len(rest: &str) -> usize {
    let mut chars = rest.char_indices().skip(1);
    match chars.next() {
        Some((_, '\\')) => rest[3..].find('\'').map_or(rest.len(), |end| end + 4),
        Some((at, c)) if rest[at + c.len_utf8()..].starts_with('\'') => at + c.len_utf8() + 1,
        _ => 1,
    }
}

fn is(tokens: &Tokens<'_>, at: usize, token: Token<'_>) -> bool {
    tokens.get(at).is_some_and(|&(_, found)| found == token)
}

/// The position after the bracket that closes the one at `open`.
fn after_group(tokens: &Tokens<'_>, open: usize) -> usize {
    let mut depth = 0;
    for (at, (_, token)) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Mark('(' | '[' | '{') => depth += 1,
            Token::Mark(')' | ']' | '}') => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return at + 1;
        }
    }
    tokens.len()
}

/// The contents of the attribute at `at`, and the position after it.
fn attribute<'t, 'a>(tokens: &'t Tokens<'a>, at: usize) -> Option<(&'t Tokens<'a>, usize)> {
    let open = at + 1 + usize::from(is(tokens, at + 1, Token::Mark('!')));
    if !is(tokens, at, Token::Mark('#')) || !is(tokens, open, Token::Mark('[')) {
        return None;
    }
    let end = after_group(tokens, open);
    Some((&tokens[open + 1..end - 1], end))
}

/// `true` for `cfg(test)` and for `cfg(all(test, ...))`.
fn is_test_only(attribute: &Tokens<'_>) -> bool {
    let words: Vec<Token<'_>> = attribute.iter().map(|&(_, token)| token).collect();
    let (cfg, all, test) = (
        Token::Ident("cfg"),
        Token::Ident("all"),
        Token::Ident("test"),
    );
    let open = Token::Mark('(');
    words.starts_with(&[cfg, open, test, Token::Mark(')')])
        || words.starts_with(&[cfg, open, all, open, test])
}

/// The position after the item, the statement, or the field at `at`. For a
/// statement or a field, the position can be too early. Then the scan also reads
/// a part of the test code.
fn after_item(tokens: &Tokens<'_>, mut at: usize) -> usize {
    if is(tokens, at, Token::Ident("pub")) {
        at += 1;
        if is(tokens, at, Token::Mark('(')) {
            at = after_group(tokens, at);
        }
    }
    let mut is_item =
        matches!(tokens.get(at), Some((_, Token::Ident(word))) if ITEMS.contains(word));
    let mut angles = 0;
    while let Some((_, token)) = tokens.get(at) {
        match token {
            Token::Mark('{') => return after_group(tokens, at),
            Token::Mark('(' | '[') => {
                at = after_group(tokens, at);
                continue;
            }
            Token::Mark(';') => return at + 1,
            Token::Mark(',') if !is_item => return at + 1,
            Token::Mark(')' | ']' | '}') => return at,
            Token::Mark('<') => angles += 1,
            Token::Mark('>') if !is_arrow(tokens, at) => {
                if angles == 0 {
                    return at;
                }
                angles -= 1;
            }
            // A closure and a function pointer type can start with an item word.
            Token::Mark('|') => is_item = false,
            Token::Ident("fn") if is(tokens, at + 1, Token::Mark('(')) => is_item = false,
            _ => {}
        }
        at += 1;
    }
    at
}

fn is_arrow(tokens: &Tokens<'_>, at: usize) -> bool {
    at > 0 && matches!(tokens[at - 1], (_, Token::Mark('-' | '=')))
}

#[derive(Debug, Default)]
pub(crate) struct Scan {
    pub(crate) ambient: Vec<(usize, String)>,
    pub(crate) library_files: Vec<(usize, SourceFile)>,
    pub(crate) declared_for_tests: Vec<SourceFile>,
}

#[derive(Debug)]
pub(crate) enum SourceFile {
    Module(String),
    RelativePath(String),
    Generated,
    Unresolved(String),
}

pub(crate) fn scan(source: &str) -> Scan {
    let tokens = tokens(source);
    let mut scan = Scan::default();
    let mut blocks = Vec::new();
    let mut paths = Vec::new();
    let mut use_end = 0;
    let mut at = 0;
    while at < tokens.len() {
        let in_macro = || blocks.iter().any(|&open| is_macro(&tokens, open));
        if let Some((contents, end)) = attribute(&tokens, at) {
            paths.extend(path_attribute(contents));
            // A macro can drop an attribute, or put it on a different item.
            if !is_test_only(contents) || in_macro() {
                at += 1;
            } else if !is(&tokens, at + 1, Token::Mark('!')) {
                at = skip_test_item(&tokens, end, &mut paths, &mut scan);
            } else if let Some(&open) = blocks.last() {
                at = if is(&tokens, open, Token::Mark('{')) {
                    after_group(&tokens, open) - 1
                } else {
                    end
                };
            } else {
                return Scan::default();
            }
            continue;
        }
        let (line, token) = tokens[at];
        match token {
            Token::Mark('(' | '[' | '{') => blocks.push(at),
            Token::Mark(')' | ']' | '}') => {
                blocks.pop();
            }
            Token::Ident("std")
                if is(&tokens, at + 1, Token::PathSep)
                    || is(&tokens, at + 1, Token::Ident("as")) =>
            {
                let mut paths = Vec::new();
                at = use_tree(&tokens, at, "", &mut paths);
                let ambient = paths.into_iter().filter(|(_, path)| is_ambient(path));
                scan.ambient.extend(ambient);
                continue;
            }
            // A macro can join `std` with a module name.
            Token::Ident("std") if !is_variable(&tokens, at) && in_macro() => {
                scan.ambient.push((line, "std".to_owned()));
            }
            Token::Ident("use") => {
                let tree = at + 1 + usize::from(is(&tokens, at + 1, Token::PathSep));
                use_end = use_tree(&tokens, tree, "", &mut Vec::new());
            }
            Token::Ident("mod") => {
                let files = module_files(&tokens, at, mem::take(&mut paths));
                let files = files.into_iter().map(|file| {
                    if blocks.is_empty() {
                        file
                    } else {
                        SourceFile::Unresolved("mod in a block".to_owned())
                    }
                });
                scan.library_files.extend(files.map(|file| (line, file)));
            }
            Token::Ident("include") => {
                let file = included_file(&tokens, at).map(|file| (line, file));
                scan.library_files.extend(file);
            }
            Token::Ident(name) => {
                let call = ambient_call(&tokens, at, name, at < use_end);
                scan.ambient.extend(call.map(|call| (line, call)));
            }
            Token::Mark('$') if is_path_type(&tokens[..at]) => {
                scan.ambient.push((line, "::$".to_owned()));
            }
            _ => {}
        }
        at += 1;
    }
    scan
}

/// `true` when the bracket at `open` can hold the input or the rules of a macro.
/// It is also `true` for `!(a)` and for the body of a function that returns `!`.
fn is_macro(tokens: &Tokens<'_>, open: usize) -> bool {
    matches!(
        tokens[..open],
        [.., (_, Token::Mark('!'))]
            | [
                ..,
                (_, Token::Ident("macro_rules")),
                (_, Token::Mark('!')),
                _
            ]
    )
}

/// `true` for a call such as `std.name()`, but not for `std.fs()`. A macro can
/// make a path from the words `std` and `fs`.
fn is_variable(tokens: &Tokens<'_>, at: usize) -> bool {
    match tokens[at + 1..] {
        [
            (_, Token::Mark('.')),
            (_, Token::Ident(name)),
            (_, Token::Mark('(')),
            ..,
        ] => !is_ambient(&format!("std::{name}")) && name != "path",
        _ => false,
    }
}

fn is_path_type(before: &Tokens<'_>) -> bool {
    matches!(
        before,
        [
            ..,
            (_, Token::Ident("Path" | "PathBuf") | Token::Mark('>')),
            (_, Token::PathSep)
        ]
    )
}

/// `true` for `use std::path::Path as P`, but not for `<Path as Trait>`. With the
/// new name, the scan cannot find `P::$method(p)` in a macro.
fn renames_path(tokens: &Tokens<'_>, at: usize) -> bool {
    matches!(tokens.get(at), Some((_, Token::Ident("Path" | "PathBuf"))))
        && is(tokens, at + 1, Token::Ident("as"))
        && !matches!(
            tokens.get(at + 3),
            Some((_, Token::PathSep | Token::Mark('<' | '>')))
        )
}

fn ambient_call(tokens: &Tokens<'_>, at: usize, name: &str, in_use: bool) -> Option<String> {
    if renames_path(tokens, at) {
        return Some(format!("{name} as"));
    }
    let is_method = AMBIENT_METHODS.contains(&name);
    match tokens[..at] {
        [.., (_, Token::Mark('.'))]
            if is_method
                && is(tokens, at + 1, Token::Mark('('))
                && is(tokens, at + 2, Token::Mark(')')) =>
        {
            Some(format!(".{name}()"))
        }
        [.., (_, Token::Mark('>')), (_, Token::PathSep)] if is_method => Some(format!("::{name}")),
        [.., (_, Token::Ident(owner)), (_, Token::PathSep)] => {
            let is_type = owner.starts_with(char::is_uppercase);
            // A module can have the name of a method, for example `metadata`.
            let is_module = in_use || is(tokens, at + 1, Token::PathSep);
            (name == "absolute" || is_method && (is_type || !is_module))
                .then(|| format!("::{name}"))
        }
        _ => None,
    }
}

struct PathAttribute {
    file: SourceFile,
    /// `true` in a `cfg_attr`. Then the module can also use its usual file.
    is_conditional: bool,
}

fn path_attribute(attribute: &Tokens<'_>) -> Option<PathAttribute> {
    let &(_, Token::Ident(kind @ ("path" | "cfg_attr"))) = attribute.first()? else {
        return None;
    };
    let at = attribute
        .windows(2)
        .position(|pair| matches!(pair, [(_, Token::Ident("path")), (_, Token::Mark('='))]))?;
    let file = match attribute.get(at + 2) {
        Some((_, Token::Text(path))) => SourceFile::RelativePath((*path).to_owned()),
        _ => SourceFile::Unresolved("#[path]".to_owned()),
    };
    Some(PathAttribute {
        file,
        is_conditional: kind == "cfg_attr",
    })
}

fn module_files(tokens: &Tokens<'_>, at: usize, paths: Vec<PathAttribute>) -> Vec<SourceFile> {
    let name = match &tokens[at + 1..] {
        [(_, Token::Ident(name)), (_, Token::Mark(';')), ..] => {
            SourceFile::Module(name.trim_start_matches("r#").to_owned())
        }
        [(_, Token::Mark('$')), _, (_, Token::Mark(';')), ..] => {
            SourceFile::Unresolved("mod $".to_owned())
        }
        _ => return Vec::new(),
    };
    let has_usual_file = paths.iter().all(|path| path.is_conditional);
    let paths = paths.into_iter().map(|path| path.file);
    paths.chain(has_usual_file.then_some(name)).collect()
}

fn included_file(tokens: &Tokens<'_>, at: usize) -> Option<SourceFile> {
    let unknown = SourceFile::Unresolved("include!".to_owned());
    if is(tokens, at + 1, Token::Ident("as")) {
        return Some(unknown);
    }
    let is_call = is(tokens, at + 1, Token::Mark('!'))
        && matches!(tokens.get(at + 2), Some((_, Token::Mark('(' | '[' | '{'))));
    if !is_call {
        return None;
    }
    let end = after_group(tokens, at + 2);
    let words: Vec<Token<'_>> = tokens[at + 3..end - 1]
        .iter()
        .map(|&(_, token)| token)
        .collect();
    Some(match words[..] {
        [Token::Text(path)] | [Token::Text(path), Token::Mark(',')] => {
            SourceFile::RelativePath(path.to_owned())
        }
        [
            Token::Ident("concat"),
            Token::Mark('!'),
            Token::Mark('('),
            Token::Ident("env"),
            Token::Mark('!'),
            Token::Mark('('),
            Token::Text("OUT_DIR"),
            Token::Mark(')'),
            Token::Mark(','),
            Token::Text(name),
            Token::Mark(')'),
        ] if !name.contains("..") && !name.contains('\\') => SourceFile::Generated,
        _ => unknown,
    })
}

fn skip_test_item(
    tokens: &Tokens<'_>,
    mut at: usize,
    paths: &mut Vec<PathAttribute>,
    scan: &mut Scan,
) -> usize {
    while let Some((contents, end)) = attribute(tokens, at) {
        paths.extend(path_attribute(contents));
        at = end;
    }
    let end = after_item(tokens, at);
    if let Some(at) = (at..end).find(|&at| is(tokens, at, Token::Ident("mod"))) {
        scan.declared_for_tests
            .extend(module_files(tokens, at, mem::take(paths)));
    }
    paths.clear();
    end
}

/// Adds each full path of the path or the `use` tree at `at` to `paths`.
/// Gives the position after the tree.
fn use_tree(
    tokens: &Tokens<'_>,
    at: usize,
    parent: &str,
    paths: &mut Vec<(usize, String)>,
) -> usize {
    let Some(&(line, token)) = tokens.get(at) else {
        return at;
    };
    match token {
        Token::Mark('{') => {
            let end = after_group(tokens, at);
            let mut next = at + 1;
            while next < end - 1 {
                next = use_tree(tokens, next, parent, paths).max(next + 1);
            }
            end
        }
        Token::Ident(name) => {
            let path = match (parent, name) {
                ("", _) => name.to_owned(),
                (_, "self") => parent.to_owned(),
                _ => format!("{parent}::{name}"),
            };
            let has_child =
                is(tokens, at + 1, Token::PathSep) && !is(tokens, at + 2, Token::Mark('<'));
            if has_child {
                return use_tree(tokens, at + 2, &path, paths);
            }
            let path = if renames_path(tokens, at) {
                format!("{path} as")
            } else {
                path
            };
            paths.push((line, path));
            at + 1
        }
        Token::Mark(mark @ ('*' | '$')) => {
            paths.push((line, format!("{parent}::{mark}")));
            at + 1
        }
        _ => at,
    }
}

fn is_ambient(path: &str) -> bool {
    let inside = |root: &&str| {
        path.strip_prefix(*root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
    };
    if PURE.iter().any(inside) {
        return false;
    }
    let mut parts = path.split("::").skip(1);
    match parts.next() {
        // A different name for `std` would hide each later path.
        None | Some("*" | "$" | "include") => true,
        Some("os") => !parts.any(|part| ["fd", "ffi", "raw"].contains(&part)),
        Some("path") => parts.any(|part| {
            ["absolute", "*", "$", "Path as", "PathBuf as"].contains(&part)
                || AMBIENT_METHODS.contains(&part)
        }),
        Some(part) => AMBIENT.contains(&part),
    }
}
