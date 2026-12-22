//! Checks the names of the files that the engine asks its host for.

use std::io;

use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{Config, Engine, Halt, Problem};

/// A host with no files that keeps the paths that the engine asks for.
#[derive(Default)]
struct Asked(Vec<String>);

impl Host for Asked {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        self.0.push(path.to_owned());
        Err(io::ErrorKind::NotFound.into())
    }

    fn current_time(&mut self) -> Timestamp {
        PureHost::default().current_time()
    }
}

/// Runs `program`, in which `|` starts a command. Returns the paths and the
/// names of the files that the engine did not find.
fn asked(program: &str) -> Result<(Vec<String>, Vec<String>), Halt> {
    let mut host = Asked::default();
    let config = Config {
        search_path: vec!["/texmf".to_owned(), "../shared".to_owned()],
        ..Config::default()
    };
    let mut engine = Engine::new(&mut host, config)?;
    let program = format!(r"\catcode`\|=0 |catcode`|\=12 {program}");
    engine.push_text("test", program)?;
    engine.run_text()?;
    let mut missing = Vec::new();
    for found in engine.diagnostics() {
        assert_eq!(found.problem, Problem::FileNotFound);
        missing.push(found.detail.clone());
    }
    Ok((host.0, missing))
}

#[test]
fn a_file_name_cannot_leave_the_folders_of_the_job() {
    let mut outside = Vec::new();
    for name in [
        "/etc/passwd",
        "../../etc/passwd",
        "a/../../b",
        "//server/share/a",
        r"\\server\share\a",
        r"\a",
        r"..\a",
        r"a\..\..\b",
        r"C:\a",
        "c:/a",
        "c:a",
    ] {
        for (command, reported) in [
            (format!("|input {name} "), 1),
            (format!("|openin1={name} "), 0),
            (format!("|font|x={name} "), 1),
        ] {
            let (paths, missing) = asked(&command).expect("the program is short");
            assert_eq!(missing, vec![name; reported], "{command}");
            outside.extend(paths);
        }
    }
    assert_eq!(outside, Vec::<String>::new());
}

#[test]
fn a_file_name_goes_to_the_folder_of_the_job_and_then_to_the_search_path() {
    let (paths, missing) =
        asked("|font|x=a/..b |relax|input ./c.tex ").expect("the program is short");
    assert_eq!(missing, ["a/..b", "./c.tex"]);
    let expected = [
        "a/..b.tfm",
        "/texmf/a/..b.tfm",
        "../shared/a/..b.tfm",
        "./c.tex",
        "/texmf/./c.tex",
        "../shared/./c.tex",
    ];
    assert_eq!(paths, expected);
}
