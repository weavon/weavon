//! Host-side validation and projections of the command registry.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Error, ErrorKind};
use std::path::Path;

mod generate;

const TABLE: &str = include_str!("cli_spec.tsv");
const HEADER: &str = "kind id parent group words target feature min_args operands flags effect policy json_schema mcp summary usage example payload";

fn invalid(reason: &str) -> Error {
    Error::new(ErrorKind::InvalidData, format!("cli_spec.tsv: {reason}"))
}

#[derive(Debug)]
struct Row<'a> {
    kind: &'a str,
    id: u16,
    group: &'a str,
    parent: &'a str,
    words: &'a str,
    target: &'a str,
    feature: &'a str,
    min_args: u8,
    operands: &'a str,
    flags: &'a str,
    effect: &'a str,
    policy: &'a str,
    schema: &'a str,
    mcp: &'a str,
    summary: &'a str,
    usage: String,
    example: &'a str,
    payload: String,
}

fn valid_schema(schema: &str) -> bool {
    schema.starts_with("weavon.") || schema == "weavon-clause-matrix/1"
}

fn validate_schemas(default_schema: &str, mapping: &str) -> io::Result<()> {
    if mapping.is_empty() {
        return Ok(());
    }
    let mut prev = "";
    let mut has_default = false;
    for entry in mapping.split(' ') {
        let Some((format, schema)) = entry.split_once('=') else {
            return Err(invalid("invalid json_schemas entry"));
        };
        if format.is_empty()
            || !format
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            || format <= prev
            || !valid_schema(schema)
        {
            return Err(invalid("invalid json_schemas mapping"));
        }
        prev = format;
        has_default |= schema == default_schema;
    }
    if !has_default {
        return Err(invalid("json_schema missing from json_schemas"));
    }
    Ok(())
}

fn decode(text: &str) -> io::Result<String> {
    if text.is_empty() {
        return Ok(String::new());
    }
    let value: String = serde_json::from_str(text)?;
    if value.contains(['\0', '\x0c', '\r']) {
        return Err(invalid("invalid control character"));
    }
    Ok(value)
}

impl<'a> Row<'a> {
    fn parse(line: &'a str) -> io::Result<Self> {
        let columns: Vec<_> = line
            .split('\t')
            .map(|v| if v == "-" { "" } else { v })
            .collect();
        let [
            kind,
            id,
            parent,
            group,
            words,
            target,
            feature,
            min_args,
            operands,
            flags,
            effect,
            policy,
            schema,
            mcp,
            summary,
            usage,
            example,
            payload,
        ] = columns[..]
        else {
            return Err(invalid("expected 18 columns"));
        };
        if line.split('\t').any(str::is_empty) || (kind != "screen" && words.is_empty()) {
            return Err(invalid("missing field"));
        }
        if !matches!(
            feature,
            "" | "reserved"
                | "index"
                | "server"
                | "lua"
                | "office-edit"
                | "pdf-edit"
                | "pdf-edit|office-edit"
        ) {
            return Err(invalid("unknown feature"));
        }
        let required: &[&str] = match kind {
            "group" => &[],
            "action" => {
                if !words
                    .split(' ')
                    .all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()))
                    || words.split(' ').count() > 3
                    || words.starts_with("build ")
                    || words.starts_with("index ")
                    || words.rsplit_once(' ').map_or("", |v| v.0) != parent
                    || (feature == "reserved") != target.is_empty()
                    || !matches!(effect, "read" | "write" | "host")
                    || !matches!(
                        mcp,
                        "E_LOCAL_ONLY"
                            | "find"
                            | "inspect"
                            | "read"
                            | "edit"
                            | "convert"
                            | "diff"
                            | "check"
                            | "help"
                    )
                    || (mcp == "E_LOCAL_ONLY") != (policy == "local")
                    || !matches!(policy, "local" | "document")
                    || !valid_schema(schema)
                {
                    return Err(invalid("invalid path, handler or operation"));
                }
                &[group, min_args, summary]
            }
            "alias" if matches!(policy, "file" | "silent" | "notice") && effect == "legacy" => {
                &[target, payload]
            }
            "legacy" if target.bytes().all(|b| b.is_ascii_alphabetic()) => {
                &[target, usage, summary, flags, example]
            }
            "option" if matches!(min_args, "0" | "1") && matches!(policy, "repeat" | "single") => {
                &[parent]
            }
            "topic" => &[usage],
            "redirect" => &[target],
            "screen" => &[payload],
            _ => return Err(invalid("unknown tag or invalid policy")),
        };
        if required.iter().any(|s| s.is_empty()) {
            return Err(invalid("missing required field"));
        }
        let payload = decode(payload)?;
        if kind == "action" {
            validate_schemas(schema, &payload)?;
        }
        Ok(Self {
            kind,
            id: id.parse().map_err(|_| invalid("invalid id"))?,
            parent,
            group,
            words,
            target,
            feature,
            min_args: if min_args.is_empty() {
                0
            } else {
                min_args.parse().map_err(|_| invalid("invalid arity"))?
            },
            operands,
            flags,
            effect,
            policy,
            schema,
            mcp,
            summary,
            usage: decode(usage)?,
            example,
            payload,
        })
    }

    fn enabled(&self) -> bool {
        self.feature.is_empty()
            || self.feature.split('|').any(|f| {
                f != "reserved"
                    && std::env::var_os(format!(
                        "CARGO_FEATURE_{}",
                        f.replace('-', "_").to_ascii_uppercase()
                    ))
                    .is_some()
            })
    }
}

struct Registry<'a>(Vec<Row<'a>>);

impl<'a> Registry<'a> {
    fn rows(&self, kind: &'static str) -> impl Iterator<Item = &Row<'a>> {
        self.0.iter().filter(move |r| r.kind == kind)
    }

    fn parse(text: &'a str) -> io::Result<Self> {
        let mut lines = text.lines();
        if lines.next() != Some(&HEADER.replace(' ', "\t")) {
            return Err(invalid("bad header"));
        }
        let mut ids = BTreeSet::new();
        let mut keys = BTreeSet::new();
        let mut rows = Vec::new();
        for (i, line) in lines.enumerate() {
            let row = Row::parse(line).map_err(|e| invalid(&format!("line {}: {e}", i + 2)))?;
            let key = if row.kind == "alias" {
                "action"
            } else {
                row.kind
            };
            if !ids.insert(row.id)
                || (key != "screen"
                    && !keys.insert((
                        key,
                        if key == "option" { row.parent } else { "" },
                        row.words,
                    )))
            {
                return Err(invalid(&format!("duplicate id or name on line {}", i + 2)));
            }
            rows.push(row);
        }
        let spec = Self(rows);
        let groups: BTreeSet<_> = spec.rows("group").map(|r| r.words).collect();
        let mut parents = BTreeMap::new();
        let mut roots = BTreeSet::new();
        let mut adapters: BTreeSet<_> = spec.rows("legacy").map(|r| r.words).collect();
        adapters.extend([
            "help", "licenses", "version", "selftest", "lua", "verify", "fill",
        ]);
        let known = |name: &str| adapters.contains(name.split(' ').next().unwrap_or_default());
        for row in spec.rows("action") {
            let root = row.words.split(' ').next().unwrap_or_default();
            if !groups.contains(row.group)
                || groups.contains(root)
                || parents
                    .insert(root, row.group)
                    .is_some_and(|g| g != row.group)
                || (!row.target.is_empty() && !known(row.target))
            {
                return Err(invalid(&format!(
                    "invalid group or handler for {}",
                    row.words
                )));
            }
            roots.insert(root);
        }
        let actions: BTreeSet<_> = spec.rows("action").map(|r| r.words).collect();
        if groups.len() != 6 || roots.len() != 31 || actions.len() != 122 {
            return Err(invalid("incomplete command tree"));
        }
        for row in spec.rows("alias") {
            if !actions.contains(row.target)
                || (!known(&row.payload)
                    && !roots.contains(row.payload.split(' ').next().unwrap_or_default()))
            {
                return Err(invalid(&format!("invalid target for {}", row.words)));
            }
        }
        let mut options = BTreeSet::new();
        for row in spec.rows("option") {
            if row.parent != "*" && !actions.contains(row.parent)
                || row
                    .words
                    .split(' ')
                    .any(|flag| !flag.starts_with('-') || !options.insert((row.parent, flag)))
            {
                return Err(invalid("bad option scope or duplicate spelling"));
            }
        }
        let reserved: BTreeSet<_> = spec
            .rows("action")
            .filter(|r| r.feature == "reserved")
            .map(|r| r.words)
            .collect();
        for row in spec.rows("redirect") {
            let mut parts = row.target.split(' ');
            let first = parts.next().unwrap_or_default();
            let second = parts.next();
            let two_word = second.map(|s| format!("{first} {s}"));
            if !roots.contains(first)
                || reserved.contains(first)
                || two_word
                    .as_deref()
                    .is_some_and(|pair| reserved.contains(pair))
            {
                return Err(invalid("unknown or reserved redirect"));
            }
        }
        let mut examples = 0;
        for row in spec.rows("screen") {
            let line = row
                .payload
                .strip_suffix('\n')
                .ok_or_else(|| invalid("screen line needs LF"))?;
            let example = line.starts_with("  weavon ");
            if line.len() > 80
                || !line.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
                || example == row.target.is_empty()
                || example && !actions.contains(row.target)
            {
                return Err(invalid("invalid screen line"));
            }
            examples += usize::from(example);
        }
        if examples != 12 || spec.rows("screen").count() > 23 {
            return Err(invalid("screen budget"));
        }
        Ok(spec)
    }
}

/// Write the feature-independent operation catalogue and common diagnostic text.
pub fn shared() -> io::Result<(String, String)> {
    let spec = Registry::parse(TABLE)?;
    let mut catalog = String::new();
    let mut hints = String::new();
    for r in spec.rows("action") {
        catalog += &format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            r.id, r.words, r.group, r.feature, r.effect, r.policy, r.schema, r.mcp
        );
    }
    for r in spec.rows("redirect") {
        hints += &format!("{}\t{}\n", r.words, r.target);
    }
    Ok((catalog, hints))
}

/// The generated help and completion topic pools for `weavon-cli`.
pub struct Topics {
    /// Completion topics placed first in the compressed bundle for prefix decoding.
    pub complete: String,
    /// Command help, receipts, schemas, and tree metadata topics.
    pub commands: String,
}

/// Generate the enabled CLI projection and the offline manual in the build directory.
pub fn generate(out: &Path) -> io::Result<Topics> {
    generate::emit(&Registry::parse(TABLE)?, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_malformed_registries() -> io::Result<()> {
        Registry::parse(TABLE)?;
        for (before, after) in [
            ("group\t1\t", "unknown\t1\t"),
            ("group\t1\t", "group\t2\t"),
            ("action\t101\t", "action\t65536\t"),
            ("\tindex\t1\tDIR", "\tinvalid\t1\tDIR"),
            ("\tinspect meta\t", "\tinspect-meta\t"),
            ("\tinspect meta\t", "\tinspect tree\t"),
            (
                "\tinspect\treading\tinspect meta\t",
                "\tindex\treading\tindex clean\t",
            ),
            ("\tfind\tgrep\t", "\tfind\tfind\t"),
            ("\tfind\tgrep\t", "\tfind\tghost\t"),
            ("weavon.inspect.config\tinspect", "-\tinspect"),
            ("weavon.inspect.config\tinspect", "weavon.inspect.config\t-"),
            ("\tinspect meta\tinspect --meta", "\tinspect meta\tinvalid"),
            (
                "\tinspect meta\tinspect --meta\t-\t1",
                "\tinspect meta\tinspect --meta\t-\t256",
            ),
            (
                "Give these commands to an AI agent",
                "Give these commands to an AI agent.",
            ),
            (
                "redirect\t552\t-\t-\tunplot\thelp all",
                "redirect\t552\t-\t-\tunplot\textract chart FILE",
            ),
            (
                "\"docx=weavon.edit pdf=weavon.fill\"",
                "\"pdf=weavon.fill docx=weavon.edit\"",
            ),
            (
                "\"docx=weavon.edit pdf=weavon.fill\"",
                "\"docx=weavon.edit\"",
            ),
            (
                "redirect\t553\t-\t-\tagain\thelp all",
                "redirect\t553\t-\t-\tagain\tupdate FILE",
            ),
        ] {
            let bad = TABLE.replacen(before, after, 1);
            assert_ne!(bad, TABLE, "bad fixture {before:?}");
            assert!(Registry::parse(&bad).is_err(), "accepted {after:?}");
        }
        Ok(())
    }
}
