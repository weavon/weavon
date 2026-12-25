//! Tests of the globals `Extensions` and `Template` of a custom writer. Each
//! expected value is what <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> shows for the same
//! script.

use weavon_ast::{Pandoc, Text};
use weavon_core::{Context, Error, Output, WriterOptions};

use super::environment;
use crate::{CustomScript, LuaFilter};

fn load(source: &str) -> Result<CustomScript, Error> {
    let filter = LuaFilter {
        path: "w.lua",
        source: source.as_bytes(),
    };
    CustomScript::load(&filter, environment(), &mut Context::pure())
}

fn names(source: &str, changes: &[(bool, &str)]) -> Result<String, String> {
    let changes: Vec<(bool, Text)> = changes
        .iter()
        .map(|&(on, name)| (on, name.into()))
        .collect();
    load(source)
        .and_then(|script| script.extensions(&changes, "w.lua"))
        .map(|(names, _)| names.join(" "))
        .map_err(|error| error.to_string())
}

#[test]
fn the_extensions_can_come_from_a_function() {
    let source = "function Extensions(...) return {smart = true, raw_tex = false, own = select('#', ...) == 0}, 1 end";
    assert_eq!(names(source, &[]).unwrap(), "smart own");
    let changed = names(source, &[(false, "smart"), (true, "raw_tex")]);
    assert_eq!(changed.unwrap(), "raw_tex own");
    // A table with `__call` is still the table.
    let callable = "Extensions = setmetatable({smart = true}, {__call = error})";
    assert_eq!(names(callable, &[]).unwrap(), "smart");
}

#[test]
fn a_bad_extensions_function_gives_the_error_of_pandoc() {
    for (result, name) in [("5", "number"), ("nil", "nil")] {
        let source = format!("function Extensions() return {result} end");
        let message = names(&source, &[]).unwrap_err();
        let expected = format!("table expected, got {name}");
        assert!(message.contains(&expected), "{message}");
    }
    let error = names("function Extensions() error('E') end", &[]).unwrap_err();
    assert!(
        error.contains("w.lua:1: E\nstack traceback:\n\tw.lua:1: in function 'Extensions'"),
        "{error}"
    );
}

#[test]
fn the_template_can_come_from_a_function_that_runs_after_extensions() {
    let mut context = Context::pure();
    let mut template = |source: &str| {
        load(source)
            .and_then(|mut script| script.template(&mut context))
            .map(|text| text.map(Text::into_string))
            .map_err(|error| error.to_string())
    };
    let counted = "local n = 0 function Extensions() n = n + 1 return {} end \
                   function Template() n = n + 10 return '$body$' .. n, 'ignored' end";
    assert_eq!(template(counted), Ok(Some("$body$11".into())));
    assert_eq!(
        template("function Template() return 7 end"),
        Ok(Some("7".into()))
    );
    assert_eq!(template("Template = 'text'"), Ok(Some("text".into())));
    assert_eq!(template("x = 1"), Ok(None));
    for source in [
        "Template = pandoc.template.compile 'a'",
        "function Template() return pandoc.template.compile 'a' end",
    ] {
        let message = template(source).unwrap_err();
        assert!(
            message.contains("string expected, got Template"),
            "{message}"
        );
    }
}

#[test]
fn a_writer_sees_no_number_offset_when_the_command_line_has_none() {
    let mut context = Context::pure();
    let mut written = |number_offset: Vec<i64>| {
        let mut script = load("function Writer(_, opts) return #opts.number_offset end").unwrap();
        let kind = script.writer_kind().unwrap();
        let mut options = WriterOptions::default();
        options.number_offset = number_offset;
        match script.write(kind, &Pandoc::default(), &options, &[], &mut context) {
            Ok(Output::Text(text)) => text.into_string(),
            other => panic!("no text: {other:?}"),
        }
    };
    assert_eq!(written(vec![0; 6]), "0");
    assert_eq!(written(vec![0, 2]), "2");
}
