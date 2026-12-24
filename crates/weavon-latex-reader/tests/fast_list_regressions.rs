//! Regression tests for `fast_list` warning slices and error recovery.

#[cfg(test)]
mod tests {
    use weavon_ast::{Block, Inline, Pandoc};
    use weavon_core::{Context, FormatSpec, LogMessage, Reader, ReaderOptions, SourcePos, Sources};

    fn default_opts() -> ReaderOptions {
        let mut opts = ReaderOptions::default();
        opts.extensions = FormatSpec::parse("latex").extensions().expect("extensions");
        opts
    }

    fn parse_latex(input: &str, context: &mut Context) -> Pandoc {
        let Reader::Text(reader) = weavon_latex_reader::reader("latex").expect("latex reader")
        else {
            panic!("expected text reader");
        };
        reader
            .read(&Sources::from_text(input), &default_opts(), context)
            .expect("parse")
    }

    #[test]
    fn fast_list_tightlist_skipped_content_includes_trailing_space() {
        let mut context = Context::pure();
        context.hold_messages();
        let doc = parse_latex(
            "\\begin{itemize}\n\\tightlist \n\\item a\n\\end{itemize}\n",
            &mut context,
        );
        let messages = context.release_messages();
        assert_eq!(
            doc.blocks,
            vec![Block::BulletList(vec![vec![Block::Para(vec![
                Inline::Str("a".into())
            ])]])]
        );
        assert_eq!(
            messages,
            vec![LogMessage::SkippedContent(
                "\\tightlist ".into(),
                SourcePos::new("", 2, 12),
            )]
        );
    }

    #[test]
    fn fast_list_mismatched_end_gives_the_messages_and_numbers_of_pandoc() {
        let input = concat!(
            "\\begin{enumerate}\n",
            "\\tightlist \n",
            "\\item First\\footnote{\\label{fn1}note1}\n",
            "\\end{itemize}\n",
            "\\end{enumerate}\n",
            "\n",
            "Next\\footnote{\\label{fn2}note2} see \\ref{fn2}.\n",
        );
        let mut context = Context::pure();
        context.hold_messages();
        let doc = parse_latex(input, &mut context);
        let messages = context.release_messages();

        // Pandoc reads the environment as a list, and then as an unknown environment.
        let tightlist_msgs: Vec<_> = messages
            .iter()
            .filter(|m| {
                matches!(m, LogMessage::SkippedContent(raw, _) if raw.as_str() == "\\tightlist ")
            })
            .collect();
        assert_eq!(tightlist_msgs.len(), 2, "messages: {messages:?}");

        let Some(Block::Para(inlines)) = doc.blocks.last() else {
            panic!("expected trailing paragraph, got: {:?}", doc.blocks);
        };
        let ref_text = inlines.iter().find_map(|inline| match inline {
            Inline::Link(b) if b.2.url.as_str() == "#fn2" => Some(b.1.as_slice()),
            _ => None,
        });
        assert_eq!(ref_text, Some([Inline::Str("1".into())].as_slice()));
    }

    #[test]
    fn fast_list_nested_document_does_not_reparse_warnings_or_footnotes() {
        let input = concat!(
            "\\begin{enumerate}\n",
            "\\tightlist \n",
            "\\item First\\footnote{\\label{fn1}note1}\n",
            "\\begin{document}\n",
            "\\end{enumerate}\n",
            "\n",
            "Next\\footnote{\\label{fn2}note2} see \\ref{fn2}.\n",
        );
        let mut context = Context::pure();
        context.hold_messages();
        let doc = parse_latex(input, &mut context);
        let messages = context.release_messages();

        let tightlist_msgs: Vec<_> = messages
            .iter()
            .filter(|m| {
                matches!(m, LogMessage::SkippedContent(raw, _) if raw.as_str() == "\\tightlist ")
            })
            .collect();
        assert_eq!(tightlist_msgs.len(), 1, "messages: {messages:?}");

        let Some(Block::Para(inlines)) = doc.blocks.last() else {
            panic!("expected trailing paragraph, got: {:?}", doc.blocks);
        };
        let ref_text = inlines.iter().find_map(|inline| match inline {
            Inline::Link(b) if b.2.url.as_str() == "#fn2" => Some(b.1.as_slice()),
            _ => None,
        });
        assert_eq!(ref_text, Some([Inline::Str("2".into())].as_slice()));
    }

    #[test]
    fn fast_list_mismatched_end_before_first_item_skips_list_and_keeps_tail() {
        let input = "\\begin{enumerate}\n\\end{itemize}\n\\item a\n\\end{enumerate}\n\nAfter.\n";
        let mut context = Context::pure();
        let doc = parse_latex(input, &mut context);
        assert_eq!(
            doc.blocks,
            vec![Block::Para(vec![Inline::Str("After.".into())])]
        );
    }
}
