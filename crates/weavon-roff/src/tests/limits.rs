use weavon_ast::{Cell, ColWidth, Meta, MetaValue};
use weavon_core::CancelToken;
use weavon_templates::Val;

use super::*;

fn str_para() -> Block {
    Block::Para(vec![Inline::Str("a".into())])
}

fn template(source: &str) -> WriterOptions {
    let mut options = WriterOptions::default();
    options.template = Some(Template::compile::<()>("test", source, 64, &mut |_| Err(())).unwrap());
    options
}

fn nested(depth: usize, wrap: impl Fn(Block) -> Block) -> Pandoc {
    Pandoc {
        blocks: vec![(0..depth).fold(str_para(), |block, _| wrap(block))],
        ..Pandoc::default()
    }
}

fn assert_too_deep(doc: Pandoc, options: &WriterOptions, formats: &[&str], case: &str) {
    for format in formats {
        let result = render(format, &doc, options, &mut Context::pure());
        assert!(
            matches!(&result, Err(Error::App(text)) if text.contains("nesting depth")),
            "{case} {format}"
        );
    }
    weavon_ast::drop_deep(doc);
}

#[test]
fn definition_lists_apply_the_depth_limit() {
    on_small_stack(|| {
        for place in 0..3 {
            let doc = nested(5_000, |block| {
                let definitions = match place {
                    0 => vec![vec![block]],
                    1 => vec![vec![str_para(), block]],
                    _ => vec![vec![str_para()], vec![block]],
                };
                Block::DefinitionList(vec![(vec![Inline::Str("t".into())], definitions)])
            });
            assert_too_deep(doc, &WriterOptions::default(), &["man", "ms"], "list");
        }
    });
}

#[test]
fn bibliography_entries_apply_the_depth_limit() {
    on_small_stack(|| {
        let mut attr = Attr::default();
        attr.classes.push("csl-entry".into());
        let doc = nested(5_000, |block| Block::div(attr.clone(), vec![block]));
        assert_too_deep(doc, &WriterOptions::default(), &["man", "ms"], "entry");
    });
}

#[test]
fn lists_notes_and_variables_apply_the_depth_limit() {
    on_small_stack(|| {
        let doc = nested(5_000, |block| Block::BulletList(vec![vec![block]]));
        assert_too_deep(doc, &WriterOptions::default(), &["man", "ms"], "bullet");
        let doc = nested(5_000, |block| Block::Para(vec![Inline::Note(vec![block])]));
        assert_too_deep(doc, &WriterOptions::default(), &["man", "ms"], "note");
        let mut options = template("$body$");
        let value = (0..25_000).fold(Val::Null, |value, _| Val::List(vec![value]));
        options.variables.insert("v", value);
        for format in ["man", "ms"] {
            let result = render(format, &Pandoc::default(), &options, &mut Context::pure());
            assert!(matches!(result, Err(Error::App(text)) if text.contains("too deeply")));
        }
        std::mem::forget(options);
    });
}

#[test]
fn metadata_applies_the_depth_limit() {
    on_small_stack(|| {
        for key in ["author", "other"] {
            let value = (0..25_000).fold(MetaValue::MetaString("a b".into()), |value, _| {
                MetaValue::MetaList(vec![value])
            });
            let mut meta = Meta::default();
            meta.insert(key, value);
            let doc = Pandoc {
                meta,
                ..Pandoc::default()
            };
            assert_too_deep(doc, &template("$body$"), &["man", "ms"], key);
        }
    });
}

#[test]
fn writers_stop_at_the_deadline_the_cancel_and_the_output_limit() {
    let doc = Pandoc {
        blocks: vec![str_para(); 200],
        ..Pandoc::default()
    };
    for options in [WriterOptions::default(), template("$body$")] {
        for format in ["man", "ms"] {
            let mut ctx = Context::pure();
            ctx.set_deadline(Some(std::time::Instant::now()));
            assert!(matches!(
                render(format, &doc, &options, &mut ctx),
                Err(Error::Timeout)
            ));

            let mut ctx = Context::pure();
            let token = CancelToken::default();
            token.cancel();
            ctx.set_cancel_token(Some(token));
            assert!(matches!(
                render(format, &doc, &options, &mut ctx),
                Err(Error::Cancelled)
            ));

            let mut ctx = Context::pure();
            let length = render(format, &doc, &options, &mut ctx).unwrap().len();
            ctx.limits.max_input_size = 1;
            let template_work_factor = if options.template.is_some() { 16 } else { 1 };
            ctx.limits.max_output_size = template_work_factor * length as u64;
            assert!(render(format, &doc, &options, &mut ctx).is_ok());
            ctx.limits.max_output_size = 1_024;
            assert!(matches!(
                render(format, &doc, &options, &mut ctx),
                Err(Error::App(text)) if text.contains("output limit")
            ));
        }
    }
}

#[test]
fn table_widths_are_finite_numbers() {
    for width in [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        f64::MAX,
        1e308,
        1e9,
        -5.0,
    ] {
        let doc = Pandoc {
            blocks: vec![Block::Table(Box::new(Table {
                col_specs: ([width, 0.5]
                    .map(|width| ColSpec {
                        width: ColWidth::ColWidth(width),
                        ..ColSpec::default()
                    })
                    .to_vec())
                .into(),
                bodies: vec![TableBody {
                    body: vec![Row::default()],
                    ..TableBody::default()
                }],
                ..Table::default()
            }))],
            ..Pandoc::default()
        };
        for format in ["man", "ms"] {
            let text = render(
                format,
                &doc,
                &WriterOptions::default(),
                &mut Context::pure(),
            )
            .unwrap();
            assert!(!text.contains("inf") && !text.contains("NaN"), "{text}");
            assert!(text.contains("lw(35.0n)"), "{text}");
            assert!(text.lines().all(|line| line.len() < 40), "{text}");
        }
    }
}

#[test]
fn a_table_stops_at_the_cancel_and_the_output_limit() {
    let row = |cell: Cell| Row {
        cells: vec![cell; 200],
        ..Row::default()
    };
    let too_deep = nested(200, |block| Block::BlockQuote(vec![block]));
    let mut rows = vec![row(Cell::default()); 2_000];
    rows[1].cells[0].content = vec![Block::Para(vec![Inline::Math(
        weavon_ast::MathType::InlineMath,
        "\\unknowncommand".into(),
    )])];
    rows.push(row(Cell {
        content: too_deep.blocks,
        ..Cell::default()
    }));
    let table = |columns, body| Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            col_specs: vec![ColSpec::default(); columns].into(),
            bodies: vec![TableBody {
                body,
                ..TableBody::default()
            }],
            ..Table::default()
        }))],
        ..Pandoc::default()
    };
    let too_deep_at_the_end = table(200, rows);
    let options = WriterOptions::default();
    for format in ["man", "ms"] {
        let mut ctx = Context::pure();
        ctx.limits.max_output_size = 100;
        assert!(matches!(
            render(format, &too_deep_at_the_end, &options, &mut ctx),
            Err(Error::App(text)) if text.contains("output limit")
        ));

        struct CancelOnMath(CancelToken);
        impl weavon_core::Host for CancelOnMath {
            fn show_log_message(&mut self, message: &weavon_core::LogMessage) {
                if matches!(message, weavon_core::LogMessage::CouldNotConvertTexMath(..)) {
                    self.0.cancel();
                }
            }
        }
        let token = CancelToken::default();
        let mut ctx = Context::new(Box::new(CancelOnMath(token.clone())));
        ctx.set_cancel_token(Some(token));
        assert!(matches!(
            render(format, &too_deep_at_the_end, &options, &mut ctx),
            Err(Error::Cancelled)
        ));

        let mut doc = table(1, vec![row(Cell::default()); 10]);
        if let Block::Table(table) = &mut doc.blocks[0] {
            table.head.rows.push(row(Cell::default()));
        }
        let mut ctx = Context::pure();
        let length = render(format, &doc, &options, &mut ctx).unwrap().len();
        ctx.limits.max_output_size = length as u64;
        assert!(render(format, &doc, &options, &mut ctx).is_ok());
    }
}
