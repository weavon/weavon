use crate::BoxError;
use crate::Result;
use crate::lists::PushAll as _;
use std::collections::BTreeMap;
use std::path::Path;
use weavon::ast::SortCold as _;
use weavon::locator::parse_locator;

use weavon::ast::json::{DEFAULT_MAX_DEPTH, JsonKind, JsonWriter, parse_value};

use crate::subcommands::publish::{Destination, read};

pub(super) const MAX_SPEC_BYTES: usize = 16 << 20;
const FLAGS: [&str; 3] = ["all", "notes", "track-changes"];

enum Field<'a> {
    Text(&'a str),
    Flag(bool),
}

pub(super) struct Job<'a> {
    pub(super) file: String,
    pub(super) checkout: Option<String>,
    pub(super) selection: Option<String>,
    pub(super) quiet: bool,
    pub(super) dry: bool,
    pub(super) require_calculation: bool,
    pub(super) request: Option<&'a str>,
    pub(super) analysis: Option<&'a str>,
    pub(super) answers: BTreeMap<String, String>,
    pub(super) dest: Destination<'a>,
    pub(super) expected: Option<&'a str>,
    pub(super) spec: String,
}

fn usage() -> BoxError {
    crate::opt_err(crate::subcommands::Subcommand::Edit.usage())
}

fn set<'a>(slot: &mut Option<&'a str>, value: &'a str) -> Result<()> {
    match slot.replace(value) {
        None => Ok(()),
        Some(_) => Err(usage()),
    }
}

#[inline(never)]
pub(super) fn parse(args: &[String]) -> Result<Job<'_>> {
    let mut args = args.iter().map(String::as_str);
    let mut positional = Vec::new();
    let mut require_calculation = false;
    let mut fields = Vec::new();
    let (mut quiet, mut dry, mut request, mut analysis, mut choices) =
        (false, false, None, None, None);
    let mut answers = BTreeMap::new();
    let mut answer = |id: &str, candidate: &str| -> Result<()> {
        if id.is_empty()
            || candidate.is_empty()
            || answers
                .insert(id.to_owned(), candidate.to_owned())
                .is_some()
        {
            return Err(opt_err!("Give one candidate per question."));
        }
        Ok(())
    };
    let (mut output, mut expected, mut ops, mut replace) = (None, None, None, false);
    while let Some(arg) = args.next() {
        if arg == "--" {
            positional.push_all(args.by_ref());
            break;
        }
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(key, value)| (key, Some(value)));
        let mut value = || inline.or_else(|| args.next()).ok_or_else(usage);
        match key {
            "-o" | "--output" => set(&mut output, value()?)?,
            "--expect-sha256" => set(&mut expected, value()?)?,
            "--request-id" => set(&mut request, value()?)?,
            "--analysis-id" => set(&mut analysis, value()?)?,
            "--quiet" | "-q" if inline.is_none() => quiet = true,
            "--dry-run" if inline.is_none() => dry = true,
            "--recalculate" if inline.is_none() => require_calculation = true,
            _ if matches!(positional.as_slice(), ["cell", _, _]) && arg.parse::<f64>().is_ok() => {
                positional.push(arg)
            }
            "--choose" => {
                let (id, candidate) = value()?.split_once('=').ok_or_else(usage)?;
                answer(id, candidate)?;
            }
            "--choices" => set(&mut choices, value()?)?,
            "--ops" => set(&mut ops, value()?)?,
            "--in-place" if !replace && inline.is_none() => replace = true,
            "--in-place" => return Err(usage()),
            _ => match key.strip_prefix("--").filter(|name| !name.is_empty()) {
                Some(name) if FLAGS.contains(&name) => {
                    let enabled = inline
                        .unwrap_or("true")
                        .parse::<bool>()
                        .map_err(|_| opt_err!("Use true or false for --{}.", name))?;
                    fields.push((name, Field::Flag(enabled)));
                }
                Some(name) => fields.push((name, Field::Text(value()?))),
                None if arg == "-" && matches!(positional.as_slice(), ["commit", _]) => {
                    positional.push(arg)
                }
                None if arg.starts_with('-') => return Err(usage()),
                None => positional.push(arg),
            },
        }
    }
    if let Some(path) = choices {
        let data = read_spec(path)?;
        let tape = parse_value(&data, DEFAULT_MAX_DEPTH).map_err(|_| usage())?;
        let root = tape.root();
        if !matches!(root.kind(), JsonKind::Object) || root.is_empty() {
            return Err(usage());
        }
        for (id, candidate) in root.entries() {
            answer(id, candidate.as_str().ok_or_else(usage)?)?;
        }
    }
    if let ["cell", file, at, value] = positional.as_slice() {
        fields.push(("at", Field::Text(at)));
        fields.push(("value", Field::Text(value)));
        positional = vec!["set-cell", file];
    } else if let ["cell", file, at] = positional.as_slice()
        && fields
            .iter()
            .any(|(name, value)| *name == "type" && matches!(value, Field::Text("empty")))
    {
        fields.push(("at", Field::Text(at)));
        positional = vec!["set-cell", file];
    } else if let ["cell", file] = positional.as_slice() {
        positional = vec!["set-cell", file];
    }
    let mut selection = None;
    let mut checkout = None;
    if let ["commit", file, view] = positional.as_slice() {
        match fields.as_slice() {
            [] => {}
            [("at", Field::Text(at))] => selection = Some((*at).to_owned()),
            _ => return Err(usage()),
        }
        checkout = Some(read_spec(view)?);
        positional = vec!["commit", file];
    }
    let raw = match (ops, positional.as_slice()) {
        (Some(_), [file]) if fields.is_empty() => *file,
        (None, [_, file]) => *file,
        _ => return Err(usage()),
    };
    let (file, part) = parse_locator(raw, None).map_err(|_| weavon::Error::address(raw, None))?;
    let at = part.map(|part| part.to_string());
    if let Some(at) = &at {
        if ops.is_some() || fields.iter().any(|(name, _)| *name == "at") {
            return Err(usage());
        }
        fields.push(("at", Field::Text(at)));
    }
    let spec = if let Some(view) = &checkout {
        if at.is_some() {
            return Err(usage());
        }
        weavon::shared::sha256_hex(view.as_bytes())
    } else if let Some(source) = ops {
        read_spec(source)?
    } else {
        fields.sort_cold_by_key(|(key, _)| *key);
        fields_json(positional[0], &fields)
    };
    if output == Some("-") || request == Some("") {
        return Err(usage());
    }
    let dest = match (replace, output, expected) {
        (true, None, Some(hash)) => Destination::Replace(hash),
        (true, _, _) => {
            return Err(opt_err!(
                "Use --in-place with --expect-sha256 and without -o."
            ));
        }
        (false, Some(out), _) => Destination::Copy(out.into()),
        (false, None, _) => Destination::Copy(super::default_output(Path::new(&file))),
    };
    Ok(Job {
        checkout,
        selection,
        file,
        dest,
        expected,
        spec,
        quiet,
        dry,
        require_calculation,
        request,
        analysis,
        answers,
    })
}

fn fields_json(op: &str, fields: &[(&str, Field<'_>)]) -> String {
    let typed = fields.iter().any(|(key, _)| *key == "type");
    let number = |key: &str, value: &str| {
        op == "set-cell"
            && key == "value"
            && !typed
            && parse_value(value, DEFAULT_MAX_DEPTH)
                .is_ok_and(|tape| matches!(tape.root().kind(), JsonKind::Number(_)))
    };
    let mut json = JsonWriter::new();
    json.object(|json| {
        json.field_str("op", op);
        for (key, value) in fields {
            match value {
                Field::Text(value) if number(key, value) => json.field_raw(key, value),
                Field::Text(value) => json.field_str(key, value),
                Field::Flag(enabled) => json.field_bool(key, *enabled),
            };
        }
    });
    json.into_string()
}

fn read_spec(source: &str) -> Result<String> {
    let bytes = if source == "-" {
        let mut bytes = Vec::new();
        let mut input = std::io::stdin().lock();
        crate::read_at_most(&mut input, MAX_SPEC_BYTES as u64 + 1, &mut bytes)
            .map_err(|error| crate::io_error("-", "readFile", &error))?;
        if bytes.len() > MAX_SPEC_BYTES {
            return Err(opt_err!("The SPEC is larger than 16 MiB."));
        }
        bytes
    } else {
        read(Path::new(source), MAX_SPEC_BYTES)?
    };
    String::from_utf8(bytes).map_err(|_| opt_err!("The SPEC is not UTF-8 text."))
}
