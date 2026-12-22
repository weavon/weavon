//! Tests of the merge of Word files that `weavon setup git` adds to Git.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

#[path = "git_document_merge/comments.rs"]
mod comments;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
const REPORT: &str = "the report.docx";
const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b";
const TEXT: &str = "\
The buyer pays the full price within 30 days of the delivery.

A paragraph with `<w:r><w:rPr><w:color w:val=\"C00000\"/></w:rPr><w:t>red words</w:t></w:r>`{=openxml} stays.

| Part  | Price |
|-------|-------|
| Wheel | 10    |
| Frame | 20    |

The seller gives a guarantee of two years on each part.
";

struct Repository(PathBuf);

impl Repository {
    fn new(name: &str) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("git-merge-{name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let repository = Self(folder);
        repository.git(&["init", "-q", "-b", "main"]);
        repository.ok(&["setup", "git"]);
        repository.commit(TEXT);
        repository
    }

    fn command(&self, program: &str, args: &[&str]) -> (i32, String, String) {
        let programs = Path::new(WEAVON).parent().unwrap().to_owned();
        let old = std::env::var_os("PATH").unwrap_or_default();
        let path = std::iter::once(programs).chain(std::env::split_paths(&old));
        let mut command = Command::new(program);
        for role in ["AUTHOR", "COMMITTER"] {
            command.env(format!("GIT_{role}_NAME"), "Test");
            command.env(format!("GIT_{role}_EMAIL"), "test@example.test");
        }
        let output = command
            .args(args)
            .current_dir(&self.0)
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.0.join("no-config"))
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
        (
            output.status.code().unwrap(),
            text(output.stdout),
            text(output.stderr),
        )
    }

    fn git(&self, args: &[&str]) -> String {
        let (code, stdout, stderr) = self.command("git", args);
        assert_eq!(code, 0, "git {args:?}: {stderr}");
        stdout
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, stdout, stderr) = self.command(WEAVON, args);
        assert_eq!(code, 0, "weavon {args:?}: {stderr}");
        stdout
    }

    fn commit(&self, text: &str) {
        fs::write(self.0.join("input.md"), text).unwrap();
        self.ok(&["input.md", "-o", REPORT]);
        self.commit_file();
    }

    fn commit_file(&self) {
        self.git(&["add", REPORT]);
        self.git(&["commit", "-q", "-m", "Change the report"]);
    }

    fn merge(&self, ours: &str, theirs: &str) -> (i32, String) {
        self.git(&["checkout", "-q", "-b", "theirs"]);
        self.commit(theirs);
        self.git(&["checkout", "-q", "main"]);
        self.commit(ours);
        self.merge_theirs()
    }

    fn merge_theirs(&self) -> (i32, String) {
        let (code, _, stderr) = self.command("git", &["merge", "-q", "theirs", "-m", "Merge"]);
        (code, stderr)
    }

    fn bytes(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn parts(&self, suffix: &str) -> Vec<Vec<u8>> {
        let bytes = self.bytes(REPORT);
        let mut package = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
        let names = package.entry_names().into_iter().map(str::to_owned);
        let names: Vec<_> = names.filter(|name| name.ends_with(suffix)).collect();
        let parts = names
            .iter()
            .map(|name| package.read(name).unwrap().unwrap());
        parts.collect()
    }

    /// Commits the text as a report with a new part. `additions` gives the XML
    /// to add before the end tag of a part.
    fn commit_with_parts(
        &self,
        text: &str,
        new_part: Option<(&str, &str)>,
        additions: &[(&str, &str, &str)],
    ) {
        fs::write(self.0.join("input.md"), text).unwrap();
        self.ok(&["input.md", "-o", REPORT]);
        let bytes = self.bytes(REPORT);
        let mut package = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
        let names: Vec<_> = package
            .entry_names()
            .iter()
            .map(|&name| name.to_owned())
            .collect();
        let mut writer = ArchiveWriter::new();
        for name in names {
            let mut part = package.read(&name).unwrap().unwrap();
            if let Some((_, at, new)) = additions.iter().find(|(part, ..)| *part == name) {
                let xml = String::from_utf8(part).unwrap();
                let xml = xml.replace("<w:sectPr />", "").replace("<w:sectPr/>", "");
                assert!(xml.contains(at), "{name}");
                part = xml.replacen(at, &format!("{new}{at}"), 1).into_bytes();
            }
            writer.write_deflated(&name, &part).unwrap();
        }
        if let Some((name, part)) = new_part {
            writer.write_deflated(name, part.as_bytes()).unwrap();
        }
        fs::write(self.0.join(REPORT), writer.finish().unwrap()).unwrap();
        self.commit_file();
    }

    fn commit_with_header(&self, text: &str, header: &str) {
        let header = format!(
            r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>{header}</w:t></w:r></w:p></w:hdr>"#
        );
        let additions = [
            (
                "[Content_Types].xml",
                "</Types>",
                r#"<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>"#,
            ),
            (
                "word/_rels/document.xml.rels",
                "</Relationships>",
                r#"<Relationship Id="rId900" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>"#,
            ),
            (
                "word/document.xml",
                "</w:body>",
                r#"<w:sectPr><w:headerReference w:type="default" r:id="rId900"/></w:sectPr>"#,
            ),
        ];
        self.commit_with_parts(text, Some(("word/header1.xml", &header)), &additions);
    }

    fn document(&self) -> String {
        String::from_utf8(self.parts("word/document.xml").remove(0)).unwrap()
    }

    fn text(&self, changes: &str) -> String {
        let changes = format!("--track-changes={changes}");
        self.ok(&[REPORT, &changes, "-t", "plain", "--wrap=none"])
    }
}

#[test]
fn the_changes_of_both_branches_merge_and_the_format_stays() {
    let repository = Repository::new("clean");
    let ours = TEXT.replace("30 days", "60 days").replace("| 20 ", "| 25 ");
    let theirs = TEXT.replace("two years", "five years");
    let (code, stderr) = repository.merge(&ours, &theirs);
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.contains("the report.docx: merged."), "{stderr}");
    assert_eq!(repository.git(&["status", "--porcelain", REPORT]), "");

    let text = repository.text("all");
    for part in ["within 60 days", "red words", "25", "of five years"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let document = repository.document();
    assert!(
        document.contains(r#"<w:color w:val="C00000"/>"#),
        "{document}"
    );
}

#[test]
fn a_conflict_becomes_a_pair_of_tracked_changes() {
    let repository = Repository::new("conflict");
    let ours = TEXT.replace("30 days", "60 days").replace("| 20 ", "| 25 ");
    let theirs = TEXT
        .replace("30 days", "90 days")
        .replace("two years", "five years");
    let (code, stderr) = repository.merge(&ours, &theirs);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("the report.docx: 1 conflict."), "{stderr}");
    assert!(stderr.contains("Ours \"60\", theirs \"90\"."), "{stderr}");
    let status = repository.git(&["status", "--porcelain", REPORT]);
    assert!(status.starts_with("UU "), "{status}");

    let document = repository.document();
    for change in ["<w:del ", "<w:ins "] {
        let (_, tag) = document.split_once(change).unwrap();
        let (tag, _) = tag.split_once('>').unwrap();
        assert!(tag.contains(r#"w:author="theirs""#), "{change}{tag}");
    }
    for (changes, days) in [("reject", "60 days"), ("accept", "90 days")] {
        let text = repository.text(changes);
        for part in [days, "25", "of five years"] {
            assert!(text.contains(part), "{changes} {part}: {text}");
        }
    }
}

/// Each clause continues the list `1. The contract`, because 1001 is the
/// `w:numId` that Weavon gives to the first list.
fn contract(clauses: &[&str]) -> String {
    let mut text = "1. The contract\n".to_owned();
    for clause in clauses {
        text.push_str(&raw_paragraph(
            r#"<w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1001"/></w:numPr><w:jc w:val="both"/></w:pPr>"#,
            clause,
        ));
        text.push_str(&raw_paragraph("", "Text between two clauses."));
    }
    text
}

fn raw_paragraph(properties: &str, text: &str) -> String {
    format!("\n```{{=openxml}}\n<w:p>{properties}<w:r><w:t>{text}</w:t></w:r></w:p>\n```\n")
}

fn paragraph_properties(document: &str) -> Vec<&str> {
    let parts = document.split("<w:pPr>").skip(1);
    parts
        .map(|part| part.split_once("</w:pPr>").unwrap().0)
        .collect()
}

#[test]
fn a_clause_with_a_new_text_keeps_its_number_and_its_format() {
    let repository = Repository::new("clauses");
    let price = "The price is 10 euro.";
    let delay = "The buyer pays in 30 days, and the seller waits 30 days.";
    let end = "The contract ends in May.";
    repository.commit(&contract(&[price, delay, end]));
    let base = repository.document();
    let (code, stderr) = repository.merge(
        &contract(&["The price is 20 euro.", delay, end]),
        &contract(&[
            "The price is 30 euro.",
            "The buyer pays in 60 days, and the seller waits 30 days.",
            "The long contract ends in June.",
        ]),
    );
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("the report.docx: 1 conflict."), "{stderr}");
    assert!(!stderr.contains("wrote these parts again"), "{stderr}");
    let document = repository.document();
    assert_eq!(
        paragraph_properties(&document),
        paragraph_properties(&base),
        "{document}"
    );
    for (changes, price) in [("reject", "20"), ("accept", "30")] {
        let text = repository.text(changes);
        for part in [
            &format!(".  The price is {price} euro."),
            ".  The buyer pays in 60 days, and the seller waits 30 days.",
            ".  The long contract ends in June.",
        ] {
            assert!(text.contains(part), "{changes} {part}: {text}");
        }
    }
}

#[test]
fn a_new_clause_of_theirs_keeps_its_place_in_the_list() {
    let repository = Repository::new("new-clause");
    let (price, end) = ("The price is 10 euro.", "The contract ends in May.");
    let theirs = contract(&[price, "The buyer pays the tax.", end]);
    repository.commit(&theirs);
    let with_clause = repository.document();
    repository.commit(&contract(&[price, end]));
    let (code, stderr) = repository.merge(&contract(&["The price is 20 euro.", end]), &theirs);
    assert_eq!(code, 0, "{stderr}");
    assert!(!stderr.contains("wrote these parts again"), "{stderr}");
    let document = repository.document();
    assert_eq!(
        paragraph_properties(&document),
        paragraph_properties(&with_clause),
        "{document}"
    );
    let clauses = ["20 euro", "pays the tax", "ends in May"].map(|text| document.find(text));
    assert!(clauses.is_sorted() && clauses[0].is_some(), "{document}");
}

#[test]
fn a_clause_from_a_file_with_other_styles_asks_for_a_check_of_the_numbers() {
    let repository = Repository::new("other-styles");
    let (price, end) = ("The price is 10 euro.", "The contract ends in May.");
    repository.commit(&contract(&[price, end]));
    let theirs = contract(&[price, "The buyer pays the tax.", end]);
    let signature = raw_paragraph("", "Signed in Rome.");
    let (code, stderr) = repository.merge(
        &contract(&["The price is 20 euro.", end]),
        &format!("{theirs}{signature}\n::: {{custom-style=\"Seal\"}}\nThe seal\n:::\n"),
    );
    assert_eq!(code, 1, "{stderr}");
    for part in [
        "Weavon wrote these parts again.",
        "\"The buyer pays the tax.\"",
        "Check the format and the list numbers",
    ] {
        assert!(stderr.contains(part), "{part}: {stderr}");
    }
    let status = repository.git(&["status", "--porcelain", REPORT]);
    assert!(status.starts_with("UU "), "{status}");
    let document = repository.document();
    let (before, _) = document.split_once("Signed in Rome.").unwrap();
    let style = paragraph_properties(before).pop().unwrap();
    assert!(style.contains(r#"w:val="Normal""#), "{style}");
}

#[test]
fn a_row_and_a_paragraph_that_one_side_deletes_can_conflict() {
    let repository = Repository::new("deleted");
    let guarantee = "\nThe seller gives a guarantee of two years on each part.\n";
    let ours = TEXT
        .replace("| Frame | 20    |\n", "")
        .replace(guarantee, "");
    let theirs = TEXT
        .replace("| Frame | 20    |", "| Frame | 45    |")
        .replace("two years", "five years");
    let (code, stderr) = repository.merge(&ours, &theirs);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("the report.docx: 2 conflicts."), "{stderr}");
    assert!(
        stderr.contains("Ours has no text, theirs \"The seller"),
        "{stderr}"
    );
    let (ours, theirs) = (repository.text("reject"), repository.text("accept"));
    for part in ["45", "five years"] {
        assert!(!ours.contains(part), "{part}: {ours}");
        assert!(theirs.contains(part), "{part}: {theirs}");
    }
}

#[test]
fn a_title_shows_both_sides_and_a_list_of_authors_stays_ours() {
    let repository = Repository::new("metadata");
    let report = |author: &str, days: &str| {
        format!("---\ntitle: The {days} day plan\nauthor: [Ana, {author}]\n---\n\n{TEXT}")
    };
    repository.commit(&report("Bo", "30"));
    let (code, stderr) = repository.merge(&report("Cy", "60"), &report("Di", "90"));
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("the report.docx: 2 conflicts."), "{stderr}");
    for (changes, days) in [("reject", "60"), ("accept", "90")] {
        let changes = format!("--track-changes={changes}");
        let text = repository.ok(&[REPORT, &changes, "-s", "-t", "markdown"]);
        assert!(
            text.contains(&format!("title: The {days} day plan")),
            "{text}"
        );
        assert!(text.contains("- Cy\n") && !text.contains("Di"), "{text}");
        assert!(stderr.contains("keeps the value of ours"), "{stderr}");
    }
}

#[test]
fn text_that_the_document_does_not_show_stays() {
    let repository = Repository::new("hidden-cell");
    let cell = |merge: &str, text: &str| {
        format!("<w:tc><w:tcPr>{merge}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>")
    };
    let rows = [("restart", "Part", "One"), ("continue", "Delivery", "Two")].map(
        |(merge, first, second)| {
            let first = cell(&format!("<w:vMerge w:val=\"{merge}\"/>"), first);
            format!("<w:tr>{first}{}</w:tr>", cell("", second))
        },
    );
    let table = format!(
        "```{{=openxml}}\n<w:tbl><w:tblPr/><w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid>{}</w:tbl>\n```\n",
        rows.concat()
    );
    let report = |text: &str, days: &str| {
        let text = raw_paragraph(r#"<w:pPr><w:jc w:val="both"/></w:pPr>"#, text);
        format!("{table}\nPay in {days} days.\n{text}")
    };
    repository.commit(&report("Delivery", "30"));
    let (_, stderr) = repository.merge(&report("Delivery", "60"), &report("Delivery in May", "30"));
    let document = repository.document();
    for part in [
        "<w:t>Delivery</w:t>",
        "<w:t>Delivery in May</w:t>",
        "60 days",
    ] {
        assert_eq!(
            document.matches(part).count(),
            1,
            "{part}: {stderr}{document}"
        );
    }
}

#[test]
fn a_text_box_stays_or_the_merge_stops() {
    let repository = Repository::new("text-box");
    let text_box = "```{=openxml}\n<w:p><w:r><w:pict><v:shape xmlns:v=\"urn:schemas-microsoft-com:vml\">\
        <v:textbox><w:txbxContent><w:p><w:r><w:t>In the box</w:t></w:r></w:p></w:txbxContent>\
        </v:textbox></v:shape></w:pict></w:r></w:p>\n```\n";
    let base = format!("{text_box}\n{TEXT}");
    repository.commit(&base);
    let ours = base.replace("30 days", "60 days");
    let (code, stderr) = repository.merge(&ours, &base.replace("two years", "five years"));
    assert_eq!(code, 0, "{stderr}");
    let document = repository.document();
    for part in ["<w:txbxContent>", "In the box", "five"] {
        assert!(document.contains(part), "{part}: {document}");
    }

    let merged = repository.bytes(REPORT);
    repository.git(&["checkout", "-q", "theirs"]);
    repository.commit(&format!("{base}\nA new end.\n"));
    repository.git(&["checkout", "-q", "main"]);
    let (code, stderr) = repository.merge_theirs();
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("such as a text box"), "{stderr}");
    assert_eq!(repository.bytes(REPORT), merged);
}

#[test]
fn a_title_that_weavon_writes_again_asks_for_a_check() {
    let repository = Repository::new("title-format");
    let title = raw_paragraph(
        r#"<w:pPr><w:pStyle w:val="Title"/><w:jc w:val="right"/></w:pPr>"#,
        "The plan",
    );
    let base = format!("{title}\n{TEXT}");
    repository.commit(&base);
    let ours = base.replace("30 days", "60 days");
    let (code, stderr) = repository.merge(&ours, &format!("{base}\nA new end.\n"));
    assert_eq!(code, 1, "{stderr}");
    for part in [
        "Check the format",
        "Weavon wrote these parts again.\n  \"The plan\"",
    ] {
        assert!(stderr.contains(part), "{part}: {stderr}");
    }
}

#[test]
fn two_images_with_one_name_stay_two_images() {
    let repository = Repository::new("images");
    let image = |red: u8| {
        let mut bytes = GIF.to_vec();
        bytes[13] = red;
        bytes
    };
    fs::write(repository.0.join("ours.gif"), image(1)).unwrap();
    fs::write(repository.0.join("theirs.gif"), image(2)).unwrap();
    let ours = format!("![Our picture](ours.gif)\n\n{TEXT}");
    let theirs = format!("{TEXT}\n![Their picture](theirs.gif)\n");
    let (code, stderr) = repository.merge(&ours, &theirs);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("Weavon wrote these parts again."),
        "{stderr}"
    );
    let images = repository.parts(".gif");
    assert_eq!(images.len(), 2);
    assert!(images.contains(&image(1)) && images.contains(&image(2)));
}

#[test]
fn one_image_in_two_places_of_ours_merges() {
    let repository = Repository::new("same-image");
    let image = |place: &str| format!("![The {place} logo]({place}.gif)\n");
    for place in ["first", "second"] {
        fs::write(repository.0.join(format!("{place}.gif")), GIF).unwrap();
    }
    let base = format!("{}\n{}\n{TEXT}", image("first"), image("second"));
    repository.commit(&base);
    let ours = base.replace("30 days", "60 days");
    let theirs = format!("{base}\nA new end.\n");
    let (code, stderr) = repository.merge(&ours, &theirs);
    assert_eq!(code, 0, "{stderr}");
    let text = repository.text("all");
    for part in ["60 days", "first logo", "second logo", "A new end."] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

#[test]
fn a_color_near_a_repeated_word_stays() {
    let repository = Repository::new("repeated-word");
    let run = |color: &str, text: &str| {
        let color = format!("<w:rPr><w:color w:val=\"{color}\"/></w:rPr>");
        format!("<w:r>{color}<w:t xml:space=\"preserve\">{text}</w:t></w:r>")
    };
    let report = |first: &str, second: &str, days: &str| {
        let runs = [
            run("000000", "Pay the "),
            run("C00000", "fee"),
            run("000000", &format!(" of {first} euro and the ")),
            run("0000C0", "tax"),
            run("000000", &format!(" of {second} euro.")),
        ];
        format!(
            "```{{=openxml}}\n<w:p>{}</w:p>\n```\n\nWait {days} days.\n",
            runs.concat()
        )
    };
    repository.commit(&report("20", "20", "30"));
    let (code, stderr) = repository.merge(&report("20", "20", "60"), &report("20", "45", "30"));
    assert_eq!(code, 0, "{stderr}");
    let document = repository.document();
    for part in [
        run("C00000", "fee"),
        run("0000C0", "tax"),
        run("000000", " of 45 euro."),
    ] {
        assert!(document.contains(&part), "{part}: {document}");
    }

    repository.git(&["checkout", "-q", "theirs"]);
    let other = report("20", "45", "30")
        .replace("fee", "fine")
        .replace("and the ", "and a ");
    repository.commit(&other.replace("Pay the ", "Pay a "));
    repository.git(&["checkout", "-q", "main"]);
    let (code, stderr) = repository.merge_theirs();
    assert_eq!(code, 0, "{stderr}");
    let document = repository.document();
    for part in [run("C00000", "fine"), run("0000C0", "tax")] {
        assert!(document.contains(&part), "{part}: {document}");
    }
}

#[test]
fn a_paragraph_that_theirs_repeats_has_no_repeated_identifier() {
    let repository = Repository::new("paragraph-identifier");
    let notice = "\n```{=openxml}\n<w:p xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\" \
        w14:paraId=\"0A0B0C0D\"><w:pPr><w:jc w:val=\"right\"/></w:pPr><w:r><w:t>Keep dry.</w:t></w:r></w:p>\n```\n";
    let base = format!("{TEXT}{notice}");
    repository.commit(&base);
    let ours = base.replace("30 days", "60 days");
    let (code, stderr) = repository.merge(&ours, &format!("{base}\nNo steps.\n{notice}"));
    assert_eq!(code, 0, "{stderr}");
    let document = repository.document();
    assert_eq!(document.matches("Keep dry.").count(), 2, "{document}");
    assert_eq!(document.matches(r#"<w:jc w:val="right"/>"#).count(), 2);
    assert_eq!(document.matches("0A0B0C0D").count(), 1, "{document}");
}

#[test]
fn a_new_chart_and_a_new_header_of_theirs_ask_for_a_comparison() {
    let repository = Repository::new("chart-and-header");
    let paragraph = |chart: &str| {
        format!(
            "{TEXT}\n```{{=openxml}}\n<w:p><w:r><w:t>See the chart.</w:t></w:r>{chart}</w:p>\n```\n"
        )
    };
    let chart = r#"<w:r><w:drawing><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId77"/></w:drawing></w:r>"#;
    let ours = paragraph("").replace("30 days", "60 days");
    repository.commit_with_header(&paragraph(""), "Draft");
    repository.git(&["checkout", "-q", "-b", "theirs"]);
    repository.commit_with_header(&paragraph(chart), "Draft");
    repository.git(&["checkout", "-q", "main"]);
    repository.commit_with_header(&ours, "Draft of ours");
    let (code, stderr) = repository.merge_theirs();
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("Compare the pictures, the charts and the shapes"),
        "{stderr}"
    );
    assert!(!stderr.contains("the headers"), "{stderr}");
    assert!(repository.text("all").contains("60 days"));

    repository.git(&["checkout", "-q", "-f", "theirs"]);
    repository.commit_with_header(&paragraph(""), "Approved");
    repository.git(&["checkout", "-q", "main"]);
    let (code, stderr) = repository.merge_theirs();
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("Compare the headers and the footers"),
        "{stderr}"
    );
    assert!(!stderr.contains("the charts"), "{stderr}");
}

#[test]
fn each_of_two_equal_paragraphs_keeps_its_own_format() {
    let breaks = [
        r#"<w:pPr><w:sectPr><w:pgSz w:w="15840" w:h="12240"/></w:sectPr></w:pPr>"#,
        r#"<w:r><w:br w:type="page"/></w:r>"#,
        r#"<w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>Keep dry.</w:t></w:r>"#,
    ];
    for (number, second) in breaks.into_iter().enumerate() {
        let repository = Repository::new(&format!("equal-{number}"));
        let text = second
            .contains("<w:t>")
            .then_some("<w:r><w:t>Keep dry.</w:t></w:r>");
        let paragraph = |content: &str| format!("\n```{{=openxml}}\n<w:p>{content}</w:p>\n```\n");
        let report = |first: &str, days: &str| {
            format!(
                "Start.\n{first}\nWait {days} days.\n{}\nEnd.\n",
                paragraph(second)
            )
        };
        let first = paragraph(text.unwrap_or_default());
        repository.commit(&report(&first, "30"));
        let (code, stderr) = repository.merge(&report(&first, "60"), &report("", "30"));
        assert_eq!(code, 0, "{stderr}");
        let document = repository.document();
        let [days, kept, end] = ["60 days", second, "End."].map(|part| document.find(part));
        assert!(days.is_some() && days < kept && kept < end, "{document}");
        assert_eq!(document.matches(second).count(), 1, "{document}");
    }
}

#[test]
fn a_file_that_weavon_cannot_read_stays_a_conflict_of_git() {
    let repository = Repository::new("damaged");
    repository.git(&["checkout", "-q", "-b", "theirs"]);
    fs::write(repository.0.join(REPORT), "This is not a Word file.").unwrap();
    repository.commit_file();
    repository.git(&["checkout", "-q", "main"]);
    repository.commit(&TEXT.replace("30 days", "60 days"));
    let ours = repository.bytes(REPORT);
    let (code, stderr) = repository.merge_theirs();
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("the report.docx: no merge."), "{stderr}");
    assert_eq!(repository.bytes(REPORT), ours);
    let status = repository.git(&["status", "--porcelain", REPORT]);
    assert!(status.starts_with("UU "), "{status}");
}

#[test]
fn a_side_with_the_same_text_leaves_the_bytes_of_ours() {
    let repository = Repository::new("same-text");
    let theirs = TEXT.replace("C00000", "0000C0");
    let ours = TEXT.replace("30 days", "60 days");
    let (code, stderr) = repository.merge(&ours, &theirs);
    assert_eq!(code, 0, "{stderr}");
    let file = |commit: &str| repository.git(&["rev-parse", &format!("{commit}:{REPORT}")]);
    assert_eq!(file("HEAD"), file("HEAD^1"));
    assert_ne!(file("HEAD"), file("HEAD^2"));
}

#[test]
fn setup_git_adds_the_merge_to_an_old_block_and_changes_nothing_later() {
    let repository = Repository::new("setup");
    let old = "# weavon git-setup\n*.docx diff=weavon\n*.pptx diff=weavon\n*.xlsx diff=weavon\n\
        *.pdf diff=weavon\n*.odt diff=weavon\n*.epub diff=weavon\n# end weavon git-setup\n\
        /drafts/*.docx -merge\n";
    fs::write(repository.0.join(".gitattributes"), old).unwrap();
    repository.git(&["config", "--unset", "merge.weavon.driver"]);

    let plan = repository.ok(&["setup", "git", "--dry-run"]);
    assert!(plan.contains("*.docx merge=weavon"), "{plan}");
    assert!(plan.contains("--replace-all merge.weavon.driver"), "{plan}");
    assert_eq!(repository.bytes(".gitattributes"), old.as_bytes());

    repository.ok(&["setup", "git"]);
    let attributes = repository.bytes(".gitattributes");
    assert_eq!(
        String::from_utf8_lossy(&attributes).replacen("*.docx merge=weavon\n", "", 1),
        old
    );
    let values = repository.git(&["check-attr", "merge", "a.docx", "drafts/a.docx", "a.odt"]);
    assert_eq!(
        values,
        "a.docx: merge: weavon\ndrafts/a.docx: merge: unset\na.odt: merge: unspecified\n"
    );
    let driver = repository.git(&["config", "--get", "merge.weavon.driver"]);
    assert!(
        driver.ends_with(" git-setup --merge -- %O %A %B %P\n"),
        "{driver}"
    );

    let config = repository.bytes(".git/config");
    let again = repository.ok(&["git-setup"]);
    assert!(again.contains("already configured"), "{again}");
    assert_eq!(repository.bytes(".gitattributes"), attributes);
    assert_eq!(repository.bytes(".git/config"), config);
}

#[test]
fn the_merge_command_refuses_other_files() {
    let repository = Repository::new("refuse");
    let files = [REPORT, REPORT, REPORT];
    let (code, _, stderr) =
        repository.command(WEAVON, &[&["git-setup", "--merge"], &files[..]].concat());
    assert_eq!(code, 6, "{stderr}");
    assert!(stderr.contains("BASE OURS THEIRS PATH"), "{stderr}");
    let args = [&["git-setup", "--merge"], &files[..], &["a.pptx"]].concat();
    let (code, _, stderr) = repository.command(WEAVON, &args);
    assert_eq!(code, 6, "{stderr}");
    assert!(stderr.contains("needs a .docx file"), "{stderr}");
}
