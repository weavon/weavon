use std::fs;
use std::path::Path;

use super::{Fixture, stored_unit};
use crate::cases::load_units;
use crate::oracle::{record, verify_oracle};
use crate::run::run;

pub(super) const VERSION: &str = "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\n";

fn notebook(first_id: &str, second_id: &str, text: &str) -> String {
    format!(
        "{VERSION}cat <<END\n{{\"cells\": [{{\"id\": \"{first_id}\", \"source\": \"{text}\"}}, {{\"id\": \"{second_id}\"}}], \"nbformat\": 4}}\nEND\n"
    )
}

// Each run is a new process, so `$$` gives each run its own identifiers.
pub(super) const RANDOM_ID: &str = "$(printf %08x $$)-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
pub(super) const OTHER_RANDOM_ID: &str = "$(printf %08x $$)-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

pub(super) fn one_command(fixture: &Fixture, fields: &str) {
    fixture.cases(&format!("[[case]]\nid = \"a\"\ncmd = [\"x\"]\n{fields}"));
}

pub(super) fn status(fixture: &Fixture, oracle: &Path, weavon: &Path) -> String {
    run(fixture.open("run", &[], oracle, weavon)).unwrap();
    fixture.report_statuses().remove("s/f/a#cmd").unwrap()
}

pub(super) fn has_a_stored_result(fixture: &Fixture) -> bool {
    fixture.root.join("conformance/expected/s/f.json").exists()
}

#[test]
fn random_cell_ids_are_recorded_and_compared_as_fixed_text() {
    let fixture = Fixture::new();
    one_command(&fixture, "");
    let oracle = fixture.program("oracle", &notebook(RANDOM_ID, OTHER_RANDOM_ID, "t"));
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let stored = stored_unit(&fixture, "a#cmd");
    assert_eq!(stored["random_fixed"], true);
    let stdout = stored["stdout"].as_str().unwrap();
    for id in ["000000000000", "000000000001"] {
        let id = format!("\"id\": \"00000000-0000-4000-8000-{id}\"");
        assert!(stdout.contains(&id), "{stdout}");
    }

    let path = fixture.root.join("conformance/expected/s/f.json");
    let first = fs::read_to_string(&path).unwrap();
    assert!(record(fixture.session("record", &["--all"], &oracle, &oracle)).unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), first);
    assert!(verify_oracle(fixture.session("verify-oracle", &[], &oracle, &oracle)).unwrap());

    for (name, first_id, second_id, text, expected) in [
        ("same", RANDOM_ID, OTHER_RANDOM_ID, "t", "pass"),
        ("text", RANDOM_ID, OTHER_RANDOM_ID, "u", "fail"),
        ("one-id", RANDOM_ID, RANDOM_ID, "t", "fail"),
        ("constant-id", RANDOM_ID, "cell", "t", "fail"),
    ] {
        let weavon = fixture.program(name, &notebook(first_id, second_id, text));
        assert_eq!(status(&fixture, &oracle, &weavon), expected, "{name}");
    }
}

#[test]
fn the_ids_of_a_stable_notebook_need_the_same_bytes() {
    let fixture = Fixture::new();
    one_command(&fixture, "");
    let id = "12345678-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let oracle = fixture.program("oracle", &notebook(id, "b", "t"));
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let stored = stored_unit(&fixture, "a#cmd");
    assert!(stored.get("random_fixed").is_none(), "{stored}");
    assert!(stored["stdout"].as_str().unwrap().contains(id));
    let weavon = fixture.program("weavon", &notebook(RANDOM_ID, "b", "t"));
    assert_eq!(status(&fixture, &oracle, &weavon), "fail");
    assert_eq!(status(&fixture, &oracle, &oracle), "pass");
}

#[test]
fn a_cell_id_of_a_fixture_file_is_not_random() {
    let fixture = Fixture::new();
    let id = "12345678-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let folder = fixture.root.join("conformance/fixtures");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("n.ipynb"), format!("{{\"id\": \"{id}\"}}")).unwrap();
    fixture.cases("[[case]]\nid = \"a\"\ncmd = [\"conformance/fixtures/n.ipynb\"]\n");
    let oracle = fixture.program("oracle", &notebook(id, RANDOM_ID, "t"));
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    assert_eq!(status(&fixture, &oracle, &oracle), "pass");
    let weavon = fixture.program("weavon", &notebook(OTHER_RANDOM_ID, RANDOM_ID, "t"));
    assert_eq!(status(&fixture, &oracle, &weavon), "fail");
}

#[test]
fn a_random_book_identifier_on_stdout_and_in_a_written_file_is_fixed_text() {
    let fixture = Fixture::new();
    one_command(&fixture, "capture_files = { zip = [\"out.epub\"] }\n");
    let book = |identifier: &str, title: &str| {
        let package = serde_json::to_string(&format!(
            "<package xmlns=\"http://www.idpf.org/2007/opf\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier>urn:uuid:%s</dc:identifier><dc:title>{title}</dc:title></metadata></package>"
        ))
        .unwrap();
        format!(
            "{VERSION}python3 -I -c '
import io, sys, uuid, zipfile
data = io.BytesIO()
with zipfile.ZipFile(data, \"w\") as book:
    for name, text in ((\"mimetype\", \"application/epub+zip\"), (\"content.opf\", {package} % {identifier})):
        book.writestr(zipfile.ZipInfo(name), text)
open(\"out.epub\", \"wb\").write(data.getvalue())
sys.stdout.buffer.write(data.getvalue())
'"
        )
    };
    let oracle = fixture.program("oracle", &book("uuid.uuid4()", "T"));
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    assert_eq!(stored_unit(&fixture, "a#cmd")["random_fixed"], true);
    assert!(verify_oracle(fixture.session("verify-oracle", &[], &oracle, &oracle)).unwrap());
    assert_eq!(status(&fixture, &oracle, &oracle), "pass");
    for (name, identifier, title) in [
        ("title", "uuid.uuid4()", "U"),
        ("constant", "\"none\"", "T"),
    ] {
        let weavon = fixture.program(name, &book(identifier, title));
        assert_eq!(status(&fixture, &oracle, &weavon), "fail", "{name}");
    }
}

#[test]
fn output_that_changes_from_run_to_run_is_never_recorded() {
    for change in [
        "echo $$",
        "echo $$ >&2",
        "echo $$ > out",
        "pwd",
        "touch \"$0.$$\"; exit $(ls \"$0.\"* | wc -l)",
    ] {
        let fixture = Fixture::new();
        one_command(&fixture, "capture_files = {}\n");
        let oracle = fixture.program("oracle", &format!("{VERSION}{change}"));
        assert!(
            !record(fixture.session("record", &[], &oracle, &oracle)).unwrap(),
            "{change}"
        );
        assert!(!has_a_stored_result(&fixture), "{change}");
    }
}

#[test]
fn a_case_runs_both_programs_without_the_fixed_clock() {
    let fixture = Fixture::new();
    fixture.cases(
        "[[case]]\nid = \"a\"\ncmd = [\"x\"]\nunset_env = [\"SOURCE_DATE_EPOCH\", \"TZ\"]\n[[case]]\nid = \"b\"\ncmd = [\"x\"]\n",
    );
    let program = fixture.program(
        "program",
        &format!("{VERSION}echo \"${{SOURCE_DATE_EPOCH-unset}} ${{TZ-unset}} $LANG\""),
    );
    assert!(record(fixture.session("record", &[], &program, &program)).unwrap());
    let stdout = |id: &str| stored_unit(&fixture, id)["stdout"].clone();
    assert_eq!(stdout("a#cmd"), "unset unset en_US.UTF-8\n");
    assert_eq!(stdout("b#cmd"), "1700000000 UTC en_US.UTF-8\n");
    assert_eq!(status(&fixture, &program, &program), "pass");
    let fixed_clock = fixture.program(
        "fixed-clock",
        &format!("{VERSION}echo '1700000000 UTC en_US.UTF-8'"),
    );
    assert_eq!(status(&fixture, &program, &fixed_clock), "fail");

    one_command(&fixture, "");
    assert_eq!(status(&fixture, &program, &program), "not_recorded");
}

#[test]
fn a_unit_that_prints_the_real_time_is_never_recorded() {
    let fixture = Fixture::new();
    one_command(&fixture, "unset_env = [\"SOURCE_DATE_EPOCH\"]\n");
    let oracle = fixture.program("oracle", &format!("{VERSION}date +%s"));
    assert!(!record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    assert!(!has_a_stored_result(&fixture));
}

#[test]
fn a_case_can_only_remove_a_variable_of_the_fixed_environment() {
    let fixture = Fixture::new();
    for fields in [
        "unset_env = [\"GHCRTS\"]",
        "unset_env = [\"HOME\"]",
        "unset_env = [\"SOURCE_DATE_EPOC\"]",
        "unset_env = [\"TZ\"]\nenv = { TZ = \"UTC\" }",
    ] {
        one_command(&fixture, fields);
        let cases = fixture.root.join("conformance/cases");
        let error = load_units(&cases, &fixture.root).unwrap_err();
        assert!(error.contains("unset_env"), "{fields}: {error}");
    }
}
