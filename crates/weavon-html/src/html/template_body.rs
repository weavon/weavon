use super::*;
use weavon_layout::sink::TapeEvent;
use weavon_templates::Template;

/// A sink cannot start after a line end, so this text makes that state.
const LINE_BEFORE: &str = "x";

fn starts_with_body(template: &Template) -> bool {
    template.source().starts_with("$body$\n")
}

fn body_has_its_own_line(template: &Template) -> bool {
    starts_with_body(template) || template.source().contains("\n$body$\n")
}

fn output_limit(context: &Context) -> usize {
    usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX)
}

pub(super) fn body_sink(
    template: &Template,
    width: Option<usize>,
    context: &Context,
) -> Option<Sink> {
    body_has_its_own_line(template).then(|| {
        let limit = output_limit(context).saturating_add(LINE_BEFORE.len() + 1);
        let mut out = Sink::with_stop(width, limit, context.layout_stop());
        if !starts_with_body(template) {
            out.text(LINE_BEFORE);
            out.newline();
        }
        out
    })
}

pub(super) fn join_template(
    template: &Template,
    fields: &mut weavon_templates::Context,
    body: &str,
    known_line_ends: Option<usize>,
    width: Option<usize>,
    context: &Context,
) -> Option<String> {
    let body = if starts_with_body(template) {
        body
    } else {
        body.strip_prefix(LINE_BEFORE)?.strip_prefix('\n')?
    };
    let content = body.trim_end_matches('\n');
    if content.is_empty() || content.starts_with('\n') {
        return None;
    }
    let line_ends = if content.len() == body.len() {
        0
    } else {
        known_line_ends?
    };
    let limit = output_limit(context);
    let (before, after) =
        template.render_around_until(fields, "body", limit.saturating_mul(4), || {
            context.check_deadline().is_err()
        })?;
    let render = |tape: Tape| tape.render_limited_with_stop(width, limit, context.layout_stop());
    let mut tape = weavon_layout::doc_to_tape(before.as_layout())?;
    tape.text(LINE_BEFORE);
    let before = render(tape)?;
    let before = before.strip_suffix(LINE_BEFORE)?;
    let after = weavon_layout::doc_to_tape(after.as_layout())?;
    let mut starts_with_newline = None;
    after.for_each_event(|event| {
        starts_with_newline.get_or_insert(matches!(event, TapeEvent::NewLine));
    });
    let before_agrees = if starts_with_body(template) {
        before.is_empty()
    } else {
        before.ends_with('\n')
    };
    if starts_with_newline != Some(true) || !before_agrees {
        return None;
    }
    let mut tape = Tape::default();
    tape.text(LINE_BEFORE);
    for _ in 0..line_ends {
        tape.newline();
    }
    tape.append(&after);
    let after = render(tape)?;
    let output = [before, content, after.strip_prefix(LINE_BEFORE)?].concat();
    (output.len() <= limit).then_some(output)
}

/// Tests with expected texts from <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::{Format, Pandoc};

    fn render(blocks: Vec<Block>, slides: Option<SlideFormat>, source: &str) -> String {
        let mut load = |name: &str| Err::<String, String>(name.to_owned());
        let mut options = WriterOptions::default();
        options.template = Some(Template::compile("t", source, 64, &mut load).unwrap());
        options.slide_level = Some(3);
        let doc = Pandoc {
            meta: Default::default(),
            blocks,
        };
        write_with_slides(&doc, &options, &mut Context::pure(), Version::Html4, slides)
            .unwrap()
            .into_string()
    }

    fn header(level: i64, id: &str) -> Block {
        let attr = Attr::new(id, Vec::new(), Vec::new());
        Block::header(level, attr, vec![Inline::Str(id.into())])
    }

    #[test]
    fn standalone_body_keeps_trailing_line_breaks_and_empty_body_is_truthy() {
        let raw = |text: &str| Block::raw_block(Format::new("html"), text.into());
        let para = || Block::Para(vec![Inline::Str("a".into())]);
        let plain_break = Block::Plain(vec![Inline::Str("a".into()), Inline::LineBreak]);
        for (blocks, expected) in [
            (vec![para()], "A\n<p>a</p>\nB\n"),
            (vec![raw("<!-- c -->\n")], "A\n<!-- c -->\n\nB\n"),
            (
                vec![para(), raw("<!-- c -->\n\n\n")],
                "A\n<p>a</p>\n<!-- c -->\n\n\n\nB\n",
            ),
            (vec![raw("\n<hr>")], "A\n\n<hr>\nB\n"),
            (vec![plain_break], "A\na<br />\n\nB\n"),
            (vec![], "A\n\nB\n"),
        ] {
            assert_eq!(render(blocks, None, "A\n$body$\nB\n"), expected);
        }
        assert_eq!(
            render(vec![], None, "[$if(body)$T$else$F$endif$|$body$|]\n"),
            "[T||]\n"
        );
        assert_eq!(
            render(vec![raw("<!-- c -->\n")], None, "A[$body$]B\n"),
            "A[<!-- c -->\n]B\n"
        );
    }

    #[test]
    fn a_space_at_the_start_of_the_output_can_become_a_line_break() {
        let mut load = |name: &str| Err::<String, String>(name.to_owned());
        let blocks = vec![Block::Plain(vec![
            Inline::SoftBreak,
            Inline::Str("jcbdjedgheb".into()),
        ])];
        for (source, columns, expected) in [
            ("$body$\n", 11, "\njcbdjedgheb\n"),
            ("$body$\n", 12, "jcbdjedgheb\n"),
            ("A\n$body$\n", 11, "A\njcbdjedgheb\n"),
            ("$if(no)$\n$endif$\n$body$\n", 11, "\njcbdjedgheb\n"),
        ] {
            let mut options = WriterOptions::default();
            options.template = Some(Template::compile("t", source, 64, &mut load).unwrap());
            options.columns = columns;
            let doc = Pandoc {
                meta: Default::default(),
                blocks: blocks.clone(),
            };
            let output = write(&doc, &options, &mut Context::pure(), Version::Html5).unwrap();
            assert_eq!(output.as_str(), expected, "{source} {columns}");
        }
    }

    #[test]
    fn the_end_of_each_title_section_adds_a_line_break() {
        let blocks = || vec![header(1, "a"), header(2, "b"), header(3, "c")];
        let output = render(blocks(), Some(SlideFormat::Slidy), "$body$\nB\n");
        assert!(output.ends_with("<h1>c</h1>\n</div>\n\n\nB\n"), "{output}");
        let output = render(
            blocks().split_off(1),
            Some(SlideFormat::Slidy),
            "$body$\nB\n",
        );
        assert!(output.ends_with("<h1>c</h1>\n</div>\n\nB\n"), "{output}");
        let output = render(
            blocks().split_off(2),
            Some(SlideFormat::Slidy),
            "$body$\nB\n",
        );
        assert!(output.ends_with("<h1>c</h1>\n</div>\nB\n"), "{output}");
        let mut with_second_top = blocks();
        with_second_top.push(header(1, "d"));
        let output = render(with_second_top, Some(SlideFormat::Slidy), "$body$\nB\n");
        assert!(
            output.contains("<h1>c</h1>\n</div>\n\n\n<div id=\"d\""),
            "{output}"
        );
        assert!(output.ends_with("<h1>d</h1>\n\n</div>\n\nB\n"), "{output}");
    }

    #[test]
    fn a_body_can_be_in_two_places_or_in_no_place() {
        let blocks = || vec![Block::Para(vec![Inline::Str("a".into())])];
        for (source, expected) in [
            ("$body$\n$body$\n", "<p>a</p>\n<p>a</p>\n"),
            ("$if(no)$\n$body$\n$endif$\nz\n", "z\n"),
            ("  $body$\n", "  <p>a</p>\n"),
        ] {
            assert_eq!(render(blocks(), None, source), expected);
        }
    }
}
