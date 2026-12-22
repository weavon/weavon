//! Reads the capabilities and the module files that one Rust source file names.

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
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
        return (
            rest.len() - raw.len() + word,
            Some(Token::Ident(&raw[..word])),
        );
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

/// The position after the item, the statement, or the field at `at`.
fn after_item(tokens: &Tokens<'_>, mut at: usize) -> usize {
    const ITEMS: &[&str] = &[
        "async", "const", "enum", "extern", "fn", "impl", "mod", "pub", "static", "struct",
        "trait", "type", "unsafe", "use",
    ];
    let is_item = matches!(tokens.get(at), Some((_, Token::Ident(word))) if ITEMS.contains(word));
    while let Some((_, token)) = tokens.get(at) {
        match token {
            Token::Mark('{') => return after_group(tokens, at),
            Token::Mark('(' | '[') => at = after_group(tokens, at),
            Token::Mark(';') => return at + 1,
            Token::Mark(',') if !is_item => return at + 1,
            Token::Mark(')' | ']' | '}') => return at,
            _ => at += 1,
        }
    }
    at
}

/// What one source file uses.
#[derive(Debug, Default)]
pub(crate) struct Scan {
    pub(crate) ambient: Vec<(usize, String)>,
    /// Each file that a library build compiles because of this file.
    pub(crate) library_files: Vec<(usize, SourceFile)>,
    /// Each file that only a test build compiles because of this file.
    pub(crate) test_files: Vec<SourceFile>,
}

#[derive(Debug)]
pub(crate) enum SourceFile {
    /// The file of `mod NAME;`.
    Module(String),
    /// The path in `#[path = "..."]` or in `include!("...")`.
    At(String),
    /// A file that the build script writes.
    Generated,
    /// The path is not in the source text, or it depends on a block.
    Unknown(String),
}

pub(crate) fn scan(source: &str) -> Scan {
    let tokens = tokens(source);
    let mut scan = Scan::default();
    let mut blocks = Vec::new();
    let mut paths = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if let Some((contents, end)) = attribute(&tokens, at) {
            paths.extend(path_attribute(contents));
            if !is_test_only(contents) {
                at += 1;
            } else if !is(&tokens, at + 1, Token::Mark('!')) {
                at = skip_test_item(&tokens, end, &mut paths, &mut scan);
            } else if let Some(&open) = blocks.last() {
                let is_block = is(&tokens, open, Token::Mark('{')) && !is_macro(&tokens, open);
                at = if is_block {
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
            // A macro can join `std` with a module name. `std.name` is a variable.
            Token::Ident("std")
                if !is(&tokens, at + 1, Token::Mark('.'))
                    && blocks.iter().any(|&open| is_macro(&tokens, open)) =>
            {
                scan.ambient.push((line, "std".to_owned()));
            }
            Token::Ident("mod") => {
                let files = module_files(&tokens, at, mem::take(&mut paths));
                let files = files.into_iter().map(|file| {
                    if blocks.is_empty() {
                        file
                    } else {
                        SourceFile::Unknown("mod in a block".to_owned())
                    }
                });
                scan.library_files.extend(files.map(|file| (line, file)));
            }
            Token::Ident("include") => {
                let file = included_file(&tokens, at).map(|file| (line, file));
                scan.library_files.extend(file);
            }
            Token::Ident(name) => {
                let call = ambient_call(&tokens, at, name).map(|call| (line, call));
                scan.ambient.extend(call);
            }
            _ => {}
        }
        at += 1;
    }
    scan
}

/// `true` when the bracket at `open` holds the input of a macro.
fn is_macro(tokens: &Tokens<'_>, open: usize) -> bool {
    open > 0 && is(tokens, open - 1, Token::Mark('!'))
}

/// The call or the path at `at`, when it ends in a function that reaches out.
fn ambient_call(tokens: &Tokens<'_>, at: usize, name: &str) -> Option<String> {
    let before = tokens[..at].iter().rev().map(|&(_, token)| token);
    let before: Vec<Token<'_>> = before.take(2).collect();
    let is_method = AMBIENT_METHODS.contains(&name);
    match before[..] {
        [Token::Mark('.'), ..]
            if is_method
                && is(tokens, at + 1, Token::Mark('('))
                && is(tokens, at + 2, Token::Mark(')')) =>
        {
            Some(format!(".{name}()"))
        }
        [Token::PathSep, Token::Mark('>')] if is_method => Some(format!("::{name}")),
        [Token::PathSep, Token::Ident(owner)]
            if name == "absolute" || is_method && owner.starts_with(char::is_uppercase) =>
        {
            Some(format!("::{name}"))
        }
        _ => None,
    }
}

/// A `path = "..."` in the attributes of a module.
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
        Some((_, Token::Text(path))) => SourceFile::At((*path).to_owned()),
        _ => SourceFile::Unknown("#[path]".to_owned()),
    };
    Some(PathAttribute {
        file,
        is_conditional: kind == "cfg_attr",
    })
}

/// Each file that the `mod` at `at`, with these attributes, can compile.
fn module_files(tokens: &Tokens<'_>, at: usize, paths: Vec<PathAttribute>) -> Vec<SourceFile> {
    let name = match &tokens[at + 1..] {
        [(_, Token::Ident(name)), (_, Token::Mark(';')), ..] => {
            SourceFile::Module((*name).to_owned())
        }
        [(_, Token::Mark('$')), _, (_, Token::Mark(';')), ..] => {
            SourceFile::Unknown("mod $".to_owned())
        }
        _ => return Vec::new(),
    };
    let has_usual_file = paths.iter().all(|path| path.is_conditional);
    let paths = paths.into_iter().map(|path| path.file);
    paths.chain(has_usual_file.then_some(name)).collect()
}

/// The file of the `include!` at `at`. `None` when `include` is a usual name.
fn included_file(tokens: &Tokens<'_>, at: usize) -> Option<SourceFile> {
    let unknown = SourceFile::Unknown("include!".to_owned());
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
            SourceFile::At(path.to_owned())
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
        scan.test_files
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
        Some("path") => parts
            .any(|part| ["absolute", "*", "$"].contains(&part) || AMBIENT_METHODS.contains(&part)),
        Some(part) => AMBIENT.contains(&part),
    }
}
