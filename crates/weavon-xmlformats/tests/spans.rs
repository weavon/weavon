//! The source spans that the reader records.

use weavon_ast::source::{LineIndex, resolve};
use weavon_core::{Context, Reader, ReaderOptions, Source, Sources, default_extensions};

fn spans(format: &str, text: &str) -> Vec<String> {
    spans_of(format, &[text])
}

fn spans_of(format: &str, texts: &[&str]) -> Vec<String> {
    let source = |text: &&str| Source {
        name: "".into(),
        text: (*text).into(),
    };
    let sources = Sources(texts.iter().map(source).collect());
    let joined = sources.concat();
    let text = joined.as_str();
    let Some(Reader::Text(reader)) = weavon_xmlformats::reader(format) else {
        unreachable!("no text reader for {format}");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(format);
    let read = |track| {
        let mut context = Context::pure();
        context.set_track_source_spans(track);
        let doc = reader
            .read(&sources, &options, &mut context)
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
fn docbook_blocks_and_inlines_have_exact_spans() {
    let text = concat!(
        "\u{feff}<?xml version=\"1.0\"?>\n<!DOCTYPE article [<!ENTITY x \"<b>\">]>\n",
        "<article><info><title>T <emphasis>not here</emphasis></title></info>\n",
        "<section xml:id=\"s\"><title>Über</title>\n",
        "<para>See <link linkend=\"s\">a <emphasis>link</emphasis></link>, <literal>x</literal><footnote><para>note</para></footnote>.</para>\n",
        "<programlisting><![CDATA[<a>\n]]>b</programlisting>\n",
        "<itemizedlist><title>List</title><listitem><para>one</para></listitem><!-- <para> -->\n",
        "<listitem><para>two <emphasis>a</emphasis><emphasis>b</emphasis> <emphasis>c</emphasis></para></listitem></itemizedlist>\n",
        "<para role=\"r\">text\n<orderedlist><listitem><simpara>in</simpara></listitem></orderedlist> tail </para>\n",
        "<variablelist><varlistentry><term>t</term><listitem><para>d</para></listitem></varlistentry></variablelist>\n",
        "<table><title>Cap</title><tgroup cols=\"1\"><tbody><row><entry>cell</entry></row></tbody></tgroup></table>\n",
        "<figure><title>Fig</title><mediaobject><imageobject><imagedata fileref=\"a.png\"/></imageobject></mediaobject></figure>\n",
        "</section></article>",
    );
    assert_eq!(
        spans("docbook", text),
        [
            "/0 Header 4:21-4:40 <title>Über</title>",
            "/1 Para 5:1-5:131 <para>See <link linkend=\"s\">a <emphasis>link</emphasis></link>, <literal>x</literal><footnote><para>note</para></footnote>.</para>",
            "/1/2 Link 5:11-5:63 <link linkend=\"s\">a <emphasis>link</emphasis></link>",
            "/1/2/2 Emph 5:31-5:56 <emphasis>link</emphasis>",
            "/1/5 Code 5:65-5:85 <literal>x</literal>",
            "/1/6 Note 5:85-5:123 <footnote><para>note</para></footnote>",
            "/1/6/0 Para 5:95-5:112 <para>note</para>",
            "/2 CodeBlock 6:1-7:22 <programlisting><![CDATA[<a>\n]]>b</programlisting>",
            "/3 Div 8:1-9:121 <itemizedlist><title>List</title><listitem><para>one</para></listitem><!-- <para> -->\n<listitem><para>two <emphasis>a</emphasis><emphasis>b</emphasis> <emphasis>c</emphasis></para></listitem></itemizedlist>",
            "/3/0 Div 8:15-8:34 <title>List</title>",
            "/3/0/0 Plain 8:15-8:34 <title>List</title>",
            "/3/1 BulletList 8:34-9:106 <listitem><para>one</para></listitem><!-- <para> -->\n<listitem><para>two <emphasis>a</emphasis><emphasis>b</emphasis> <emphasis>c</emphasis></para></listitem>",
            "/3/1/0 Item 8:34-8:71 <listitem><para>one</para></listitem>",
            "/3/1/0/0 Para 8:44-8:60 <para>one</para>",
            "/3/1/1 Item 9:1-9:106 <listitem><para>two <emphasis>a</emphasis><emphasis>b</emphasis> <emphasis>c</emphasis></para></listitem>",
            "/3/1/1/0 Para 9:11-9:95 <para>two <emphasis>a</emphasis><emphasis>b</emphasis> <emphasis>c</emphasis></para>",
            "/3/1/1/0/2 Emph 9:21-9:65 <emphasis>a</emphasis><emphasis>b</emphasis>",
            "/3/1/1/0/4 Emph 9:66-9:88 <emphasis>c</emphasis>",
            "/4 Para 10:16-10:20 text",
            "/5 OrderedList 11:1-11:70 <orderedlist><listitem><simpara>in</simpara></listitem></orderedlist>",
            "/5/0 Item 11:14-11:56 <listitem><simpara>in</simpara></listitem>",
            "/5/0/0 Para 11:24-11:45 <simpara>in</simpara>",
            "/6 Para 11:71-11:75 tail",
            "/7 DefinitionList 12:1-12:108 <variablelist><varlistentry><term>t</term><listitem><para>d</para></listitem></varlistentry></variablelist>",
            "/7/0 DefItem 12:15-12:93 <varlistentry><term>t</term><listitem><para>d</para></listitem></varlistentry>",
            "/7/0/0 Term 12:29-12:43 <term>t</term>",
            "/7/0/1 Item 12:43-12:78 <listitem><para>d</para></listitem>",
            "/7/0/1/0 Para 12:53-12:67 <para>d</para>",
            "/8 Table 13:1-13:105 <table><title>Cap</title><tgroup cols=\"1\"><tbody><row><entry>cell</entry></row></tbody></tgroup></table>",
            "/8/0 Caption 13:8-13:26 <title>Cap</title>",
            "/8/0/0 Plain 13:8-13:26 <title>Cap</title>",
            "/8/1 Cell 13:55-13:74 <entry>cell</entry>",
            "/8/1/0 Plain 13:62-13:66 cell",
            "/9 Figure 14:1-14:118 <figure><title>Fig</title><mediaobject><imageobject><imagedata fileref=\"a.png\"/></imageobject></mediaobject></figure>",
            "/9/0 Caption 14:9-14:27 <title>Fig</title>",
            "/9/0/0 Plain 14:9-14:27 <title>Fig</title>",
            "/9/1 Plain 14:27-14:109 <mediaobject><imageobject><imagedata fileref=\"a.png\"/></imageobject></mediaobject>",
            "/9/1/0 Image 14:27-14:109 <mediaobject><imageobject><imagedata fileref=\"a.png\"/></imageobject></mediaobject>",
        ]
    );
}

#[test]
fn jats_blocks_and_citations_have_exact_spans() {
    let text = concat!(
        "<article><front><article-meta><abstract><p>not here</p></abstract></article-meta></front>\n",
        "<body><sec><title>One</title>\n",
        "<p>As <xref ref-type=\"bibr\" rid=\"ref-a\">1</xref> and <xref ref-type=\"fn\" rid=\"fn1\">2</xref> and ",
        "<inline-formula><tex-math>$x$</tex-math></inline-formula>.</p>\n",
        "<disp-formula><tex-math>$$y$$</tex-math></disp-formula>\n",
        "<list list-type=\"order\"><list-item><p>a</p></list-item></list>\n",
        "<def-list><def-item><term>t</term><def><p>d</p></def></def-item></def-list>\n",
        "</sec></body>\n",
        "<back><fn-group><fn id=\"fn1\"><p>the note</p></fn></fn-group>",
        "<ref-list><title>Refs</title><ref id=\"ref-a\"/></ref-list></back></article>\n",
    );
    assert_eq!(
        spans("jats", text),
        [
            "/0 Header 2:12-2:30 <title>One</title>",
            "/1 Para 3:1-3:159 <p>As <xref ref-type=\"bibr\" rid=\"ref-a\">1</xref> and <xref ref-type=\"fn\" rid=\"fn1\">2</xref> and <inline-formula><tex-math>$x$</tex-math></inline-formula>.</p>",
            "/1/2 Cite 3:7-3:49 <xref ref-type=\"bibr\" rid=\"ref-a\">1</xref>",
            "/1/6 Note 3:54-3:92 <xref ref-type=\"fn\" rid=\"fn1\">2</xref>",
            "/1/10 Math 3:97-3:154 <inline-formula><tex-math>$x$</tex-math></inline-formula>",
            "/2 Para 4:1-4:56 <disp-formula><tex-math>$$y$$</tex-math></disp-formula>",
            "/2/0 Math 4:1-4:56 <disp-formula><tex-math>$$y$$</tex-math></disp-formula>",
            "/3 OrderedList 5:1-5:63 <list list-type=\"order\"><list-item><p>a</p></list-item></list>",
            "/3/0 Item 5:25-5:56 <list-item><p>a</p></list-item>",
            "/3/0/0 Para 5:36-5:44 <p>a</p>",
            "/4 DefinitionList 6:1-6:76 <def-list><def-item><term>t</term><def><p>d</p></def></def-item></def-list>",
            "/4/0 DefItem 6:11-6:65 <def-item><term>t</term><def><p>d</p></def></def-item>",
            "/4/0/0 Term 6:21-6:35 <term>t</term>",
            "/4/0/1 Item 6:35-6:54 <def><p>d</p></def>",
            "/4/0/1/0 Para 6:40-6:48 <p>d</p>",
            "/5 Header 8:71-8:90 <title>Refs</title>",
            "/6 Div 8:61-8:71 <ref-list>",
        ]
    );
}

#[test]
fn fictionbook_blocks_and_inlines_have_exact_spans() {
    let text = concat!(
        "<FictionBook><description><title-info><annotation><p>not here</p></annotation></title-info></description>\r\n",
        "<body><section><title><p>One</p></title>\r\n<p>A <strong>b</strong> <a href=\"u\">c</a> <code>d</code></p>\r\n",
        "<cite><p>e</p></cite><empty-line/><poem><stanza><v>v</v></stanza></poem>",
        "<image href=\"#i\"/></section></body></FictionBook>",
    );
    assert_eq!(
        spans("fb2", text),
        [
            "/0 Div 2:7-4:101 <section><title><p>One</p></title>\r\n<p>A <strong>b</strong> <a href=\"u\">c</a> <code>d</code></p>\r\n<cite><p>e</p></cite><empty-line/><poem><stanza><v>v</v></stanza></poem><image href=\"#i\"/></section>",
            "/0/0 Header 2:16-2:41 <title><p>One</p></title>",
            "/0/1 Para 3:1-3:61 <p>A <strong>b</strong> <a href=\"u\">c</a> <code>d</code></p>",
            "/0/1/2 Strong 3:6-3:24 <strong>b</strong>",
            "/0/1/4 Link 3:25-3:42 <a href=\"u\">c</a>",
            "/0/1/6 Code 3:43-3:57 <code>d</code>",
            "/0/2 BlockQuote 4:1-4:22 <cite><p>e</p></cite>",
            "/0/2/0 Para 4:7-4:15 <p>e</p>",
            "/0/3 HorizontalRule 4:22-4:35 <empty-line/>",
            "/0/4 LineBlock 4:41-4:66 <stanza><v>v</v></stanza>",
            "/0/5 Para 4:73-4:91 <image href=\"#i\"/>",
            "/0/5/0 Image 4:73-4:91 <image href=\"#i\"/>",
        ]
    );
}

#[test]
fn a_document_in_two_sources_has_the_same_text_with_spans() {
    for (format, before, after, span) in [
        (
            "docbook",
            "<article><programlisting>\u{e9}",
            "b</programlisting></article>",
            "/0 CodeBlock 1:10-3:19 <programlisting>\u{e9}\n\nb</programlisting>",
        ),
        (
            "jats",
            "<article><body><preformat>\u{e9}",
            "b</preformat></body></article>",
            "/0 CodeBlock 1:16-3:14 <preformat>\u{e9}\n\nb</preformat>",
        ),
        (
            "bits",
            "<book><book-body><preformat>\u{e9}",
            "b</preformat></book-body></book>",
            "/0 CodeBlock 1:18-3:14 <preformat>\u{e9}\n\nb</preformat>",
        ),
        (
            "fb2",
            "<FictionBook><body><section><p><code>\u{e9}",
            "b</code></p></section></body></FictionBook>",
            "/0/0/0 Code 1:32-3:9 <code>\u{e9}\n\nb</code>",
        ),
    ] {
        let spans = spans_of(format, &[before, after]);
        assert!(spans.iter().any(|entry| entry == span), "{spans:?}");
    }
}
