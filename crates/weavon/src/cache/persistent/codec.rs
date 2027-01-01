//! JSON payload codecs for persistent cache entries.

use weavon_ast::json::{JsonTape, JsonWriter, from_json_with_limit, to_json};
use weavon_ast::walk::{query_blocks, walk_blocks_mut};
use weavon_ast::{Block, ColSpecs, Pandoc, SortCold as _};

use super::{
    CACHE_SCHEMA_VERSION, CachedAst, DepDigest, MAX_AST_JSON_DEPTH, MAX_CACHE_JSON_VALUES,
    is_valid_hex_key,
};

pub(super) fn encode_deps(writer: &mut JsonWriter, deps: &[DepDigest]) {
    writer.array(|w| {
        for dep in deps {
            w.item(|w| {
                w.object(|w| {
                    w.field_str("path", &dep.path)
                        .field_str("sha256", &dep.sha256);
                });
            });
        }
    });
}

pub(super) fn decode_deps(value: weavon_ast::json::JsonValue<'_>) -> Option<Vec<DepDigest>> {
    if !value.is_array() {
        return None;
    }
    let mut deps = Vec::new();
    for item in value.items() {
        let path = item.lookup("path")?.as_str()?.to_owned();
        let sha256 = item.lookup("sha256")?.as_str()?.to_owned();
        if !is_valid_hex_key(&sha256) {
            return None;
        }
        deps.push(DepDigest { path, sha256 });
    }
    Some(deps)
}

fn collect_auto_table_ordinals(document: &Pandoc) -> Vec<u64> {
    let mut ordinal = 0u64;
    let mut auto_tables = Vec::new();
    query_blocks(document, |block| {
        if let Block::Table(table) = block {
            if table.col_specs.is_automatic() {
                auto_tables.push(ordinal);
            }
            ordinal += 1;
        }
    });
    auto_tables
}

fn restore_auto_table_ordinals(document: &mut Pandoc, auto_tables: &[u64]) -> bool {
    if auto_tables.is_empty() {
        return true;
    }
    let mut ordinal = 0u64;
    let mut cursor = 0usize;
    let mut selected = Vec::with_capacity(auto_tables.len());
    query_blocks(document, |block| {
        if let Block::Table(table) = block {
            if auto_tables.get(cursor).copied() == Some(ordinal) {
                selected.push(std::ptr::from_ref(table.as_ref()) as usize);
                cursor += 1;
            }
            ordinal += 1;
        }
    });
    if cursor != auto_tables.len() {
        return false;
    }
    selected.sort_cold();
    walk_blocks_mut(document, |block| {
        if let Block::Table(table) = block
            && selected
                .binary_search(&(std::ptr::from_ref(table.as_ref()) as usize))
                .is_ok()
        {
            let specs = std::mem::take(&mut table.col_specs).into_vec();
            table.col_specs = ColSpecs::automatic(specs);
        }
    });
    true
}

pub(super) fn encode_ast_parts(
    document: &Pandoc,
    included_files: &[String],
    deps: &[DepDigest],
) -> String {
    let doc_json = to_json(document);
    let auto_tables = collect_auto_table_ordinals(document);
    let mut writer = JsonWriter::new();
    writer.object(|w| {
        w.field_u64("v", u64::from(CACHE_SCHEMA_VERSION))
            .field("included_files", |w| {
                w.array(|w| {
                    for file in included_files {
                        w.item_str(file);
                    }
                });
            })
            .field("deps", |w| encode_deps(w, deps));
        if !auto_tables.is_empty() {
            w.field("auto_tables", |w| {
                w.array(|w| {
                    for &ordinal in &auto_tables {
                        w.item_u64(ordinal);
                    }
                });
            });
        }
        w.field_raw("doc", &doc_json);
    });
    writer.into_string()
}

pub(super) fn decode_ast_payload(payload: &[u8]) -> Option<CachedAst> {
    let tape = JsonTape::parse_with_max_values(payload, MAX_CACHE_JSON_VALUES).ok()?;
    let root = tape.root();
    if root.lookup("v")?.as_u64()? != u64::from(CACHE_SCHEMA_VERSION) {
        return None;
    }
    let included_val = root.lookup("included_files")?;
    if !included_val.is_array() {
        return None;
    }
    let mut included_files = Vec::new();
    for item in included_val.items() {
        included_files.push(item.as_str()?.to_owned());
    }
    let deps = decode_deps(root.lookup("deps")?)?;
    let mut auto_tables = Vec::new();
    if let Some(auto_val) = root.lookup("auto_tables") {
        if !auto_val.is_array() {
            return None;
        }
        for item in auto_val.items() {
            let ordinal = item.as_u64()?;
            if auto_tables.last().is_some_and(|&prev| ordinal <= prev) {
                return None;
            }
            auto_tables.push(ordinal);
        }
    }
    let doc_val = root.lookup("doc")?;
    let doc_json = doc_val.to_compact_json();
    let mut document = from_json_with_limit(&doc_json, MAX_AST_JSON_DEPTH).ok()?;
    if !restore_auto_table_ordinals(&mut document, &auto_tables) {
        return None;
    }
    Some(CachedAst {
        document,
        included_files,
        deps,
    })
}

pub(super) fn encode_diagram_payload(ids: &str, svg: &str) -> String {
    let mut writer = JsonWriter::new();
    writer.object(|w| {
        w.field_u64("v", u64::from(CACHE_SCHEMA_VERSION))
            .field_str("ids", ids)
            .field_str("svg", svg);
    });
    writer.into_string()
}

pub(super) fn decode_diagram_payload(payload: &[u8], expected_ids: &str) -> Option<String> {
    let tape = JsonTape::parse_with_max_values(payload, MAX_CACHE_JSON_VALUES).ok()?;
    let root = tape.root();
    if root.lookup("v")?.as_u64()? != u64::from(CACHE_SCHEMA_VERSION) {
        return None;
    }
    if root.lookup("ids")?.as_str()? != expected_ids {
        return None;
    }
    Some(root.lookup("svg")?.as_str()?.to_owned())
}
