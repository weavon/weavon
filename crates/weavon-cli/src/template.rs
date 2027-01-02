//! The template of a standalone run and the template variables that come
//! from the command line and the environment. The writer adds the variables
//! that depend on the document and renders the template.

use crate::Result;
use crate::lists::CollectVec as _;
use weavon::ast::slicing::SliceExt as _;
use weavon::ast::{Block, Inline, MetaValue, Pandoc, Text};
use weavon::shared::IntoText;
use weavon::{Context, Error, FormatId, LogMessage};
use weavon_templates::{CompileError, Context as Variables, Template, Val};

use std::collections::VecDeque;

use crate::convert::{check_utf8, data_path, resource_candidates};
use crate::settings::{Settings, VarJson, VarValue};

/// The version that `pandoc-version` gives.
const PANDOC_VERSION: &str = weavon::PANDOC_VERSION;

/// Where the text of a template comes from. Partials of a template file are
/// first searched next to the file; partials of a default template only in
/// the data folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateText {
    /// The path that error messages name and that partial paths start from.
    pub path: String,
    /// The text, without a byte order mark and carriage returns.
    pub text: String,
    /// True for a file that `--template` names.
    pub is_file: bool,
}

/// Where a run reads a template and its partials. Pandoc reads them with
/// full file access, so `--sandbox` limits these reads only with
/// `current_folder_only`.
#[derive(Debug, Clone, Copy)]
pub struct TemplateFiles<'a> {
    /// True with `--sandbox`: the reads go past the host of the sandbox.
    pub native: bool,
    /// Read a file only from the current folder.
    pub current_folder_only: bool,
    /// The user data folder.
    pub data_dir: &'a str,
    /// The resource path, for a template file and its partials.
    pub resource_path: &'a VecDeque<String>,
    /// The record of the files that `--depfile` names.
    pub depfile: Option<&'a crate::convert::Depfile>,
}

impl<'a> TemplateFiles<'a> {
    /// Returns where the run of `settings` reads templates.
    pub fn new(settings: &'a Settings, data_dir: &'a str) -> Self {
        TemplateFiles {
            native: settings.sandbox,
            current_folder_only: settings.native.current_folder_only,
            data_dir,
            resource_path: &settings.resource_path,
            depfile: settings.native.depfile.as_ref(),
        }
    }

    /// Reads a template file or a partial.
    pub fn read(&self, path: &str, context: &mut Context) -> std::io::Result<Vec<u8>> {
        let max_bytes = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
        if self.current_folder_only {
            crate::convert::read_outside_as_missing(path, max_bytes)
        } else if self.native {
            let bytes = if context.compat_mode().is_compat() {
                weavon::Host::read_file_limited(&mut weavon::NativeHost, path, max_bytes)?
            } else {
                weavon::read_regular_nofollow_file(std::path::Path::new(path), Some(max_bytes))
                    .map_err(|error| {
                        if error.kind() == std::io::ErrorKind::PermissionDenied
                            && error.raw_os_error().is_none()
                        {
                            std::io::Error::new(std::io::ErrorKind::InvalidInput, error)
                        } else {
                            error
                        }
                    })?
            };
            if let Some(depfile) = self.depfile {
                depfile.record(path);
            }
            Ok(bytes)
        } else {
            context.host().read_file_limited(path, max_bytes)
        }
    }

    #[inline(never)]
    fn read_confined(
        &self,
        root_dir: &std::path::Path,
        candidate: &str,
        context: &mut Context,
    ) -> std::io::Result<Vec<u8>> {
        let max_bytes = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
        if self.current_folder_only {
            return crate::convert::read_outside_as_missing(candidate, max_bytes);
        }
        let root_str = root_dir.to_string_lossy();
        let use_pinned = self.native || context.host().canonical_path(&root_str).is_ok();
        if !use_pinned {
            return context.host().read_file_limited(candidate, max_bytes);
        }
        let root = weavon::PinnedRoot::new(root_dir)?;
        let path = std::path::Path::new(candidate);
        let Some(name) = path.file_name() else {
            return Err(std::io::ErrorKind::NotFound.into());
        };
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => std::path::Path::new("."),
        };
        let canon_parent = std::fs::canonicalize(parent)?;
        let folder = root.open_folder(&canon_parent)?;
        let bytes = folder.read_file(name, max_bytes)?;
        if let Some(depfile) = self.depfile {
            depfile.record(candidate);
        }
        Ok(bytes)
    }
}

/// Returns the format whose built-in default template applies when `format`
/// runs in standalone mode without an explicit `--template`. Native Markdown
/// dialects reuse the CommonMark default template so `-s` renders front matter
/// and body while an explicit zero-byte `--template` still renders empty output.
pub(crate) fn default_template_format(format: &str) -> &str {
    match FormatId::from_name(format) {
        Some(
            FormatId::LlmMarkdown
            | FormatId::DocusaurusMdx
            | FormatId::MkdocsMd
            | FormatId::HugoMd
            | FormatId::StarlightMd
            | FormatId::MystMd,
        ) => "commonmark",
        _ => format,
    }
}

pub(crate) fn bundled_template(name: &str, format: &str, native: bool) -> Option<String> {
    let bytes = weavon_data::data_file(name)?;
    let source = String::from_utf8_lossy(bytes);
    if native && FormatId::from_name(format) == Some(FormatId::Latex) {
        return Some(source.replacen(
            "\\maketitle\n$if(abstract)$\n\\begin{abstract}\n$abstract$\n\\end{abstract}\n$endif$\n$endif$",
            "\\maketitle\n$endif$\n$if(abstract)$\n\\begin{abstract}\n$abstract$\n\\end{abstract}\n$endif$",
            1,
        ));
    }
    Some(source.into_owned())
}

fn template_dirs<'a>(user: &'a str, extra: &'a [Text]) -> impl Iterator<Item = &'a str> {
    (user != crate::NO_FOLDER)
        .then_some(user)
        .into_iter()
        .chain(extra.iter().map(Text::as_str))
}

/// Returns the default template of an output format: the file of the user
/// data folder, else the template of `weavon-data`. A format without a
/// default template (`json`, `native`) gives an empty template. A file of
/// the user data folder that is not UTF-8 is an error; a missing file or a
/// folder gives the template of `weavon-data`.
pub fn default_template(
    format: &str,
    files: &TemplateFiles,
    context: &mut Context,
) -> weavon::Result<TemplateText> {
    let template_format = default_template_format(format);
    let name = crate::info::template_name(template_format);
    // Pandoc names the template by the output format for partial paths and
    // syntax errors: `-t html` reads `default.html5` as `default.html`.
    let path = weavon_data::concat2("templates/default.", format);
    // Pandoc does not look in the user data folder for a format that has no
    // default template.
    if weavon_data::default_template(template_format).is_none() {
        return Ok(TemplateText {
            path,
            text: String::new(),
            is_file: false,
        });
    }
    let extra_dirs = context.state.data_dirs.clone();
    let mut text = None;
    for dir in template_dirs(files.data_dir, &extra_dirs) {
        let candidate = crate::convert::data_path(dir, &name);
        let read = if files.native && context.compat_mode().is_native() {
            files.read_confined(
                &std::path::Path::new(dir).join("templates"),
                &candidate,
                context,
            )
        } else {
            files.read(&candidate, context)
        };
        if let Ok(bytes) = read {
            crate::convert::check_utf8(&name, &bytes)?;
            text =
                Some(String::from_utf8_lossy(&crate::convert::clean_template(bytes)).into_owned());
            break;
        }
    }
    let text = text.unwrap_or_else(|| {
        bundled_template(&name, template_format, context.compat_mode().is_native())
            .unwrap_or_default()
    });
    Ok(TemplateText {
        path,
        text,
        is_file: false,
    })
}

/// Static references to top-level HTML metadata variables in a compiled
/// template and its partials.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TemplateRefs {
    /// True when the template or any partial references top-level `lang`.
    pub lang: bool,
    /// True when the template or any partial references top-level `pagetitle`.
    pub pagetitle: bool,
}

/// Scans template source text for top-level references to `lang` and
/// `pagetitle`, skipping `$--` comments, escaped `$$`, and dotted paths like
/// `$lang.foo$`.
fn scan_template_refs(source: &str, refs: &mut TemplateRefs) {
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'$' {
            i += 1;
            continue;
        }
        let next = i + 1;
        if next >= bytes.len() {
            break;
        }
        if bytes[next] == b'$' {
            i += 2;
            continue;
        }
        if bytes.get(next..next + 2) == Some(b"--") {
            i = match source.at(next + 2..).find('\n') {
                Some(offset) => next + 2 + offset + 1,
                None => bytes.len(),
            };
            continue;
        }
        let (directive, after) = if bytes[next] == b'{' {
            let rest = source.at(next + 1..);
            match rest.find('}') {
                Some(offset) => (rest.at(..offset), next + 1 + offset + 1),
                None => {
                    i = next;
                    continue;
                }
            }
        } else if bytes[next].is_ascii_alphabetic() || matches!(bytes[next], b' ' | b'\t') {
            // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> permits white space inside the delimiters, as in
            // `$ pagetitle $`.
            let rest = source.at(next..);
            let first = rest.trim_start_matches([' ', '\t']);
            if !first.starts_with(|c: char| c.is_ascii_alphabetic()) {
                i = next;
                continue;
            }
            let line_end = rest.find('\n').unwrap_or(rest.len());
            match rest.at(..line_end).find('$') {
                Some(offset) => (rest.at(..offset), next + offset + 1),
                None => {
                    i = next;
                    continue;
                }
            }
        } else {
            i = next;
            continue;
        };
        record_directive_ref(directive.trim(), refs);
        i = after;
    }
}

fn record_directive_ref(directive: &str, refs: &mut TemplateRefs) {
    let expr = if let Some(inner) = directive
        .strip_prefix("if(")
        .or_else(|| directive.strip_prefix("elseif("))
        .or_else(|| directive.strip_prefix("for("))
    {
        inner.strip_suffix(')').unwrap_or(inner).trim()
    } else if directive.contains('(') {
        // Partial call `$partial()$` or applied partial `$var:partial()$`.
        match directive.split_once(':') {
            Some((var, _)) => var.trim(),
            None => return,
        }
    } else {
        directive
            .split(['/', '['])
            .next()
            .unwrap_or(directive)
            .trim()
    };
    match expr {
        "lang" => refs.lang = true,
        "pagetitle" => refs.pagetitle = true,
        _ => {}
    }
}

/// Compiles a template. A partial `$name()$` of a template file is read in
/// the folders of the resource path, then as `templates/FILE` of the user
/// data folder, then from `weavon-data`; a partial of a default template only
/// in the last two. A partial that is not UTF-8 is an error that names the
/// partial path.
pub fn compile(
    template: &TemplateText,
    files: &TemplateFiles,
    context: &mut Context,
) -> weavon::Result<Template> {
    Ok(compile_with_refs(template, files, context).map(|(compiled, _)| compiled)?)
}

#[inline(never)]
fn try_read_partial(
    path: &str,
    candidate: &str,
    root: Option<&std::path::Path>,
    is_local: bool,
    files: &TemplateFiles,
    context: &mut Context,
    refs: &mut TemplateRefs,
) -> Result<Option<String>> {
    let read = match root {
        Some(root_dir) => files.read_confined(root_dir, candidate, context),
        None => files.read(candidate, context),
    };
    match read {
        Ok(bytes) => {
            if is_local {
                context.report(LogMessage::LoadedResource(
                    path.into_text(),
                    candidate.into_text(),
                ));
            }
            crate::convert::check_utf8(path, &bytes)?;
            let partial =
                String::from_utf8_lossy(&crate::convert::clean_template(bytes)).into_owned();
            scan_template_refs(&partial, refs);
            Ok(Some(partial))
        }
        Err(error) if is_local => {
            unreadable_absolute_path(path, candidate, &error)?;
            Ok(None)
        }
        Err(_) => Ok(None),
    }
}

#[inline(never)]
fn load_partial_file(
    path: &str,
    template: &TemplateText,
    files: &TemplateFiles,
    context: &mut Context,
    refs: &mut TemplateRefs,
) -> Result<String> {
    let is_native_mode = context.compat_mode().is_native();
    let extra_dirs = context.state.data_dirs.clone();
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let data_path = weavon_data::concat2("templates/", file);
    if template.is_file {
        if is_native_mode {
            let tpl = std::path::Path::new(&template.path);
            let tpl_dir = tpl.parent().filter(|p| !p.as_os_str().is_empty());
            if tpl.is_absolute() {
                let root = tpl_dir.unwrap_or_else(|| std::path::Path::new("/"));
                if let Some(partial) =
                    try_read_partial(path, path, Some(root), true, files, context, refs)?
                {
                    return Ok(partial);
                }
            } else {
                for rp in files.resource_path {
                    let root_buf;
                    let root = match (rp.as_str(), tpl_dir) {
                        ("." | "", Some(dir)) => dir,
                        ("." | "", None) => std::path::Path::new("."),
                        (base, Some(dir)) => {
                            root_buf = std::path::Path::new(base).join(dir);
                            &root_buf
                        }
                        (base, None) => std::path::Path::new(base),
                    };
                    let candidate_buf;
                    let candidate = if rp == "." || rp.is_empty() {
                        path
                    } else {
                        candidate_buf = crate::convert::data_path(rp, path);
                        &candidate_buf
                    };
                    if let Some(partial) =
                        try_read_partial(path, candidate, Some(root), true, files, context, refs)?
                    {
                        return Ok(partial);
                    }
                }
            }
        } else {
            for candidate in crate::convert::resource_candidates(path, files.resource_path) {
                if let Some(partial) =
                    try_read_partial(path, &candidate, None, true, files, context, refs)?
                {
                    return Ok(partial);
                }
            }
        }
    }
    for dir in template_dirs(files.data_dir, &extra_dirs) {
        let candidate = crate::convert::data_path(dir, &data_path);
        let root_buf;
        let root = if is_native_mode {
            root_buf = std::path::Path::new(dir).join("templates");
            Some(root_buf.as_path())
        } else {
            None
        };
        if let Some(partial) =
            try_read_partial(path, &candidate, root, false, files, context, refs)?
        {
            return Ok(partial);
        }
    }
    let partial = weavon_data::data_file(&data_path)
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .ok_or_else(|| Error::CouldNotFindDataFile(data_path.into_text()))?;
    scan_template_refs(&partial, refs);
    Ok(partial)
}

/// Compiles a template and collects static `lang` / `pagetitle` references
/// across the template and its loaded partials.
pub(crate) fn compile_with_refs(
    template: &TemplateText,
    files: &TemplateFiles,
    context: &mut Context,
) -> Result<(Template, TemplateRefs)> {
    let max_depth = context.limits.max_nesting_depth;
    let is_native_mode = context.compat_mode().is_native();
    let mut refs = TemplateRefs::default();
    scan_template_refs(&template.text, &mut refs);
    let mut load = |path: &str| load_partial_file(path, template, files, context, &mut refs);
    let compiled = if is_native_mode {
        Template::compile(&template.path, &template.text, max_depth, &mut load)
    } else {
        Template::compile_compat(&template.path, &template.text, max_depth, &mut load)
    }
    .map_err(|error| match error {
        CompileError::Syntax(text) => {
            Error::Template(weavon_data::concat3("'", &text, "'").into_text())
        }
        CompileError::Partial(error) => error.into(),
        CompileError::TooDeep => Error::Template(
            say!("'{}': the template is nested too deeply", (template.path)).into_text(),
        ),
    })?;
    Ok((compiled, refs))
}

/// Pandoc reads an absolute template name or partial name at once, so a
/// file that exists and cannot be read (a folder) is an error. For a
/// relative name, a file of the resource path that cannot be read sends the
/// search on, also when the folder of the resource path is absolute.
pub fn unreadable_absolute_path(
    name: &str,
    path: &str,
    error: &std::io::Error,
) -> weavon::Result<()> {
    if std::path::Path::new(name).has_root() && error.kind() != std::io::ErrorKind::NotFound {
        return Err(crate::io_error(path, "withBinaryFile", error).into());
    }
    Ok(())
}

/// The include files of a run, as text, in the order of the command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Includes {
    /// `--include-in-header`.
    pub header: Vec<String>,
    /// `--include-before-body`.
    pub before: Vec<String>,
    /// `--include-after-body`.
    pub after: Vec<String>,
}

/// Builds the template variables of the command line and the environment.
///
/// `-V` adds a value to the earlier values of the same name; `--variable-json`
/// and the `variables` key of a defaults file replace them. The options
/// `--css` and the include files add their values after the `-V` values.
/// `--epub-cover-image` and `--title-prefix` apply only when no variable of
/// that name is set.
/// `sourcefile` adds each input file; `outputfile`, `curdir` and
/// `pandoc-version` apply only when no `-V` sets them. A JSON value with
/// more than `max_depth` levels is an error.
pub fn variables(
    settings: &Settings,
    inputs: &[String],
    includes: &Includes,
    curdir: &str,
    max_depth: usize,
) -> weavon::Result<Variables> {
    let mut vars = Variables::new();
    for (name, value) in &settings.variables {
        match value {
            VarValue::Text(text) => add(&mut vars, name, Val::text(text.as_str())),
            VarValue::Json(json) => {
                let value = json_val(json, max_depth).ok_or_else(|| {
                    app_err!(
                        "The value of the template variable '{}' has more than {} levels.",
                        display: name,
                        max_depth
                    )
                })?;
                vars.insert(name.as_str(), value);
            }
        }
    }
    for (name, option) in [
        ("epub-cover-image", &settings.epub_cover_image),
        ("title-prefix", &settings.title_prefix),
    ] {
        if let Some(value) = option
            && vars.get(name).is_none()
        {
            vars.insert(name, Val::text(value.as_str()));
        }
    }
    let lists: [(&str, &Vec<String>); 4] = [
        ("css", &settings.css),
        ("header-includes", &includes.header),
        ("include-before", &includes.before),
        ("include-after", &includes.after),
    ];
    for (name, values) in lists {
        for value in values {
            add(&mut vars, name, Val::text(value.as_str()));
        }
    }
    let sources: Vec<&str> = if inputs.is_empty() {
        vec!["-"]
    } else {
        inputs.iter().map(String::as_str).collect_vec()
    };
    // `sourcefile` is a list, also for one input (oracle matrix of the Lua
    // writer options).
    if vars.get("sourcefile").is_none() {
        vars.insert(
            "sourcefile",
            Val::List(sources.into_iter().map(Val::text).collect_vec()),
        );
    } else {
        for source in sources {
            add(&mut vars, "sourcefile", Val::text(source));
        }
    }
    let output = settings.output_file.as_deref().unwrap_or("-");
    for (name, value) in [
        ("outputfile", output),
        ("curdir", curdir),
        ("pandoc-version", PANDOC_VERSION),
    ] {
        if vars.get(name).is_none() {
            vars.insert(name, Val::text(value));
        }
    }
    Ok(vars)
}

/// Adds a value to a variable: the first value stays a single value, more
/// values make a list.
fn add(vars: &mut Variables, name: &str, value: Val) {
    let new = match vars.0.remove(name) {
        None => value,
        Some(Val::List(mut items)) => {
            items.push(value);
            Val::List(items)
        }
        Some(old) => Val::List(vec![old, value]),
    };
    vars.insert(name, new);
}

/// Converts a JSON value of `--variable-json` or a defaults file, or gives
/// `None` for a value with more than `depth` levels of lists and maps.
fn json_val(json: &VarJson, depth: usize) -> Option<Val> {
    Some(match json {
        VarJson::Null => Val::Null,
        VarJson::Bool(b) => Val::Bool(*b),
        VarJson::Number(n) => Val::text(number_display(n).unwrap_or_else(|| n.clone())),
        VarJson::String(s) => Val::text(s.as_str()),
        VarJson::Array(items) => {
            let depth = depth.checked_sub(1)?;
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_val(item, depth)?);
            }
            Val::List(out)
        }
        VarJson::Object(map) => {
            let depth = depth.checked_sub(1)?;
            let mut vars = Variables::new();
            for (key, value) in map {
                vars.insert(key.as_str(), json_val(value, depth)?);
            }
            Val::Map(vars)
        }
    })
}

/// The most zeros that an integral number gets in its text. A larger one
/// takes the floating-point form.
const MAX_ZEROS: i64 = 100_000;

/// The text of a template variable for the decimal number `token`, as
/// Pandoc gives it: an exact integer gives all its digits
/// (`1e22`, `2.0`, `9007199254740993.0`), and another number gives the text
/// of the nearest `f64` in the Haskell form (`1.5`, `1.0e-6`, `1.23456785e7`).
/// `None` for a token that is not a number.
pub fn number_display(token: &str) -> Option<String> {
    let (negative, unsigned) = match token.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, token.strip_prefix('+').unwrap_or(token)),
    };
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => (
            unsigned.at(..at),
            unsigned.at(at + 1..).parse::<i64>().ok()?,
        ),
        None => (unsigned, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = weavon_data::concat2(whole, fraction);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let length = i64::try_from(digits.len()).ok()?;
    let point = i64::try_from(whole.len()).ok()?.saturating_add(exponent);
    let after_point = usize::try_from(point.clamp(0, length)).ok()?;
    if digits.at(after_point..).bytes().all(|b| b == b'0')
        && point.saturating_sub(length) <= MAX_ZEROS
    {
        let zeros = usize::try_from(point.saturating_sub(length).max(0)).ok()?;
        let integer = weavon::ast::join_text!(&digits[..after_point], "0".repeat(zeros));
        let integer = integer.trim_start_matches('0');
        return Some(match (integer.is_empty(), negative) {
            (true, _) => "0".to_owned(),
            (false, true) => weavon_data::concat2("-", integer),
            (false, false) => integer.to_owned(),
        });
    }
    let value: f64 = token.parse().ok()?;
    Some(haskell_double(value))
}

/// The text of `show` of a Haskell `Double`: the shortest digits, in fixed
/// form from 0.1 to 10^7 and in exponent form otherwise.
fn haskell_double(value: f64) -> String {
    let sign = if value < 0.0 { "-" } else { "" };
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i64 = exponent.parse().unwrap_or(0);
    let digits = mantissa.replace('.', "");
    let (first, rest) = digits.split_at(1.min(digits.len()));
    let rest = if rest.is_empty() { "0" } else { rest };
    if !(0.1..1e7).contains(&value.abs()) {
        return format!("{sign}{first}.{rest}e{exponent}");
    }
    if exponent < 0 {
        return weavon_data::concat3(sign, "0.", &digits);
    }
    let whole = usize::try_from(exponent).unwrap_or(0) + 1;
    let padded = format!("{digits:0<whole$}");
    let (integer, fraction) = padded.split_at(whole);
    let fraction = if fraction.is_empty() { "0" } else { fraction };
    weavon_data::concat4(sign, integer, ".", fraction)
}

/// Replaces each number of the JSON text `text` with a string that holds its
/// [`number_display`] text, so that no digit is lost to `f64`. A template
/// variable shows a number and a string in the same way.
pub fn exact_numbers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    let mut in_string = false;
    while let Some((start, c)) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => {
                    if let Some((_, escaped)) = chars.next() {
                        out.push(escaped);
                    }
                }
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
            continue;
        }
        if c == '-' || c.is_ascii_digit() {
            let mut end = start + c.len_utf8();
            while let Some(&(at, next)) = chars.peek() {
                if !(next.is_ascii_digit() || matches!(next, '.' | 'e' | 'E' | '+' | '-')) {
                    break;
                }
                end = at + next.len_utf8();
                chars.next();
            }
            let token = &text[start..end];
            match number_display(token) {
                Some(display) => {
                    out.push('"');
                    out.push_str(&display);
                    out.push('"');
                }
                None => out.push_str(token),
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Reports `NoLangSpecified` for an HTML format when the compiled template
/// references `lang` and neither variables nor metadata supply a text value
/// (I-CLI-35). Must run before [`page_title_fallback`] to match Pandoc's
/// verbose log order.
pub(crate) fn warn_missing_lang(vars: &Variables, doc: &Pandoc, context: &mut Context) {
    let has_lang = match vars.get("lang") {
        Some(Val::Simple(_)) => true,
        Some(_) => false,
        None => matches!(
            doc.meta.0.get("lang"),
            Some(MetaValue::MetaString(_) | MetaValue::MetaInlines(_) | MetaValue::MetaBlocks(_))
        ),
    };
    if !has_lang {
        context.report(LogMessage::NoLangSpecified);
    }
}

/// Sets `pagetitle` for an HTML format when the page has no usable title,
/// from the first `sourcefile` without folder and extension.
///
/// The page title is the variable `pagetitle`, else the metadata field
/// `pagetitle`, else the plain text of the metadata field `title`. Usable
/// values follow Pandoc's rule: a list (a repeated `-V`), a Boolean value and
/// a map are never usable; a variable needs text; the `pagetitle` field needs
/// more than white space; the `title` field needs plain text with more than
/// line breaks.
pub fn page_title_fallback(vars: &mut Variables, doc: &Pandoc, context: &mut Context) {
    let usable = match (vars.get("pagetitle"), doc.meta.0.get("pagetitle")) {
        (Some(variable), _) => matches!(variable, Val::Simple(_)) && !val_text(variable).is_empty(),
        (None, Some(field)) => renders_text(field),
        (None, None) => doc.meta.0.get("title").is_some_and(|title| {
            matches!(
                title,
                MetaValue::MetaString(_) | MetaValue::MetaInlines(_) | MetaValue::MetaBlocks(_)
            ) && !weavon::shared::stringify_meta(title)
                .trim_matches('\n')
                .is_empty()
        }),
    };
    if usable {
        return;
    }
    let first = match vars.get("sourcefile") {
        Some(Val::List(items)) => items.first().cloned(),
        other => other.cloned(),
    };
    let source = first.map(|v| val_text(&v)).unwrap_or_default();
    let fallback = base_name(&source);
    context.report(LogMessage::NoTitleElement(fallback.as_str().into_text()));
    vars.insert("pagetitle", Val::text(fallback));
}

/// Returns true when the HTML form of a metadata value has more than white
/// space: an empty `Str`, a space and a soft line break give none.
fn renders_text(value: &MetaValue) -> bool {
    let inline_text = |inlines: &[Inline]| {
        inlines.iter().any(|inline| {
            !matches!(inline, Inline::Space | Inline::SoftBreak)
                && !matches!(inline, Inline::Str(text) if text.is_empty())
        })
    };
    match value {
        MetaValue::MetaString(text) => !text.trim().is_empty(),
        MetaValue::MetaInlines(inlines) => inline_text(inlines),
        MetaValue::MetaBlocks(blocks) => blocks.iter().any(|block| match block {
            Block::Plain(inlines) | Block::Para(inlines) => inline_text(inlines),
            _ => true,
        }),
        MetaValue::MetaBool(_) | MetaValue::MetaMap(_) | MetaValue::MetaList(_) => false,
    }
}

fn val_text(val: &Val) -> String {
    match val {
        Val::Simple(doc) => doc.render(None),
        _ => String::new(),
    }
}

/// The file name of a path without its extension, as Haskell's `takeBaseName`.
fn base_name(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rfind('.')
        .map_or(file, |index| file.at(..index))
        .to_owned()
}

/// Removes the byte order mark and each carriage return of a template, as
/// Pandoc does for a template and for each partial.
pub fn clean_template(mut bytes: Vec<u8>) -> Vec<u8> {
    if bytes.starts_with(b"\xef\xbb\xbf") {
        bytes.drain(..3);
    }
    bytes.retain(|&byte| byte != b'\r');
    bytes
}

/// Finds and compiles a template as Pandoc does: the first of the template
/// candidates that can be read. For a NAME without an extension, a file
/// that cannot be read, is not UTF-8 or does not compile sends the search
/// on to NAME.FORMAT.
pub(crate) fn find_template(
    name: &str,
    format: &str,
    files: &TemplateFiles,
    context: &mut Context,
) -> Result<(weavon_templates::Template, TemplateRefs)> {
    let mode = context.compat_mode();
    let names = template_names(name, format);
    // The first file of a name that can be read is the one attempt for that
    // name: when the attempt fails, the search goes on with the next name,
    // not with the next file of the same name.
    for tried in &names {
        let resource = crate::convert::resource_name(tried, mode)?;
        for candidate in &candidates_of_name(
            tried,
            &resource,
            files.data_dir,
            &context.state.data_dirs,
            files.resource_path,
        ) {
            let attempt = match files.read(&candidate.path, context) {
                Ok(bytes) => compile_template_file(candidate, bytes, files, context),
                Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => {
                    return Err(crate::io_error(&candidate.path, "withBinaryFile", &error));
                }
                Err(_) if candidate.in_data_dir => continue,
                Err(error) => match crate::template::unreadable_absolute_path(
                    &candidate.name,
                    &candidate.path,
                    &error,
                ) {
                    Ok(()) => continue,
                    Err(error) => Err(error.into()),
                },
            };
            match attempt {
                Ok(found) => return Ok(found),
                Err(_) if tried == name && names.len() > 1 => break,
                Err(error) => return Err(error),
            }
        }
    }
    let last = names.last().map_or(name, String::as_str);
    Err(Error::CouldNotFindDataFile(
        weavon_data::concat2("templates/", file_name(last)).into_text(),
    )
    .into())
}

/// Decodes and compiles the template file that the search found. Error
/// messages and partial paths use the template name, not the path of the
/// file. A template of the user data directory gives no log record.
fn compile_template_file(
    candidate: &TemplateCandidate,
    bytes: Vec<u8>,
    files: &TemplateFiles,
    context: &mut Context,
) -> Result<(weavon_templates::Template, TemplateRefs)> {
    if !candidate.in_data_dir {
        context.report(LogMessage::LoadedResource(
            candidate.name.as_str().into_text(),
            candidate.path.as_str().into_text(),
        ));
    }
    check_utf8(&candidate.name, &bytes)?;
    let text = TemplateText {
        path: candidate.name.clone(),
        text: String::from_utf8_lossy(&clean_template(bytes)).into_owned(),
        is_file: true,
    };
    crate::template::compile_with_refs(&text, files, context)
}

/// Returns the part of a path after the last `/`.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Returns true when the file name of a path has an extension as Haskell
/// defines it: a `.` at each place of the file name, also the first place.
/// So `.layout` and `tpl.` have an extension, and Pandoc adds no format to them.
fn has_extension(path: &str) -> bool {
    file_name(path).contains('.')
}

/// One file that the template search tries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateCandidate {
    /// The template name that Pandoc reports: NAME or NAME.FORMAT.
    pub name: String,
    /// The file.
    pub path: String,
    /// True for a file of the user data directory.
    pub in_data_dir: bool,
}

fn template_names(name: &str, format: &str) -> Vec<String> {
    let mut names = vec![name.to_owned()];
    if !has_extension(name) {
        names.push(weavon_data::concat3(name, ".", format));
    }
    names
}

/// The files for one template name. `resource` is the name in the resource
/// path, which can be a decoded form of `name`.
fn candidates_of_name(
    name: &str,
    resource: &str,
    data_dir: &str,
    extra_data_dirs: &[Text],
    resource_path: &VecDeque<String>,
) -> Vec<TemplateCandidate> {
    let mut candidates = Vec::new();
    for path in resource_candidates(resource, resource_path) {
        candidates.push(TemplateCandidate {
            name: resource.to_owned(),
            path,
            in_data_dir: false,
        });
    }
    for dir in template_dirs(data_dir, extra_data_dirs) {
        candidates.push(TemplateCandidate {
            path: data_path(dir, &weavon_data::concat2("templates/", file_name(name))),
            name: name.to_owned(),
            in_data_dir: true,
        });
    }
    candidates
}

#[cfg(test)]
mod tests {
    use weavon::PureHost;

    use super::*;

    /// Renders `source` with the variables of a command line, as the writer
    /// renders the template of `WriterOptions`.
    fn render(source: &str, args: &[&str], includes: &Includes) -> String {
        let settings = settings(args);
        let vars = variables(&settings, &["x.md".to_owned()], includes, "/cwd", 128).unwrap();
        let mut none = |_: &str| -> std::result::Result<String, ()> { Err(()) };
        let template = Template::compile("t", source, 128, &mut none).unwrap();
        template.render(&vars).render(None)
    }

    struct NoDefaults;

    impl crate::cli::Environment for NoDefaults {
        fn warn(&mut self, _: &str) {}
        fn apply_defaults(&mut self, _: &mut Settings, _: &str) -> weavon::Result<()> {
            Ok(())
        }
    }

    fn settings(args: &[&str]) -> Settings {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        crate::settings_from_args(&args, &mut NoDefaults).unwrap().0
    }

    const LIST: &str = "$for(x)$<$x$>$endfor$";

    // Expected values: <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> with `-t plain --template=t.tpl`.
    #[test]
    fn variable_options_add_or_replace_values() {
        let none = Includes::default();
        let cases: &[(&[&str], &str)] = &[
            (&["-V", "x=1", "-V", "x=2"], "<1><2>"),
            (&["-V", "x=1", "--variable-json", "x=2"], "<2>"),
            (&["--variable-json", "x=1", "-V", "x=2"], "<1><2>"),
            (&["--variable-json", "x:[2,3]"], "<2><3>"),
            (&["--variable-json", "x=[2,3]"], "<2><3>"),
            (
                &[
                    "-V",
                    "x=1",
                    "-V",
                    "x=2",
                    "--variable-json",
                    "x=[3]",
                    "-V",
                    "x=4",
                ],
                "<3><4>",
            ),
            (&["-V", "x=1", "-V", "x"], "<1><true>"),
            (&["-V", "x="], "<>"),
            (&["-V", "x:a=b"], "<a=b>"),
            (&["--variable-json", "x"], "<true>"),
            (&["--variable-json", "x=null"], ""),
            (&["--variable-json", "x=1.50"], "<1.5>"),
            (&["--variable-json", "x=false"], "<false>"),
            (&["--variable-json", "x=[[1,2],3]"], "<12><3>"),
            (&["--variable-json", "x={\"a\":1}"], "<true>"),
        ];
        for (args, expected) in cases {
            assert_eq!(render(LIST, args, &none), *expected, "{args:?}");
        }
    }

    #[test]
    fn option_values_follow_the_variables() {
        let includes = Includes {
            header: vec!["H".to_owned()],
            before: vec!["B".to_owned()],
            after: vec!["A".to_owned()],
        };
        let source = "css=[$for(css)$$css$;$endfor$] h=[$for(header-includes)$$header-includes$;$endfor$] \
                      b=[$for(include-before)$$include-before$;$endfor$] \
                      a=[$for(include-after)$$include-after$;$endfor$] \
                      tp=[$for(title-prefix)$$title-prefix$;$endfor$]";
        assert_eq!(
            render(
                source,
                &[
                    "--css=a.css",
                    "-V",
                    "css=z",
                    "-V",
                    "header-includes=V",
                    "-V",
                    "include-before=V",
                    "-V",
                    "include-after=V",
                    "--title-prefix=O",
                    "-V",
                    "title-prefix=V"
                ],
                &includes
            ),
            "css=[z;a.css;] h=[V;H;] b=[V;B;] a=[V;A;] tp=[V;]"
        );
        assert_eq!(
            render(
                source,
                &["-V", "title-prefix=V", "--title-prefix=O"],
                &Includes::default()
            ),
            "css=[] h=[] b=[] a=[] tp=[V;]"
        );
        assert_eq!(
            render(
                source,
                &["--title-prefix=A", "--title-prefix=B"],
                &Includes::default()
            ),
            "css=[] h=[] b=[] a=[] tp=[B;]"
        );
    }

    #[test]
    fn environment_variables_yield_to_the_options() {
        let none = Includes::default();
        let source = "s=[$for(sourcefile)$$sourcefile$;$endfor$] o=$outputfile$ c=$curdir$ v=$pandoc-version$";
        assert_eq!(render(source, &[], &none), "s=[x.md;] o=- c=/cwd v=3.15");
        assert_eq!(
            render(source, &["-o", "out.txt"], &none),
            "s=[x.md;] o=out.txt c=/cwd v=3.15"
        );
        assert_eq!(
            render(
                source,
                &[
                    "-V",
                    "sourcefile=SF",
                    "-V",
                    "outputfile=OF",
                    "-V",
                    "curdir=CD",
                    "-V",
                    "pandoc-version=PV"
                ],
                &none
            ),
            "s=[SF;x.md;] o=OF c=CD v=PV"
        );
        let settings = settings(&[]);
        let vars = variables(
            &settings,
            &["m.md".to_owned(), "abbr".to_owned()],
            &none,
            "/c",
            128,
        )
        .unwrap();
        assert_eq!(
            vars.get("sourcefile"),
            Some(&Val::List(vec![Val::text("m.md"), Val::text("abbr")]))
        );
        // Pandoc 3.14: a Lua filter sees `sourcefile={1="-"}` for standard input.
        let vars = variables(&settings, &[], &none, "/c", 128).unwrap();
        assert_eq!(
            vars.get("sourcefile"),
            Some(&Val::List(vec![Val::text("-")]))
        );
    }

    /// Nests `depth` lists or maps around a string, without recursion.
    fn nested_json(depth: usize, map: bool) -> VarJson {
        let mut value = VarJson::String("x".to_owned());
        for _ in 0..depth {
            value = if map {
                VarJson::Object(vec![("k".to_owned(), value)])
            } else {
                VarJson::Array(vec![value])
            };
        }
        value
    }

    /// Takes a nested value apart without recursion, so that its drop is safe.
    fn take_apart(value: VarJson) {
        drop(value);
    }

    // Deeply nested JSON values must hit the depth limit without overflowing the stack.
    #[test]
    fn deep_json_variables_give_the_depth_error_on_a_small_stack() {
        let run = || {
            for map in [false, true] {
                for (depth, ok) in [(127, true), (128, true), (10_000, false), (100_000, false)] {
                    let mut settings = Settings::default();
                    settings
                        .variables
                        .push(("x".to_owned(), VarValue::Json(nested_json(depth, map))));
                    let result = variables(&settings, &[], &Includes::default(), "/c", 128);
                    assert_eq!(result.is_ok(), ok, "{depth} {map}");
                    if let Err(error) = result {
                        assert_eq!(
                            error.to_string(),
                            "The value of the template variable 'x' has more than 128 levels."
                        );
                    }
                    for (_, value) in std::mem::take(&mut settings.variables) {
                        if let VarValue::Json(json) = value {
                            take_apart(json);
                        }
                    }
                }
            }
        };
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(run)
            .unwrap()
            .join()
            .unwrap();
    }

    // Pandoc 3.14 for `--variable-json=x:TOKEN` and the template `$x$`.
    #[test]
    fn numbers_give_the_text_of_pandoc() {
        let pairs = [
            ("9007199254740993.0", "9007199254740993"),
            ("1e-6", "1.0e-6"),
            ("1e15", "1000000000000000"),
            ("1.5", "1.5"),
            ("2.0", "2"),
            ("1e22", "10000000000000000000000"),
            ("1e7", "10000000"),
            ("1234567.5", "1234567.5"),
            ("12345678.5", "1.23456785e7"),
            ("0.1", "0.1"),
            ("0.01", "1.0e-2"),
            ("-0.0", "0"),
            ("-2.50", "-2.5"),
            (
                "123456789012345678901234567890",
                "123456789012345678901234567890",
            ),
            ("0.5e1", "5"),
            ("1E2", "100"),
            ("-1e-7", "-1.0e-7"),
            ("3.14159265358979323846", "3.141592653589793"),
        ];
        for (token, text) in pairs {
            assert_eq!(number_display(token).as_deref(), Some(text), "{token}");
        }
        assert_eq!(number_display("1e400").map(|t| t.len()), Some(401));
        assert_eq!(number_display("-").as_deref(), None);
        assert_eq!(
            exact_numbers(r#"{"a":[1e-6,"2.0\"",-0.0]}"#),
            r#"{"a":["1.0e-6","2.0\"","0"]}"#
        );
    }

    #[test]
    fn a_defaults_file_replaces_the_variables() {
        let mut settings = settings(&["-V", "x=1"]);
        settings.variables.push((
            "x".to_owned(),
            VarValue::Json(VarJson::Array(vec![
                VarJson::String("d1".to_owned()),
                VarJson::String("d2".to_owned()),
            ])),
        ));
        settings
            .variables
            .push(("x".to_owned(), VarValue::Text("1".to_owned())));
        let vars = variables(&settings, &[], &Includes::default(), "/c", 128).unwrap();
        let mut none = |_: &str| -> std::result::Result<String, ()> { Err(()) };
        let template = Template::compile("t", LIST, 128, &mut none).unwrap();
        assert_eq!(template.render(&vars).render(None), "<d1><d2><1>");
    }

    // Pandoc 3.14: `-s -t html` gives `<title>x</title>` for `x.md`, `-` for
    // standard input, `a.b` for `./a.b.md`, and the document title when it has one.
    #[test]
    fn html_output_without_a_title_takes_the_source_file_name() {
        let title = |sources: &[&str], meta: Option<&str>, args: &[&str]| {
            let settings = settings(args);
            let inputs: Vec<String> = sources.iter().map(|s| (*s).to_owned()).collect();
            let mut vars = variables(&settings, &inputs, &Includes::default(), "/c", 128).unwrap();
            let mut doc = Pandoc::default();
            if let Some(text) = meta {
                doc.meta
                    .0
                    .insert("title".into(), MetaValue::MetaString(text.into()));
            }
            let mut context = Context::pure();
            page_title_fallback(&mut vars, &doc, &mut context);
            (vars.get("pagetitle").cloned(), context.log().to_vec())
        };
        let (value, log) = title(&["x.md"], None, &[]);
        assert_eq!(value, Some(Val::text("x")));
        assert_eq!(log, [LogMessage::NoTitleElement("x".into())]);
        assert_eq!(title(&[], None, &[]).0, Some(Val::text("-")));
        assert_eq!(title(&["./a.b.md"], None, &[]).0, Some(Val::text("a.b")));
        assert_eq!(title(&["x.md", "abbr"], None, &[]).0, Some(Val::text("x")));
        assert_eq!(
            title(&["x.md"], None, &["-V", "sourcefile="]).0,
            Some(Val::text(""))
        );
        let (value, log) = title(&["x.md"], Some("T"), &[]);
        assert_eq!((value, log.len()), (None, 0));
        assert_eq!(
            title(&["x.md"], None, &["-V", "pagetitle=PV"]).0,
            Some(Val::text("PV"))
        );
    }

    fn context_with(files: &[(&str, &str)]) -> Context {
        let mut host = PureHost::default();
        for (path, text) in files {
            host.files.insert((*path).into(), text.as_bytes().to_vec());
        }
        Context::new(Box::new(host))
    }

    static RESOURCE_PATH: std::sync::LazyLock<VecDeque<String>> =
        std::sync::LazyLock::new(|| VecDeque::from([".".to_owned()]));

    fn files() -> TemplateFiles<'static> {
        TemplateFiles {
            native: false,
            current_folder_only: false,
            data_dir: "/u",
            resource_path: &RESOURCE_PATH,
            depfile: None,
        }
    }

    #[test]
    fn a_disabled_user_folder_cannot_supply_an_empty_template() {
        let files = TemplateFiles {
            data_dir: crate::NO_FOLDER,
            ..files()
        };
        let device = data_path(crate::NO_FOLDER, "templates/x.html");
        let mut context = context_with(&[(&device, ""), ("/extra/templates/x.html", "extra")]);
        assert!(matches!(
            find_template("x", "html", &files, &mut context),
            Err(error) if error.exit_code() == 97
        ));
        context.state.data_dirs.push("/extra".into());
        let (template, _) = find_template("x", "html", &files, &mut context).unwrap();
        assert_eq!(template.render(&Variables::new()).render(None), "extra");
    }

    fn file(path: &str, text: &str) -> TemplateText {
        TemplateText {
            path: path.to_owned(),
            text: text.to_owned(),
            is_file: true,
        }
    }

    // Pandoc 3.14: `--template=sub/pt.tpl` with `$part()$|$sub/q()$|$../part()$`
    // gives `SUBPART|Q|UP`, and the data folder when the file next to the
    // template is missing; a missing partial gives exit 97.
    #[test]
    fn partials_are_read_next_to_the_template_then_in_the_data_folders() {
        let source = "p:$part()$|$sub/q()$|$../part()$";
        let mut context = context_with(&[
            ("sub/part.tpl", "SUBPART\n"),
            ("sub/sub/q.tpl", "Q\n"),
            ("sub/../part.tpl", "UP\n"),
        ]);
        let template = compile(&file("sub/pt.tpl", source), &files(), &mut context).unwrap();
        assert_eq!(
            template.render(&Variables::new()).render(None),
            "p:SUBPART|Q|UP"
        );
        let mut context = context_with(&[
            ("sub/part.tpl", "SUBPART\n"),
            ("sub/sub/q.tpl", "Q\n"),
            ("/u/templates/part.tpl", "DDPART\n"),
        ]);
        let template = compile(&file("sub/pt.tpl", source), &files(), &mut context).unwrap();
        assert_eq!(
            template.render(&Variables::new()).render(None),
            "p:SUBPART|Q|DDPART"
        );
        let error = compile(
            &file("pt.tpl", "p:$part()$"),
            &files(),
            &mut context_with(&[]),
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Could not find data file 'templates/part.tpl'"
        );
        assert_eq!(error.exit_code(), 97);
    }

    #[test]
    fn a_default_template_reads_partials_only_from_the_data_folders() {
        let mut context = context_with(&[("templates/common.latex", "LOCAL")]);
        let template = default_template("latex", &files(), &mut context).unwrap();
        assert_eq!(template.path, "templates/default.latex");
        assert!(!template.is_file);
        assert!(compile(&template, &files(), &mut context).is_ok());
        // Pandoc 3.14: `-s -t native --data-dir=dd` ignores `dd/templates/default.native`.
        let mut context = context_with(&[
            ("/u/templates/default.plain", "USER $body$"),
            ("/u/templates/default.native", "$if(x)$"),
        ]);
        assert_eq!(
            default_template("plain", &files(), &mut context)
                .unwrap()
                .text,
            "USER $body$"
        );
        assert_eq!(
            default_template("native", &files(), &mut context)
                .unwrap()
                .text,
            ""
        );
        let user = TemplateText {
            is_file: false,
            ..file("templates/default.latex", "$common()$")
        };
        let mut context = context_with(&[("templates/common.latex", "LOCAL")]);
        let rendered = compile(&user, &files(), &mut context)
            .unwrap()
            .render(&Variables::new())
            .render(None);
        assert_ne!(rendered, "LOCAL");
        for dialect in [
            "llm-markdown",
            "docusaurus-mdx",
            "mkdocs-md",
            "hugo-md",
            "starlight-md",
            "myst-md",
        ] {
            let text = default_template(dialect, &files(), &mut context).unwrap();
            assert_eq!(text.path, format!("templates/default.{dialect}"));
            assert!(text.text.contains("$body$"), "{dialect}: {}", text.text);
            assert!(
                text.text.contains("$titleblock$"),
                "{dialect}: {}",
                text.text
            );
        }
    }

    // Pandoc 3.14: `--template=bad.tpl` with `a $if(x)$ b` gives exit 5.
    #[test]
    fn a_syntax_error_names_the_template() {
        let error = compile(
            &file("bad.tpl", "a $if(x)$ b\n"),
            &files(),
            &mut context_with(&[]),
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Error compiling template '\"bad.tpl\" (line 2, column 1):\nunexpected end of input\n\
             expecting \" \", \"\\t\", \"$--\", \"\\n\", \"\\r\\n\", \"\\r\", \"$\", \"${\" or \"$$\"'"
        );
        assert_eq!(error.exit_code(), 5);
    }

    #[test]
    fn template_refs_detect_top_level_lang_and_pagetitle() {
        let scan = |text: &str| {
            let mut refs = TemplateRefs::default();
            scan_template_refs(text, &mut refs);
            refs
        };
        assert_eq!(
            scan("$lang$ $pagetitle$"),
            TemplateRefs {
                lang: true,
                pagetitle: true
            }
        );
        assert_eq!(
            scan("${if(lang)}x${endif}"),
            TemplateRefs {
                lang: true,
                pagetitle: false
            }
        );
        assert_eq!(
            scan("$lang/uppercase$"),
            TemplateRefs {
                lang: true,
                pagetitle: false
            }
        );
        assert_eq!(
            scan("$lang.foo$ $if(lang.bar)$x$endif$ $-- $lang$\n$$lang$$ $body$"),
            TemplateRefs {
                lang: false,
                pagetitle: false
            }
        );
        // White space inside the delimiters, as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> permits.
        for text in [
            "<title>$ pagetitle $</title>",
            "<title>${ pagetitle }</title>",
            "<title>$\tpagetitle\t$</title>",
            "$ if(pagetitle) $x$ endif $",
        ] {
            assert!(scan(text).pagetitle, "{text}");
        }
        assert!(scan("<html lang=\"$ lang $\">").lang);
        assert_eq!(scan("$ $ $ 5$ $\n$"), TemplateRefs::default());
    }
}
