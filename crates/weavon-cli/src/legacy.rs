//! Resolve opt-in Pandoc presets against the whole job before applying any option.
use crate::{
    NativeEnvironment, Result, Settings,
    cli::Environment,
    native::{self, FilterApiVersion},
    opts::{self, Opt},
};
use weavon::{CompatMode, HtmlMathMethod};
use weavon_migrate_rules::{
    Fuel, MAX_BYTES,
    preset::{self, Defaults},
};
use weavon_yaml::{Kind, Node, Style};

pub(super) fn selected(
    program: &str,
    args: &[String],
    variable: Option<&str>,
) -> Option<Result<i32>> {
    if !args
        .iter()
        .take_while(|s| *s != "--")
        .any(|s| s == "--legacy-preset" || s.starts_with("--legacy-preset="))
    {
        return None;
    }
    let mut rest = args.to_vec();
    let mut preset = None;
    let taken = opts::take_options(&mut rest, &mut |arg, words| {
        let value = if arg == "--legacy-preset" {
            words.next().map(String::as_str).unwrap_or_default()
        } else if let Some(value) = arg.strip_prefix("--legacy-preset=") {
            value
        } else {
            return Ok(false);
        };
        if !matches!(value, "2.19" | "3.1") || preset.as_deref().is_some_and(|old| old != value) {
            return Err(opt_err!("Choose one legacy preset, 2.19 or 3.1."));
        }
        preset = Some(value.to_owned());
        Ok(true)
    });
    if let Err(error) = taken {
        return Some(Err(error));
    }
    let pin = preset?;
    Some(convert(program, &rest, variable, &pin))
}

#[inline(never)]
fn convert(program: &str, args: &[String], variable: Option<&str>, pin: &str) -> Result<i32> {
    let (mode, mut rest, explicit) = native::resolve_job_mode(args, variable, program, true)?;
    if mode == CompatMode::Native && explicit {
        return Err(opt_err!("Cannot combine --legacy-preset with native mode."));
    }
    if program != "pandoc" && rest.first().is_some_and(|word| word == "convert") {
        rest.remove(0);
    }
    let mut env = NativeEnvironment {
        legacy: Some(Job {
            collecting: true,
            guards: Defaults::default(),
            files: Vec::new(),
            fuel: Fuel::new(64 << 20, 128 << 20, 64),
        }),
        ..Default::default()
    };
    let mut initial = Settings::default();
    for action in opts::parse(&rest).actions {
        let value = action.value.as_deref().unwrap_or_default();
        match action.opt {
            Opt::Defaults => env.apply_defaults(&mut initial, value)?,
            Opt::DataDir => initial.data_dir = action.value,
            _ => {}
        }
    }
    let Some(job) = env.legacy.as_mut() else {
        return Err(limit());
    };
    job.collecting = false;
    let mut words = vec!["--legacy-preset", pin];
    words.extend(rest.iter().map(String::as_str));
    let plan = job
        .guards
        .resolve(&words, None, &mut job.fuel, &opts::requires_value)
        .map_err(|_| limit())?
        .ok_or_else(limit)?;
    let parsed = opts::parse(&plan.argv);
    crate::check_parsed(&parsed, CompatMode::Pandoc)?;
    let mut base = Settings::default();
    if plan.math_default.is_some() {
        base.html_math_method = HtmlMathMethod::PlainMath;
    }
    if plan.filter_api == preset::FilterApiVersion::V1_22 {
        base.native.filter_api = Some(FilterApiVersion::V1_22);
    }
    let (settings, command) = crate::apply_actions(&parsed, base, &mut env)?;
    if let Some(command) = command {
        crate::run_info(&command, program, &settings)?;
    } else {
        crate::convert::run_once(settings, parsed.positional)?;
    }
    Ok(0)
}

pub(super) struct Job {
    collecting: bool,
    guards: Defaults,
    files: Vec<(String, weavon::revision::Sha256Digest)>,
    fuel: Fuel,
}

fn limit() -> crate::BoxError {
    opt_err!("Cannot plan this legacy job within its input and work limits.")
}

fn set(node: &mut Node, value: &str) {
    node.kind = Kind::Scalar {
        text: value.to_owned(),
        style: Style::Plain,
    };
}

fn plain_node(template: &Node, value: &str) -> Node {
    let mut node = template.clone();
    set(&mut node, value);
    node
}

#[inline(never)]
fn unquote_yaml(value: &str) -> String {
    if let Some(inner) = value.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\'
                && let Some(next) = chars.next()
            {
                out.push(next);
            } else {
                out.push(c);
            }
        }
        return out;
    }
    value.to_owned()
}

impl Job {
    fn rewrite(&mut self, key: &str, value: &str) -> Result<Option<String>> {
        self.guards
            .rewrite(key, value, &mut self.fuel)
            .map_err(|_| limit())
    }

    #[inline(never)]
    pub(super) fn defaults(
        &mut self,
        path: &str,
        bytes: &[u8],
        entries: &mut Vec<(Node, Node)>,
    ) -> Result<bool> {
        if bytes.len() > MAX_BYTES {
            return Err(limit());
        }
        let identity = (path.to_owned(), weavon::revision::Sha256Digest::of(bytes));
        if self.collecting {
            if self.files.len() >= 256 {
                return Err(limit());
            }
            self.files.push(identity);
        } else if !self.files.contains(&identity) {
            return Err(opt_err!(
                "A defaults file changed while planning the conversion."
            ));
        }
        let mut output = Vec::with_capacity(entries.len());
        for (mut key, mut value) in std::mem::take(entries) {
            let name = key.scalar_text().unwrap_or_default().to_owned();
            if name == "filters"
                && let Kind::Sequence(items) = &mut value.kind
            {
                for item in items {
                    if item.get("type").and_then(Node::scalar_text) == Some("citeproc") {
                        if self.collecting {
                            self.guards.observe("citeproc", Some("true"));
                        }
                        continue;
                    }
                    let kind = item.get("type").and_then(Node::scalar_text);
                    let scalar_path = item.scalar_text();
                    let map_path = (kind.is_none()
                        || kind == Some(weavon::FormatId::Json.as_str()))
                    .then(|| item.get("path").and_then(Node::scalar_text))
                    .flatten();
                    let Some(text) = scalar_path.or(map_path) else {
                        continue;
                    };
                    if self.collecting {
                        self.guards.observe("filter", Some(text));
                    } else if self.rewrite("filter", text)?.as_deref() == Some("citeproc") {
                        set(item, "citeproc");
                    }
                }
            } else if let Kind::Sequence(items) = &value.kind {
                if self.collecting {
                    if items.is_empty() {
                        self.guards.observe(&name, None);
                    } else {
                        for item in items {
                            self.guards.observe(&name, item.scalar_text());
                        }
                    }
                } else {
                    let mut target_key: Option<String> = None;
                    let mut all_ok = !items.is_empty();
                    for item in items {
                        let Some(raw) = item.scalar_text() else {
                            all_ok = false;
                            break;
                        };
                        let Some(fix) = self.rewrite(&name, raw)? else {
                            all_ok = false;
                            break;
                        };
                        let Some((k, _)) = fix.split_once(": ") else {
                            all_ok = false;
                            break;
                        };
                        if target_key.as_deref().is_some_and(|prev| prev != k) {
                            all_ok = false;
                            break;
                        }
                        if target_key.is_none() {
                            target_key = Some(k.to_owned());
                        }
                    }
                    if all_ok && let Some(k) = target_key {
                        set(&mut key, &k);
                    }
                }
            } else if self.collecting {
                self.guards.observe(&name, value.scalar_text());
            } else if let Some(raw) = value.scalar_text().map(str::to_owned)
                && let Some(fix) = self.rewrite(&name, &raw)?
            {
                if fix.is_empty() {
                    continue;
                }
                if fix == "embed-resources: true\nstandalone: true" {
                    set(&mut key, "standalone");
                    output.push((key.clone(), value.clone()));
                    set(&mut key, "embed-resources");
                } else if fix.starts_with("math-method:\n  method: ") {
                    let method = plain_node(&value, &name);
                    let url = plain_node(&value, &raw);
                    let k_method = plain_node(&key, "method");
                    let k_url = plain_node(&key, "url");
                    set(&mut key, "math-method");
                    value.kind = Kind::Mapping(vec![(k_method, method), (k_url, url)]);
                } else if let Some((k, v)) = fix.split_once(": ") {
                    set(&mut key, k);
                    set(&mut value, &unquote_yaml(v));
                }
            }
            output.push((key, value));
        }
        *entries = output;
        Ok(self.collecting)
    }
}
