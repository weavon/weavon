//! The command line and the configuration of `weavon build`.

use super::*;
use crate::Result;
use crate::native::FilterApiVersion;
use crate::native::config::Applied;
use crate::settings::Filter;

/// Options extracted for multi-target project / book builds.
#[derive(Default)]
pub(super) struct BookCli {
    pub(super) targets: Vec<String>,
    pub(super) config: Option<String>,
    pub(super) profile: Option<String>,
    pub(super) output_dir: Option<String>,
    pub(super) jobs: Option<usize>,
    pub(super) keep_going: bool,
    pub(super) no_config: bool,
    pub(super) clean: bool,
    pub(super) clean_output: bool,
    clean_markup: bool,
    pub(super) force: bool,
    pub(super) sandbox: bool,
    pub(super) offline: bool,
    pdf_preset: Option<String>,
    pdf_standard: Option<String>,
    pub(super) optimize_assets: bool,
    pub(super) max_image_width: Option<u32>,
    pub(super) cache_dir: Option<String>,
    pub(super) no_cache: bool,
    pub(super) allow_missing_glyphs: bool,
    pub(super) verbose: bool,
    pub(super) json_summary: bool,
    pub(super) json: crate::JsonMode,
    pub(super) from: Option<String>,
    pub(super) metadata: Vec<(String, String)>,
    pub(super) variables: Vec<(String, String)>,
    pub(super) template: Option<String>,
    pub(super) csl: Option<String>,
    pub(super) bibliography: Vec<String>,
    pub(super) reference_doc: Option<String>,
    pub(super) css: Vec<String>,
    pub(super) syntax_definitions: Vec<String>,
    pub(super) filters: Vec<Filter>,
    pub(super) filter_api: Option<FilterApiVersion>,
    pub(super) toc: Option<bool>,
    pub(super) number_sections: Option<bool>,
    pub(super) positionals: Vec<String>,
    pub(super) has_legacy_flags: bool,
    pub(super) unsupported_book_option: Option<String>,
    pub(super) unknown_option: Option<String>,
}

fn parse_key_value_arg(raw: &str) -> (String, String) {
    if let Some((k, v)) = raw.split_once('=') {
        (k.to_owned(), v.to_owned())
    } else if let Some((k, v)) = raw.split_once(':') {
        (k.to_owned(), v.to_owned())
    } else {
        (raw.to_owned(), "true".to_owned())
    }
}

#[inline(never)]
pub(super) fn scan_build_args(arguments: &[String]) -> Result<BookCli> {
    let mut cli = BookCli::default();
    let mut iter = arguments.iter();
    let mut only_pos = false;
    while let Some(arg) = iter.next() {
        if only_pos || arg == "-" || !arg.starts_with('-') {
            cli.positionals.push(arg.clone());
        } else if arg == "--" {
            only_pos = true;
        } else if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (long, None),
            };
            scan_long_option(&mut cli, name, inline, &mut iter)?;
        } else {
            scan_short_option(&mut cli, arg, &mut iter)?;
        }
    }
    Ok(cli)
}

fn next_val(
    name: &str,
    inline: Option<&str>,
    it: &mut std::slice::Iter<'_, String>,
) -> Result<String> {
    match inline {
        Some(v) => Ok(v.to_owned()),
        None => it
            .next()
            .cloned()
            .ok_or_else(|| opt_err!("weavon build: option `{}' requires an argument", name)),
    }
}

#[inline(never)]
fn scan_long_option(
    cli: &mut BookCli,
    name: &str,
    inline: Option<&str>,
    iter: &mut std::slice::Iter<'_, String>,
) -> Result<()> {
    weavon::ast::match_name! { name,
        "target" => cli.targets.push(next_val("--target", inline, iter)?),
        "config" => cli.config = Some(next_val("--config", inline, iter)?),
        "profile" => cli.profile = Some(next_val("--profile", inline, iter)?),
        "output-dir" => cli.output_dir = Some(next_val("--output-dir", inline, iter)?),
        "jobs" => {
            let raw = next_val("--jobs", inline, iter)?;
            cli.jobs = Some(crate::native::parse_jobs(&raw)?);
        },
        "keep-going" => cli.keep_going = true,
        "no-config" => cli.no_config = true,
        "trust-config" => {
            return Err(opt_err!("weavon build: {}", crate::native::hints::TRUST_CONFIG_REMOVED));
        },
        "clean" => cli.clean = true,
        "clean-output" => cli.clean_output = true,
        "clean-markup" => {
            cli.clean_markup = true;
            cli.has_legacy_flags = true;
        },
        "force" => cli.force = true,
        "sandbox" => {
            cli.sandbox = !inline.is_some_and(|v| v.eq_ignore_ascii_case("false"));
        },
        "offline" => cli.offline = true,
        "pdf-preset" => {
            let raw = next_val("--pdf-preset", inline, iter)?;
            cli.pdf_preset = Some(crate::native::parse_pdf_preset(&raw)?);
        },
        "pdf-standard" => {
            let raw = next_val("--pdf-standard", inline, iter)?;
            cli.pdf_standard = Some(crate::native::parse_pdf_standard(&raw)?);
        },
        "optimize-assets" => cli.optimize_assets = true,
        "max-image-width" => {
            let raw = next_val("--max-image-width", inline, iter)?;
            cli.max_image_width = Some(crate::native::parse_max_image_width(&raw)?);
        },
        "cache-dir" => cli.cache_dir = Some(next_val("--cache-dir", inline, iter)?),
        "no-cache" => cli.no_cache = true,
        "allow-missing-glyphs" => cli.allow_missing_glyphs = parse_inline_bool("--allow-missing-glyphs", inline)?,
        "verbose" => cli.verbose = true,
        "diagnostics" => {
            let raw = next_val("--diagnostics", inline, iter)?;
            if raw.eq_ignore_ascii_case("json") {
                cli.json_summary = true;
            }
        },
        "from" | "read" => {
            cli.from = Some(next_val(&weavon_data::concat2("--", name), inline, iter)?);
        },
        "metadata" => {
            let raw = next_val("--metadata", inline, iter)?;
            cli.metadata.push(parse_key_value_arg(&raw));
        },
        "variable" => {
            let raw = next_val("--variable", inline, iter)?;
            cli.variables.push(parse_key_value_arg(&raw));
        },
        "template" => {
            cli.template = Some(next_val("--template", inline, iter)?);
        },
        "csl" => {
            cli.csl = Some(next_val("--csl", inline, iter)?);
        },
        "bibliography" => {
            cli.bibliography
                .push(next_val("--bibliography", inline, iter)?);
        },
        "reference-doc" => {
            cli.reference_doc = Some(next_val("--reference-doc", inline, iter)?);
        },
        "css" => {
            cli.css.push(next_val("--css", inline, iter)?);
        },
        "syntax-definition" | "syntax-definitions" => {
            cli.syntax_definitions
                .push(next_val(&weavon_data::concat2("--", name), inline, iter)?);
        },
        "filter" => cli
            .filters
            .push(Filter::Json(next_val("--filter", inline, iter)?)),
        "lua-filter" => {
            cli.filters
                .push(Filter::Lua(next_val("--lua-filter", inline, iter)?));
        },
        "filter-api" => {
            let raw = next_val("--filter-api", inline, iter)?;
            cli.filter_api = Some(crate::native::parse_filter_api(&raw)?);
        },
        "toc" | "table-of-contents" => {
            cli.toc = Some(parse_inline_bool(
                &weavon_data::concat2("--", name),
                inline,
            )?);
        },
        "no-toc" => {
            cli.toc = Some(false);
        },
        "number-sections" => {
            cli.number_sections = Some(parse_inline_bool("--number-sections", inline)?);
        },
        "to" | "write" | "output" | "base-url" | "include-root" | "diagram-cache"
        | "citations-lockfile" | "resolve-citations" | "pdf-fallback" => {
            cli.has_legacy_flags = true;
            if cli.unsupported_book_option.is_none() {
                cli.unsupported_book_option = Some(weavon_data::concat2("--", name));
            }
            if inline.is_none() {
                let _ = iter.next();
            }
        },
        "standalone"
        | "main-content"
        | "emit-llms-txt"
        | "math-svg"
        | "docx-live-fields"
        | "allow-include-outside"
        | "print-config" => {
            cli.has_legacy_flags = true;
            if cli.unsupported_book_option.is_none() {
                cli.unsupported_book_option = Some(weavon_data::concat2("--", name));
            }
        },
        _ => {
            cli.has_legacy_flags = true;
            if cli.unknown_option.is_none() {
                cli.unknown_option = Some(weavon_data::concat2("--", name));
            }
        }
    }
    Ok(())
}

/// A short option can have an attached value, as in `-j4`, `-fgfm` and
/// `-Mtitle=Draft`.
#[inline(never)]
fn scan_short_option(
    cli: &mut BookCli,
    arg: &str,
    iter: &mut std::slice::Iter<'_, String>,
) -> Result<()> {
    let short = arg.at(1..);
    let mut chars = short.chars();
    let Some(first) = chars.next() else {
        return Ok(());
    };
    let rest = chars.as_str();
    let take_short_val =
        |flag: &str, rest: &str, it: &mut std::slice::Iter<'_, String>| -> Result<String> {
            if !rest.is_empty() {
                Ok(rest.to_owned())
            } else {
                next_val(flag, None, it)
            }
        };
    match first {
        'j' => {
            let raw = take_short_val("-j", rest, iter)?;
            cli.jobs = Some(crate::native::parse_jobs(&raw)?);
        }
        'f' | 'r' => {
            cli.from = Some(take_short_val(
                &weavon::ast::join_text!("-", first),
                rest,
                iter,
            )?);
        }
        'M' => {
            let raw = take_short_val("-M", rest, iter)?;
            cli.metadata.push(parse_key_value_arg(&raw));
        }
        'V' => {
            let raw = take_short_val("-V", rest, iter)?;
            cli.variables.push(parse_key_value_arg(&raw));
        }
        'c' => {
            cli.css.push(take_short_val("-c", rest, iter)?);
        }
        'F' => {
            cli.filters
                .push(Filter::Json(take_short_val("-F", rest, iter)?));
        }
        'L' => {
            cli.filters
                .push(Filter::Lua(take_short_val("-L", rest, iter)?));
        }
        'N' if rest.is_empty() => {
            cli.number_sections = Some(true);
        }
        't' | 'w' | 'o' | 'd' => {
            cli.has_legacy_flags = true;
            if cli.unsupported_book_option.is_none() {
                cli.unsupported_book_option = Some(weavon::ast::join_text!("-", first));
            }
            if rest.is_empty() {
                let _ = iter.next();
            }
        }
        's' if rest.is_empty() => {
            cli.has_legacy_flags = true;
            if cli.unsupported_book_option.is_none() {
                cli.unsupported_book_option = Some("-s".to_owned());
            }
        }
        _ => {
            cli.has_legacy_flags = true;
            if cli.unknown_option.is_none() {
                cli.unknown_option = Some(arg.to_owned());
            }
        }
    }
    Ok(())
}

#[inline(never)]
pub(super) fn load_raw_book_config(
    cli: &BookCli,
    host: &mut dyn weavon::Host,
) -> Result<Option<crate::native::config::Loaded>> {
    let mut native = crate::native::NativeSettings::default();
    native.config.clone_from(&cli.config);
    native.profile.clone_from(&cli.profile);
    native.no_config = cli.no_config;
    crate::native::config::load(&native, cli.sandbox, &cli.positionals, None, host)
        .map_err(Into::into)
}

fn parse_inline_bool(flag: &str, inline: Option<&str>) -> Result<bool> {
    match inline {
        None => Ok(true),
        Some(v) if v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes") || v == "1" => {
            Ok(true)
        }
        Some(v) if v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("no") || v == "0" => {
            Ok(false)
        }
        Some(v) => Err(opt_err!(
            "weavon build: invalid value '{}' for {} (use true or false).",
            v,
            flag
        )),
    }
}

#[inline(never)]
pub(super) fn resolve_book_pdf_css_paths(config: &mut ResolvedConfig) {
    let project_dir = config
        .config_path
        .as_deref()
        .map(crate::native::config::parent_folder)
        .unwrap_or_else(|| ".".to_owned());
    for map in [&mut config.metadata, &mut config.variables] {
        if let Some(value) = map.get_mut("pdf-css") {
            let trimmed = value.trim();
            if weavon::config::names_css_file(trimmed)
                && !Path::new(trimmed).is_absolute()
                && !is_remote(trimmed)
            {
                *value = join(&project_dir, trimmed);
            }
        }
    }
}

#[inline(never)]
pub(super) fn apply_book_trust_policy(loaded: crate::native::config::Loaded) -> Result<Applied> {
    let name = loaded.name().to_owned();
    let applied = loaded.apply_trust();
    match applied.refusal {
        Some(Refusal::Changed(what)) if !applied.skipped.is_empty() => {
            Err(opt_err!("weavon build: {}, so the build stops.", what))
        }
        Some(_) if !applied.skipped.is_empty() => Err(opt_err!(
            "weavon build: refused to build with skipped settings from {} (which would produce incomplete output).\nhint: run 'weavon trust' to trust {} and its scripts, or pass '--config {}' to trust it for one build",
            name,
            name,
            name
        )),
        _ => Ok(applied),
    }
}

#[inline(never)]
pub(super) fn check_book_settings(config: &ExtendedConfig) -> Result<()> {
    let ExtendedConfig {
        base,
        pdf_preset,
        pdf_standard,
        pdf_fallback,
        docx_live_fields,
        ..
    } = config;
    let ResolvedConfig {
        from: _,
        chapters: _,
        targets: _,
        title: _,
        author: _,
        output_file: _,
        output_dir: _,
        search: _,
        citeproc: _,
        toc: _,
        number_sections: _,
        css: _,
        template: _,
        syntax_definitions: _,
        csl: _,
        reference_doc: _,
        bibliography: _,
        metadata: _,
        variables: _,
        optimize_assets: _,
        max_image_width: _,
        jobs: _,
        keep_going: _,
        config_path,
        origins: _,
        available_profiles: _,
        unknown_key_warnings: _,
        compat: _,
        to,
        standalone,
        pdf_engine,
        include_in_header,
        columns,
        wrap,
        clean,
        main_content,
        base_url,
        diagnostics,
        filter_api: _,
        emit_llms_txt,
        filters: _,
        lua_filters: _,
    } = base;
    let name = config_path
        .as_deref()
        .and_then(|path| path.rsplit(['/', '\\']).next())
        .unwrap_or("weavon.yaml");
    let unused: Vec<&str> = [
        ("to", to.is_some()),
        ("standalone", standalone.is_some()),
        ("pdf-engine", pdf_engine.is_some()),
        ("pdf-preset", pdf_preset.is_some()),
        ("pdf-standard", pdf_standard.is_some()),
        ("pdf-fallback", pdf_fallback.is_some()),
        ("docx-live-fields", docx_live_fields.is_some()),
        ("include-in-header", !include_in_header.is_empty()),
        ("columns", columns.is_some()),
        ("wrap", wrap.is_some()),
        ("clean", clean.is_some()),
        ("main-content", main_content.is_some()),
        ("base-url", base_url.is_some()),
        ("diagnostics", diagnostics.is_some()),
        ("emit-llms-txt", emit_llms_txt.is_some()),
    ]
    .into_iter()
    .filter_map(|(key, set)| set.then_some(key))
    .collect_vec();
    if !unused.is_empty() {
        note(&say!(
            "[WARNING] {}: a book with 'targets' does not use '{}'",
            name,
            unused.join("', '")
        ));
    }
    Ok(())
}

#[inline(never)]
pub(super) fn apply_book_cli_overrides(config: &mut ResolvedConfig, cli: &BookCli) {
    if let Some(from) = &cli.from {
        config.from = Some(from.clone());
    }
    for (k, v) in &cli.metadata {
        if k == "title" {
            config.title = Some(v.clone());
        }
        config.metadata.insert(k.clone(), v.clone());
    }
    for (k, v) in &cli.variables {
        config.variables.insert(k.clone(), v.clone());
    }
    if let Some(tpl) = &cli.template {
        config.template = Some(tpl.clone());
        for target in &mut config.targets {
            target.template = None;
        }
    }
    if let Some(csl) = &cli.csl {
        config.csl = Some(csl.clone());
    }
    if !cli.bibliography.is_empty() {
        config.bibliography.extend(cli.bibliography.iter().cloned());
    }
    if let Some(ref_doc) = &cli.reference_doc {
        config.reference_doc = Some(ref_doc.clone());
        for target in &mut config.targets {
            target.reference_doc = None;
        }
    }
    if !cli.css.is_empty() {
        config.css.extend(cli.css.iter().cloned());
        for target in &mut config.targets {
            if !target.css.is_empty() {
                target.css.extend(cli.css.iter().cloned());
            }
        }
    }
    if !cli.syntax_definitions.is_empty() {
        config
            .syntax_definitions
            .extend(cli.syntax_definitions.iter().cloned());
    }
    if let Some(toc) = cli.toc {
        config.toc = Some(toc);
        for target in &mut config.targets {
            target.toc = Some(toc);
        }
    }
    if let Some(number_sections) = cli.number_sections {
        config.number_sections = Some(number_sections);
        for target in &mut config.targets {
            target.number_sections = Some(number_sections);
        }
    }
}

#[inline(never)]
pub(super) fn resolve_targets(cli: &BookCli, config: &ResolvedConfig) -> Result<Vec<TargetConfig>> {
    let mut requested: Vec<String> = Vec::new();
    for raw in &cli.targets {
        for part in raw.split(',') {
            let token = part.trim().to_ascii_lowercase();
            if token.is_empty() {
                return Err(opt_err!("weavon build: empty target in --target."));
            }
            requested.push(token);
        }
    }
    let mut selected: Vec<TargetConfig> = Vec::new();
    let normalize_target = |mut target: TargetConfig| -> Result<TargetConfig> {
        let norm = target.format.trim().to_ascii_lowercase();
        if norm != FormatId::Pdf && formats::writer_with_mode(&norm, CompatMode::Native).is_none() {
            return Err(opt_err!("weavon build: unknown target format '{}'.", norm));
        }
        target.format = norm.clone();
        if norm == FormatId::Pdf {
            if let Some(preset) = &cli.pdf_preset {
                target.preset = Some(preset.clone());
            }
            if let Some(std_val) = &cli.pdf_standard {
                target.standard = Some(std_val.clone());
            }
        }
        Ok(target)
    };

    if requested.is_empty() {
        if config.targets.is_empty() {
            let fallback = config
                .to
                .as_ref()
                .map_or_else(|| "html".to_owned(), |f| f.as_str().to_owned());
            selected.push(normalize_target(TargetConfig {
                format: fallback,
                ..TargetConfig::default()
            })?);
        } else {
            for target in &config.targets {
                selected.push(normalize_target(target.clone())?);
            }
        }
    } else {
        let mut used_config: Vec<usize> = Vec::new();
        let mut seen_cli_ad_hoc: HashSet<String> = HashSet::new();
        for req in requested {
            if req == "all" {
                if config.targets.is_empty() {
                    let fallback = config
                        .to
                        .as_ref()
                        .map_or_else(|| "html".to_owned(), |f| f.as_str().to_owned());
                    if seen_cli_ad_hoc.insert(fallback.to_ascii_lowercase()) {
                        selected.push(normalize_target(TargetConfig {
                            format: fallback,
                            ..TargetConfig::default()
                        })?);
                    }
                } else {
                    for (idx, target) in config.targets.iter().enumerate() {
                        if !used_config.contains(&idx) {
                            used_config.push(idx);
                            selected.push(normalize_target(target.clone())?);
                        }
                    }
                }
                continue;
            }
            let mut matched_any = false;
            for (idx, target) in config.targets.iter().enumerate() {
                if target.format.eq_ignore_ascii_case(&req) {
                    matched_any = true;
                    if !used_config.contains(&idx) {
                        used_config.push(idx);
                        selected.push(normalize_target(target.clone())?);
                    }
                }
            }
            if !matched_any && seen_cli_ad_hoc.insert(req.clone()) {
                selected.push(normalize_target(TargetConfig {
                    format: req,
                    ..TargetConfig::default()
                })?);
            }
        }
    }
    if selected.is_empty() {
        return Err(opt_err!("weavon build: no targets selected."));
    }
    Ok(selected)
}

#[inline(never)]
pub(super) fn book_chapters(cli: &BookCli, config: &ExtendedConfig) -> Result<Vec<String>> {
    if !config.base.chapters.is_empty() {
        if !cli.positionals.is_empty() {
            return Err(opt_err!(
                "weavon build: unexpected input '{}' when 'chapters' is already set in weavon.yaml.\nhint: edit 'chapters' in weavon.yaml, or pass --no-config to build explicit files.",
                cli.positionals[0]
            ));
        }
        Ok(config.base.chapters.clone())
    } else if !cli.positionals.is_empty() {
        Ok(cli.positionals.clone())
    } else if !config.input_files.is_empty() {
        Ok(config.input_files.clone())
    } else {
        Err(opt_err!(
            "weavon build: no chapters or input files declared in weavon.yaml."
        ))
    }
}

/// The output folder of a book and its real path. The command line names
/// any folder, and `weavon.yaml` names a folder inside the project. The
/// check comes before any folder is made, cleaned or written.
#[inline(never)]
pub(super) fn book_output_root(
    cli: &BookCli,
    config: &ResolvedConfig,
    project_dir: &str,
    canonical_project_root: &Path,
) -> Result<(String, PathBuf)> {
    Ok(match &cli.output_dir {
        Some(dir) => {
            let root = resolve_real_path(&weavon::os_path::decode(dir))
                .map_err(|error| crate::io_error(dir, "canonicalize", &error))?;
            (dir.clone(), root)
        }
        None => {
            let raw = config
                .output_dir
                .clone()
                .unwrap_or_else(|| join(project_dir, "dist"));
            let root =
                ensure_within_root(canonical_project_root, Path::new(&raw), "output-dir", &raw)?;
            (raw, root)
        }
    })
}

pub(super) fn book_persistent_cache(
    cli: &BookCli,
    project_dir: &str,
) -> Option<Arc<PersistentCache>> {
    if cli.sandbox || cli.no_cache {
        None
    } else {
        let dir = cli
            .cache_dir
            .clone()
            .unwrap_or_else(|| join(project_dir, DEFAULT_CACHE_DIR));
        PersistentCache::open(&dir).map(Arc::new)
    }
}
