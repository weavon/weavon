//! Tests of the globals `Extensions` and `Template` of a custom writer. Each
//! expected value is what <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> shows for the same
//! script.

use std::time::{Duration, Instant};
use weavon_ast::{Pandoc, Text};

use weavon_core::{CancelToken, Context, Error, Output, WriterOptions};

use super::environment;
use crate::{CustomScript, LuaFilter, Mode};

fn load(source: &str) -> Result<CustomScript, Error> {
    load_in(Mode::Full, source, &mut Context::pure())
}

fn load_in(mode: Mode, source: &str, context: &mut Context) -> Result<CustomScript, Error> {
    let filter = LuaFilter {
        path: "w.lua",
        source: source.as_bytes(),
    };
    let mut environment = environment();
    environment.mode = mode;
    CustomScript::load(&filter, environment, context)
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

/// The global `Extensions` with `count` names. Each second one is on.
fn many_extensions(count: usize) -> String {
    format!(
        "Extensions = {{}} \
         for i = 1, {count} do Extensions[string.format('own%05d', i)] = i % 2 == 0 end"
    )
}

#[test]
fn a_large_extensions_table_gives_each_name_in_order() {
    for count in [10_000, 20_000] {
        let script = load_in(
            Mode::Sandboxed,
            &many_extensions(count),
            &mut Context::pure(),
        )
        .unwrap();
        let changes = [(false, "own00002".into()), (true, "own00003".into())];
        let start = Instant::now();
        let (names, _) = script.extensions(&changes, "w.lua").unwrap();
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(start.elapsed() < Duration::from_millis(200), "{count}");
        }
        let expected: Vec<Text> = std::iter::once(3)
            .chain((4..=count).step_by(2))
            .map(|i| format!("own{i:05}").into())
            .collect();
        assert_eq!(names, expected);
    }
}

#[test]
fn the_extensions_table_stops_at_the_deadline_and_at_a_cancellation() {
    let mut context = Context::pure();
    let deadline = Instant::now() + Duration::from_secs(2);
    context.set_deadline(Some(deadline));
    let script = load_in(Mode::Sandboxed, &many_extensions(10), &mut context).unwrap();
    assert!(script.extensions(&[], "w.lua").is_ok());
    std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
    assert!(matches!(
        script.extensions(&[], "w.lua"),
        Err(Error::Timeout)
    ));

    let mut context = Context::pure();
    let token = CancelToken::new();
    context.set_cancel_token(Some(token.clone()));
    let script = load_in(Mode::Sandboxed, &many_extensions(10), &mut context).unwrap();
    assert!(script.extensions(&[], "w.lua").is_ok());
    token.cancel();
    assert!(matches!(
        script.extensions(&[], "w.lua"),
        Err(Error::Cancelled)
    ));
}

#[test]
fn a_custom_script_at_the_step_limit_gives_the_exit_code_of_that_limit() {
    let endless = |name: &str| format!("function {name}() while true do end end");
    let load = |source: &str| {
        let mut context = Context::pure();
        context.limits.max_filter_steps = 500_000;
        load_in(Mode::Sandboxed, source, &mut context)
    };
    let write = |source: &str| {
        let mut script = load(source)?;
        let options = WriterOptions::default();
        let kind = script.writer_kind()?;
        script.write(
            kind,
            &Pandoc::default(),
            &options,
            &[],
            &mut Context::pure(),
        )
    };
    for (place, error) in [
        ("top level", load("while true do end").err()),
        ("Extensions function", load(&endless("Extensions")).err()),
        (
            "Extensions table",
            load(&many_extensions(20_000))
                .unwrap()
                .extensions(&[], "w.lua")
                .err(),
        ),
        (
            "Template",
            load(&endless("Template"))
                .unwrap()
                .template(&mut Context::pure())
                .err(),
        ),
        ("Writer", write(&endless("Writer")).err()),
    ] {
        let error = error.unwrap_or_else(|| panic!("{place}: no error"));
        assert!(
            error.to_string().contains(crate::INSTRUCTION_LIMIT_MESSAGE),
            "{place}: {error}"
        );
        assert_eq!(error.exit_code(), 83, "{place}: {error}");
    }
    let error = write("function Writer() error('E') end").unwrap_err();
    assert_eq!(error.exit_code(), 84, "{error}");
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
