//! Probe: the smallest thread stack that parses each nesting at a depth.

use std::process::Command;

use weavon_core::{Context, FormatSpec, Reader, ReaderOptions, Sources};

const CONSTRUCTS: &[(&str, &str, &str)] = &[
    ("brace", "{", "}"),
    ("emph", "\\emph{", "}"),
    ("begingroup", "\\begingroup ", "\\endgroup "),
    ("scshape", "\\scshape ", ""),
    ("MakeUppercase", "\\MakeUppercase{", "}"),
    ("proof", "\\begin{proof}", "\\end{proof}"),
    ("alltt", "\\begin{alltt}", "\\end{alltt}"),
];
const FORMATS: &[&str] = &["latex", "latex+raw_tex-latex_macros-smart"];

fn convert(input: &str, format: &str) -> Result<(), String> {
    let Some(Reader::Text(reader)) = weavon_latex_reader::reader("latex") else {
        return Err("no reader".into());
    };
    let mut options = ReaderOptions::default();
    options.extensions = FormatSpec::parse(format).extensions().map_err(|e| e.to_string())?;
    let mut context = Context::pure();
    match reader.read(&Sources::from_text(input), &options, &mut context) {
        Ok(_) => Ok(()),
        Err(e) if e.to_string().contains("nested too deeply") => Err("depth".into()),
        Err(e) => Err(e.to_string()),
    }
}

fn input(name: &str, levels: usize) -> String {
    let (_, open, close) = CONSTRUCTS.iter().find(|c| c.0 == name).copied().unwrap();
    format!("{}x{}", open.repeat(levels), close.repeat(levels))
}

#[test]
#[ignore]
fn probe_child() {
    let var = |k: &str| std::env::var(k).unwrap();
    let stack: usize = var("PROBE_STACK").parse().unwrap();
    let levels: usize = var("PROBE_LEVELS").parse().unwrap();
    let text = input(&var("PROBE_NAME"), levels);
    let format = var("PROBE_FORMAT");
    let outcome = std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || convert(&text, &format))
        .unwrap()
        .join()
        .unwrap();
    println!("PROBE_OUTCOME {outcome:?}");
    assert!(outcome.is_ok() || outcome.as_ref().is_err_and(|e| e == "depth"), "{outcome:?}");
}

fn fits(name: &str, format: &str, levels: usize, stack: usize) -> bool {
    Command::new(std::env::current_exe().unwrap())
        .args(["probe_child", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env("PROBE_STACK", stack.to_string())
        .env("PROBE_LEVELS", levels.to_string())
        .env("PROBE_NAME", name)
        .env("PROBE_FORMAT", format)
        .output()
        .unwrap()
        .status
        .success()
}

/// The smallest stack, in KiB, that parses the input.
fn smallest_kib(name: &str, format: &str, levels: usize) -> usize {
    let (mut lo, mut hi) = (16usize, 64 * 1024usize);
    if !fits(name, format, levels, hi * 1024) {
        return usize::MAX;
    }
    while hi - lo > 4 {
        let mid = (lo + hi) / 2;
        if fits(name, format, levels, mid * 1024) { hi = mid } else { lo = mid }
    }
    hi
}

#[test]
#[ignore]
fn probe_stack_per_level() {
    let levels: Vec<usize> = std::env::var("PROBE_DEPTHS")
        .unwrap_or_else(|_| "32,64,128,129".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    for format in FORMATS {
        for (name, _, _) in CONSTRUCTS {
            let kib: Vec<usize> = levels.iter().map(|&l| smallest_kib(name, format, l)).collect();
            let (a, b) = (levels[1], levels[2]);
            let per_level = (kib[2] as f64 - kib[1] as f64) * 1024.0 / (b - a) as f64;
            println!("ROW {format:40} {name:14} kib={kib:?} bytes_per_level={per_level:.0}");
        }
    }
}
