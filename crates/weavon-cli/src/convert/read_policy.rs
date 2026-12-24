use crate::lists::CollectVec as _;
use std::path::{Path, PathBuf};

use weavon::ast::MetaValue;
use weavon::shared::stringify_meta;
use weavon::{CompatMode, Context};

use super::metadata::abbreviations_file_name;
use crate::settings::{Settings, VarJson, VarValue};

pub(crate) fn local_candidates(name: &str, resource_path: &[weavon::ast::Text]) -> Vec<PathBuf> {
    let local = |url| weavon::local_resource(url, CompatMode::Native);
    let without_suffix = name.split(['?', '#']).next().unwrap_or(name);
    let (whole, part) = (local(name), local(without_suffix));
    let names = [
        name,
        whole.path().unwrap_or(name),
        part.path().unwrap_or(name),
    ];
    let mut paths: Vec<PathBuf> = names.iter().map(PathBuf::from).collect_vec();
    for folder in resource_path {
        for name in names {
            paths.push(Path::new(&**folder).join(name));
        }
    }
    paths
}

pub(crate) fn build_read_policy(
    settings: &Settings,
    roots: &[impl AsRef<Path>],
    context: &Context,
) -> weavon::CapabilityPolicy {
    let state = &context.state;
    let mut policy = weavon::CapabilityPolicy::deny_all();
    for root in roots {
        policy
            .read_roots
            .push(root.as_ref().to_string_lossy().into_owned());
    }
    let data_folders: Vec<&str> = if settings.sandbox {
        settings.data_dir.iter().map(String::as_str).collect_vec()
    } else {
        let folders = state.user_data_dir.iter().chain(&state.data_dirs);
        folders.map(|folder| &**folder).collect_vec()
    };
    for folder in data_folders {
        if !folder.is_empty() {
            policy.read_roots.push(folder.to_owned());
        }
    }
    let mut allow = |name: &str| {
        for path in local_candidates(name, &state.resource_path) {
            if path.is_file() {
                let path = path.to_string_lossy().into_owned();
                policy.allowed_read_files.insert(path);
            }
        }
    };
    let styles = settings
        .csl
        .iter()
        .map(|csl| weavon_citeproc::style_file_name(csl));
    for name in settings.css.iter().chain(&settings.epub_fonts) {
        allow(name);
    }
    let abbreviations = settings
        .citation_abbreviations
        .iter()
        .chain(&settings.citation_abbreviations_options)
        .map(|name| abbreviations_file_name(name));
    for name in settings
        .bibliography
        .iter()
        .cloned()
        .chain(styles)
        .chain(abbreviations)
    {
        allow(&name);
    }
    for name in [
        &settings.reference_doc,
        &settings.epub_cover_image,
        &settings.epub_metadata,
    ] {
        allow(name.as_deref().unwrap_or_default());
    }
    for (key, value) in &settings.metadata {
        let values = match value {
            MetaValue::MetaList(items) => items.as_slice(),
            value => std::slice::from_ref(value),
        };
        for value in values {
            let text = stringify_meta(value);
            match key.as_str() {
                "csl" | "citation-style" => allow(&weavon_citeproc::style_file_name(&text)),
                "citation-abbreviations" => allow(&abbreviations_file_name(&text)),
                _ => allow(&text),
            }
        }
    }
    for (_, value) in &settings.variables {
        let values = match value {
            VarValue::Text(text) => {
                allow(text);
                continue;
            }
            VarValue::Json(VarJson::Array(items)) => items.as_slice(),
            VarValue::Json(value) => std::slice::from_ref(value),
        };
        for value in values {
            if let VarJson::String(text) = value {
                allow(text);
            }
        }
    }
    policy
}
