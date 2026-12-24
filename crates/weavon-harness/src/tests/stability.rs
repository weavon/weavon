use std::path::Path;

use super::{Fixture, stored_unit};
use crate::cases::load_units;
use crate::oracle::record;
use crate::run::run;

const VERSION: &str = "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\n";

fn one_command(fixture: &Fixture, fields: &str) {
    fixture.cases(&format!("[[case]]\nid = \"a\"\ncmd = [\"x\"]\n{fields}"));
}

fn status(fixture: &Fixture, oracle: &Path, weavon: &Path) -> String {
    run(fixture.open("run", &[], oracle, weavon)).unwrap();
    fixture.report_statuses().remove("s/f/a#cmd").unwrap()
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
