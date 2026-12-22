//! Runs the source of each paper of the arXiv corpus with the definition
//! commands of `tests/cases/latex.inc`. The papers are not in the repository.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::Path;

use weavon_core::{Host, Timestamp};
use weavon_tex::{Config, Encoding, Engine, Halt, Limits, Problem};

type Files = BTreeMap<String, Vec<u8>>;

struct PaperHost<'a> {
    kernel: &'a Files,
    paper: &'a Files,
}

impl Host for PaperHost<'_> {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        let file = self.kernel.get(path).or_else(|| self.paper.get(path));
        file.cloned().ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn current_time(&mut self) -> Timestamp {
        Timestamp::default()
    }
}

fn unpack_tar(archive: &[u8]) -> io::Result<Files> {
    let text = |bytes: &[u8]| {
        let end = bytes.iter().position(|byte| *byte == 0);
        String::from_utf8_lossy(&bytes[..end.unwrap_or(bytes.len())]).into_owned()
    };
    let mut files = Files::new();
    let mut rest = archive;
    while let Some((header, body)) = rest.split_at_checked(512)
        && header[0] != 0
    {
        let size = usize::from_str_radix(text(&header[124..136]).trim(), 8);
        let size = size.map_err(io::Error::other)?;
        if matches!(header[156], 0 | b'0') {
            let name = text(&header[..100]);
            let name = name.strip_prefix("./").unwrap_or(&name).to_owned();
            files.insert(name, body[..size].to_vec());
        }
        rest = &body[size.next_multiple_of(512).min(body.len())..];
    }
    Ok(files)
}

fn read_paper(path: &Path) -> io::Result<Files> {
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path)?).read_to_end(&mut bytes)?;
    if path.to_string_lossy().ends_with(".tex.gz") {
        return Ok(Files::from([("main.tex".to_owned(), bytes)]));
    }
    unpack_tar(&bytes)
}

#[test]
#[ignore = "needs the papers of WEAVON_ENV, LIM-792"]
fn each_paper_ends_with_no_panic() {
    let Some(corpus) = std::env::var_os("WEAVON_ENV") else {
        return;
    };
    let corpus = Path::new(&corpus).join("corpus/arxiv-probe");
    let cases = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases");
    let kernel = ["setup.inc", "latex.inc"].map(|name| {
        let text = std::fs::read(cases.join(name)).expect("the kernel is present");
        (name.to_owned(), text)
    });
    let kernel = Files::from(kernel);
    let mut paths: Vec<_> = std::fs::read_dir(corpus)
        .expect("the corpus is present")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == "gz"))
        .collect();
    paths.sort();
    let limits = Limits {
        steps: 50_000_000,
        problems: 100_000,
        ..Limits::default()
    };
    let (mut complete, mut definitions, mut most) = (0, 0, 0);
    for path in &paths {
        let paper = read_paper(path).expect("the paper is a complete archive");
        let main = paper
            .iter()
            .filter(|(name, _)| name.ends_with(".tex"))
            .max_by_key(|(_, text)| {
                let start = b"\n\\begin{document}";
                text.windows(start.len()).any(|window| window == start)
            });
        let (name, text) = main.expect("each paper has a TeX file");
        let mut host = PaperHost {
            kernel: &kernel,
            paper: &paper,
        };
        let config = Config {
            encoding: Encoding::Bytes,
            limits,
            ..Config::default()
        };
        let mut engine = Engine::new(&mut host, config).expect("the primitives fit");
        let start = "\\input latex.inc \\let\\document=\\relax\n";
        let result = engine
            .push_text(name, text)
            .and_then(|()| engine.push_text("start", start))
            .and_then(|()| {
                while engine.next_event()?.is_some() {}
                engine.finish()
            });
        most = most.max(engine.steps());
        definitions += engine
            .messages()
            .iter()
            .filter(|text| text.contains("macro:"))
            .count();
        let undefined = Problem::UndefinedControlSequence;
        let problems = engine.diagnostics().len();
        let unknown = engine
            .diagnostics()
            .iter()
            .filter(|found| found.problem == undefined)
            .count();
        println!(
            "{}: {} steps, {problems} problems, {unknown} unknown commands, {}",
            path.display(),
            engine.steps(),
            match result {
                Ok(()) => "complete".to_owned(),
                Err(Halt::Limit(limit)) => format!("{limit:?}"),
            }
        );
        complete += usize::from(result.is_ok());
    }
    println!(
        "{complete} of {} papers complete, {definitions} definitions, at most {most} steps",
        paths.len()
    );
    assert!(paths.len() >= 100 && complete == paths.len());
}
