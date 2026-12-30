use crate::{JsonMode, Result};
use std::io::IsTerminal;

#[derive(Clone, Copy)]
struct Span(u16);

impl Span {
    fn get(self, pool: &'static str) -> &'static str {
        let start = usize::from(self.0 & ((1 << OFFSET_BITS) - 1));
        let len = usize::from(self.0 >> OFFSET_BITS);
        &pool[start..start + len]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RoutePolicy(u8);

impl RoutePolicy {
    const SILENT: Self = Self(u8::MAX - 1);
    const FILE_FIRST: Self = Self(u8::MAX);

    fn is_file_first(self) -> bool {
        self == Self::FILE_FIRST
    }

    fn notice(self) -> Option<&'static Route> {
        ROUTES.get(usize::from(self.0))
    }
}

struct Route {
    words: Span,
    target: Span,
    min: u8,
    policy: RoutePolicy,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Policy {
    pub(crate) unattended: bool,
    pub(crate) canonical_watch: bool,
    pub(crate) leading_sandbox: bool,
}

include!(concat!(env!("OUT_DIR"), "/commands.rs"));

impl Subcommand {
    /// Find the original command handler.
    pub fn from_name(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|cmd| cmd.name() == word)
    }

    /// Return the command's one-line description.
    pub fn summary(self) -> &'static str {
        topic(&weavon_data::concat2("summary ", self.name()))
    }

    pub(crate) fn usage(self) -> &'static str {
        topic(self.name())
    }

    /// Return whether the command line can run a job other than one conversion.
    #[doc(hidden)]
    pub fn is_command(args: &[String]) -> bool {
        command_args(args).first().is_some_and(|word| {
            word != "convert" && (word == "__complete" || words().any(|root| root == word))
        })
    }
}

pub(crate) fn command_args(mut args: &[String]) -> &[String] {
    while let Some((word, rest)) = args.split_first() {
        args = match word.as_str() {
            "--json" | "--offline" | "--sandbox" | "--non-interactive" => rest,
            "--compat" | "--error-format" if !rest.is_empty() => &rest[1..],
            arg if arg.starts_with("--compat=") || arg.starts_with("--error-format=") => rest,
            _ => break,
        };
    }
    args
}

pub(crate) fn words() -> impl Iterator<Item = &'static str> {
    ROUTES
        .iter()
        .filter_map(|r| r.words.get(WORDS).split(' ').next())
}

pub(crate) fn enabled_words() -> impl Iterator<Item = &'static str> {
    ROUTES
        .iter()
        .filter(|r| !r.target.get(WORDS).is_empty())
        .filter_map(|r| r.words.get(WORDS).split(' ').next())
}

pub(crate) fn complete_path(prior: &[String]) -> Option<(&'static str, &'static str)> {
    for r in ROUTES {
        let target = r.target.get(WORDS);
        if target.is_empty() {
            continue;
        }
        let path = r.words.get(WORDS);
        let mut parts = path.split(' ');
        let mut args = prior.iter();
        if parts.all(|word| args.next().is_some_and(|arg| arg == word)) {
            let canonical = r.policy.notice().map_or(path, |c| c.words.get(WORDS));
            let handler = target.split(' ').next().unwrap_or(canonical);
            return Some((canonical, handler));
        }
    }
    None
}

#[inline(never)]
pub(crate) fn topic(name: &str) -> &'static str {
    let all = if name == "paths"
        || name == "choices"
        || name.starts_with("flags ")
        || name.starts_with("allowed ")
    {
        crate::cold_text::complete_topics()
    } else {
        crate::cold_text::command_topics()
    };
    all.split('\x0c')
        .find_map(|s| s.strip_prefix(name)?.strip_prefix('\t'))
        .unwrap_or_default()
}

pub(crate) fn takes_value(command: &str, flag: &str) -> bool {
    if !flag.starts_with('-') || flag.contains('=') {
        return false;
    }
    if let Some(value) = scoped_arity(command, flag) {
        return value;
    }
    if flag == "--compat"
        || flag == "--error-format"
        || command != "convert"
            && words().any(|root| root == command)
            && VALUED.split(' ').any(|name| name == flag)
    {
        return true;
    }
    crate::opts::requires_value(flag)
}

fn is_negative_number(token: &str) -> bool {
    token
        .as_bytes()
        .get(1)
        .is_some_and(|b| b.is_ascii_digit() || *b == b'.')
        && token.parse::<f64>().is_ok()
}

fn indexed_tokens<'a>(
    command: &'a str,
    args: &'a [String],
) -> impl Iterator<Item = (usize, bool, &'a str)> {
    let (mut value, mut literal) = (false, false);
    args.iter().enumerate().filter_map(move |(i, s)| {
        if std::mem::take(&mut value) {
            return None;
        }
        if !literal && s == "--" {
            literal = true;
            return None;
        }
        let option = !literal && s.starts_with('-') && s != "-" && !is_negative_number(s);
        value = option && takes_value(command, s);
        Some((i, option, s.as_str()))
    })
}

fn operands<'a>(command: &'a str, args: &'a [String]) -> impl Iterator<Item = &'a str> {
    indexed_tokens(command, args).filter_map(|(_, option, s)| (!option).then_some(s))
}

fn operand_positions(command: &str, args: &[String], offset: usize) -> [Option<usize>; 3] {
    let mut out = [None; 3];
    let mut found = 0;
    for (i, option, _) in indexed_tokens(command, args) {
        if !option {
            out[found] = Some(offset + i);
            found += 1;
            if found == out.len() {
                break;
            }
        }
    }
    out
}

fn has_option(command: &str, args: &[String], names: &[&str]) -> bool {
    indexed_tokens(command, args).any(|(_, option, token)| {
        option
            && names.iter().any(|name| {
                token == *name
                    || token
                        .strip_prefix(name)
                        .is_some_and(|rest| rest.starts_with('='))
            })
    })
}

pub(crate) fn has_help(command: &str, args: &[String]) -> bool {
    indexed_tokens(command, args).any(|(_, option, s)| option && matches!(s, "--help" | "-h"))
}

pub(crate) fn legacy_name(path: &str) -> &str {
    if Subcommand::from_name(path).is_some() {
        return path;
    }
    ROUTES
        .iter()
        .find(|r| r.words.get(WORDS) == path)
        .and_then(|r| r.target.get(WORDS).split(' ').next())
        .unwrap_or(path)
}

fn supports_sandbox(path: &str, handler: &str) -> bool {
    handler == "selftest"
        || topic(&weavon_data::concat2("flags +", path))
            .split(' ')
            .any(|flag| flag == "--sandbox")
        || topic(&weavon_data::concat2("flags ", handler))
            .split(' ')
            .any(|flag| flag == "--sandbox")
}

fn has_enabled_parent(path: &str) -> bool {
    let Some((parent, _)) = path.rsplit_once(' ') else {
        return false;
    };
    ROUTES
        .iter()
        .any(|r| r.words.get(WORDS) == parent && !r.target.get(WORDS).is_empty())
}

fn reserved_route(args: &[String]) -> Option<&'static str> {
    ROUTES.iter().find_map(|r| {
        if !r.target.get(WORDS).is_empty() {
            return None;
        }
        let path = r.words.get(WORDS);
        let mut names = path.split(' ');
        let mut given = args.iter();
        names
            .all(|word| given.next().is_some_and(|arg| arg == word))
            .then_some(path)
    })
}

fn root_state(root: &str) -> (bool, bool) {
    let mut has_any = false;
    let mut has_enabled = false;
    for r in ROUTES {
        if r.words.get(WORDS).split(' ').next() == Some(root) {
            has_any = true;
            if !r.target.get(WORDS).is_empty() {
                has_enabled = true;
                break;
            }
        }
    }
    (has_any, has_enabled)
}

#[inline(never)]
fn finish_unmatched_root(args: &mut Vec<String>, policy: Policy) -> Result<()> {
    let root = args[0].as_str();
    let (has_any, has_enabled) = root_state(root);
    if !has_any {
        return Ok(());
    }
    let help = has_help(root, &args[1..]);
    if !has_enabled {
        return Err(opt_err!(
            "The command 'weavon {}' is unavailable in this build.",
            root
        ));
    }
    if Subcommand::from_name(root).is_some() {
        if policy.leading_sandbox && !help && !supports_sandbox(root, root) {
            return Err(opt_err!("weavon {} does not support --sandbox.", root));
        }
        return Ok(());
    }
    if help && !topic(root).is_empty() {
        let name = root.to_owned();
        *args = vec!["help".to_owned(), name];
        return Ok(());
    }
    if policy.leading_sandbox && !supports_sandbox(root, root) {
        return Err(opt_err!("weavon {} does not support --sandbox.", root));
    }
    Err(crate::opt_err(topic(root)))
}

pub(crate) fn policy(args: &mut Vec<String>) -> Result<Policy> {
    let mut offline = false;
    let mut watch = false;
    let mut accessible = false;
    let mut unattended = false;
    let leading = args.len() - command_args(args).len();
    let command = args
        .get(leading)
        .is_some_and(|a| words().any(|root| a == root));
    let args_are_convert = args.get(leading).is_some_and(|a| a == "convert");
    let leading_sandbox =
        command && leading > 0 && args[..leading].iter().any(|arg| arg == "--sandbox");
    if command && leading > 0 {
        let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
        args[..end].rotate_left(leading);
    }
    crate::opts::take_options(args, &mut |arg, _| {
        match arg {
            "--non-interactive" => unattended = true,
            "--offline" if command => offline = true,
            "--watch" if !command || args_are_convert => watch = true,
            "--accessible" if !command || args_are_convert => accessible = true,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    if accessible {
        args.insert(
            usize::from(args_are_convert),
            "--pdf-standard=pdfua-1".to_owned(),
        );
    }
    if watch {
        if args_are_convert {
            args.remove(0);
        }
        args.insert(0, "watch".to_owned());
    }
    crate::native::OFFLINE.set(offline);
    Ok(Policy {
        unattended,
        canonical_watch: watch,
        leading_sandbox,
    })
}

fn check_json_stdout_output(root: &str, args: &[String]) -> Result<()> {
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if arg == "--" {
            break;
        }
        let value = takes_value(root, arg).then(|| words.next()).flatten();
        if matches!(arg.as_str(), "--output=-" | "-o-")
            || matches!(arg.as_str(), "-o" | "--output") && value.is_some_and(|v| v == "-")
        {
            return Err(opt_err!(
                "Use a file for --output when --json writes to standard output."
            ));
        }
    }
    Ok(())
}

pub(crate) fn normalize(args: &mut Vec<String>, json: JsonMode, policy: Policy) -> Result<()> {
    let Some((root, rest)) = args.split_first() else {
        return Ok(());
    };
    if json == JsonMode::Output {
        check_json_stdout_output(root, args)?;
    }
    if root == "help" {
        if matches!(rest, [flag] if matches!(flag.as_str(), "-h" | "--help")) && !json.enabled() {
            return Ok(());
        }
        let mut literal = false;
        args.retain(|s| {
            literal |= s == "--";
            literal || !matches!(s.as_str(), "--sandbox" | "-h" | "--help")
        });
        if let Some(reserved) = reserved_route(args) {
            return Err(opt_err!(
                "The command 'weavon {}' is unavailable in this build.",
                reserved
            ));
        }
        if let Some(topic) = args.get(1..)
            && !topic.is_empty()
        {
            if let Some(reserved) = reserved_route(topic) {
                return Err(opt_err!(
                    "The command 'weavon {}' is unavailable in this build.",
                    reserved
                ));
            }
            if topic.len() == 1 && root_state(&topic[0]) == (true, false) {
                return Err(opt_err!(
                    "The command 'weavon {}' is unavailable in this build.",
                    topic[0]
                ));
            }
        }
        return Ok(());
    }
    if root.starts_with('-') {
        return Ok(());
    }
    if matches!(root.as_str(), "lua" | "serve" | "server" | "convert") && has_help(root, rest) {
        let name = if root == "serve" {
            "server"
        } else {
            root.as_str()
        };
        *args = vec!["help".to_owned(), name.to_owned()];
        return Ok(());
    }
    let mut route = None;
    for r in ROUTES {
        let path = r.words.get(WORDS);
        let mut names = path.split(' ');
        if names.next() != Some(root) {
            continue;
        }
        if r.policy.is_file_first() && std::path::Path::new(root).is_file() {
            return Ok(());
        }
        let mut tail = rest.iter();
        if !names.all(|name| tail.next().is_some_and(|word| word == name)) {
            continue;
        }
        let tail = tail.as_slice();
        let depth = args.len() - tail.len();
        if depth > 1
            && has_enabled_parent(path)
            && operands(root, tail).count() < usize::from(r.min)
            && !has_help(root, tail)
        {
            continue;
        }
        route = Some((r, depth));
        break;
    }
    let Some((r, n)) = route else {
        return finish_unmatched_root(args, policy);
    };
    let path = r.words.get(WORDS);
    let root = path.split(' ').next().unwrap_or_default();
    let mut target = r.target.get(WORDS);
    if target.is_empty() {
        return Err(opt_err!(
            "The command 'weavon {}' is unavailable in this build.",
            path
        ));
    }
    if !r.policy.is_file_first()
        && operands(root, &args[n..]).count() < usize::from(r.min)
        && std::path::Path::new(root).is_file()
        && !has_help(root, &args[n..])
    {
        return Err(opt_err!("Missing input for weavon {}.", path));
    }
    if let Some(notice) = r.policy.notice()
        && !policy.unattended
        && !(policy.canonical_watch && path == "watch")
        && !json.enabled()
        && std::env::var_os("CI").is_none()
        && std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
        && crate::memory::child::stderr_is_terminal()
    {
        let _ = crate::stderr::text(&say!(
            "Use weavon {} for weavon {}.\n",
            notice.words.get(WORDS),
            path
        ));
    }
    if n > 1 && path != "setup git" && has_help(root, &args[n..]) && !topic(path).is_empty() {
        args.clear();
        args.extend(["help".into(), path.into()]);
        return Ok(());
    }
    if path == "serve" && !has_help(root, &args[n..]) && operands(root, &args[n..]).next().is_some()
    {
        target = "preview";
    }
    if path == "fill" && has_help(root, &args[n..]) {
        *args = vec!["help".into(), "fill".into()];
        return Ok(());
    }
    if policy.leading_sandbox && !has_help(root, &args[n..]) {
        let handler = target.split(' ').next().unwrap_or(root);
        if !supports_sandbox(path, handler) {
            return Err(opt_err!("weavon {} does not support --sandbox.", path));
        }
    }
    if path == "fill" {
        let explicit = has_option(root, &args[n..], &["--data", "--set"]);
        let pos = operand_positions(root, &args[n..], n);
        let Some(file_idx) = pos[0] else {
            return Err(opt_err!("Use weavon fill FILE DATA."));
        };
        target = if args[file_idx].to_ascii_lowercase().ends_with(".pdf") {
            "pdf fill"
        } else {
            "edit fill"
        };
        if !explicit {
            let Some(data_idx) = pos[1] else {
                return Err(opt_err!("Use weavon fill FILE DATA."));
            };
            let data = args.remove(data_idx);
            args.insert(n, weavon_data::concat2("--data=", &data));
        }
    }
    if path == "edit text" || path == "edit cell" {
        let (names, first, second) = if path == "edit text" {
            (&["--find", "--replace"][..], "--find=", "--replace=")
        } else {
            (&["--at", "--value"][..], "--at=", "--value=")
        };
        if !has_option(root, &args[n..], names) {
            match operand_positions(root, &args[n..], n) {
                [Some(_), Some(a_idx), Some(b_idx)] => {
                    let b = args.remove(b_idx);
                    let a = args.remove(a_idx);
                    args.insert(n, weavon_data::concat2(second, &b));
                    args.insert(n, weavon_data::concat2(first, &a));
                }
                [Some(_), Some(a_idx), None] if path == "edit cell" => {
                    let a = args.remove(a_idx);
                    args.insert(n, weavon_data::concat2(first, &a));
                }
                _ => {}
            }
        }
    }
    if path == "extract fields" {
        target = "extract";
        if !has_option(root, &args[n..], &["--schema"]) {
            let [Some(_), Some(schema_idx), _] = operand_positions(root, &args[n..], n) else {
                return Err(opt_err!("Use weavon extract fields FILE SCHEMA."));
            };
            let schema = args.remove(schema_idx);
            args.insert(n, weavon_data::concat2("--schema=", &schema));
        }
    }
    if path != target {
        args.drain(..n);
        for word in target.rsplit(' ') {
            args.insert(0, word.to_owned());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boolean_conversion_options_are_never_valued() {
        let mut flags = Vec::new();
        for def in crate::native::native_options() {
            if def.value.is_none() || def.optional {
                flags.push(format!("--{}", def.long));
                if let Some(short) = def.short {
                    flags.push(format!("-{short}"));
                }
            }
        }
        for def in crate::opts::OPTIONS {
            for long in def.long_names() {
                let flag = format!("--{long}");
                if !crate::opts::requires_value(&flag) {
                    flags.push(flag);
                }
            }
            for short in def.short().chars() {
                let flag = format!("-{short}");
                if !crate::opts::requires_value(&flag) {
                    flags.push(flag);
                }
            }
        }
        for command in ["plain.md", "convert", "build", "watch"] {
            for flag in &flags {
                assert!(
                    !takes_value(command, flag),
                    "boolean conversion option {flag} takes value on {command}"
                );
            }
        }
        for command in ["check", "preflight", "extract"] {
            assert!(takes_value(command, "--overlay"), "{command}");
        }
    }
}
