use super::{Registry, Row, invalid};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::Path;

const OFFSET_BITS: u32 = 11;

#[derive(Default)]
struct Pool(String);

impl Pool {
    fn span(&mut self, text: &str) -> io::Result<String> {
        let offset = self.0.find(text).unwrap_or_else(|| {
            let at = self.0.len();
            self.0.push_str(text);
            at
        });
        let start = u16::try_from(offset).map_err(|_| invalid("string pool overflow"))?;
        let len = u16::try_from(text.len()).map_err(|_| invalid("name overflow"))?;
        if start >= 1 << OFFSET_BITS || len >= 1 << (u16::BITS - OFFSET_BITS) {
            return Err(invalid("command span overflow"));
        }
        Ok(format!("Span({})", start | len << OFFSET_BITS))
    }
}

fn manual(dir: &Path, path: &str, text: &str) -> io::Result<()> {
    let name = if path.is_empty() {
        "weavon".into()
    } else {
        format!("weavon-{}", path.replace(' ', "-"))
    };
    let mut page = format!(
        ".TH {} 1\n.SH NAME\n{name}\n.SH SYNOPSIS\n.nf\n",
        name.to_ascii_uppercase()
    );
    for line in text.lines() {
        if line.starts_with(['.', '\'']) {
            page.push_str("\\&");
        }
        page += &line.replace('\\', "\\e").replace('-', "\\-");
        page.push('\n');
    }
    page += ".fi\n";
    fs::write(dir.join(format!("{name}.1")), page)
}

fn names(rows: &[&Row<'_>]) -> String {
    rows.iter()
        .map(|r| format!("Self::{},", r.target))
        .collect()
}

fn legacy(
    spec: &Registry<'_>,
    pool: &mut Pool,
    code: &mut String,
    topics: &mut BTreeMap<String, String>,
) -> io::Result<()> {
    let mut all: Vec<_> = spec.rows("legacy").collect();
    all.sort_by_key(|r| r.id);
    let commands: Vec<_> = all
        .iter()
        .copied()
        .filter(|r| !matches!(r.words, "convert" | "server"))
        .collect();
    if commands.len() < 26 {
        return Err(invalid("missing legacy command"));
    }
    let mut spans = String::new();
    let mut variants = String::new();
    let mut aliases = String::new();
    for row in &commands {
        variants += &format!("#[doc={:?}] {},", row.summary, row.target);
        spans += &format!("{},", pool.span(row.words)?);
    }
    for alias in spec.rows("alias") {
        if let Some((cmd, flag)) = alias.payload.split_once(' ')
            && flag.starts_with('-')
            && !alias.words.contains(' ')
            && let Some(row) = commands.iter().find(|r| r.words == cmd)
        {
            aliases += &format!("{:?}=>Some((Self::{},{flag:?})),", alias.words, row.target);
        }
    }
    *code += &format!(
        r#"
        const OFFSET_BITS: u32 = {OFFSET_BITS};
        #[doc="A native command handler."]
        #[derive(Debug,Clone,Copy,PartialEq,Eq)]
        pub enum Subcommand {{ {variants} }}
        impl Subcommand {{
            #[doc="Handlers in their original public order."]
            pub const ALL:[Self;{}]=[{}];
            #[doc="Return the original command word."]
            pub fn name(self)->&'static str {{
                const NAMES:&[Span]=&[{spans}];
                NAMES[self as usize].get(WORDS)
            }}
            #[doc="Return a legacy option alias."]
            pub fn from_alias(word:&str)->Option<(Self,&'static str)>{{
                match word {{{aliases} _=>None}}
            }}
        }}
    "#,
        commands.len(),
        names(&commands)
    );
    let mut visible = String::new();
    let enabled = |feature: &str| std::env::var_os(format!("CARGO_FEATURE_{feature}")).is_some();
    for row in spec.rows("legacy") {
        let mut usage = row.usage.clone();
        let mut flags: Vec<_> = row.flags.split(' ').collect();
        let mut summary = row.summary;
        if !enabled("INDEX") {
            let skip = match row.words {
                "build" => Some(("--to vault", 2, &["--title"][..])),
                "extract" => Some(("--schema SCHEMA", 1, &["--schema"][..])),
                "inspect" => Some((
                    "--citations",
                    3,
                    &["--citations", "-t", "--to", "-o", "--output"][..],
                )),
                _ => None,
            };
            if let Some((marker, count, drop)) = skip {
                let mut lines: Vec<_> = usage.split_inclusive('\n').collect();
                let pos = lines
                    .iter()
                    .position(|s| s.trim_start().starts_with(marker))
                    .ok_or_else(|| invalid(marker))?;
                lines.drain(pos..pos + count);
                usage = lines.concat();
                flags.retain(|f| !drop.contains(f));
            }
            if row.feature == "index" {
                usage = topics["noindex"].clone();
            }
        }
        if row.target == "Pdf" && !enabled("PDF_EDIT") {
            summary = "Inspect PDF files";
            usage = topics["pdfinfo"].clone();
            flags.retain(|f| {
                matches!(
                    *f,
                    "--json" | "--help" | "--compat" | "--error-format" | "--expect-sha256"
                )
            });
        }
        if row.words == "edit" && !enabled("OFFICE_EDIT") {
            usage = topics["noedit"].clone();
        }
        let name = row.words;
        let arguments: Vec<_> = row.operands.split_whitespace().collect();
        topics.insert(format!("args {name}"), json!(arguments).to_string());
        topics.insert(format!("example {name}"), json!([row.example]).to_string());
        if row.enabled() {
            visible += name;
            visible.push(' ');
        }
        topics.insert(name.to_owned(), usage);
        topics.insert(format!("summary {name}"), summary.to_owned());
        topics.insert(format!("flags {name}"), flags.join(" "));
    }
    topics.insert("legacy".into(), visible.trim_end().to_owned());
    Ok(())
}

fn path_help(row: &Row<'_>) -> String {
    let suffix = if row.operands.is_empty() {
        String::new()
    } else {
        format!(" {}", row.operands)
    };
    format!("Usage: weavon {}{suffix}\n\n{}\n", row.words, row.summary)
}

fn action_flags(r: &Row<'_>, topics: &mut BTreeMap<String, String>) -> String {
    let handler = r.target.split(' ').next().unwrap_or_default();
    let mut flags = topics
        .get(&format!("flags {handler}"))
        .cloned()
        .unwrap_or_default();
    let mut receipt = None;
    if !r.flags.is_empty() {
        if r.target.starts_with("pdf ") || r.words == "fill" {
            flags = String::from("--help --json --error-format --compat");
            if r.flags.split(' ').any(|flag| flag == "--output") {
                flags.push_str(" -o");
            }
            let target = if r.words == "fill" {
                "pdf fill"
            } else {
                r.target
            };
            topics.insert(format!("allowed {target}"), r.flags.to_owned());
            if r.effect == "write" && r.words != "pdf redact" {
                receipt = Some(target);
            }
        } else if flags.is_empty() {
            flags = String::from("--help --json --error-format --compat");
        }
        flags.push(' ');
        flags.push_str(r.flags);
        topics.insert(format!("flags +{}", r.words), flags.clone());
    }
    if matches!(r.words, "diff" | "diff matrix" | "extract tables") {
        receipt = Some(r.words);
    }
    if let Some(target) = receipt {
        let saved = json!({"schema":r.schema,"schema_version":"1.0","status":"written"});
        topics.insert(format!("receipt {target}"), format!("{saved}\n"));
    }
    if matches!(r.words, "edit format" | "extract tables") {
        topics.insert(format!("schema {}", r.words), r.schema.into());
    }
    flags
}

fn options(spec: &Registry<'_>, actions: &BTreeMap<&str, &Row<'_>>, code: &mut String) -> String {
    let mut valued = String::new();
    let mut choices = String::new();
    let mut scoped_map: BTreeMap<(&str, &str), bool> = BTreeMap::new();
    for r in spec.rows("option") {
        if r.parent == "*" {
            if r.min_args == 1 {
                valued += r.words;
                valued.push(' ');
            }
        } else if let Some(action) = actions.get(r.parent) {
            let root = r.parent.split(' ').next().unwrap_or_default();
            let handler = action.target.split_whitespace().next().unwrap_or_default();
            let mut spellings: Vec<&str> = [root, handler]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect();
            if !r.parent.contains(' ') {
                for alias in spec.rows("alias") {
                    if alias.payload.split_whitespace().next() == Some(handler)
                        && !alias.words.contains(' ')
                    {
                        spellings.push(alias.words);
                    }
                }
            }
            for spelling in spellings {
                for flag in r.words.split(' ') {
                    scoped_map.insert((spelling, flag), r.min_args == 1);
                }
            }
        } else {
            continue;
        }
        if !r.target.is_empty() {
            for flag in r.words.split(' ') {
                choices += &format!("{} {flag}\t{}\n", r.parent, r.target);
            }
        }
    }
    let mut scoped = String::new();
    for ((spelling, flag), takes_val) in scoped_map {
        scoped += &format!("({spelling:?},{flag:?})=>Some({takes_val}),");
    }
    *code += &format!(
        "fn scoped_arity(command:&str,flag:&str)->Option<bool>{{match (command,flag){{{scoped}_=>None}}}}"
    );
    *code += &format!("const VALUED:&str={valued:?};");
    choices
}

pub(super) fn emit(spec: &Registry<'_>, out: &Path) -> io::Result<super::Topics> {
    let mut topics: BTreeMap<_, _> = spec
        .rows("topic")
        .map(|r| (r.words.to_owned(), r.usage.clone()))
        .collect();
    let mut code = String::new();
    let mut pool = Pool::default();
    let mut names: Vec<_> = spec
        .0
        .iter()
        .filter(|r| {
            matches!(r.kind, "action" | "alias") && (r.enabled() || r.feature == "reserved")
        })
        .flat_map(|r| {
            [
                r.words,
                if r.kind == "alias" {
                    &r.payload
                } else {
                    r.target
                },
            ]
        })
        .collect();
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    for name in names {
        pool.span(name)?;
    }
    legacy(spec, &mut pool, &mut code, &mut topics)?;
    let actions: BTreeMap<_, _> = spec
        .rows("action")
        .filter(|r| r.enabled())
        .map(|r| (r.words, r))
        .collect();
    let mut routes = String::new();
    let mut old = String::new();
    let mut paths = BTreeSet::new();
    let mut tree = String::new();
    let mut groups = String::from("Commands:\n");
    for group in spec.rows("group") {
        let mut text = String::new();
        for r in spec
            .rows("action")
            .filter(|r| r.group == group.words && r.enabled())
        {
            let mut path = r.words;
            while paths.insert(path) {
                if let Some((prefix, _)) = path.rsplit_once(' ') {
                    path = prefix;
                } else {
                    break;
                }
            }
            text += &format!("    {:<20} {}\n", r.words, r.summary);
            let _ = action_flags(r, &mut topics);
            let flags_key = if r.flags.is_empty() {
                r.target.split(' ').next().unwrap_or_default().to_owned()
            } else {
                format!("+{}", r.words)
            };
            tree += &format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                r.id,
                r.words,
                r.group,
                r.min_args,
                r.operands,
                r.schema,
                r.mcp,
                r.effect,
                flags_key
            );
            topics.entry(r.words.into()).or_insert_with(|| path_help(r));
        }
        if !text.is_empty() {
            groups += &format!("\n  {}:\n{text}", group.words);
            topics.insert(group.words.into(), text);
        }
    }
    for path in &paths {
        topics.entry((*path).into()).or_insert_with(|| {
            let mut text = format!("Usage: weavon {path} COMMAND\n\n");
            for p in actions
                .keys()
                .filter(|p| p.starts_with(&format!("{path} ")))
            {
                text += &format!("  weavon {p}\n");
            }
            text
        });
    }
    let mut entries = Vec::new();
    for r in spec.rows("action").chain(spec.rows("alias")) {
        let alias = r.kind == "alias";
        let canonical = if alias { r.target } else { r.words };
        let Some(action) = actions.get(canonical) else {
            if !alias && r.feature == "reserved" {
                entries.push((r.words, "", "", r.min_args, false));
            }
            continue;
        };
        let adapter = if alias { r.payload.as_str() } else { r.target };
        let notice = if r.policy == "notice" { canonical } else { "" };
        if alias {
            old += &format!("  {}  ->  {canonical}\n", r.words);
        }
        entries.push((
            r.words,
            adapter,
            notice,
            action.min_args,
            r.policy == "file",
        ));
    }
    entries.sort_by_key(|(name, ..)| (std::cmp::Reverse(name.split(' ').count()), *name));
    if entries.len() > usize::from(u8::MAX) - 1 {
        return Err(invalid("too many routes for a notice index"));
    }
    for &(words, target, notice, min, file) in &entries {
        let policy = if file {
            "RoutePolicy::FILE_FIRST".to_owned()
        } else if notice.is_empty() {
            "RoutePolicy::SILENT".to_owned()
        } else {
            let index = entries
                .iter()
                .position(|entry| entry.0 == notice)
                .and_then(|index| u8::try_from(index).ok())
                .ok_or_else(|| invalid("missing notice target"))?;
            format!("RoutePolicy({index})")
        };
        routes += &format!(
            "Route{{words:{},target:{},min:{min},policy:{policy}}},\n",
            pool.span(words)?,
            pool.span(target)?,
        );
    }
    code += &format!(
        "const WORDS:&str={:?}; const ROUTES:&[Route]=&[{routes}];",
        pool.0
    );
    let choices = options(spec, &actions, &mut code);
    topics.insert("choices".into(), choices);
    topics.insert("old".into(), old);
    topics.insert("tree".into(), tree);
    topics.insert(
        "paths".into(),
        paths.iter().copied().collect::<Vec<_>>().join("\n"),
    );
    topics.insert("all".into(), groups);
    let mut screen = String::new();
    for row in spec.rows("screen") {
        if (row.target.is_empty() || actions.contains_key(row.target))
            && (!row.payload.starts_with("One command") || actions.contains_key("edit cell"))
        {
            screen += &row.payload;
        }
    }
    let dir = out.join("man");
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    manual(&dir, "", &screen)?;
    let mut manuals = String::from("&[");
    for path in &paths {
        manuals += &format!(
            "({path:?},include_str!(concat!(env!(\"OUT_DIR\"),\"/man/weavon-{}.1\"))),",
            path.replace(' ', "-")
        );
        manual(&dir, path, &topics[*path])?;
    }
    manuals.push(']');
    fs::write(out.join("manuals.rs"), manuals)?;
    topics.insert("screen".into(), screen);
    let mut bytes = String::new();
    let mut fast = String::new();
    for (name, value) in topics {
        let pool = if name == "paths"
            || name == "choices"
            || name.starts_with("flags ")
            || name.starts_with("allowed ")
        {
            &mut fast
        } else {
            &mut bytes
        };
        pool.push_str(&name);
        pool.push('\t');
        pool.push_str(&value);
        pool.push('\x0c');
    }
    fs::write(out.join("commands.rs"), code)?;
    Ok(super::Topics {
        complete: fast,
        commands: bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_and_lengths_do_not_truncate() {
        let mut pool = Pool::default();
        assert!(pool.span(&"x".repeat(32)).is_err());
        let mut pool = Pool("a".repeat(2048));
        assert!(pool.span("b").is_err());
    }
}
