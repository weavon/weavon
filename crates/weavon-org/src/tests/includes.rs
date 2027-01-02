use super::*;

#[test]
fn an_included_definition_runs_on_into_the_next_line() -> Result<()> {
    let mut host = PureHost::default();
    host.files
        .insert("d.org".into(), b"- a :: b\n\n  c\n".to_vec());
    let mut context = Context::new(Box::new(host));
    let doc = read("#+include: \"d.org\"\nz", &mut context)?;
    assert!(
        matches!(
            doc.blocks.as_slice(),
            [Block::DefinitionList(items), Block::Para(_)]
                if matches!(items[0].1[0].as_slice(), [Block::Para(_), Block::Plain(_)])
        ),
        "{:?}",
        doc.blocks
    );
    Ok(())
}

#[test]
fn text_before_an_included_list_stays_a_paragraph() -> Result<()> {
    for input in [
        "- a\n  #+include: \"l.org\"",
        "- o\n  #+begin_quote\n  a\n  #+include: \"l.org\"\n  #+end_quote",
    ] {
        let mut host = PureHost::default();
        host.files.insert("l.org".into(), b"- m\n".to_vec());
        let doc = read(input, &mut Context::new(Box::new(host)))?;
        let [Block::BulletList(items)] = doc.blocks.as_slice() else {
            return Err(Error::App(format!("{input:?}: {:?}", doc.blocks).into()));
        };
        let blocks = match items[0].as_slice() {
            [_, Block::BlockQuote(quoted)] => quoted,
            blocks => blocks,
        };
        assert!(
            matches!(blocks, [Block::Para(_), Block::BulletList(_)]),
            "{input:?}: {blocks:?}"
        );
    }
    Ok(())
}

/// Checks each included file against the blocks that the oracle gives for a
/// document that includes it.
fn assert_included_blocks(cases: &[(&str, &str)]) -> Result<()> {
    let Some(Reader::Text(native)) = weavon_native::reader("native") else {
        return Err(Error::App("Missing native reader.".into()));
    };
    let Some(Reader::Text(org)) = reader("org") else {
        return Err(Error::App("Missing Org reader.".into()));
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("org");
    options.columns = 72;
    for (file, expected) in cases {
        let expected = native.read(
            &Sources::from_text(*expected),
            &ReaderOptions::default(),
            &mut Context::pure(),
        )?;
        let mut host = PureHost::default();
        host.files.insert("f.org".into(), file.as_bytes().to_vec());
        let actual = org.read(
            &Sources::from_text("#+include: \"f.org\"\n"),
            &options,
            &mut Context::new(Box::new(host)),
        )?;
        assert_eq!(actual.blocks, expected.blocks, "{file:?}");
    }
    Ok(())
}

#[test]
fn the_last_line_of_an_included_file_without_a_newline_starts_no_item() -> Result<()> {
    assert_included_blocks(&rows! {
        "- k :: v\n\n  c"
            => "[ DefinitionList [ ( [ Str \"k\" ] , [ [ Plain [ Str \"v\" ] ] ] ) ] , Plain [ Str \"c\" ] ]";
        "- a" => "[ Plain [ Str \"-\" , Space , Str \"a\" ] ]";
        "- a\n- b"
            => "[ BulletList [ [ Plain [ Str \"a\" ] ] ] , Plain [ Str \"-\" , Space , Str \"b\" ] ]";
        "- a\n  b" => "[ BulletList [ [ Plain [ Str \"a\" ] ] ] , Plain [ Str \"b\" ] ]";
        "- a\n  - n"
            => "[ BulletList [ [ Plain [ Str \"a\" ] ] ] , Plain [ Str \"-\" , Space , Str \"n\" ] ]";
        "- a :: b"
            => "[ Plain [ Str \"-\" , Space , Str \"a\" , Space , Str \"::\" , Space , Str \"b\" ] ]";
        "- a :: b\n- c :: d"
            => "[ DefinitionList [ ( [ Str \"a\" ] , [ [ Plain [ Str \"b\" ] ] ] ) ] , Plain [ Str \"-\" , Space , Str \"c\" , Space , Str \"::\" , Space , Str \"d\" ] ]";
        "x\n- b" => "[ Para [ Str \"x\" ] , Plain [ Str \"-\" , Space , Str \"b\" ] ]";
        "* h\n- b"
            => "[ Header 1 ( \"h\" , [] , [] ) [ Str \"h\" ] , Plain [ Str \"-\" , Space , Str \"b\" ] ]";
        "- a\n\n- b"
            => "[ BulletList [ [ Plain [ Str \"a\" ] ] ] , Plain [ Str \"-\" , Space , Str \"b\" ] ]";
        "- a\n  b\n\n  c"
            => "[ BulletList [ [ Plain [ Str \"a\" , SoftBreak , Str \"b\" ] ] ] , Plain [ Str \"c\" ] ]";
        "- a\n  # c"
            => "[ BulletList [ [ Plain [ Str \"a\" ] ] ] , Plain [ Str \"#\" , Space , Str \"c\" ] ]";
        "- a\n  :d:" => "[ BulletList [ [ Plain [ Str \"a\" ] ] ] , Plain [ Str \":d:\" ] ]";
        "1. a\n   b"
            => "[ OrderedList ( 1 , DefaultStyle , DefaultDelim ) [ [ Plain [ Str \"a\" ] ] ] , Plain [ Str \"b\" ] ]";
        "x\ny" => "[ Plain [ Str \"x\" , SoftBreak , Str \"y\" ] ]";
        "p\n\nq" => "[ Para [ Str \"p\" ] , Plain [ Str \"q\" ] ]";
        "- k :: v\n\n  c\n"
            => "[ DefinitionList [ ( [ Str \"k\" ] , [ [ Para [ Str \"v\" ] , Plain [ Str \"c\" ] ] ] ) ] ]";
    })
}

#[test]
fn an_included_file_that_ends_in_a_keyword_or_headline_without_a_newline_is_not_included()
-> Result<()> {
    let raw = "[ RawBlock (Format \"org\") \"#+include: \\\"f.org\\\"\" ]";
    assert_included_blocks(&rows! {
        "- a\n  #+key: v" => raw;
        "#+key: v" => raw;
        "a\n#+title: x" => raw;
        "#+begin_src" => raw;
        "x\n\n** h" => raw;
        "* " => raw;
        "#+macro:" => raw;
        "#+link: " => raw;
        "#+options: x" => "[]";
        "#+macro: m" => "[]";
        "#+link: a b" => "[]";
        "*x" => "[ Plain [ Str \"*x\" ] ]";
        "#+begin_quote\nq\n#+end_quote" => "[ BlockQuote [ Para [ Str \"q\" ] ] ]";
        "- a\n  #+key: v\n"
            => "[ BulletList [ [ Para [ Str \"a\" ] , RawBlock (Format \"org\") \"#+key: v\" ] ] ]";
    })
}

#[test]
fn the_last_line_of_an_included_file_without_a_newline_cannot_end_a_block_that_needs_one()
-> Result<()> {
    assert_included_blocks(&rows! {
        "x\n-----" => "[ Plain [ Str \"x\" , SoftBreak , Str \"\\8212\\8211\" ] ]";
        "-----" => "[ Plain [ Str \"\\8212\\8211\" ] ]";
        "x\n#" => "[ Plain [ Str \"x\" , SoftBreak , Str \"#\" ] ]";
        "#" => "[ Plain [ Str \"#\" ] ]";
        "x\n:d:" => "[ Plain [ Str \"x\" , SoftBreak , Str \":d:\" ] ]";
        "x\n::" => "[ Plain [ Str \"x\" , SoftBreak , Str \"::\" ] ]";
        "x\n-----\n" => "[ Para [ Str \"x\" ] , HorizontalRule ]";
    })
}

#[test]
fn an_unterminated_last_comment_or_fixed_width_line_of_an_included_file_is_plain_text() -> Result<()>
{
    let raw = "[ RawBlock (Format \"org\") \"#+include: \\\"f.org\\\"\" ]";
    let comment = "Plain [ Str \"#\" , Space , Str \"c\" ]";
    let fixed = "Plain [ Str \":\" , Space , Str \"x\" ]";
    assert_included_blocks(&rows! {
        "# c" => raw;
        " # c" => raw;
        "#\n# c" => raw;
        "# d\n# c" => raw;
        "\n# c" => &format!("[ {comment} ]");
        "#+title: t\n# c" => &format!("[ {comment} ]");
        "x\n# c" => &format!("[ Para [ Str \"x\" ] , {comment} ]");
        "x\n # c" => &format!("[ Para [ Str \"x\" ] , {comment} ]");
        "- a\n# d\n# c" => &format!("[ BulletList [ [ Plain [ Str \"a\" ] ] ] , {comment} ]");
        ": x" => &format!("[ {fixed} ]");
        " : x" => &format!("[ {fixed} ]");
        ": y\n: x" => &format!("[ CodeBlock ( \"\" , [] , [] ) \"y\\n\" , {fixed} ]");
        "- a\n\n: x" => &format!("[ BulletList [ [ Plain [ Str \"a\" ] ] ] , {fixed} ]");
        "# c\n" => "[]";
        ": x\n" => "[ CodeBlock ( \"\" , [] , [] ) \"x\\n\" ]";
    })
}

#[test]
fn an_unterminated_last_keyword_that_reads_to_the_end_after_a_list_item_gives_no_block()
-> Result<()> {
    let list = "[ BulletList [ [ Plain [ Str \"a\" ] ] ] ]";
    assert_included_blocks(&rows! {
        "- a\n #+macro: m" => list;
        "- a\n #+link: a b" => list;
        "- a\n #+options: x" => list;
        "- a\n  - b\n #+macro: m"
            => "[ BulletList [ [ Plain [ Str \"a\" ] , BulletList [ [ Plain [ Str \"b\" ] ] ] ] ] ]";
    })
}
