//! Reads the values of the keys of a project file.

use weavon_core::shared::IntoText;
use weavon_core::{Error, did_you_mean};
use weavon_yaml::{Kind, Node, Value};

use crate::lint::RuleLevel;
use crate::{BoxError, WeavonResult as Result};

use super::trust::PdfFallback;
use super::{ConfigOrigin, ExtendedConfig, ResolvedConfig, TargetConfig, known_keys};

#[cold]
#[inline(never)]
/// Finds the line of the first key, value, or tag with a control
/// character, which a message would send to the terminal. A value can hold a
/// tab and a line feed.
pub(super) fn control_character(node: &Node, is_key: bool) -> Option<(usize, char)> {
    let allowed = |c: char| !is_key && matches!(c, '\t' | '\n');
    let found = node
        .tag
        .as_deref()
        .into_iter()
        .chain(node.scalar_text())
        .flat_map(str::chars)
        .find(|&c| c.is_control() && !allowed(c));
    if let Some(c) = found {
        return Some((node.mark.line, c));
    }
    match &node.kind {
        Kind::Scalar { .. } => None,
        Kind::Sequence(items) => items.iter().find_map(|item| control_character(item, false)),
        Kind::Mapping(entries) => entries.iter().find_map(|(key, value)| {
            control_character(key, true).or_else(|| control_character(value, false))
        }),
    }
}

#[cold]
#[inline(never)]
fn at_line(path: &str, node: &Node, text: &str) -> String {
    say!("{}: line {}: {}", path, node.mark.line, text)
}

fn line_error(path: &str, node: &Node, text: &str) -> BoxError {
    Error::Option(at_line(path, node, text).into_text()).into()
}

pub(super) fn type_error(path: &str, key: &str, node: &Node, expected: &str) -> BoxError {
    line_error(
        path,
        node,
        &weavon_ast::join_text!("`", key, "` must be ", expected),
    )
}

fn unknown_key(path: &str, name: &str, key: &str, node: &Node, known: &str) -> String {
    let mut warning = at_line(path, node, &say!("unknown key `{}`", name));
    if let Some(near) = did_you_mean(key, known.split(' ')) {
        warning.push_str(&say!(". Did you mean `{}`?", near));
    }
    warning
}

enum Slot<'a> {
    Text(&'a mut Option<String>),
    CommaList(&'a mut Option<String>),
    Texts(&'a mut Vec<String>),
    Flag(&'a mut Option<bool>),
    Count(&'a mut Option<usize>),
    Stored,
}

impl Slot<'_> {
    fn read(self, path: &str, key: &str, node: &Node) -> Result<()> {
        match self {
            Slot::Text(slot) => *slot = Some(text(path, key, node)?),
            Slot::CommaList(slot) => *slot = Some(texts(path, key, node)?.join(",")),
            Slot::Texts(slot) => *slot = texts(path, key, node)?,
            Slot::Flag(slot) => *slot = Some(flag(path, key, node)?),
            Slot::Count(slot) => *slot = Some(count(path, key, node)?),
            Slot::Stored => {}
        }
        Ok(())
    }
}

fn text(path: &str, key: &str, node: &Node) -> Result<String> {
    node.scalar_text()
        .map(str::to_owned)
        .ok_or_else(|| type_error(path, key, node, "a text value"))
}

fn flag(path: &str, key: &str, node: &Node) -> Result<bool> {
    match node.value() {
        Ok(Value::Bool(value)) => Ok(value),
        _ => Err(type_error(path, key, node, "true or false")),
    }
}

fn count(path: &str, key: &str, node: &Node) -> Result<usize> {
    let value = match node.value() {
        Ok(Value::Integer(value)) => usize::try_from(value).ok(),
        _ => None,
    };
    value.ok_or_else(|| type_error(path, key, node, "a whole number"))
}

/// Returns a text value or the items of a list of text values.
fn texts(path: &str, key: &str, node: &Node) -> Result<Vec<String>> {
    match &node.kind {
        Kind::Sequence(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(text(path, key, item)?);
            }
            Ok(out)
        }
        Kind::Scalar { text: value, .. } if value.is_empty() => Ok(Vec::new()),
        _ => Ok(vec![text(path, key, node)?]),
    }
}

/// Returns the JSON and Lua filter paths of a `filters` value. An entry is
/// a path or a map with `path` and `type`.
fn filter_paths(path: &str, node: &Node) -> Result<(Vec<String>, Vec<String>)> {
    let items = match &node.kind {
        Kind::Sequence(items) => items,
        _ => std::slice::from_ref(node),
    };
    let (mut json, mut lua) = (Vec::new(), Vec::new());
    for item in items {
        let (file, kind) = match &item.kind {
            Kind::Mapping(_) => {
                let file = item.get("path").ok_or_else(|| {
                    type_error(path, "filters", item, "a path or a map with `path`")
                })?;
                let file = text(path, "filters", file)?;
                let kind = item
                    .get("type")
                    .and_then(Node::scalar_text)
                    .map(str::to_owned);
                (file, kind)
            }
            _ => (text(path, "filters", item)?, None),
        };
        let is_lua = match kind.as_deref() {
            Some("lua") => true,
            Some(_) => false,
            None => file.ends_with(".lua"),
        };
        if is_lua {
            lua.push(file);
        } else {
            json.push(file);
        }
    }
    Ok((json, lua))
}

/// Known keys inside a `targets.<format>` mapping.
const TARGET_KEYS: &str = "output-file preset standard css search template reference-doc toc number-sections syntax-definitions";

/// Parses `targets` as either a list (`[pdf, epub, docx, html]`) or a map
/// (`pdf: { preset: book, standard: "a-2u,ua-1" }`).
fn parse_targets(path: &str, node: &Node, warnings: &mut Vec<String>) -> Result<Vec<TargetConfig>> {
    let mut targets = Vec::new();
    let mut add = |key: &str, name: &Node, body: Option<&Node>| {
        let format = text(path, key, name)?;
        targets.push(parse_target_body(path, format, body, warnings)?);
        Ok::<(), BoxError>(())
    };
    match &node.kind {
        Kind::Sequence(items) => {
            for item in items {
                match &item.kind {
                    Kind::Mapping(entries) => match entries.as_slice() {
                        [(name, body)] => add("targets", name, Some(body))?,
                        _ => {
                            let format = item.get("format").ok_or_else(|| {
                                type_error(
                                    path,
                                    "targets",
                                    item,
                                    cold!("a target format name or a map with `format`"),
                                )
                            })?;
                            add("targets.format", format, Some(item))?;
                        }
                    },
                    _ => add("targets", item, None)?,
                }
            }
        }
        Kind::Mapping(entries) => {
            for (name, body) in entries {
                add("targets", name, Some(body))?;
            }
        }
        Kind::Scalar { text: value, .. } if value.trim().is_empty() => {}
        _ => {
            return Err(type_error(
                path,
                "targets",
                node,
                cold!("a list of target names or a mapping"),
            ));
        }
    }
    Ok(targets)
}

fn parse_target_body(
    path: &str,
    format: String,
    body: Option<&Node>,
    warnings: &mut Vec<String>,
) -> Result<TargetConfig> {
    let prefix = weavon_ast::join_text!("targets.", format);
    let mut cfg = TargetConfig {
        format,
        ..TargetConfig::default()
    };
    let Some(node) = body else {
        return Ok(cfg);
    };
    let entries = match &node.kind {
        Kind::Mapping(entries) => entries,
        Kind::Scalar { text: value, .. } if matches!(value.trim(), "" | "null") => {
            return Ok(cfg);
        }
        _ => return Err(type_error(path, &prefix, node, "a mapping")),
    };
    for (name, value) in entries {
        let key = name.scalar_text().unwrap_or_default();
        let full_key = weavon_ast::join_text!(prefix, ".", key);
        let slot = weavon_ast::match_name! { key,
            "format" => Slot::Stored,
            "output-file" => Slot::Text(&mut cfg.output_file),
            "preset" | "pdf-preset" => Slot::Text(&mut cfg.preset),
            "standard" | "pdf-standard" => Slot::CommaList(&mut cfg.standard),
            "css" => Slot::Texts(&mut cfg.css),
            "search" => Slot::Flag(&mut cfg.search),
            "template" => Slot::Text(&mut cfg.template),
            "reference-doc" => Slot::Text(&mut cfg.reference_doc),
            "toc" | "table-of-contents" => Slot::Flag(&mut cfg.toc),
            "number-sections" => Slot::Flag(&mut cfg.number_sections),
            "syntax-definitions" | "syntax_definitions" | "syntax-definition" => {
                Slot::Texts(&mut cfg.syntax_definitions)
            },
            _ => {
                warnings.push(unknown_key(path, &full_key, key, value, TARGET_KEYS));
                Slot::Stored
            }
        };
        slot.read(path, &full_key, value)?;
    }
    Ok(cfg)
}

pub(super) fn apply(
    config: &mut ExtendedConfig,
    key: &str,
    node: &Node,
    origin: &ConfigOrigin,
    path: &str,
) -> Result<()> {
    let base = &mut config.base;
    let (name, slot) = weavon_ast::match_name! { key,
        "pdf-preset" => (key, Slot::Text(&mut config.pdf_preset)),
        "pdf-standard" => (key, Slot::CommaList(&mut config.pdf_standard)),
        "pdf-fallback" => {
            config.pdf_fallback = Some(pdf_fallback(path, key, node)?);
            (key, Slot::Stored)
        },
        "docx-live-fields" => (key, Slot::Flag(&mut config.docx_live_fields)),
        "lint" => {
            config.lint_rules = lint_rules(path, key, node)?;
            (key, Slot::Stored)
        },
        "from" | "reader" => ("from", Slot::Text(&mut base.from)),
        "to" | "writer" => ("to", Slot::Text(&mut base.to)),
        "standalone" => (key, Slot::Flag(&mut base.standalone)),
        "output-file" => (key, Slot::Text(&mut base.output_file)),
        "output-dir" => (key, Slot::Text(&mut base.output_dir)),
        "title" => (key, Slot::Text(&mut base.title)),
        "author" => (key, Slot::Texts(&mut base.author)),
        "input-file" | "input-files" => ("input-files", Slot::Texts(&mut config.input_files)),
        "epub-cover-image" => (key, Slot::Text(&mut config.epub_cover_image)),
        "epub-fonts" | "epub-embed-font" => ("epub-fonts", Slot::Texts(&mut config.epub_fonts)),
        "chapters" => (key, Slot::Texts(&mut base.chapters)),
        "targets" => {
            base.targets = parse_targets(path, node, &mut base.unknown_key_warnings)?;
            (key, Slot::Stored)
        },
        "search" => (key, Slot::Flag(&mut base.search)),
        "citeproc" => (key, Slot::Flag(&mut base.citeproc)),
        "toc" | "table-of-contents" => ("toc", Slot::Flag(&mut base.toc)),
        "number-sections" => (key, Slot::Flag(&mut base.number_sections)),
        "pdf-engine" => (key, Slot::Text(&mut base.pdf_engine)),
        "include-in-header" => (key, Slot::Texts(&mut base.include_in_header)),
        "css" => (key, Slot::Texts(&mut base.css)),
        "template" => (key, Slot::Text(&mut base.template)),
        "syntax-definitions" | "syntax_definitions" | "syntax-definition" => {
            ("syntax-definitions", Slot::Texts(&mut base.syntax_definitions))
        },
        "columns" => (key, Slot::Count(&mut base.columns)),
        "wrap" => (key, Slot::Text(&mut base.wrap)),
        "clean" => (key, Slot::Flag(&mut base.clean)),
        "main-content" => (key, Slot::Flag(&mut base.main_content)),
        "base-url" => (key, Slot::Text(&mut base.base_url)),
        "diagnostics" => (key, Slot::Text(&mut base.diagnostics)),
        "filter-api" => {
            base.filter_api = Some(filter_api(path, key, node)?);
            (key, Slot::Stored)
        },
        "compat" => return Err(line_error(
            path,
            node,
            cold!("`compat` is not permitted in a project file. The program selects the mode before it reads the file, so use --compat or WEAVON_COMPAT."),
        )),
        "jobs" => (key, Slot::Count(&mut base.jobs)),
        "keep-going" => (key, Slot::Flag(&mut base.keep_going)),
        "emit-llms-txt" => (key, Slot::Flag(&mut base.emit_llms_txt)),
        "optimize-assets" | "optimize_assets" => {
            ("optimize-assets", Slot::Flag(&mut base.optimize_assets))
        },
        "max-image-width" | "max_image_width" => {
            base.max_image_width = Some(max_image_width(path, key, node)?);
            ("max-image-width", Slot::Stored)
        },
        "csl" => (key, Slot::Text(&mut base.csl)),
        "reference-doc" => (key, Slot::Text(&mut base.reference_doc)),
        "bibliography" => (key, Slot::Texts(&mut base.bibliography)),
        "filters" => {
            (base.filters, base.lua_filters) = filter_paths(path, node)?;
            base.origins.remove("lua-filters");
            if base.filters.is_empty() && base.lua_filters.is_empty() {
                base.origins.remove(key);
                return Ok(());
            }
            (key, Slot::Stored)
        },
        "lua-filters" => {
            base.lua_filters = texts(path, key, node)?;
            if base.filters.is_empty() {
                base.origins.remove("filters");
            }
            if base.lua_filters.is_empty() {
                base.origins.remove(key);
                return Ok(());
            }
            (key, Slot::Stored)
        },
        "metadata" | "variables" => return apply_text_map(base, key, node, origin, path),
        _ => {
            let keys = known_keys();
            let warning = if key == "profiles" {
                at_line(path, node, "`profiles` has no effect inside a profile. Put it at the top level of weavon.yaml.")
            } else if keys.split(' ').any(|known| known == key) {
                at_line(
                    path,
                    node,
                    &say!("`{}` has no effect in weavon.yaml. Use a defaults file with -d instead.", key),
                )
            } else {
                unknown_key(path, key, key, node, keys)
            };
            base.unknown_key_warnings.push(warning);
            return Ok(());
        }
    };
    slot.read(path, key, node)?;
    set_origin(base, name.to_owned(), origin);
    Ok(())
}

fn set_origin(config: &mut ResolvedConfig, key: String, origin: &ConfigOrigin) {
    config.origins.insert(key, origin.clone());
}

fn lint_rules(path: &str, key: &str, node: &Node) -> Result<Vec<(String, RuleLevel)>> {
    let Kind::Mapping(entries) = &node.kind else {
        return Err(type_error(path, key, node, "a mapping"));
    };
    let mut levels = Vec::new();
    for (name, value) in entries {
        if name.scalar_text() != Some("rules") {
            return Err(type_error(
                path,
                key,
                name,
                cold!("a mapping with the key `rules`"),
            ));
        }
        let Kind::Mapping(rules) = &value.kind else {
            return Err(type_error(path, "lint.rules", value, "a mapping"));
        };
        for (rule, level) in rules {
            let code = rule.scalar_text().unwrap_or_default().to_ascii_uppercase();
            let rule_key = weavon_ast::join_text!("lint.rules.", code);
            if !crate::lint::is_known_rule(&code) {
                return Err(type_error(
                    path,
                    &rule_key,
                    rule,
                    "a rule from W001 to W010",
                ));
            }
            let level = match level.scalar_text() {
                Some("off") => RuleLevel::Off,
                Some("warning") => RuleLevel::Warning,
                Some("error") => RuleLevel::Error,
                _ => return Err(type_error(path, &rule_key, level, "off, warning or error")),
            };
            match levels.iter_mut().find(|(known, _)| *known == code) {
                Some(entry) => entry.1 = level,
                None => levels.push((code, level)),
            }
        }
    }
    Ok(levels)
}

fn value_error(path: &str, key: &str, node: &Node, value: &str, values: &str) -> BoxError {
    line_error(
        path,
        node,
        &say!(
            "unknown `{}` value '{}'. The values are {}.",
            key,
            value,
            values
        ),
    )
}

fn pdf_fallback(path: &str, key: &str, node: &Node) -> Result<PdfFallback> {
    let value = text(path, key, node)?;
    PdfFallback::parse(&value)
        .ok_or_else(|| value_error(path, key, node, &value, "off, fragment and document"))
}

fn filter_api(path: &str, key: &str, node: &Node) -> Result<String> {
    let value = text(path, key, node)?;
    match value.trim() {
        version @ ("1.22" | "1.23" | "1.24") => Ok(version.to_owned()),
        _ => Err(value_error(path, key, node, &value, "1.22, 1.23 and 1.24")),
    }
}

fn max_image_width(path: &str, key: &str, node: &Node) -> Result<u32> {
    let px = count(path, key, node)?;
    u32::try_from(px)
        .ok()
        .filter(|&w| (1..=16_384).contains(&w))
        .ok_or_else(|| type_error(path, key, node, cold!("a whole number between 1 and 16384")))
}

fn apply_text_map(
    config: &mut ResolvedConfig,
    key: &str,
    node: &Node,
    origin: &ConfigOrigin,
    path: &str,
) -> Result<()> {
    let Kind::Mapping(entries) = &node.kind else {
        return Err(type_error(path, key, node, "a mapping"));
    };
    for (name, value) in entries {
        let name = name.scalar_text().unwrap_or_default();
        let entry_key = weavon_ast::join_text!(key, ".", name);
        let value = match &value.kind {
            Kind::Sequence(_) => texts(path, &entry_key, value)?.join(", "),
            _ => text(path, &entry_key, value)?,
        };
        set_origin(config, entry_key, origin);
        let map = if key == "metadata" {
            &mut config.metadata
        } else {
            &mut config.variables
        };
        map.insert(name.to_owned(), value);
    }
    Ok(())
}
