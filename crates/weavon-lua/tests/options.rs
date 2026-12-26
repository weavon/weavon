//! The oracle matrix of `PANDOC_READER_OPTIONS` and `PANDOC_WRITER_OPTIONS`
//! (`tools/options-matrix.py`). The function `environment_for` is a model
//! of the command line: it sets the options fields as the program must set
//! them for each option of the matrix.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use weavon_ast::{MetaValue, Pandoc};
use weavon_core::{
    CaptionPosition, CiteMethod, HtmlMathMethod, ObfuscationMethod, ReferenceLocation,
    TopLevelDivision, TrackChanges, WrapOption,
};
use weavon_core::{CompatMode, Context};
use weavon_lua::{FilterEnvironment, LuaFilter, apply_filter};
use weavon_templates::Val;

/// All fields of `PANDOC_READER_OPTIONS` and `PANDOC_WRITER_OPTIONS` match
/// the oracle without exceptions.
const KNOWN: [&str; 0] = [];

fn position(value: &str) -> CaptionPosition {
    if value == "above" {
        CaptionPosition::CaptionAbove
    } else {
        CaptionPosition::CaptionBelow
    }
}

fn environment_for(case: &str) -> FilterEnvironment {
    let words: Vec<&str> = case.split_whitespace().collect();
    let format = words
        .iter()
        .position(|word| *word == "-t")
        .and_then(|index| words.get(index + 1))
        .copied()
        .unwrap_or("json");
    let mut environment = FilterEnvironment::new(format);
    // The matrix writes to the file `out` (`-o out`).
    environment
        .writer_options
        .variables
        .insert("outputfile", Val::Simple(weavon_layout::literal("out")));
    let reader = &mut environment.reader_options;
    let writer = &mut environment.writer_options;
    let mut index = 0;
    while let Some(word) = words.get(index) {
        let value = words.get(index + 1).copied().unwrap_or_default();
        let number = || value.parse::<i64>().unwrap();
        let mut takes_value = true;
        match *word {
            "-t" => {}
            "--columns" => {
                reader.columns = number();
                writer.columns = number();
            }
            "--tab-stop" => {
                reader.tab_stop = number();
                writer.tab_stop = number();
            }
            "--toc-depth" => writer.toc_depth = number(),
            "--dpi" => writer.dpi = number(),
            "--slide-level" => writer.slide_level = Some(number()),
            "--split-level" => {
                writer.split_level = number();
            }
            "--number-offset" => {
                writer.number_offset = value.split(',').map(|n| n.parse().unwrap()).collect();
                writer.number_sections = true;
            }
            "--id-prefix" => writer.identifier_prefix = value.into(),
            "--email-obfuscation" => {
                writer.email_obfuscation = match value {
                    "javascript" => ObfuscationMethod::JavascriptObfuscation,
                    "references" => ObfuscationMethod::ReferenceObfuscation,
                    _ => ObfuscationMethod::NoObfuscation,
                };
            }
            "--top-level-division" => {
                writer.top_level_division = match value {
                    "part" => TopLevelDivision::TopLevelPart,
                    "chapter" => TopLevelDivision::TopLevelChapter,
                    "section" => TopLevelDivision::TopLevelSection,
                    _ => TopLevelDivision::TopLevelDefault,
                };
            }
            "--wrap" => {
                writer.wrap_text = match value {
                    "none" => WrapOption::WrapNone,
                    "preserve" => WrapOption::WrapPreserve,
                    _ => WrapOption::WrapAuto,
                };
            }
            "--reference-location" => {
                writer.reference_location = match value {
                    "block" => ReferenceLocation::EndOfBlock,
                    "section" => ReferenceLocation::EndOfSection,
                    _ => ReferenceLocation::EndOfDocument,
                };
            }
            "--figure-caption-position" => writer.figure_caption_position = position(value),
            "--table-caption-position" => writer.table_caption_position = position(value),
            "--chunk-template" => writer.chunk_template = value.into(),
            "--reference-doc" => writer.reference_doc = Some(value.into()),
            "--markdown-headings" => writer.setext_headers = value == "setext",
            "--track-changes" => {
                reader.track_changes = match value {
                    "all" => TrackChanges::AllChanges,
                    "reject" => TrackChanges::RejectChanges,
                    _ => TrackChanges::AcceptChanges,
                };
            }
            "--indented-code-classes" => {
                reader.indented_code_classes =
                    value.split(',').map(weavon_ast::Text::new).collect();
            }
            "--default-image-extension" => reader.default_image_extension = value.into(),
            "-V" | "--variable" => {
                let (name, text) = value.split_once('=').unwrap_or((value, "true"));
                let text = Val::Simple(weavon_layout::literal(text));
                let variables = &mut writer.variables.0;
                let new = match variables.remove(name) {
                    None => text,
                    Some(Val::List(mut items)) => {
                        items.push(text);
                        Val::List(items)
                    }
                    Some(first) => Val::List(vec![first, text]),
                };
                variables.insert(name.to_string(), new);
            }
            flag => {
                takes_value = false;
                match flag {
                    "--toc" => writer.table_of_contents = true,
                    "-N" => writer.number_sections = true,
                    "--section-divs" => writer.section_divs = true,
                    "--natbib" => writer.cite_method = CiteMethod::Natbib,
                    "--biblatex" => writer.cite_method = CiteMethod::Biblatex,
                    "--html-q-tags" => writer.html_q_tags = true,
                    "--ascii" => writer.prefer_ascii = true,
                    "--reference-links" => writer.reference_links = true,
                    "--list-tables" => writer.list_tables = true,
                    "-i" => writer.incremental = true,
                    "--no-highlight" => writer.highlight_style = None,
                    "--lof" => writer.list_of_figures = true,
                    "--lot" => writer.list_of_tables = true,
                    "--link-images" => writer.link_images = true,
                    "--strip-comments" => reader.strip_comments = true,
                    "--mathjax" => {
                        writer.html_math_method = HtmlMathMethod::MathJax(
                            "https://cdn.jsdelivr.net/npm/mathjax@4/tex-chtml.js".into(),
                        );
                    }
                    "--katex" => {
                        writer.html_math_method = HtmlMathMethod::KaTex(
                            "https://cdn.jsdelivr.net/npm/katex@latest/dist/".into(),
                        );
                    }
                    other => panic!("the model has no option {other}"),
                }
            }
        }
        index += if takes_value { 2 } else { 1 };
    }
    environment
}

#[test]
fn the_options_objects_give_the_fields_of_pandoc() {
    let filter_source = include_str!("replay/options-dump.lua");
    let expected = include_str!("replay/options-expected.txt");
    let mut failures = Vec::new();
    let mut count = 0;
    for case in expected.split("@@@ ").skip(1) {
        let (command, lines) = case.split_once('\n').unwrap();
        count += 1;
        let filter = LuaFilter {
            path: "options-dump.lua",
            source: filter_source.as_bytes(),
        };
        let mut doc = Pandoc::default();
        apply_filter(
            &mut doc,
            &filter,
            &environment_for(command),
            &mut Context::pure(),
        )
        .unwrap();
        let Some(MetaValue::MetaString(actual)) = doc.meta.0.get("options") else {
            panic!("{command}: no result");
        };
        let differs =
            |want: &str, have: &str| want != have && !KNOWN.iter().any(|k| want.starts_with(k));
        for (want, have) in lines.trim_end().lines().zip(actual.lines()) {
            if differs(want, have) {
                failures.push(format!("{command}\n  oracle: {want}\n  weavon: {have}"));
            }
        }
        if lines.trim_end().lines().count() != actual.lines().count() {
            failures.push(format!("{command}: other number of lines"));
        }
    }
    assert!(count >= 20);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn lua_constructors_and_helpers_match_the_oracle() {
    let filter = LuaFilter {
        path: "options-constructors.lua",
        source: include_bytes!("replay/options-constructors.lua"),
    };
    let mut context = Context::pure();
    let resource_path = context.state.resource_path.clone();
    apply_filter(
        &mut Pandoc::default(),
        &filter,
        &FilterEnvironment::new("html"),
        &mut context,
    )
    .unwrap();
    assert_eq!(context.state.resource_path, resource_path);
}

#[test]
fn svg_math_round_trips_through_the_writer_options() {
    let source = br#"
assert(PANDOC_WRITER_OPTIONS.html_math_method == "mathsvg",
  tostring(PANDOC_WRITER_OPTIONS.html_math_method))
local options = pandoc.WriterOptions(PANDOC_WRITER_OPTIONS)
assert(options.html_math_method == "mathsvg", tostring(options.html_math_method))
options = pandoc.WriterOptions{html_math_method = "mathsvg"}
assert(options.html_math_method == "mathsvg", tostring(options.html_math_method))
"#;
    let filter = LuaFilter {
        path: "math-svg.lua",
        source,
    };
    let mut environment = FilterEnvironment::new("html");
    environment.writer_options.html_math_method = HtmlMathMethod::MathSvg;
    apply_filter(
        &mut Pandoc::default(),
        &filter,
        &environment,
        &mut Context::pure().with_compat(CompatMode::Native),
    )
    .unwrap();
}

/// Runs `source` as a filter and returns the error text, if any.
fn filter_error(source: &[u8], mode: CompatMode) -> Option<String> {
    let filter = LuaFilter {
        path: "math-method.lua",
        source,
    };
    apply_filter(
        &mut Pandoc::default(),
        &filter,
        &FilterEnvironment::new("html"),
        &mut Context::pure().with_compat(mode),
    )
    .err()
    .map(|error| error.to_string())
}

#[test]
fn svg_math_needs_native_mode_and_no_url() {
    let constructor = br#"pandoc.WriterOptions{html_math_method = "mathsvg"}"#;
    let table = br#"pandoc.WriterOptions{html_math_method = {method = "mathsvg"}}"#;
    let with_url =
        br#"pandoc.WriterOptions{html_math_method = {method = "mathsvg", url = "https://x"}}"#;
    for (source, shown) in [
        (&constructor[..], r#""mathsvg""#),
        (table, r#"{"method":"mathsvg"}"#),
    ] {
        assert_eq!(filter_error(source, CompatMode::Native), None);
        let error = filter_error(source, CompatMode::Pandoc3_14).unwrap();
        assert!(
            error.contains(&format!(
                "failed to decode: Unknown HTML math method {shown}"
            )),
            "{error}"
        );
    }
    let error = filter_error(with_url, CompatMode::Native).unwrap();
    assert!(
        error.contains(r#"Unknown HTML math method {"method":"mathsvg","url":"https://x"}"#),
        "{error}"
    );
}

#[test]
fn writer_options_html_math_method_matches_pandoc_json_decoding() {
    let numeric_url = br#"pandoc.WriterOptions{html_math_method = {method = "katex", url = 42}}"#;
    let error = filter_error(numeric_url, CompatMode::Pandoc3_14)
        .expect("numeric url must be rejected to match Pandoc");
    assert!(
        error.contains("failed to decode"),
        "unexpected error for numeric url: {error}"
    );

    let lossy_url = br#"
local opts = pandoc.WriterOptions{html_math_method = {method = "katex", url = "\255"}}
assert(opts.html_math_method.method == "katex")
assert(opts.html_math_method.url == "\239\191\189", tostring(opts.html_math_method.url))
"#;
    assert_eq!(filter_error(lossy_url, CompatMode::Pandoc3_14), None);

    let invalid_method = br#"pandoc.WriterOptions{html_math_method = {method = "\255"}}"#;
    let error = filter_error(invalid_method, CompatMode::Pandoc3_14)
        .expect("unknown lossy method must be rejected");
    assert!(
        error.contains("Unknown HTML math method {\"method\":\"\u{fffd}\"}"),
        "unexpected error for invalid UTF-8 method: {error}"
    );

    let numeric_method = br#"pandoc.WriterOptions{html_math_method = {method = 42}}"#;
    let error = filter_error(numeric_method, CompatMode::Pandoc3_14)
        .expect("numeric method must be rejected");
    assert!(
        error.contains("failed to decode"),
        "unexpected error for numeric method: {error}"
    );
}

#[test]
fn a_wrong_html_math_method_shows_its_json_form_as_pandoc_does() {
    let source = br#"
for _, case in ipairs{
  {7, '7'}, {2.5, '2.5'}, {true, 'true'}, {'MathJax', '"MathJax"'}, {'a"b', '"a\\"b"'},
  {{method = 'bogus', url = 'u'}, '{"method":"bogus","url":"u"}'},
  {{method = 'mathjax', url = 7}, '{"method":"mathjax","url":7}'},
  {{url = 'u'}, '{"url":"u"}'}, {{1, 2}, '[1,2]'}, {{}, '{}'},
} do
  local ok, err = pcall(pandoc.WriterOptions, {html_math_method = case[1]})
  local expected = 'failed to decode: Unknown HTML math method ' .. case[2]
  assert(not ok and tostring(err):find(expected, 1, true), tostring(err))
end
"#;
    assert_eq!(filter_error(source, CompatMode::Pandoc3_14), None);
}

#[test]
fn the_short_option_names_of_pandoc_give_the_same_values() {
    let source = br#"
local W, R = pandoc.WriterOptions, pandoc.ReaderOptions
local names = {
  {W, 'wrap_text', {auto = 'wrap-auto', none = 'wrap-none', preserve = 'wrap-preserve'}},
  {W, 'top_level_division', {part = 'top-level-part', chapter = 'top-level-chapter',
    section = 'top-level-section', default = 'top-level-default'}},
  {W, 'reference_location', {block = 'end-of-block', section = 'end-of-section',
    document = 'end-of-document'}},
  {R, 'track_changes', {accept = 'accept-changes', reject = 'reject-changes',
    all = 'all-changes', AcceptChanges = 'accept-changes',
    RejectChanges = 'reject-changes', AllChanges = 'all-changes'}},
}
for _, case in ipairs(names) do
  local constructor, field = case[1], case[2]
  for short, long in pairs(case[3]) do
    assert(constructor{[field] = short}[field] == long, field .. ' ' .. short)
    assert(constructor{[field] = long}[field] == long, field .. ' ' .. long)
    local options = constructor{}
    options[field] = short
    assert(options[field] == short, field .. ' ' .. short)
  end
end
for _, wrong in ipairs{'WrapNone', 'Auto', 'auto '} do
  local ok, err = pcall(W, {wrap_text = wrong})
  local expected = 'failed to decode: Unknown wrap method "' .. wrong .. '"'
  assert(not ok and tostring(err):find(expected, 1, true), tostring(err))
end
local ok, err = pcall(W, {top_level_division = 'TopLevelChapter'})
assert(not ok and tostring(err):find('Unknown top level division "TopLevelChapter"', 1, true))
"#;
    assert_eq!(filter_error(source, CompatMode::Pandoc3_14), None);
}

#[test]
fn pandoc_write_takes_each_name_of_a_wrap_method() {
    let source = br#"
local doc = pandoc.Pandoc{pandoc.Para('one two three four five six seven')}
local wrapped = 'one two\nthree four\nfive six\nseven\n'
local unwrapped = 'one two three four five six seven\n'
for name, expected in pairs{
  auto = wrapped, ['wrap-auto'] = wrapped,
  none = unwrapped, ['wrap-none'] = unwrapped,
  preserve = unwrapped, ['wrap-preserve'] = unwrapped,
} do
  local text = pandoc.write(doc, 'plain', {columns = 10, wrap_text = name})
  assert(text == expected, name .. ': ' .. text)
end
local options = pandoc.WriterOptions{columns = 10}
options.wrap_text = 'none'
assert(pandoc.write(doc, 'plain', options) == unwrapped)
local soft = pandoc.Pandoc{pandoc.Para{pandoc.Str 'one', pandoc.SoftBreak(), pandoc.Str 'two'}}
assert(pandoc.write(soft, 'markdown', {wrap_text = 'preserve'}) == 'one\ntwo\n')
assert(pandoc.write(soft, 'markdown', {wrap_text = 'none'}) == 'one two\n')
"#;
    let filter = LuaFilter {
        path: "wrap.lua",
        source,
    };
    let mut environment = FilterEnvironment::new("json");
    environment.writers = weavon::formats::writer;
    apply_filter(
        &mut Pandoc::default(),
        &filter,
        &environment,
        &mut Context::pure(),
    )
    .unwrap();
}

/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> parses an assigned option value when a function uses
/// the options, so a later assignment can correct a wrong value.
#[test]
fn an_assigned_option_value_is_parsed_when_a_function_uses_it() {
    let source = br#"
local doc = pandoc.Pandoc{pandoc.Para('one two three four five six seven')}
local wrapped = 'one two\nthree four\nfive six\nseven\n'
local unwrapped = 'one two three four five six seven\n'
local W = pandoc.WriterOptions
local function fails(expected, f, ...)
  local ok, err = pcall(f, ...)
  assert(not ok and tostring(err) == expected, tostring(err))
end
for _, name in ipairs{'none', 'wrap-none', 'preserve', 'wrap-preserve'} do
  local options = W{columns = 10}
  options.wrap_text = name
  assert(options.wrap_text == name, name)
  assert(pandoc.write(doc, 'plain', options) == unwrapped, name)
end
local options = W{columns = 10}
options.wrap_text = 'Bogus'
assert(options.wrap_text == 'Bogus')
options.wrap_text = 'none'
assert(pandoc.write(doc, 'plain', options) == unwrapped)
options = W{}
options.columns = 'ten'
options.columns = 10
assert(pandoc.write(doc, 'plain', options) == wrapped)
options = W{columns = 10}
options.columns = 'ten'
options.columns = nil
assert(options.columns == 10)
assert(pandoc.write(doc, 'plain', options) == wrapped)
options = W{split_level = 3}
options.epub_chapter_level = 5
options.epub_chapter_level = nil
assert(options.split_level == 3 and options.epub_chapter_level == 3)
local unknown = 'failed to decode: Unknown wrap method "Bogus"'
options = W{}
options.wrap_text = 'Bogus'
fails(unknown, pandoc.write, doc, 'plain', options)
fails(unknown, tostring, options)
fails(unknown, W, options)
fails(unknown, function() return options.columns end)
options.wrap_text = 42
fails('failed to decode: Unknown wrap method 42', pandoc.write, doc, 'plain', options)
for field, case in pairs{
  columns = {'ten', 'Integral expected, got string'},
  number_offset = {'x', 'table expected, got string\n\twhile retrieving list'},
  variables = {7, 'table expected, got number\n\twhile retrieving Map'},
  identifier_prefix = {{}, 'string expected, got table'},
  highlight_method = {'x', 'failed to decode: Unknown highlighting method x'},
} do
  options = W{}
  options[field] = case[1]
  assert(options[field] == case[1], field)
  fails(case[2], pandoc.write, doc, 'plain', options)
  fails(case[2], pandoc.write, doc, 'plain', {[field] = case[1]})
end
assert(pandoc.write(doc, 'plain', {template = 7}) == unwrapped)
local offset = {2}
options = W{number_sections = true}
options.number_offset = offset
offset[1] = 6
local html = pandoc.write(pandoc.Pandoc{pandoc.Header(1, 'H')}, 'html', options)
assert(html:find('data-number="7"', 1, true), html)
local reader = pandoc.ReaderOptions{}
reader.track_changes = 'Bogus'
assert(reader.track_changes == 'Bogus')
fails('all choices failed', pandoc.read, 'x', 'markdown', reader)
reader.track_changes = 'accept'
assert(pandoc.read('x', 'markdown', reader).blocks[1].tag == 'Para')
"#;
    let filter = LuaFilter {
        path: "assigned.lua",
        source,
    };
    let mut environment = FilterEnvironment::new("json");
    environment.readers = weavon::formats::reader;
    environment.writers = weavon::formats::writer;
    apply_filter(
        &mut Pandoc::default(),
        &filter,
        &environment,
        &mut Context::pure(),
    )
    .unwrap();
}

/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> uses a table that a filter read from the options
/// and then changed.
#[test]
fn a_changed_table_of_the_options_applies_at_the_next_use() {
    let source = br#"
local doc = pandoc.Pandoc{pandoc.Header(1, 'H'), pandoc.Para('one two')}
local options = pandoc.WriterOptions{template = pandoc.template.compile('[$foo$]$body$')}
options.variables.foo = 'bar'
assert(pandoc.write(doc, 'plain', options) == '[bar]H\n\none two\n')
assert(tostring(pandoc.WriterOptions(options).variables.foo) == 'bar')
options = pandoc.WriterOptions{number_sections = true}
options.number_offset[1] = 4
assert(pandoc.write(doc, 'html', options):find('data-number="5"', 1, true))
options.number_offset[1] = 'x'
local ok, err = pcall(pandoc.write, doc, 'html', options)
assert(not ok and tostring(err) ==
  'Integral expected, got string\n\twhile retrieving index 1\n\twhile retrieving list', tostring(err))
local reader = pandoc.ReaderOptions{}
table.insert(reader.indented_code_classes, 'lua')
assert(pandoc.read('    x = 1\n', 'markdown', reader).blocks[1].classes[1] == 'lua')
PANDOC_WRITER_OPTIONS.variables.foo = 'global'
assert(tostring(pandoc.WriterOptions(PANDOC_WRITER_OPTIONS).variables.foo) == 'global')
"#;
    let filter = LuaFilter {
        path: "changed-table.lua",
        source,
    };
    let mut environment = FilterEnvironment::new("json");
    environment.readers = weavon::formats::reader;
    environment.writers = weavon::formats::writer;
    apply_filter(
        &mut Pandoc::default(),
        &filter,
        &environment,
        &mut Context::pure(),
    )
    .unwrap();
}

/// After a filter reads `variables`, <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> reads an empty
/// list of the context back as an empty map, which a template counts as a
/// value.
#[test]
fn an_empty_list_variable_reads_back_as_an_empty_map() {
    let source = br#"
local doc = pandoc.Pandoc{pandoc.Para('a')}
local function show()
  local options = pandoc.WriterOptions(PANDOC_WRITER_OPTIONS)
  options.template = pandoc.template.compile(
    '$if(x)$x-yes$else$x-no$endif$ $if(y)$y-yes$else$y-no$endif$ [$for(x)$i$endfor$]\n')
  return pandoc.write(doc, 'plain', options)
end
assert(show() == 'x-no y-yes []\n', show())
assert(#PANDOC_WRITER_OPTIONS.variables.x == 0)
assert(show() == 'x-yes y-yes [i]\n', show())
"#;
    let filter = LuaFilter {
        path: "empty-list.lua",
        source,
    };
    let mut environment = FilterEnvironment::new("plain");
    environment.writers = weavon::formats::writer;
    let variables = &mut environment.writer_options.variables;
    variables.insert("x", Val::List(Vec::new()));
    variables.insert("y", Val::Map(weavon_templates::Context::new()));
    apply_filter(
        &mut Pandoc::default(),
        &filter,
        &environment,
        &mut Context::pure(),
    )
    .unwrap();
}

/// A style table that a filter read keeps its style until the filter
/// changes it, as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[test]
fn a_changed_style_table_applies_and_an_unchanged_one_keeps_its_style() {
    let source = br#"
local doc = pandoc.Pandoc{pandoc.CodeBlock('x = 1', {class = 'lua'})}
local function out()
  return pandoc.write(doc, 'docx', pandoc.WriterOptions(PANDOC_WRITER_OPTIONS))
end
local before = out()
local style = PANDOC_WRITER_OPTIONS.highlight_method
assert(out() == before, 'reading the style changed the output')
style['background-color'] = '#000000'
assert(out() ~= before, 'the changed style was not used')
assert(pandoc.WriterOptions(PANDOC_WRITER_OPTIONS).highlight_method['background-color']
  == '#000000')
"#;
    let filter = LuaFilter {
        path: "style-table.lua",
        source,
    };
    let mut environment = FilterEnvironment::new("html");
    environment.writers = weavon::formats::writer;
    environment.writer_options.highlight_method =
        weavon_core::HighlightMethod::Style("kate".into());
    environment.writer_options.highlight_style = Some("kate".into());
    apply_filter(
        &mut Pandoc::default(),
        &filter,
        &environment,
        &mut Context::pure(),
    )
    .unwrap();
}

/// A reused Lua state gives each document new options objects, so a table
/// that one document changed does not reach the next document.
#[test]
fn a_changed_table_of_the_options_stays_in_its_document_when_the_state_is_reused() {
    let source = br#"
local variables = PANDOC_WRITER_OPTIONS.variables
assert(variables.leak == nil, 'the variable of the document before is still there')
variables.leak = 'yes'
assert(tostring(pandoc.WriterOptions(PANDOC_WRITER_OPTIONS).variables.leak) == 'yes')
"#;
    let filter = LuaFilter {
        path: "pooled-table.lua",
        source,
    };
    let environment = FilterEnvironment::new("html");
    let _pool = weavon_lua::enable_thread_pool();
    weavon_lua::reset_pool_stats();
    for _ in 0..2 {
        apply_filter(
            &mut Pandoc::default(),
            &filter,
            &environment,
            &mut Context::pure(),
        )
        .unwrap();
    }
    assert_eq!(weavon_lua::pool_stats().hits, 1);
}

#[test]
fn reader_and_writer_options_abbreviations_highlight_method_and_tostring() {
    let source = br#"
-- Library ReaderOptions{} uses Pandoc's 28 default abbreviations.
local ro = pandoc.ReaderOptions{}
local ro_keys = {}
for k in pairs(ro.abbreviations) do ro_keys[#ro_keys + 1] = k end
table.sort(ro_keys)
assert(#ro_keys == 28, 'expected 28 library abbreviations, got ' .. #ro_keys)
assert(ro.abbreviations['M.D.'] and ro.abbreviations['Ph.D.'])
assert(not ro.abbreviations['Apr.'])

-- CLI PANDOC_READER_OPTIONS uses all 80 default abbreviations.
local cli_keys = {}
for k in pairs(PANDOC_READER_OPTIONS.abbreviations) do cli_keys[#cli_keys + 1] = k end
assert(#cli_keys == 80, 'expected 80 CLI abbreviations, got ' .. #cli_keys)
assert(PANDOC_READER_OPTIONS.abbreviations['M.D.'])
assert(PANDOC_READER_OPTIONS.abbreviations['Ph.D.'])
assert(PANDOC_READER_OPTIONS.abbreviations['aetat.'])

-- highlight_method for a named style is a skylighting style table.
local hm = PANDOC_WRITER_OPTIONS.highlight_method
assert(type(hm) == 'table', 'expected style table, got ' .. type(hm))
assert(hm['background-color'] == '#ffffff', tostring(hm['background-color']))
assert(hm['text-styles']['Alert'].bold == true)

-- WriterOptions accepts a style table and formats tostring in Pandoc Show form.
local wo = pandoc.WriterOptions{ highlight_method = hm }
assert(type(wo.highlight_method) == 'table')
assert(wo.highlight_method['background-color'] == '#ffffff')
local ws = tostring(pandoc.WriterOptions{})
assert(ws:sub(1, 15) == 'WriterOptions {', ws)
assert(ws:find('writerHighlightMethod = DefaultHighlighting', 1, true), ws)
"#;
    let filter = LuaFilter {
        path: "opts_parity.lua",
        source,
    };
    let mut env = FilterEnvironment::new("html");
    env.writer_options.highlight_method = weavon_core::HighlightMethod::Style("kate".into());
    env.writer_options.highlight_style = Some("kate".into());
    apply_filter(&mut Pandoc::default(), &filter, &env, &mut Context::pure()).unwrap();
}
