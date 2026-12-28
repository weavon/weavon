//! Checks the readers of the iCalendar and vCard formats.

use std::time::Instant;

use weavon_ast::{Block, Pandoc};
use weavon_core::shared::stringify_blocks;
use weavon_core::{
    CompatMode, Context, Error, LogMessage, Output, Reader, ReaderOptions, Result, Source, Sources,
    WriterOptions, default_extensions,
};

const CALENDAR: &str = include_str!("fixtures/calendar.ics");
const CONTACTS: &str = include_str!("fixtures/contacts.vcf");

fn native() -> Context {
    let mut context = Context::pure();
    context.set_compat_mode(CompatMode::Native);
    context
}

fn read_sources(name: &str, sources: &Sources, context: &mut Context) -> Result<Pandoc> {
    match weavon_light::reader(name) {
        Some(Reader::Text(reader)) => reader.read(sources, &ReaderOptions::default(), context),
        _ => Err(Error::UnknownReader(name.into())),
    }
}

fn read_in(name: &str, text: &str, context: &mut Context) -> Result<Pandoc> {
    read_sources(name, &Sources::from_text(text), context)
}

fn markdown(doc: &Pandoc) -> Result<String> {
    let writer = weavon_markdown_writer::writer("markdown")
        .ok_or_else(|| Error::UnknownWriter("markdown".into()))?;
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("markdown");
    let output = writer.write(doc, &options, &mut native())?;
    Ok(match output {
        Output::Text(text) => text.trim_end().to_owned(),
        Output::Binary(_) => String::new(),
    })
}

fn event(lines: &str) -> Result<String> {
    let input = format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\n{lines}\nEND:VEVENT\nEND:VCALENDAR\n");
    markdown(&read_in("ics", &input, &mut native())?)
}

fn card(lines: &str) -> Result<String> {
    let input = format!("BEGIN:VCARD\n{lines}\nEND:VCARD\n");
    markdown(&read_in("vcf", &input, &mut native())?)
}

#[test]
fn a_calendar_gives_events_tasks_and_journal_entries() -> Result<()> {
    let doc = read_in("icalendar", CALENDAR, &mut native())?;
    assert_eq!(
        markdown(&doc)?,
        r"# Design review, part 1 {#design-review-part-1 .event}

Start
: 2026-01-12 09:30 Europe/Paris

End
: 2026-01-12 11:00 Europe/Paris

Repeats
: `FREQ=WEEKLY;COUNT=4;BYDAY=MO`

Not on
: 2026-01-19 09:30 Europe/Paris

Location
: Room 4; second floor

Organizer
: [Moreau, Ana](mailto:ana@example.org)

Attendees
: [Li Wei](mailto:li@example.org), optional, accepted
: <sam@example.org>, needs action

Status
: confirmed

Categories
: Design, Weekly

URL
: <https://example.org/review>

Read the draft before the meeting.\
Bring your notes.

The second part is on Friday.

# Offsite {#offsite .event}

Start
: 2026-02-27

End
: 2026-02-28

# Send the report {#send-the-report .todo}

Due
: 2026-01-30 17:00 UTC

Status
: in process

Complete
: 40%

# Journal entry {#journal-entry .journal}

Start
: 2026-01-13

The review took two hours."
    );
    let title = doc.meta.0.get("title");
    assert_eq!(
        title.map(weavon_core::shared::stringify_meta).as_deref(),
        Some("Team calendar")
    );
    Ok(())
}

#[test]
fn cards_of_each_version_give_contacts() -> Result<()> {
    assert_eq!(
        markdown(&read_in("vcard", CONTACTS, &mut native())?)?,
        r"# Ana Moreau {#ana-moreau .contact}

Organization
: Example, Inc., Research

Title
: Lead engineer

Email (work)
: <ana@example.org>

Email (home)
: <ana@home.example>

Phone (work)
: +33-1-555-0100

Phone (cell)
: +33 6 55 50 10 11

Address (work)
: 12 Rue Exemple, Paris, 75001, France

URL
: <https://example.org/ana>

Birthday
: 1985-04-12

Categories
: Design, Research

Prefers email.\
Works from Paris on Mondays.

# José García {#josé-garcía .contact}

Phone (home)
: 555-0123

The first line\
and the second line"
    );
    Ok(())
}

#[test]
fn an_event_shows_its_last_day_and_its_length() -> Result<()> {
    let one_day = event("ORGANIZER:x\nDTSTART;VALUE=DATE:20260301\nDTEND;VALUE=DATE:20260302")?;
    assert!(
        one_day.contains("Start\n: 2026-03-01\n\nOrganizer\n: x"),
        "{one_day}"
    );
    let new_year = event("DTSTART:20251230\nDTEND:20260101")?;
    assert!(new_year.ends_with("End\n: 2025-12-31"), "{new_year}");
    for (value, expected) in [
        ("PT1H30M", "1 hour 30 minutes"),
        ("P1DT12H", "1 day 12 hours"),
        ("+P2W", "2 weeks"),
        ("-PT5M", "-PT5M"),
        ("PT", "PT"),
        ("P99999999999999999999D", "P99999999999999999999D"),
    ] {
        let text = event(&format!("DURATION:{value}"))?;
        assert!(text.ends_with(&format!("Duration\n: {expected}")), "{text}");
    }
    Ok(())
}

#[test]
fn a_date_that_is_not_valid_stays_as_text() -> Result<()> {
    for value in [
        "20260230",
        "20250229T100000",
        "20261301",
        "20260101T250000Z",
        "2026-01-01",
        "00000000",
        "T",
        "tomorrow",
        "２０２６０１０１",
    ] {
        let text = event(&format!("DTSTART:{value}"))?;
        assert!(text.ends_with(&format!("Start\n: {value}")), "{text}");
    }
    assert!(event("DTSTART:20240229T235960Z")?.ends_with(": 2024-02-29 23:59:60 UTC"));
    Ok(())
}

#[test]
fn a_link_needs_a_web_or_email_address() -> Result<()> {
    let text = event("URL:javascript:alert(1)\nORGANIZER;CN=Room 4:urn:uuid:1")?;
    assert!(!text.contains("]("), "{text}");
    assert!(text.contains("Organizer\n: Room 4"), "{text}");
    Ok(())
}

#[test]
fn malformed_lines_are_skipped_with_a_message() -> Result<()> {
    let lines = " a first line that is folded\nBEGIN:VCALENDAR\nno colon\n:no name\nX;A=\"open:1\nEND:VEVENT\nBEGIN:VEVENT\nSUMMARY:On\n\t e\n \nLOCATION\n :Here\nSUM MARY:x\n";
    let mut context = native();
    let doc = read_in("ics", lines, &mut context)?;
    assert_eq!(markdown(&doc)?, "# On e {#on-e .event}\n\nLocation\n: Here");
    let skipped: Vec<&str> = (context.log().iter())
        .filter_map(|message| match message {
            LogMessage::SkippedContent(text, _) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        skipped,
        [
            "a first line that is folded",
            "no colon",
            ":no name",
            "X;A=\"open:1",
            "END",
            "SUM MARY:x"
        ]
    );
    Ok(())
}

#[test]
fn an_open_component_does_not_change_the_next_one() -> Result<()> {
    let doc = read_in(
        "ics",
        "BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:a\nBEGIN:VALARM\nSUMMARY:x\nEND:VEVENT\n\
         BEGIN:VEVENT\nSUMMARY:a\n",
        &mut native(),
    )?;
    assert_eq!(markdown(&doc)?, "# a {#a .event}\n\n# a {#a-1 .event}");
    Ok(())
}

#[test]
fn a_card_in_a_card_does_not_change_the_outer_card() -> Result<()> {
    assert_eq!(
        card("FN:Ana\nAGENT:\nBEGIN:VCARD\nFN:Agent\nEND:VCARD\nTITLE:Lead")?,
        "# Ana {#ana .contact}\n\nTitle\n: Lead"
    );
    assert_eq!(card("TEL:")?, "# Contact {#contact .contact}");
    Ok(())
}

#[test]
fn a_quoted_printable_value_keeps_its_text() -> Result<()> {
    for (line, expected) in [
        ("NOTE;QUOTED-PRINTABLE:hello =\r\n world", "hello world"),
        ("NOTE;QUOTED-PRINTABLE:hello= \t\r\nworld", "helloworld"),
        ("NOTE;QUOTED-PRINTABLE:a=\n=3D=\n=\nb", "a=b"),
        ("NOTE;ENCODING=\n QUOTED-PRINTABLE:a=C3=\n=A9\n b", "aéb"),
        (
            "NOTE;QUOTED-PRINTABLE:100% = %41 =ZZ =4",
            "100% = %41 =ZZ =4",
        ),
        ("NOTE;X=\"a:b=\n c\";QUOTED-PRINTABLE:d=\ne", "de"),
        ("NOTE:a =\n b", "a =b"),
        (
            "URL;ENCODING=QUOTED-PRINTABLE:https://example.com/?a=1&b=2",
            "URL\n: <https://example.com/?a=1&b=2>",
        ),
    ] {
        let text = card(&format!("FN:Ana\n{line}\nTITLE:Lead"))?;
        let text = text.replace('\\', "");
        assert!(text.contains("Title\n: Lead"), "{line} {text}");
        assert!(text.contains(expected), "{line} {text}");
    }
    Ok(())
}

#[test]
fn an_attached_file_shows_its_name_and_not_its_data() -> Result<()> {
    for (line, expected) in [
        ("ATTACH;ENCODING=BASE64;VALUE=BINARY:QUJD", "Embedded file"),
        ("ATTACH;VALUE=BINARY;FMTTYPE=image/png:QUJD", "image/png"),
        (
            "ATTACH;FMTTYPE=image/png;encoding=base64;X-FILENAME=\"a b.png\":QUJD",
            "a b.png",
        ),
        ("ATTACH;FILENAME=a.txt:data:text/plain;base64,QUJD", "a.txt"),
        (
            "ATTACH:https://example.org/QUJD",
            "<https://example.org/QUJD>",
        ),
    ] {
        let mut context = native();
        let input = format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\n{line}\n");
        let text = markdown(&read_in("ics", &input, &mut context)?)?;
        assert!(
            text.ends_with(&format!("Attachments\n: {expected}")),
            "{text}"
        );
        let has_message = !context.log().is_empty();
        assert_eq!(has_message, !expected.contains("QUJD"), "{line}");
    }
    Ok(())
}

#[test]
fn the_readers_stop_at_the_deadline_in_each_line() {
    for (name, begin) in [("ics", "BEGIN:VCALENDAR\n"), ("vcf", "BEGIN:VCARD\n")] {
        for (head, unit) in [
            ("", "text\n"),
            ("", "\n"),
            ("X:\n", " a\n"),
            (begin, "A:b\n"),
        ] {
            let mut context = native();
            context.set_deadline(Some(Instant::now()));
            let input = format!("{head}{}", unit.repeat(50_000));
            assert_eq!(read_in(name, &input, &mut context), Err(Error::Timeout));
        }
    }
}

#[test]
fn two_files_give_one_document() -> Result<()> {
    let source = |name: &str, text: &str| Source {
        name: name.into(),
        text: text.into(),
    };
    let sources = Sources(vec![source("a", CONTACTS), source("b", CONTACTS)]);
    let doc = read_sources("vcf", &sources, &mut native())?;
    let headings: Vec<_> = (doc.blocks.iter())
        .filter_map(|block| match block {
            Block::Header(header) => Some(header.1.id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        headings,
        ["ana-moreau", "josé-garcía", "ana-moreau-1", "josé-garcía-1"]
    );
    Ok(())
}

#[test]
fn a_file_of_another_type_is_an_error() {
    for name in ["ics", "vcf"] {
        let result = read_in(name, "Some text: here\n", &mut native());
        assert!(matches!(result, Err(Error::Parse(_))));
        assert_eq!(read_in(name, "\n", &mut native()), Ok(Pandoc::default()));
    }
}

#[test]
fn a_damaged_file_gives_a_document_or_an_error() {
    for (name, input) in [("ics", CALENDAR), ("vcf", CONTACTS)] {
        for (at, c) in input.char_indices() {
            let (before, after) = input.split_at(at);
            let shorter = format!("{before}{}", &after[c.len_utf8()..]);
            for damaged in [before, &shorter, &format!("{before}\n{after}")] {
                let result = read_in(name, damaged, &mut native());
                assert!(matches!(result, Ok(_) | Err(Error::Parse(_))));
            }
        }
    }
}

#[test]
fn deep_and_long_input_stays_in_the_limits() -> Result<()> {
    for (name, begin) in [("ics", "BEGIN:VCALENDAR\n"), ("vcf", "BEGIN:VCARD\n")] {
        assert!(read_in(name, &begin.repeat(64), &mut native()).is_ok());
        let deep = read_in(name, &begin.repeat(65), &mut native());
        assert!(matches!(deep, Err(Error::App(_))));
        for unit in [
            "\n ",
            " \r",
            "X\n",
            ";",
            "A;\"",
            "END:X\n",
            "SUMMARY:a\\\nFN:b\n",
            "\n =",
            "X;A=\"\n :=",
            "N;QUOTED-PRINTABLE:=\n",
        ] {
            let input = format!("{begin}{}", unit.repeat(200_000));
            let mut context = native();
            read_in(name, &input, &mut context)?;
            assert!(context.log().len() <= 20, "{name} {unit}");
        }
        let mut context = native();
        context.limits.max_input_size = 10;
        assert!(matches!(
            read_in(name, begin, &mut context),
            Err(Error::App(_))
        ));
    }
    let people = "ATTENDEE:mailto:a@example.org\n".repeat(50_000);
    let input = format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\n{people}");
    let doc = read_in("ics", &input, &mut native())?;
    assert_eq!(stringify_blocks(&doc.blocks).matches('@').count(), 50_000);
    Ok(())
}
