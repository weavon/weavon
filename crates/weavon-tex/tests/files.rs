//! Checks the names of the files that the engine asks its host for.

use std::io;

use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{Config, Engine, Halt, Problem};

#[derive(Default)]
struct EmptyHost {
    asked: Vec<String>,
}

impl Host for EmptyHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        self.asked.push(path.to_owned());
        Err(io::ErrorKind::NotFound.into())
    }

    fn current_time(&mut self) -> Timestamp {
        PureHost::default().current_time()
    }
}

struct Files {
    asked: Vec<String>,
    not_found: Vec<String>,
}

fn files_of(program: &str) -> Result<Files, Halt> {
    let mut host = EmptyHost::default();
    let config = Config {
        search_path: vec!["/texmf".to_owned(), "../shared".to_owned()],
        ..Config::default()
    };
    let mut engine = Engine::new(&mut host, config)?;
    let program = format!(r"\catcode`\|=0 |catcode`|\=12 {program}");
    engine.push_text("test", program)?;
    engine.run_text()?;
    let mut not_found = Vec::new();
    for found in engine.diagnostics() {
        assert_eq!(found.problem, Problem::FileNotFound);
        not_found.push(found.detail.clone());
    }
    Ok(Files {
        asked: host.asked,
        not_found,
    })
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
            let files = files_of(&command).expect("the program is short");
            assert_eq!(files.not_found, vec![name; reported], "{command}");
            outside.extend(files.asked);
        }
    }
    assert_eq!(outside, Vec::<String>::new());
}

#[test]
fn a_name_without_a_file_does_not_go_to_the_host() {
    let mut asked = Vec::new();
    for name in ["", ".", "..", "a/", "a/.", "a/..", "./", "a/./."] {
        for (command, reported) in [
            (format!(r#"|input "{name}" "#), 1),
            (format!(r#"|openin1="{name}" "#), 0),
            (format!(r#"|font|x="{name}" "#), 1),
        ] {
            let files = files_of(&command).expect("the program is short");
            assert_eq!(files.not_found, vec![name; reported], "{command}");
            asked.extend(files.asked);
        }
    }
    assert_eq!(asked, Vec::<String>::new());
}

#[test]
fn a_file_name_goes_to_the_folder_of_the_job_and_then_to_the_search_path() {
    let files = files_of("|font|x=a/..b |relax|input ./c.tex ").expect("the program is short");
    assert_eq!(files.not_found, ["a/..b", "./c.tex"]);
    let expected = [
        "a/..b.tfm",
        "/texmf/a/..b.tfm",
        "../shared/a/..b.tfm",
        "./c.tex",
        "/texmf/./c.tex",
        "../shared/./c.tex",
    ];
    assert_eq!(files.asked, expected);
}
