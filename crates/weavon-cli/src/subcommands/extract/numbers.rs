use super::*;
use weavon::numbers;

pub(in crate::subcommands) fn run(args: &[String], check: bool) -> Result<i32> {
    let mut parser = Args::new(
        if check {
            "check truth"
        } else {
            "extract numbers"
        },
        args,
    );
    let (mut input, mut linkbase, mut output) = (None, None, None);
    let mut options = LoadOptions::default();
    while let Some(arg) = parser.next_arg() {
        match arg {
            Arg::Positional(path) if input.is_none() => input = Some(path),
            Arg::Positional(path) => return Err(parser.extra(path)),
            Arg::Option(name) => match name {
                "--from" | "-f" => options.from = Some(parser.text()?),
                "--output" | "-o" => output = Some(parser.text()?),
                "--linkbase" => linkbase = Some(parser.text()?),
                "--format" if FormatId::from_name(parser.text()?) == Some(FormatId::Json) => {}
                _ => return Err(parser.unknown()),
            },
        }
    }
    let input = input.ok_or_else(|| opt_err!("Give a document to read."))?;
    refuse_output_over_input(input, output)?;
    let mut context = crate::subcommands::document::native_context();
    let bytes = read_bytes(Some(input), &mut context)?;
    let report = if numbers::is_filing(&bytes) || linkbase.is_some() {
        return Err(app_err!(
            "Inline XBRL checks require the press pack (operation ixbrl.check)."
        ));
    } else {
        let document = load_bytes(&bytes, input, &options, &mut context)?;
        let revision = weavon::document_tools::revision(input, &bytes);
        numbers::check(&document.doc, &revision).map_err(|e| opt_err!("{}", e))?
    };
    if check {
        for question in &report.questions {
            super::super::document::note(question.trim_end());
        }
    }
    write_regular_output(output, report.json.as_bytes(), "-o takes")?;
    Ok(if check { report.status } else { 0 })
}
