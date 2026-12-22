//! The source spans that the reader records.

use weavon_ast::source::{LineIndex, resolve};
use weavon_core::{Context, Reader, ReaderOptions, Sources, default_extensions};

/// Each span as `path kind line:column-line:column`, with its source text.
fn spans(format: &str, text: &str) -> Vec<String> {
    let Some(Reader::Text(reader)) = weavon_ipynb::reader(format) else {
        unreachable!("no text reader for {format}");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(format);
    let read = |track| {
        let mut context = Context::pure();
        context.set_track_source_spans(track);
        let doc = reader
            .read(&Sources::from_text(text), &options, &mut context)
            .unwrap_or_else(|error| unreachable!("{error}"));
        (doc, context.span_table().clone())
    };
    let (plain, none) = read(false);
    let (doc, map) = read(true);
    assert!(none.is_empty());
    assert_eq!(plain, doc, "the spans do not change the document");
    assert!(map.invalid_spans(text).is_empty());
    let lines = LineIndex::new(text);
    let place = |offset| match lines.line_col(text, offset) {
        Some(at) => format!("{}:{}", at.line, at.col),
        None => "?".to_owned(),
    };
    map.iter()
        .map(|(path, entry)| {
            let kind = resolve(&doc.blocks, path).map(|node| node.kind());
            assert_eq!(kind, Some(entry.kind), "{path}");
            let (start, end) = (place(entry.span.start), place(entry.span.end));
            let source = entry.span.slice(text).unwrap_or_default();
            format!("{path} {:?} {start}-{end} {source}", entry.kind)
        })
        .collect()
}

#[test]
fn cells_have_exact_spans_through_the_escapes_of_the_strings() {
    let text = r##"{
 "cells": [
  {"cell_type": "markdown", "metadata": {"a": "[{"}, "source": [
    "# The *caf\u00e9* \"A\"\n",
    "\n",
    "See [x\\_y](u) and `c\ud83d\ude00d` @doe.\n",
    "\n",
    "- one\n",
    "- **two**\n",
    "\n",
    "```\n",
    "a\tb\n",
    "```"
  ]},
  {"cell_type": "code", "execution_count": 1, "metadata": {}, "source": ["x = \"1\"\n", "y\n"],
   "outputs": [
    {"output_type": "stream", "name": "stdout", "text": "o\\ut\n"},
    {"output_type": "execute_result", "execution_count": 1, "metadata": {},
     "data": {"text/plain": ["42"]}},
    {"output_type": "display_data", "metadata": {},
     "data": {"text/plain": "p", "image/png": "aGk="}},
    {"output_type": "error", "ename": "E", "evalue": "v", "traceback": ["t1", "t2"]}
   ]},
  {"cell_type": "raw", "metadata": {}, "source": "<b>"},
  {"cell_type": "markdown", "metadata": {}, "source": []}
 ],
 "metadata": {}, "nbformat": 4, "nbformat_minor": 5
}"##;
    assert_eq!(
        spans("ipynb", text),
        [
            "/0 Div 3:3-14:5 {\"cell_type\": \"markdown\", \"metadata\": {\"a\": \"[{\"}, \"source\": [\n    \"# The *caf\\u00e9* \\\"A\\\"\\n\",\n    \"\\n\",\n    \"See [x\\\\_y](u) and `c\\ud83d\\ude00d` @doe.\\n\",\n    \"\\n\",\n    \"- one\\n\",\n    \"- **two**\\n\",\n    \"\\n\",\n    \"```\\n\",\n    \"a\\tb\\n\",\n    \"```\"\n  ]}",
            "/0/0 Header 4:6-4:29 # The *caf\\u00e9* \\\"A\\\"",
            "/0/0/2 Emph 4:12-4:23 *caf\\u00e9*",
            "/0/1 Para 6:6-6:47 See [x\\\\_y](u) and `c\\ud83d\\ude00d` @doe.",
            "/0/1/2 Link 6:10-6:20 [x\\\\_y](u)",
            "/0/1/6 Code 6:25-6:41 `c\\ud83d\\ude00d`",
            "/0/2 BulletList 8:6-9:15 - one\\n\",\n    \"- **two**",
            "/0/2/0/0 Plain 8:8-8:11 one",
            "/0/2/1/0 Plain 9:8-9:15 **two**",
            "/0/2/1/0/0 Strong 9:8-9:15 **two**",
            "/0/3 CodeBlock 11:6-13:9 ```\\n\",\n    \"a\\tb\\n\",\n    \"```",
            "/1 Div 15:3-23:6 {\"cell_type\": \"code\", \"execution_count\": 1, \"metadata\": {}, \"source\": [\"x = \\\"1\\\"\\n\", \"y\\n\"],\n   \"outputs\": [\n    {\"output_type\": \"stream\", \"name\": \"stdout\", \"text\": \"o\\\\ut\\n\"},\n    {\"output_type\": \"execute_result\", \"execution_count\": 1, \"metadata\": {},\n     \"data\": {\"text/plain\": [\"42\"]}},\n    {\"output_type\": \"display_data\", \"metadata\": {},\n     \"data\": {\"text/plain\": \"p\", \"image/png\": \"aGk=\"}},\n    {\"output_type\": \"error\", \"ename\": \"E\", \"evalue\": \"v\", \"traceback\": [\"t1\", \"t2\"]}\n   ]}",
            "/1/0 CodeBlock 15:75-15:93 x = \\\"1\\\"\\n\", \"y\\n",
            "/1/1 Div 17:5-17:67 {\"output_type\": \"stream\", \"name\": \"stdout\", \"text\": \"o\\\\ut\\n\"}",
            "/1/1/0 CodeBlock 17:58-17:65 o\\\\ut\\n",
            "/1/2 Div 18:5-19:37 {\"output_type\": \"execute_result\", \"execution_count\": 1, \"metadata\": {},\n     \"data\": {\"text/plain\": [\"42\"]}}",
            "/1/2/0 CodeBlock 19:31-19:33 42",
            "/1/3 Div 20:5-21:55 {\"output_type\": \"display_data\", \"metadata\": {},\n     \"data\": {\"text/plain\": \"p\", \"image/png\": \"aGk=\"}}",
            "/1/3/0 Para 21:48-21:52 aGk=",
            "/1/3/0/0 Image 21:48-21:52 aGk=",
            "/1/4 Div 22:5-22:85 {\"output_type\": \"error\", \"ename\": \"E\", \"evalue\": \"v\", \"traceback\": [\"t1\", \"t2\"]}",
            "/1/4/0 CodeBlock 22:74-22:82 t1\", \"t2",
            "/2 Div 24:3-24:56 {\"cell_type\": \"raw\", \"metadata\": {}, \"source\": \"<b>\"}",
            "/2/0 RawBlock 24:51-24:54 <b>",
            "/3 Div 25:3-25:58 {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": []}",
        ]
    );
}

#[test]
fn an_early_notebook_has_spans_in_each_worksheet() {
    let text = r##"{"nbformat": 3, "nbformat_minor": 0, "metadata": {}, "worksheets": [
 {"cells": [{"cell_type": "heading", "level": 2, "metadata": {}, "source": "A *b*"}]},
 {"cells": [{"cell_type": "code", "input": "z", "language": "r", "metadata": {}, "outputs": [
  {"output_type": "pyout", "prompt_number": 1, "metadata": {}, "html": "<i>", "text": ["r"]}]}]}
]}"##;
    assert_eq!(
        spans("ipynb", text),
        [
            "/0 Div 2:13-2:84 {\"cell_type\": \"heading\", \"level\": 2, \"metadata\": {}, \"source\": \"A *b*\"}",
            "/0/0 Header 2:77-2:82 A *b*",
            "/0/0/2 Emph 2:79-2:82 *b*",
            "/1 Div 3:13-4:95 {\"cell_type\": \"code\", \"input\": \"z\", \"language\": \"r\", \"metadata\": {}, \"outputs\": [\n  {\"output_type\": \"pyout\", \"prompt_number\": 1, \"metadata\": {}, \"html\": \"<i>\", \"text\": [\"r\"]}]}",
            "/1/0 CodeBlock 3:45-3:46 z",
            "/1/1 Div 4:3-4:93 {\"output_type\": \"pyout\", \"prompt_number\": 1, \"metadata\": {}, \"html\": \"<i>\", \"text\": [\"r\"]}",
            "/1/1/0 CodeBlock 4:89-4:90 r",
        ]
    );
}
