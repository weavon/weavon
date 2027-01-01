//! A receipt stores NUL-separated fields. An empty path ends the reads. Only
//! an absent input has an empty digest. A copied product names its source.

use super::super::output_plan::AssetReservation;
use super::*;
use weavon::shared::sha256_hex;

#[cold]
#[inline(never)]
pub(super) fn settings_key(
    settings: &Settings,
    deps: &str,
    project_root: Option<&Path>,
) -> Option<String> {
    let native = &settings.native;
    if !native.mode.is_native()
        || native.emit_llms_txt
        || native.diagnostics.is_some()
        || native.json.enabled()
        || native.loss_report.is_some()
        || native.password.is_some()
        || settings.extract_media.is_some()
        || settings.log_file.is_some()
        || !settings.filters.is_empty()
        || settings.trace
        || settings.dump_args
        || settings.verbosity < Verbosity::Warning
        || settings.from.as_deref().is_some_and(formats::is_lua_script)
        || settings.to.as_deref().is_some_and(formats::is_lua_script)
    {
        return None;
    }
    let mut args = std::env::args_os().skip(1);
    if args.next()? != "build" {
        return None;
    }
    let mut key = CacheKeyBuilder::new("folder-v1")
        .field_str("deps", deps)
        .field(
            "cwd",
            std::env::current_dir().ok()?.as_os_str().as_encoded_bytes(),
        )
        .field_str("data", &crate::default_user_data_dir())
        .field_bool("offline", native.offline);
    for arg in args {
        let text = arg.to_str()?;
        if text.starts_with("--defaults") || text.starts_with("-d") {
            return None;
        }
        if text != "--fail-if-warnings" {
            key = key.field_str("arg", text);
        }
    }
    if let Some(root) = project_root {
        for name in ["weavon.yaml", ".weavon.yaml", "weavon.toml"] {
            let path = root.join(name);
            if path.try_exists().ok()? {
                key = key.field_str(name, &hash_file_content(&path)?);
            }
        }
    }
    Some(key.finish())
}

pub(super) fn output_key(root: &Path, output: &str) -> String {
    CacheKeyBuilder::new("product")
        .field("root", root.as_os_str().as_encoded_bytes())
        .field_str("output", output)
        .finish()
}

#[derive(Default)]
pub(in crate::subcommands::batch) struct Files {
    reads: Vec<(String, Option<String>)>,
    products: Vec<(String, String, String)>,
    invalid: bool,
}

impl Files {
    #[cold]
    #[inline(never)]
    pub(in crate::subcommands::batch) fn read_asset(&mut self, path: &Path, roots: &[PathBuf]) {
        let hash = match path.canonicalize() {
            Ok(real) if roots.iter().any(|root| real.starts_with(root)) => {
                let Some(hash) = hash_file_content(path) else {
                    self.invalid = true;
                    return;
                };
                Some(hash)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            _ => {
                self.invalid = true;
                return;
            }
        };
        self.reads
            .push((encode(path.as_os_str()).into_owned(), hash));
    }

    #[cold]
    #[inline(never)]
    pub(in crate::subcommands::batch) fn product(
        &mut self,
        path: &Path,
        digest: Option<String>,
        source: Option<&Path>,
    ) {
        if let Some(hash) = digest {
            self.products.push((
                encode(path.as_os_str()).into_owned(),
                hash,
                source
                    .map(|p| encode(p.as_os_str()).into_owned())
                    .unwrap_or_default(),
            ));
        } else {
            self.invalid = true;
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn optimize_inputs(
        &mut self,
        doc: &Pandoc,
        ctx: &Context,
        source: &Path,
        roots: &[PathBuf],
    ) {
        weavon::ast::walk::query_inlines(doc, |inline| {
            if let Inline::Image(image) = inline {
                let url = image.2.url.as_str();
                let name = url.split(['?', '#']).next().unwrap_or(url);
                if !weavon::shared::is_non_local_url(url) && ctx.media.get(name).is_none() {
                    let name = weavon_archive::media::decode_percent_bytes(name, 4096)
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                        .unwrap_or_else(|| name.to_owned());
                    self.read_asset(&source.join(name), roots);
                }
            }
        });
    }

    pub(super) fn optimized_products(&mut self, doc: &Pandoc, ctx: &Context, out: &Path) {
        weavon::ast::walk::query_inlines(doc, |inline| {
            if let Inline::Image(image) = inline
                && let Some(item) = ctx.media.get(&image.2.url)
            {
                self.product(
                    &out.join(&*image.2.url),
                    Some(sha256_hex(&item.contents)),
                    None,
                );
            }
        });
    }

    #[cold]
    #[inline(never)]
    pub(super) fn encode(
        mut self,
        log: &weavon::DependencyLog,
        settings: &str,
        diagnostics: &str,
        warning: bool,
    ) -> Option<String> {
        if self.invalid || diagnostics.contains('\0') {
            return None;
        }
        self.reads.extend(log.build_reads()?);
        self.reads.sort_cold();
        self.reads.dedup();
        self.products.sort_cold();
        self.products.dedup();
        let mut out = String::new();
        let mut field = |value: &str| {
            out.push_str(value);
            out.push('\0');
        };
        field(settings);
        field(if warning { "1" } else { "0" });
        field(diagnostics);
        for (path, hash) in self.reads {
            field(&path);
            field(hash.as_deref().unwrap_or(""));
        }
        field("");
        for (path, hash, source) in self.products {
            field(&path);
            field(&hash);
            field(&source);
        }
        Some(out)
    }
}

#[cold]
#[inline(never)]
pub(super) fn verify<'a>(
    text: &'a str,
    settings: &str,
    input: &str,
    output: &str,
    root: &Path,
    reservations: &Mutex<OutputPlanner>,
) -> Option<(&'a str, bool)> {
    let mut fields = text.strip_suffix('\0')?.split('\0');
    if fields.next()? != settings {
        return None;
    }
    let warning = match fields.next()? {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    let diagnostics = fields.next()?;
    let mut copies = Vec::new();
    for (required, reads) in [(input, true), (output, false)] {
        let mut previous = "";
        let mut found = false;
        loop {
            let Some(path) = fields.next() else {
                if reads {
                    return None;
                }
                break;
            };
            if reads && path.is_empty() {
                break;
            }
            if path <= previous {
                return None;
            }
            previous = path;
            let digest = fields.next()?;
            if reads && digest.is_empty() {
                if std::fs::symlink_metadata(decode(path)).err()?.kind()
                    != std::io::ErrorKind::NotFound
                {
                    return None;
                }
            } else {
                if hash_file_content(&decode(path))? != digest {
                    return None;
                }
                found |= path == required;
                if !reads {
                    let source = fields.next()?;
                    if !source.is_empty() {
                        if path == required {
                            return None;
                        }
                        copies.push((path, source));
                    }
                }
            }
        }
        if !found {
            return None;
        }
    }
    for (path, source) in copies {
        let reservation = reservations
            .lock()
            .ok()?
            .reserve_asset(&decode(path), &decode(source), root)
            .ok()?;
        match reservation {
            AssetReservation::Write(tracker) => tracker.finish(Ok(())),
            AssetReservation::Wait(tracker) => tracker.wait().ok()?,
        }
    }
    Some((diagnostics, warning))
}
