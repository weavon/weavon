use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use super::Fixture;
use super::stability::{
    OTHER_RANDOM_ID, RANDOM_ID, VERSION, has_a_stored_result, one_command, status,
};
use crate::cases::load_expected;
use crate::oracle::{record, verify_oracle};

const FIRST: &str = "00000000-0000-4000-8000-000000000000";
const SECOND: &str = "00000000-0000-4000-8000-000000000001";
const CONSTANT: &str = "12345678-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

fn print(text: &str) -> String {
    format!("{VERSION}cat <<END\n{text}\nEND\n")
}

fn two_cells(first_id: &str, second_id: &str) -> String {
    print(&format!(
        "{{\"cells\": [{{\"id\": \"{first_id}\"}}, {{\"id\": \"{second_id}\"}}], \"nbformat\": 4}}"
    ))
}

/// Each `%U` in an entry becomes one random UUID, which is new for each run.
fn archive(entries: &[(&str, &str)]) -> String {
    format!(
        "{VERSION}python3 -I -c '
import io, json, sys, uuid, zipfile
data = io.BytesIO()
random = str(uuid.uuid4())
with zipfile.ZipFile(data, \"w\") as archive:
    for name, text in json.load(sys.stdin):
        entry = zipfile.ZipInfo(name)
        entry.compress_type = zipfile.ZIP_STORED if name == \"mimetype\" else zipfile.ZIP_DEFLATED
        archive.writestr(entry, text.replace(\"%U\", random))
sys.stdout.buffer.write(data.getvalue())
' <<'END'
{}
END
",
        serde_json::to_string(entries).unwrap()
    )
}

const MIMETYPE: (&str, &str) = ("mimetype", "application/epub+zip");
const PACKAGE: &str = "<dc:identifier id=\"i\">urn:uuid:%U</dc:identifier>";
const NAVIGATION: &str = "<meta name=\"dtb:uid\" content=\"urn:uuid:%U\" />";

fn book(package: &str, navigation: &str) -> String {
    archive(&[
        MIMETYPE,
        ("EPUB/content.opf", package),
        ("EPUB/toc.ncx", navigation),
    ])
}

fn records(fixture: &Fixture, oracle: &Path) -> bool {
    let recorded = record(fixture.session("record", &[], oracle, oracle)).unwrap();
    assert_eq!(recorded, has_a_stored_result(fixture));
    recorded
}

fn stored_stdout(fixture: &Fixture) -> Vec<u8> {
    let expected = load_expected(&fixture.root.join("conformance/expected"), "s/f").unwrap();
    let outcome = &expected.units["a#cmd"];
    assert!(outcome.random_fixed);
    outcome.stdout_bytes().unwrap()
}

fn stored_cell_ids(fixture: &Fixture) -> Vec<String> {
    let notebook: serde_json::Value = serde_json::from_slice(&stored_stdout(fixture)).unwrap();
    notebook["cells"]
        .as_array()
        .unwrap()
        .iter()
        .map(|cell| cell["id"].as_str().unwrap().to_owned())
        .collect()
}

fn never_recorded(programs: &[(&str, String)]) {
    let recorded: Vec<&str> = programs
        .iter()
        .filter(|(_, body)| {
            let fixture = Fixture::new();
            one_command(&fixture, "");
            records(&fixture, &fixture.program("oracle", body))
        })
        .map(|(name, _)| *name)
        .collect();
    assert!(recorded.is_empty(), "{recorded:#?}");
}

#[test]
fn a_random_cell_id_never_becomes_an_id_of_the_input() {
    let fixture = Fixture::new();
    one_command(&fixture, &format!("input = \"{FIRST}\"\n"));
    let oracle = fixture.program("oracle", &two_cells(FIRST, RANDOM_ID));
    assert!(records(&fixture, &oracle));
    assert_eq!(stored_cell_ids(&fixture), [FIRST, SECOND]);
    assert_eq!(status(&fixture, &oracle, &oracle), "pass");
    let same_id = fixture.program("same-id", &two_cells(FIRST, FIRST));
    assert_eq!(status(&fixture, &oracle, &same_id), "fail");
}

#[test]
fn a_cell_id_of_an_environment_variable_is_not_random() {
    let fixture = Fixture::new();
    one_command(&fixture, &format!("env = {{ CELL = \"{CONSTANT}\" }}\n"));
    let oracle = fixture.program("oracle", &two_cells("$CELL", RANDOM_ID));
    assert!(records(&fixture, &oracle));
    assert_eq!(stored_cell_ids(&fixture), [CONSTANT, FIRST]);
    let weavon = fixture.program("weavon", &two_cells(OTHER_RANDOM_ID, RANDOM_ID));
    assert_eq!(status(&fixture, &oracle, &weavon), "fail");
}

#[test]
fn a_random_cell_id_never_becomes_an_id_of_another_cell() {
    for (first_id, second_id) in [(RANDOM_ID, FIRST), (FIRST, RANDOM_ID)] {
        let fixture = Fixture::new();
        one_command(&fixture, "");
        let oracle = fixture.program("oracle", &two_cells(first_id, second_id));
        assert!(records(&fixture, &oracle));
        let ids = stored_cell_ids(&fixture);
        assert_ne!(ids[0], ids[1]);
        assert_eq!(status(&fixture, &oracle, &oracle), "pass");
        for (name, first_id, second_id) in [
            ("second-first", SECOND, FIRST),
            ("same-first", FIRST, FIRST),
            ("same-second", SECOND, SECOND),
            ("same-random", RANDOM_ID, RANDOM_ID),
        ] {
            let weavon = fixture.program(name, &two_cells(first_id, second_id));
            assert_eq!(status(&fixture, &oracle, &weavon), "fail", "{name}");
        }
    }
}

#[test]
fn only_the_id_of_a_cell_is_random_in_a_notebook() {
    let notebook = |cell: &str, other: &str| {
        print(&format!(
            "{{\"cells\": [{{\"id\": \"{cell}\", \"outputs\": [{{\"data\": {{\"application/json\": {{\"id\": \"{other}\"}}}}}}]}}], \"metadata\": {{\"id\": \"{other}\"}}, \"nbformat\": 4}}"
        ))
    };
    never_recorded(&[
        ("the cell id again", notebook(RANDOM_ID, RANDOM_ID)),
        ("another id", notebook(RANDOM_ID, OTHER_RANDOM_ID)),
    ]);

    let fixture = Fixture::new();
    one_command(&fixture, "");
    let oracle = fixture.program("oracle", &notebook(RANDOM_ID, CONSTANT));
    assert!(records(&fixture, &oracle));
    assert_eq!(status(&fixture, &oracle, &oracle), "pass");
    for other in [FIRST, RANDOM_ID] {
        let weavon = fixture.program("weavon", &notebook(RANDOM_ID, other));
        assert_eq!(status(&fixture, &oracle, &weavon), "fail", "{other}");
    }
}

#[test]
fn text_that_is_no_version_4_notebook_has_no_random_cell_id() {
    never_recorded(
        &[
            "{\"nbformat\": 0, \"cells\": [{\"id\": \"%U\"}], \"other\": \"val\"}",
            "{\"nbformat\": 3, \"cells\": [{\"id\": \"%U\"}]}",
            "{\"nbformat\": \"4\", \"cells\": [{\"id\": \"%U\"}]}",
            "{\"nbformat\": 4, \"cells\": {\"id\": \"%U\"}}",
            "{\"nbformat\": 4, \"id\": \"%U\"}",
            "{\"nbformat\": 4, \"cells\": [[\"%U\"]]}",
            "[4, [{\"id\": \"%U\"}]]",
        ]
        .map(|text| (text, print(&text.replace("%U", RANDOM_ID)))),
    );
}

#[test]
fn only_the_book_identifier_is_random_in_a_book() {
    let source = |id: &str| format!("{PACKAGE}<dc:source>urn:uuid:{id}</dc:source>");
    let text = |id: &str| format!("{NAVIGATION}<text>urn:uuid:{id}</text>");
    never_recorded(&[
        ("source", book(&source("%U"), NAVIGATION)),
        ("text", book(PACKAGE, &text("%U"))),
    ]);

    let fixture = Fixture::new();
    one_command(&fixture, "");
    let oracle = fixture.program("oracle", &book(&source(CONSTANT), &text(CONSTANT)));
    assert!(records(&fixture, &oracle));
    assert!(verify_oracle(fixture.session("verify-oracle", &[], &oracle, &oracle)).unwrap());
    assert_eq!(status(&fixture, &oracle, &oracle), "pass");
    let constant_navigation = NAVIGATION.replace("%U", FIRST);
    for (name, package, navigation) in [
        ("source", source(FIRST), text(CONSTANT)),
        ("text", source(CONSTANT), text(FIRST)),
        (
            "navigation",
            source(CONSTANT),
            text(CONSTANT).replace(NAVIGATION, &constant_navigation),
        ),
        ("no navigation", source(CONSTANT), String::new()),
    ] {
        let weavon = fixture.program("weavon", &book(&package, &navigation));
        assert_eq!(status(&fixture, &oracle, &weavon), "fail", "{name}");
    }
}

#[test]
fn a_random_book_identifier_never_becomes_a_value_of_the_book() {
    let fixture = Fixture::new();
    one_command(&fixture, "");
    let package = |source: &str| format!("{PACKAGE}<dc:source>urn:uuid:{source}</dc:source>");
    let oracle = fixture.program("oracle", &book(&package(FIRST), NAVIGATION));
    assert!(records(&fixture, &oracle));
    assert_eq!(status(&fixture, &oracle, &oracle), "pass");
    let one_value = fixture.program("one-value", &book(&package("%U"), NAVIGATION));
    assert_eq!(status(&fixture, &oracle, &one_value), "fail");
}

#[test]
fn an_archive_that_is_no_book_with_one_package_has_no_random_identifier() {
    let constant = PACKAGE.replace("%U", CONSTANT);
    never_recorded(
        &[
            (
                "no mimetype",
                &[("word/document.xml", "<w/>"), ("extra/a.opf", PACKAGE)][..],
            ),
            ("only a package", &[("EPUB/content.opf", PACKAGE)]),
            (
                "another mimetype",
                &[
                    ("mimetype", "application/vnd.oasis.opendocument.text"),
                    ("content.opf", PACKAGE),
                ],
            ),
            (
                "random second package",
                &[MIMETYPE, ("a.opf", &constant), ("b.opf", PACKAGE)],
            ),
            (
                "random first package",
                &[MIMETYPE, ("a.opf", PACKAGE), ("b.opf", &constant)],
            ),
            (
                "equal packages",
                &[MIMETYPE, ("a.opf", PACKAGE), ("b.opf", PACKAGE)],
            ),
            (
                "another navigation identifier",
                &[
                    MIMETYPE,
                    ("a.opf", PACKAGE),
                    ("toc.ncx", &NAVIGATION.replace("%U", CONSTANT)),
                ],
            ),
        ]
        .map(|(name, entries)| (name, archive(entries))),
    );
}

#[test]
fn a_stored_book_keeps_the_compression_method_of_each_entry() {
    let fixture = Fixture::new();
    one_command(&fixture, "");
    let oracle = fixture.program("oracle", &book(PACKAGE, NAVIGATION));
    assert!(records(&fixture, &oracle));
    let mut stored = zip::ZipArchive::new(Cursor::new(stored_stdout(&fixture))).unwrap();
    let entries: Vec<_> = (0..stored.len())
        .map(|index| {
            let mut entry = stored.by_index(index).unwrap();
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            (entry.compression(), text)
        })
        .collect();
    let (stored, deflated) = (
        zip::CompressionMethod::Stored,
        zip::CompressionMethod::Deflated,
    );
    assert_eq!(
        entries,
        [
            (stored, MIMETYPE.1.to_owned()),
            (deflated, PACKAGE.replace("%U", FIRST)),
            (deflated, NAVIGATION.replace("%U", FIRST)),
        ]
    );
}

fn counted_runs(fixture: &Fixture, body: &str) -> PathBuf {
    fixture.program(
        "oracle",
        &format!("{VERSION}echo run >> \"$0.runs\"\nrun=$(($(wc -l < \"$0.runs\")))\n{body}"),
    )
}

#[test]
fn text_that_differs_only_in_the_first_run_is_never_recorded() {
    let fixture = Fixture::new();
    one_command(&fixture, "");
    let oracle = counted_runs(
        &fixture,
        "if [ $run = 1 ]; then echo alpha; else echo beta; fi",
    );
    assert!(!records(&fixture, &oracle));
}

#[test]
fn a_notebook_with_another_change_in_the_first_run_is_never_recorded() {
    let fixture = Fixture::new();
    one_command(&fixture, "");
    let oracle = counted_runs(
        &fixture,
        &format!(
            "if [ $run = 1 ]; then text=alpha; else text=beta; fi\ncat <<END\n{{\"cells\": [{{\"id\": \"{RANDOM_ID}\", \"source\": \"$text\"}}], \"nbformat\": 4}}\nEND"
        ),
    );
    assert!(!records(&fixture, &oracle));
}

#[test]
fn an_identifier_in_a_compressed_entry_of_a_fixture_is_not_random() {
    let fixture = Fixture::new();
    let folder = fixture.root.join("conformance/fixtures");
    fs::create_dir_all(&folder).unwrap();
    let make =
        |name: &str, text: &str| fixture.program(name, &book(&PACKAGE.replace("%U", text), ""));
    let input = std::process::Command::new(make("make-input", CONSTANT))
        .output()
        .unwrap()
        .stdout;
    assert!(
        !input
            .windows(CONSTANT.len())
            .any(|window| window == CONSTANT.as_bytes()),
        "the fixture shows its identifier without decompression"
    );
    fs::write(folder.join("in.epub"), input).unwrap();
    fixture.cases("[[case]]\nid = \"a\"\ncmd = [\"conformance/fixtures/in.epub\"]\n");

    let sometimes_input = counted_runs(
        &fixture,
        &format!(
            "id={CONSTANT}\nif [ $((run % 2)) = 0 ]; then id={RANDOM_ID}; fi\ncat <<END\n{{\"cells\": [{{\"id\": \"$id\"}}], \"nbformat\": 4}}\nEND"
        ),
    );
    assert!(!records(&fixture, &sometimes_input));

    let oracle = fixture.program("keeps-input", &two_cells(CONSTANT, RANDOM_ID));
    assert!(records(&fixture, &oracle));
    assert_eq!(stored_cell_ids(&fixture), [CONSTANT, FIRST]);
    let weavon = fixture.program("weavon", &two_cells(OTHER_RANDOM_ID, RANDOM_ID));
    assert_eq!(status(&fixture, &oracle, &weavon), "fail");
}

#[test]
fn a_book_whose_archive_metadata_changes_is_never_recorded() {
    let programs = [
        ("archive comment", "archive.comment = changing"),
        ("package comment", "package.comment = changing"),
        (
            "package extra field",
            "package.extra = b\"\\xfe\\xca\" + struct.pack(\"<H\", len(changing)) + changing",
        ),
        (
            "package time",
            "package.date_time = (1980 + int(random[:2], 16) % 100, 1, 1, 0, 0, 0)",
        ),
        (
            "package attributes",
            "package.external_attr = int(random[:4], 16) << 16",
        ),
        ("mimetype comment", "mimetype.comment = changing"),
        (
            "mimetype extra field",
            "mimetype.extra = b\"\\xfe\\xca\" + struct.pack(\"<H\", len(changing)) + changing",
        ),
    ]
    .map(|(name, change)| {
        let body = format!(
            "{VERSION}python3 -I -c '
import io, struct, sys, uuid, zipfile
data = io.BytesIO()
random = str(uuid.uuid4())
changing = str(uuid.uuid4()).encode()
with zipfile.ZipFile(data, \"w\") as archive:
    mimetype, package = zipfile.ZipInfo(\"mimetype\"), zipfile.ZipInfo(\"a.opf\")
    {change}
    archive.writestr(mimetype, \"application/epub+zip\")
    archive.writestr(package, \"<dc:identifier>urn:uuid:%s</dc:identifier>\" % random)
sys.stdout.buffer.write(data.getvalue())
'"
        );
        (name, body)
    });
    never_recorded(&programs);
}
